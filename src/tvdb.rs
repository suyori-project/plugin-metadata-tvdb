//! TVDB API v4 client, authentication, and Show and Movie metadata mapping.

mod episodes;
mod fields;
mod language;
mod media;
mod quota;
mod search;
mod transport;
mod wire;

use suyori_contracts::suyori::common::v1::{ExternalId, MediaDomain};
use thiserror::Error;
use tokio::sync::RwLock;

use crate::config::TvdbConfig;
use transport::get_json_authed;
use wire::{TvdbEnvelope, TvdbRemoteIdMatch};

pub use episodes::{fetch_episodes_metadata, fetch_localized_episodes};
pub use fields::map_tvdb_status;
pub use language::normalize_tvdb_language;
pub(crate) use language::prioritize;
pub use media::fetch_media_metadata;
pub use quota::RateLimitSnapshot;
pub use search::search_media;
pub use transport::{TokenCache, ensure_authenticated};

/// TVDB external ID provider identifier.
pub const TVDB_PROVIDER: &str = "tvdb";
/// IMDb external ID provider identifier.
pub const IMDB_PROVIDER: &str = "imdb";
/// TMDB external ID provider identifier.
pub const TMDB_PROVIDER: &str = "tmdb";
/// Rate-limit bucket identifier reported via `GetRateLimitStatus`.
pub const RATE_LIMIT_BUCKET_NAME: &str = "tvdb_v4";
/// Maximum batch size advertised by `GetMetadataCapabilities`.
pub const MAX_BATCH_SIZE: u32 = 20;

/// Paginated TVDB response metadata.
#[derive(Debug, Clone, Default)]
pub struct PageMeta {
    /// Next page token (empty when no more pages exist).
    pub next_page_token: String,
    /// Optional total item count reported by TVDB.
    pub total_size: Option<u64>,
}

/// Errors raised while authenticating or querying the TVDB v4 REST API.
#[derive(Debug, Error)]
pub enum TvdbError {
    /// Caller supplied invalid arguments.
    #[error("invalid TVDB metadata request: {0}")]
    InvalidArgument(String),

    /// Requested media or resource was not found.
    #[error("TVDB resource not found: {0}")]
    NotFound(String),

    /// Missing or rejected TVDB v4 authentication credentials.
    #[error("TVDB authentication failed: {0}")]
    Unauthorized(String),

    /// Valid authentication with insufficient access.
    #[error("TVDB permission denied: {0}")]
    Forbidden(String),

    /// TVDB rate limit exceeded (HTTP 429).
    #[error("TVDB rate limit exceeded: {0}")]
    RateLimited(String),

    /// Upstream HTTP transport or JSON decoding failure.
    #[error("TVDB upstream error: {0}")]
    Upstream(String),
}

/// Shared execution context for outbound TVDB v4 HTTP calls.
pub struct TvdbRequestContext<'a> {
    /// Reusable `reqwest` HTTP client.
    pub client: &'a reqwest::Client,
    /// Active TVDB configuration.
    pub config: &'a TvdbConfig,
    /// Shared bearer JWT token cache.
    pub token_cache: &'a TokenCache,
    /// Shared rate-limit snapshot updated from response headers.
    pub rate_limit: &'a RwLock<Option<RateLimitSnapshot>>,
}

fn parse_provider_id(raw: &str) -> Option<u64> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u64>().ok().filter(|n| *n > 0)
}

pub(crate) fn validate_id(external_id: &ExternalId) -> Result<(), TvdbError> {
    let valid = match external_id.provider.trim().to_ascii_lowercase().as_str() {
        "" | TVDB_PROVIDER | TMDB_PROVIDER => parse_provider_id(external_id.value.trim()).is_some(),
        IMDB_PROVIDER => external_id
            .value
            .trim()
            .strip_prefix("tt")
            .and_then(parse_provider_id)
            .is_some(),
        _ => false,
    };
    valid.then_some(()).ok_or_else(|| {
        TvdbError::InvalidArgument("expected a positive TVDB/TMDB ID or IMDb title ID".into())
    })
}

async fn resolve_tvdb_id(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    external_id: &ExternalId,
) -> Result<u64, TvdbError> {
    if !matches!(
        domain,
        MediaDomain::MEDIA_DOMAIN_SHOW | MediaDomain::MEDIA_DOMAIN_MOVIE
    ) || external_id.domain != domain
    {
        return Err(TvdbError::InvalidArgument(
            "expected a matching Show or Movie external ID".into(),
        ));
    }
    validate_id(external_id)?;
    let raw = external_id.value.trim();
    match external_id.provider.trim().to_ascii_lowercase().as_str() {
        "" | TVDB_PROVIDER => parse_provider_id(raw)
            .ok_or_else(|| TvdbError::InvalidArgument("invalid TVDB ID".into())),
        _ => find_by_remote_id(ctx, domain, raw).await,
    }
}

async fn find_by_remote_id(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    remote_id: &str,
) -> Result<u64, TvdbError> {
    let path = format!("/search/remoteid/{remote_id}");
    let envelope: TvdbEnvelope<Vec<TvdbRemoteIdMatch>> = get_json_authed(ctx, &path, &[]).await?;
    let matches = envelope.data.unwrap_or_default();

    let mut found = matches.into_iter().filter_map(|entry| match domain {
        MediaDomain::MEDIA_DOMAIN_SHOW => entry.series.map(|s| s.id),
        MediaDomain::MEDIA_DOMAIN_MOVIE => entry.movie.map(|m| m.id),
        _ => None,
    });

    let Some(id) = found.next().filter(|id| *id > 0) else {
        return Err(TvdbError::NotFound("no matching TVDB record".into()));
    };
    if found.any(|other| other != id) {
        return Err(TvdbError::InvalidArgument(
            "ambiguous remote ID, supply a TVDB ID".into(),
        ));
    }
    Ok(id)
}
