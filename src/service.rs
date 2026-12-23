//! ConnectRPC `PluginLifecycle` and `MetadataPluginService` implementations
//! for TheTVDB API v4 (non-anime Shows and Movies).

use std::sync::Arc;

use suyori_contracts::CONTRACT_VERSION;
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::Struct;
use suyori_contracts::connectrpc::{
    ConnectError, Encodable, RequestContext, Response, ServiceRequest, ServiceResult,
};
use suyori_contracts::suyori::common::v1::{MediaDomain, PageRequest, PageResponse};
use suyori_contracts::suyori::plugin::v1::{
    BatchGetMediaMetadataRequest, BatchGetMediaMetadataResponse, GetEpisodesMetadataRequest,
    GetEpisodesMetadataResponse, GetMediaMetadataRequest, GetMediaMetadataResponse,
    GetMetadataCapabilitiesRequest, GetMetadataCapabilitiesResponse, MetadataCapabilities,
    MetadataPluginService, PluginCategory, PluginManifest, RateLimitBucket,
    SearchMediaMetadataRequest, SearchMediaMetadataResponse,
};
use suyori_plugin_sdk::{ConfigValidation, HealthReport, ManifestBuilder, PluginLifecycle};
use tokio::sync::RwLock;

use crate::config::{TvdbConfig, validate_declarative_config};
use crate::tvdb::{
    self, IMDB_PROVIDER, MAX_BATCH_SIZE, RateLimitSnapshot, TMDB_PROVIDER, TVDB_PROVIDER,
    TokenCache, TvdbError, TvdbRequestContext,
};

/// Plugin manifest identifier registered with Suyori Core.
pub const PLUGIN_ID: &str = "metadata_tvdb";
/// Human-readable display name.
pub const PLUGIN_NAME: &str = "TVDB v4 Metadata";
/// SPDX license identifier matching the repository `LICENSE`.
pub const PLUGIN_LICENSE_SPDX: &str = "AGPL-3.0-or-later";

/// Suyori Metadata plugin backed by TheTVDB API v4.
#[derive(Clone)]
pub struct TvdbMetadataPlugin {
    inner: Arc<TvdbMetadataInner>,
}

struct TvdbMetadataInner {
    manifest: PluginManifest,
    config: TvdbConfig,
    http: Result<reqwest::Client, String>,
    token_cache: TokenCache,
    rate_limit: RwLock<Option<RateLimitSnapshot>>,
}

impl TvdbMetadataPlugin {
    /// Construct a new [`TvdbMetadataPlugin`] from declarative configuration.
    pub fn new(config: TvdbConfig) -> Self {
        let manifest = build_manifest(&config);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(config.request_timeout)
            .user_agent(format!(
                "suyori-plugin-metadata-tvdb/{}",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|err| format!("failed to construct HTTP client: {err}"));

        Self {
            inner: Arc::new(TvdbMetadataInner {
                manifest,
                config,
                http,
                token_cache: TokenCache::new(),
                rate_limit: RwLock::new(None),
            }),
        }
    }

    fn request_context(&self) -> Result<TvdbRequestContext<'_>, ConnectError> {
        self.inner
            .config
            .validate()
            .map_err(|_| ConnectError::failed_precondition("invalid TVDB configuration"))?;
        let client = self
            .inner
            .http
            .as_ref()
            .map_err(|msg| ConnectError::internal(msg.clone()))?;
        Ok(TvdbRequestContext {
            client,
            config: &self.inner.config,
            token_cache: &self.inner.token_cache,
            rate_limit: &self.inner.rate_limit,
        })
    }
}

impl PluginLifecycle for TvdbMetadataPlugin {
    fn manifest(&self) -> &PluginManifest {
        &self.inner.manifest
    }

    async fn health_check(&self) -> HealthReport {
        let Ok(ctx) = self.request_context() else {
            return HealthReport::unhealthy("HTTP client initialization failed");
        };

        if self.inner.config.api_key.is_none() {
            return HealthReport::unhealthy("TVDB API key not configured (set TVDB_API_KEY_FILE)");
        }

        match tvdb::ensure_authenticated(&ctx).await {
            Ok(()) => HealthReport::healthy("TVDB v4 API authenticated and reachable"),
            Err(TvdbError::RateLimited(msg)) => HealthReport::degraded(msg),
            Err(TvdbError::Unauthorized(msg)) => HealthReport::unhealthy(msg),
            Err(err) => HealthReport::unhealthy(format!("TVDB v4 API unreachable: {err}")),
        }
    }

    async fn validate_config(&self, config: Option<&Struct>) -> ConfigValidation {
        validate_declarative_config(&self.inner.config, config)
    }

    async fn rate_limits(&self) -> Vec<RateLimitBucket> {
        let guard = self.inner.rate_limit.read().await;
        match guard.as_ref() {
            Some(snapshot) => vec![snapshot.to_proto()],
            None => Vec::new(),
        }
    }
}

