# Suyori TVDB v4 Metadata Plugin

> **Status:** Pre-alpha plugin — paused pending Milestone 1. Verified against loopback mocks only; live TVDB v4 JSON `null` collection handling and `preferred_languages` episode localization are tracked for post-Milestone 1. See [issue #1](https://github.com/suyori-project/plugin-metadata-tvdb/issues/1) and the [Suyori Roadmap](https://github.com/orgs/suyori-project/projects/1).

Official TheTVDB API v4 metadata plugin for [Suyori](https://github.com/suyori-project), licensed under `AGPL-3.0-or-later`.

`suyori-plugin-metadata-tvdb` translates TheTVDB v4 REST responses into Suyori's `MetadataPluginService` ConnectRPC contract strictly for the non-anime `Show` and `Movie` domains.

## Capabilities

- **JWT Login & Token Caching**: Authenticates against `POST /login` using credentials loaded from `file://` secret files, caches the resulting bearer token with single-flight refresh, and automatically re-authenticates once on HTTP 401 expiry.
- **Non-Anime Series & Movie Metadata**: Fetches `/series/{id}/extended` and `/movies/{id}/extended` with localized titles, synopses, genres, networks/studios, release statuses, artwork, and cross-provider external IDs (`tvdb`, `imdb`, `tmdb`).
- **Season & Episode Metadata**: Fetches default-order episode listings from `/series/{id}/episodes/default`, supporting optional season filtering and mapping season `0` entries to specials.
- **Search**: Queries `/search` for non-anime TV series and movies with optional release year and pagination.
- **Strict Domain Separation**: Explicitly rejects `MEDIA_DOMAIN_ANIME` requests; anime metadata is handled exclusively by dedicated anime metadata plugins.

## Configuration

| Environment Variable | Required | Description |
| --- | --- | --- |
| `SUYORI_LISTEN_ADDR` | No | Listen address (default `0.0.0.0:8081`) |
| `TVDB_API_BASE` | No | TVDB v4 REST API base URL (default `https://api4.thetvdb.com/v4`) |
| `TVDB_API_KEY_FILE` | Yes (production) | `file://` path to a TVDB v4 project API key |
| `TVDB_PIN_FILE` | No | Optional `file://` path to a TVDB subscriber PIN |
| `TVDB_TOKEN_TTL_SECS` | No | Cached bearer JWT lifetime in seconds (default `82800` / 23 hours) |
| `TVDB_TIMEOUT_MS` | No | Outbound HTTP request timeout in milliseconds (default `10000`) |

## Documentation & Contracts

- Operator setup and deployment guides: [`suyori-project/docs`](https://github.com/suyori-project/docs)
- Wire contracts (`MetadataPluginService`): [`suyori-project/contracts`](https://github.com/suyori-project/contracts)

## Building and Testing

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```
