//! Configuration loading and validation for `suyori-plugin-metadata-tvdb`.

use std::env;
use std::time::Duration;

use suyori_contracts::buffa_types::google::protobuf::{Struct, value::Kind};
use suyori_plugin_sdk::{ConfigValidation, SecretString, read_secret_file};
use thiserror::Error;
use url::Url;

/// Default TheTVDB API v4 base URL.
pub const DEFAULT_TVDB_API_BASE: &str = "https://api4.thetvdb.com/v4";
/// Default cached bearer JWT lifetime (23 hours; TVDB v4 tokens last ~1 month).
pub const DEFAULT_TOKEN_TTL_SECS: u64 = 23 * 3600;
/// Default outbound HTTP timeout in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;

/// Environment variable overriding the TVDB v4 REST API base URL.
pub const ENV_TVDB_API_BASE: &str = "TVDB_API_BASE";
/// Environment variable pointing to a `file://` secret containing the TVDB v4 API key.
pub const ENV_TVDB_API_KEY_FILE: &str = "TVDB_API_KEY_FILE";
/// Environment variable pointing to an optional `file://` secret containing a TVDB subscriber PIN.
pub const ENV_TVDB_PIN_FILE: &str = "TVDB_PIN_FILE";
/// Environment variable overriding the cached JWT lifetime in seconds.
pub const ENV_TVDB_TOKEN_TTL_SECS: &str = "TVDB_TOKEN_TTL_SECS";
/// Environment variable overriding the outbound HTTP timeout in milliseconds.
pub const ENV_TVDB_TIMEOUT_MS: &str = "TVDB_TIMEOUT_MS";

/// Errors raised while loading or validating [`TvdbConfig`].
#[derive(Debug, Error)]
pub enum TvdbConfigError {
    /// Configured URL is invalid or uses an unsupported scheme.
    #[error("invalid URL for `{field}`: {reason}")]
    InvalidUrl {
        /// Field name.
        field: &'static str,
        /// Safe diagnostic description.
        reason: String,
    },

    /// Failed to read a secret file via `suyori_plugin_sdk::read_secret_file`.
    #[error("secret load failure for `{field}`: {source}")]
    SecretRead {
        /// Field name.
        field: &'static str,
        /// Underlying SDK error (redacted).
        #[source]
        source: suyori_plugin_sdk::SdkError,
    },

    /// Environment variable value failed parsing or validation.
    #[error("invalid value for `{field}`: {reason}")]
    InvalidValue {
        /// Field name.
        field: &'static str,
        /// Safe diagnostic description.
        reason: String,
    },
}

/// Runtime configuration for `suyori-plugin-metadata-tvdb`.
#[derive(Debug, Clone)]
pub struct TvdbConfig {
    /// TVDB v4 REST API base URL (without trailing slash).
    pub api_base: String,
    /// TVDB v4 project API key loaded strictly from a `file://` secret file.
    pub api_key: Option<SecretString>,
    /// Optional TVDB v4 subscriber PIN loaded strictly from a `file://` secret file.
    pub pin: Option<SecretString>,
    /// Maximum time to reuse a cached bearer JWT before refreshing via `POST /login`.
    pub token_ttl: Duration,
    /// Outbound HTTP request timeout.
    pub request_timeout: Duration,
}

impl Default for TvdbConfig {
    fn default() -> Self {
        Self {
            api_base: DEFAULT_TVDB_API_BASE.to_owned(),
            api_key: None,
            pin: None,
            token_ttl: Duration::from_secs(DEFAULT_TOKEN_TTL_SECS),
            request_timeout: Duration::from_millis(DEFAULT_TIMEOUT_MS),
        }
    }
}

impl TvdbConfig {
    /// Override the TVDB v4 API base URL (useful for local tests or proxies).
    pub fn with_api_base(mut self, base: impl Into<String>) -> Self {
        self.api_base = base.into().trim_end_matches('/').to_owned();
        self
    }