impl MetadataPluginService for TvdbMetadataPlugin {
    async fn get_metadata_capabilities<'a>(
        &'a self,
        _ctx: RequestContext,
        _request: ServiceRequest<'_, GetMetadataCapabilitiesRequest>,
    ) -> ServiceResult<impl Encodable<GetMetadataCapabilitiesResponse> + Send + use<'a>> {
        let capabilities = MetadataCapabilities {
            supported_domains: vec![
                EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
            ],
            supported_id_providers: vec![
                TVDB_PROVIDER.to_owned(),
                IMDB_PROVIDER.to_owned(),
                TMDB_PROVIDER.to_owned(),
            ],
            supports_episodes: true,
            supports_relations: false,
            supports_artwork: true,
            supports_search: true,
            max_batch_size: MAX_BATCH_SIZE,
            native_id_provider: TVDB_PROVIDER.to_owned(),
            ..Default::default()
        };

        Ok(Response::new(GetMetadataCapabilitiesResponse {
            capabilities: MessageField::some(capabilities),
            ..Default::default()
        }))
    }

    async fn get_media_metadata<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, GetMediaMetadataRequest>,
    ) -> ServiceResult<impl Encodable<GetMediaMetadataResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        let ext_id = req
            .external_id
            .into_option()
            .ok_or_else(|| ConnectError::invalid_argument("external_id is required"))?;
        let domain = require_show_or_movie_domain(ext_id.domain)?;

        let ctx = self.request_context()?;
        let mut metadata = tvdb::fetch_media_metadata(&ctx, domain, &ext_id)
            .await
            .map_err(map_tvdb_error)?;

        tvdb::prioritize(&mut metadata, &req.preferred_languages);
        Ok(Response::new(GetMediaMetadataResponse {
            metadata: MessageField::some(metadata),
            ..Default::default()
        }))
    }

    async fn batch_get_media_metadata<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, BatchGetMediaMetadataRequest>,
    ) -> ServiceResult<impl Encodable<BatchGetMediaMetadataResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        let max_items = usize::try_from(MAX_BATCH_SIZE).unwrap_or(20);
        if req.external_ids.len() > max_items {
            return Err(ConnectError::invalid_argument(format!(
                "batch size {} exceeds max_batch_size {MAX_BATCH_SIZE}",
                req.external_ids.len()
            )));
        }

        let mut validated = Vec::with_capacity(req.external_ids.len());
        for ext in &req.external_ids {
            let domain = require_show_or_movie_domain(ext.domain)?;
            tvdb::validate_id(ext).map_err(map_tvdb_error)?;
            validated.push((domain, ext));
        }

        let ctx = self.request_context()?;
        let mut items = Vec::with_capacity(validated.len());
        for (domain, ext) in validated {
            match tvdb::fetch_media_metadata(&ctx, domain, ext).await {
                Ok(mut meta) => {
                    tvdb::prioritize(&mut meta, &req.preferred_languages);
                    items.push(meta);
                }
                Err(TvdbError::NotFound(_)) => continue,
                Err(err) => return Err(map_tvdb_error(err)),
            }
        }

        Ok(Response::new(BatchGetMediaMetadataResponse {
            items,
            ..Default::default()
        }))
    }

    async fn get_episodes_metadata<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, GetEpisodesMetadataRequest>,
    ) -> ServiceResult<impl Encodable<GetEpisodesMetadataResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        let ext_id = req
            .external_id
            .into_option()
            .ok_or_else(|| ConnectError::invalid_argument("external_id is required"))?;
        require_show_domain(ext_id.domain)?;

        let ctx = self.request_context()?;
        let episodes = tvdb::fetch_localized_episodes(
            &ctx,
            &ext_id,
            req.season_number,
            &req.preferred_languages,
        )
        .await
        .map_err(map_tvdb_error)?;

        Ok(Response::new(GetEpisodesMetadataResponse {
            episodes,
            ..Default::default()
        }))
    }

    async fn search_media_metadata<'a>(
        &'a self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, SearchMediaMetadataRequest>,
    ) -> ServiceResult<impl Encodable<SearchMediaMetadataResponse> + Send + use<'a>> {
        let req = request.to_owned_message();
        let domain = validate_search_domain(req.domain)?;
        let (page_index, page_size) = parse_tvdb_page(req.page.as_option())?;

        let ctx = self.request_context()?;
        let (items, page_meta) = tvdb::search_media(
            &ctx,
            domain,
            &req.query,
            req.release_year,
            page_index,
            page_size,
        )
        .await
        .map_err(map_tvdb_error)?;

        Ok(Response::new(SearchMediaMetadataResponse {
            items,
            page: MessageField::some(PageResponse {
                next_page_token: page_meta.next_page_token,
                total_size: page_meta.total_size,
                ..Default::default()
            }),
            ..Default::default()
        }))
    }
}

