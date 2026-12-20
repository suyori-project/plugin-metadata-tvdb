//! Official Suyori TheTVDB API v4 metadata plugin (non-anime Shows and Movies).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod service;
pub mod tvdb;

use std::sync::Arc;

use suyori_contracts::connectrpc::Router;
use suyori_contracts::suyori::plugin::v1::MetadataPluginServiceExt;
use suyori_plugin_sdk::PluginServer;

pub use config::{TvdbConfig, TvdbConfigError};
pub use service::{PLUGIN_ID, PLUGIN_LICENSE_SPDX, PLUGIN_NAME, TvdbMetadataPlugin};

/// Assemble a ConnectRPC [`Router`] exposing `PluginService` and `MetadataPluginService`.
///
/// Suitable for mounting in-process inside `plugin-runner` or testing in memory.
pub fn build_router(config: TvdbConfig) -> Router {
    build_server(config).into_router()
}

/// Expose the ConnectRPC endpoints and SDK HTTP probes on the same socket.
pub fn build_axum_router(config: TvdbConfig) -> suyori_plugin_sdk::axum::Router {
    build_server(config).into_axum_router()
}

/// Register all services on the same TVDB HTTP client and token cache.
pub fn build_server(config: TvdbConfig) -> PluginServer {
    let plugin = TvdbMetadataPlugin::new(config);
    let shared = Arc::new(plugin.clone());
    PluginServer::with_lifecycle(plugin)
        .register(|router| MetadataPluginServiceExt::register(shared, router))
}
