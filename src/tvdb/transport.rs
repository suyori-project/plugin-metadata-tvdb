//! Single-flight bearer token cache and authenticated TVDB requests.

use std::time::Instant;

use reqwest::{RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use suyori_plugin_sdk::SecretString;
use tokio::sync::{Mutex, RwLock};

use super::wire::{LoginData, LoginRequest, TvdbEnvelope};
use super::{RateLimitSnapshot, TvdbConfig, TvdbError, TvdbRequestContext, quota};

#[derive(Clone)]
struct CachedToken {
    value: SecretString,
    expires_at: Instant,
}

/// Concurrency-safe, single-flight bearer JWT cache backed by `POST /login`.
#[derive(Default)]
pub struct TokenCache {
    cached: RwLock<Option<CachedToken>>,
    refresh_guard: Mutex<()>,
}

impl TokenCache {
    /// Create an empty token cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Return a valid cached JWT token, or acquire a new one via `POST /login`.
    pub async fn get_or_login(
        &self,
        client: &reqwest::Client,
        config: &TvdbConfig,
        rate_limit: &RwLock<Option<RateLimitSnapshot>>,
    ) -> Result<SecretString, TvdbError> {
        {
            let guard = self.cached.read().await;
            if let Some(entry) = guard.as_ref()
                && Instant::now() < entry.expires_at
            {
                return Ok(entry.value.clone());
            }
        }

        let _refresh_lock = self.refresh_guard.lock().await;
        {
            let guard = self.cached.read().await;
            if let Some(entry) = guard.as_ref()
                && Instant::now() < entry.expires_at
            {
                return Ok(entry.value.clone());
            }
        }

        let fresh = perform_login(client, config, rate_limit).await?;
        let expires_at = Instant::now()
            .checked_add(config.token_ttl)
            .ok_or_else(|| TvdbError::InvalidArgument("invalid TVDB token lifetime".into()))?;
        {
            let mut guard = self.cached.write().await;
            *guard = Some(CachedToken {
                value: fresh.clone(),
                expires_at,
            });
        }
        Ok(fresh)
    }

    /// Clear the cached JWT if it still matches `failed_token` (used on HTTP 401 retry).
    pub async fn invalidate_if_matches(&self, failed_token: &SecretString) {
        let mut guard = self.cached.write().await;
        if guard
            .as_ref()
            .is_some_and(|entry| entry.value == *failed_token)
        {
            *guard = None;
        }
    }
}

/// Require a live authenticated response even when a bearer token is cached.
pub async fn ensure_authenticated(ctx: &TvdbRequestContext<'_>) -> Result<(), TvdbError> {
    #[derive(serde::Deserialize)]
    struct Language {
        id: String,
    }
    let languages: TvdbEnvelope<Vec<Language>> = get_json_authed(ctx, "/languages", &[]).await?;
    if languages
        .data
        .is_some_and(|rows| rows.iter().any(|l| !l.id.trim().is_empty()))
    {
        Ok(())
    } else {
        Err(TvdbError::Upstream("TVDB returned no languages".into()))
    }
}

async fn perform_login(
    client: &reqwest::Client,
    config: &TvdbConfig,
    rate_limit: &RwLock<Option<RateLimitSnapshot>>,
) -> Result<SecretString, TvdbError> {
    let api_key = config.api_key.as_ref().ok_or_else(|| {
        TvdbError::Unauthorized(
            "TVDB API key not configured (set TVDB_API_KEY_FILE to a file:// secret path)".into(),
        )
    })?;

    let base = config.api_base.trim_end_matches('/');
    let url = format!("{base}/login");
    let body = LoginRequest {
        apikey: api_key.expose(),
        pin: config.pin.as_ref().map(|p| p.expose()),
    };

    let request = client.post(&url).json(&body);
    let response: TvdbEnvelope<LoginData> = send(request, rate_limit, true).await?;
    let token = response
        .data
        .map(|d| d.token)
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| TvdbError::Upstream("TVDB login returned no token".into()))?;
    Ok(SecretString::new(token.trim().to_owned()))
}

pub(super) async fn get_json_authed<T: DeserializeOwned>(
    ctx: &TvdbRequestContext<'_>,
    path: &str,
    query: &[(&str, &str)],
) -> Result<TvdbEnvelope<T>, TvdbError> {
    let base = ctx.config.api_base.trim_end_matches('/');
    let url = format!("{base}{path}");
    let mut retried = false;
    loop {
        quota::check(ctx.rate_limit).await?;
        let token = ctx
            .token_cache
            .get_or_login(ctx.client, ctx.config, ctx.rate_limit)
            .await?;
        let request = ctx
            .client
            .get(&url)
            .bearer_auth(token.expose())
            .query(query);
        let result = send(request, ctx.rate_limit, false).await;
        match result {
            Err(TvdbError::Unauthorized(_)) => {
                ctx.token_cache.invalidate_if_matches(&token).await;
                if retried {
                    return result;
                }
                retried = true;
            }
            other => return other,
        }
    }
}

async fn send<T: DeserializeOwned>(
    request: RequestBuilder,
    budget: &quota::Budget,
    login: bool,
) -> Result<TvdbEnvelope<T>, TvdbError> {
    quota::check(budget).await?;
    let response = request
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| TvdbError::Upstream("TVDB transport failed".into()))?;
    let status = response.status();
    quota::observe(
        budget,
        response.headers(),
        status == StatusCode::TOO_MANY_REQUESTS,
    )
    .await;
    match status {
        StatusCode::TOO_MANY_REQUESTS => {
            quota::check(budget).await?;
            return Err(TvdbError::RateLimited("TVDB returned HTTP 429".into()));
        }
        StatusCode::UNAUTHORIZED => {
            return Err(TvdbError::Unauthorized("TVDB rejected credentials".into()));
        }
        StatusCode::FORBIDDEN => return Err(TvdbError::Forbidden("TVDB denied access".into())),
        StatusCode::BAD_REQUEST if login => {
            return Err(TvdbError::Unauthorized("TVDB rejected login".into()));
        }
        StatusCode::BAD_REQUEST => {
            return Err(TvdbError::InvalidArgument(
                "TVDB rejected request parameters".into(),
            ));
        }
        StatusCode::NOT_FOUND | StatusCode::GONE if !login => {
            return Err(TvdbError::NotFound("TVDB record unavailable".into()));
        }
        code if !code.is_success() => {
            return Err(TvdbError::Upstream(format!(
                "TVDB returned HTTP {}",
                code.as_u16()
            )));
        }
        _ => {}
    }

    let envelope: TvdbEnvelope<T> = response
        .json()
        .await
        .map_err(|_| TvdbError::Upstream("invalid TVDB JSON response".into()))?;
    if envelope.status.eq_ignore_ascii_case("success") {
        return Ok(envelope);
    }
    if !login
        && envelope.message.as_deref().is_some_and(|m| {
            matches!(
                m.trim().to_ascii_lowercase().as_str(),
                "not found" | "notfoundexception: not found"
            )
        })
    {
        return Err(TvdbError::NotFound("TVDB record unavailable".into()));
    }
    Err(TvdbError::Upstream(
        "TVDB returned an unsuccessful response".into(),
    ))
}