    /// Load the TVDB v4 API key from an absolute `file://` URI.
    pub fn with_api_key_file(mut self, uri_or_path: &str) -> Result<Self, TvdbConfigError> {
        let key = read_mounted_secret(uri_or_path, ENV_TVDB_API_KEY_FILE)?;
        self.api_key = Some(key);
        Ok(self)
    }

    /// Load an optional TVDB subscriber PIN from an absolute `file://` URI.
    pub fn with_pin_file(mut self, uri_or_path: &str) -> Result<Self, TvdbConfigError> {
        let pin = read_mounted_secret(uri_or_path, ENV_TVDB_PIN_FILE)?;
        self.pin = Some(pin);
        Ok(self)
    }

    /// Override the cached JWT token lifetime.
    pub fn with_token_ttl(mut self, ttl: Duration) -> Self {
        self.token_ttl = ttl;
        self
    }

    /// Override the outbound HTTP timeout.
    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    /// Load configuration from environment variables and `file://` secret paths.
    pub fn from_env() -> Result<Self, TvdbConfigError> {
        let mut cfg = Self::default();

        if let Some(base) = non_empty_env(ENV_TVDB_API_BASE) {
            cfg.api_base = base.trim_end_matches('/').to_owned();
        }
        if let Some(key_file) = non_empty_env(ENV_TVDB_API_KEY_FILE) {
            cfg = cfg.with_api_key_file(&key_file)?;
        }
        if let Some(pin_file) = non_empty_env(ENV_TVDB_PIN_FILE) {
            cfg = cfg.with_pin_file(&pin_file)?;
        }
        if let Some(raw_ttl) = non_empty_env(ENV_TVDB_TOKEN_TTL_SECS) {
            let secs: u64 = raw_ttl
                .parse()
                .map_err(|err| TvdbConfigError::InvalidValue {
                    field: ENV_TVDB_TOKEN_TTL_SECS,
                    reason: format!("{err}"),
                })?;
            if secs == 0 {
                return Err(TvdbConfigError::InvalidValue {
                    field: ENV_TVDB_TOKEN_TTL_SECS,
                    reason: "must be greater than zero".into(),
                });
            }
            cfg.token_ttl = Duration::from_secs(secs);
        }
        if let Some(raw_timeout) = non_empty_env(ENV_TVDB_TIMEOUT_MS) {
            let ms: u64 = raw_timeout
                .parse()
                .map_err(|err| TvdbConfigError::InvalidValue {
                    field: ENV_TVDB_TIMEOUT_MS,
                    reason: format!("{err}"),
                })?;
            if ms == 0 {
                return Err(TvdbConfigError::InvalidValue {
                    field: ENV_TVDB_TIMEOUT_MS,
                    reason: "must be greater than zero".into(),
                });
            }
            cfg.request_timeout = Duration::from_millis(ms);
        }

        cfg.validate()?;
        if cfg.api_key.is_none() {
            return Err(TvdbConfigError::InvalidValue {
                field: ENV_TVDB_API_KEY_FILE,
                reason: "a mounted project key is required".into(),
            });
        }
        Ok(cfg)
    }

    /// Validate that `api_base` uses HTTP or HTTPS with a valid host.
    pub fn validate(&self) -> Result<Url, TvdbConfigError> {
        validate_http_url(&self.api_base, ENV_TVDB_API_BASE)
    }

    /// Extract the egress host hint for `PluginManifest.egress_hosts_hint`.
    pub fn egress_host_hint(&self) -> Option<String> {
        let parsed = Url::parse(&self.api_base).ok()?;
        let host = parsed.host_str()?;
        match parsed.port() {
            Some(port) => Some(format!("{host}:{port}")),
            None => Some(host.to_owned()),
        }
    }
}