fn build_manifest(config: &TvdbConfig) -> PluginManifest {
    let mut builder = ManifestBuilder::new(
        PLUGIN_ID,
        PLUGIN_NAME,
        env!("CARGO_PKG_VERSION"),
        PLUGIN_LICENSE_SPDX,
    )
    .category(PluginCategory::PLUGIN_CATEGORY_METADATA)
    .domain(MediaDomain::MEDIA_DOMAIN_SHOW)
    .domain(MediaDomain::MEDIA_DOMAIN_MOVIE)
    .supports_batching(true);

    if let Some(host) = config.egress_host_hint() {
        builder = builder.egress_host(host);
    }

    builder.build().unwrap_or_else(|_| PluginManifest {
        id: PLUGIN_ID.to_owned(),
        name: PLUGIN_NAME.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        contract_version: CONTRACT_VERSION.to_owned(),
        license_spdx: PLUGIN_LICENSE_SPDX.to_owned(),
        categories: vec![EnumValue::from(PluginCategory::PLUGIN_CATEGORY_METADATA)],
        supported_domains: vec![
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
        ],
        supports_batching: true,
        ..Default::default()
    })
}

fn require_show_or_movie_domain(
    domain: EnumValue<MediaDomain>,
) -> Result<MediaDomain, ConnectError> {
    match domain {
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_SHOW) => Ok(MediaDomain::MEDIA_DOMAIN_SHOW),
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_MOVIE) => Ok(MediaDomain::MEDIA_DOMAIN_MOVIE),
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_ANIME) => Err(ConnectError::invalid_argument(
            "metadata_tvdb strictly rejects MEDIA_DOMAIN_ANIME; only MEDIA_DOMAIN_SHOW and MEDIA_DOMAIN_MOVIE are supported",
        )),
        _ => Err(ConnectError::invalid_argument(
            "metadata_tvdb requires domain MEDIA_DOMAIN_SHOW or MEDIA_DOMAIN_MOVIE",
        )),
    }
}

fn require_show_domain(domain: EnumValue<MediaDomain>) -> Result<(), ConnectError> {
    match domain {
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_SHOW) => Ok(()),
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_ANIME) => Err(ConnectError::invalid_argument(
            "metadata_tvdb strictly rejects MEDIA_DOMAIN_ANIME; only MEDIA_DOMAIN_SHOW supports episodes",
        )),
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_MOVIE) => Err(ConnectError::invalid_argument(
            "MEDIA_DOMAIN_MOVIE does not support episodic metadata",
        )),
        _ => Err(ConnectError::invalid_argument(
            "GetEpisodesMetadata requires MEDIA_DOMAIN_SHOW",
        )),
    }
}

fn validate_search_domain(domain: EnumValue<MediaDomain>) -> Result<MediaDomain, ConnectError> {
    match domain {
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_SHOW) => Ok(MediaDomain::MEDIA_DOMAIN_SHOW),
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_MOVIE) => Ok(MediaDomain::MEDIA_DOMAIN_MOVIE),
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED) => {
            Ok(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED)
        }
        EnumValue::Known(MediaDomain::MEDIA_DOMAIN_ANIME) => Err(ConnectError::invalid_argument(
            "metadata_tvdb strictly rejects MEDIA_DOMAIN_ANIME; only MEDIA_DOMAIN_SHOW and MEDIA_DOMAIN_MOVIE are supported",
        )),
        EnumValue::Unknown(_) => Err(ConnectError::invalid_argument("unknown media domain")),
    }
}

fn parse_tvdb_page(page: Option<&PageRequest>) -> Result<(u32, u32), ConnectError> {
    let Some(req) = page else {
        return Ok((0, 20));
    };
    let page_index = if req.page_token.trim().is_empty() {
        0
    } else {
        req.page_token.trim().parse::<u32>().map_err(|_| {
            ConnectError::invalid_argument(format!("invalid page_token `{}`", req.page_token))
        })?
    };
    let page_size = if req.page_size == 0 {
        20
    } else {
        req.page_size.clamp(1, 50)
    };
    Ok((page_index, page_size))
}

fn map_tvdb_error(err: TvdbError) -> ConnectError {
    match err {
        TvdbError::InvalidArgument(msg) => ConnectError::invalid_argument(msg),
        TvdbError::NotFound(msg) => ConnectError::not_found(msg),
        TvdbError::Unauthorized(msg) => ConnectError::unauthenticated(msg),
        TvdbError::Forbidden(msg) => ConnectError::permission_denied(msg),
        TvdbError::RateLimited(msg) => ConnectError::resource_exhausted(msg),
        TvdbError::Upstream(msg) => ConnectError::unavailable(msg),
    }
}