/// Validate declarative configuration passed via `PluginService::ValidateConfig`.
pub fn validate_declarative_config(
    active: &TvdbConfig,
    override_cfg: Option<&Struct>,
) -> ConfigValidation {
    let mut validation = ConfigValidation::ok();

    if let Err(err) = active.validate() {
        validation = validation.with_error(err.to_string());
    }

    if active.api_key.is_none() {
        validation = validation.with_error("TVDB_API_KEY_FILE is required");
    }

    let Some(cfg) = override_cfg else {
        return validation;
    };

    if let Some(val) = cfg.fields.get("api_base") {
        match &val.kind {
            Some(Kind::StringValue(raw)) => {
                if let Err(err) = validate_http_url(raw, ENV_TVDB_API_BASE) {
                    validation = validation.with_error(err.to_string());
                }
            }
            _ => {
                validation = validation.with_error("api_base must be a string");
            }
        }
    }

    if let Some(val) = cfg.fields.get("token_ttl_secs") {
        match &val.kind {
            Some(Kind::NumberValue(secs)) if secs.is_finite() && *secs > 0.0 => {}
            _ => {
                validation = validation.with_error("token_ttl_secs must be a positive number");
            }
        }
    }

    if let Some(val) = cfg.fields.get("timeout_ms") {
        match &val.kind {
            Some(Kind::NumberValue(ms)) if ms.is_finite() && *ms > 0.0 => {}
            _ => {
                validation = validation.with_error("timeout_ms must be a positive number");
            }
        }
    }

    validation
}

fn read_mounted_secret(raw: &str, field: &'static str) -> Result<SecretString, TvdbConfigError> {
    let invalid = || TvdbConfigError::InvalidValue {
        field,
        reason: "expected an absolute file:// URI for a non-empty secret".into(),
    };
    if !raw.starts_with("file:///") {
        return Err(invalid());
    }
    let value =
        read_secret_file(raw).map_err(|source| TvdbConfigError::SecretRead { field, source })?;
    if value.expose().trim().is_empty() {
        return Err(invalid());
    }
    Ok(value)
}

fn validate_http_url(raw: &str, field: &'static str) -> Result<Url, TvdbConfigError> {
    let parsed = Url::parse(raw).map_err(|err| TvdbConfigError::InvalidUrl {
        field,
        reason: err.to_string(),
    })?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => {
            return Err(TvdbConfigError::InvalidUrl {
                field,
                reason: format!("unsupported scheme `{other}`"),
            });
        }
    }
    if !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return Err(TvdbConfigError::InvalidUrl {
            field,
            reason: "credentials, query and fragment are forbidden".into(),
        });
    }
    if parsed.host_str().is_none() {
        return Err(TvdbConfigError::InvalidUrl {
            field,
            reason: "URL must contain a host".into(),
        });
    }
    Ok(parsed)
}

fn non_empty_env(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_api_key_and_pin_secrets() {
        let cfg = TvdbConfig {
            api_key: Some(SecretString::new("super-sensitive-tvdb-key")),
            pin: Some(SecretString::new("super-sensitive-tvdb-pin")),
            ..Default::default()
        };
        let debug_str = format!("{cfg:?}");
        assert!(!debug_str.contains("super-sensitive-tvdb-key"));
        assert!(!debug_str.contains("super-sensitive-tvdb-pin"));
        assert!(debug_str.contains("REDACTED"));
    }

    #[test]
    fn requires_file_uris_and_rejects_sensitive_base_urls() {
        assert!(TvdbConfig::default().with_api_key_file("inline").is_err());
        assert!(TvdbConfig::default().with_pin_file("/relative").is_err());
        assert!(
            TvdbConfig::default()
                .with_api_base("https://example.com/v4?value=x")
                .validate()
                .is_err()
        );
        assert!(
            TvdbConfig::default()
                .with_api_base("https://alice@example.com/v4")
                .validate()
                .is_err()
        );
    }

    #[test]
    fn rejects_invalid_scheme_url() {
        let cfg = TvdbConfig::default().with_api_base("ftp://example.invalid/v4");
        assert!(cfg.validate().is_err());
    }
}
