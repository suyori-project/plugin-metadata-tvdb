# Suyori TVDB v4 Metadata Plugin

This plugin supplies [Suyori](https://github.com/suyori-project) with show and movie metadata from [TheTVDB API v4](https://thetvdb.github.io/v4-api/). It supports search, individual and batch lookups, artwork and default-order show episodes. Requests for the Anime domain are rejected.

**Pre-alpha.** Tests run the standalone ConnectRPC service against a local HTTP provider using [published response samples](tests/fixtures/README.md). Live verification with a TVDB subscription or project key remains open in [issue #1](https://github.com/suyori-project/plugin-metadata-tvdb/issues/1).

## Configuration

Mount a TVDB v4 project key as a read-only file. Set `TVDB_API_KEY_FILE` to an absolute file URI such as `file:///run/secrets/tvdb-key`. If your project requires a subscriber PIN, mount it separately and set `TVDB_PIN_FILE`. The service refuses to start without a readable, non-empty key.

| Variable | Default | Purpose |
| --- | --- | --- |
| `SUYORI_LISTEN_ADDR` | `0.0.0.0:8081` | ConnectRPC and HTTP health endpoint |
| `TVDB_API_BASE` | `https://api4.thetvdb.com/v4` | Trusted API base receiving the login credentials |
| `TVDB_TOKEN_TTL_SECS` | `82800` | Maximum lifetime of the cached bearer token in seconds |
| `TVDB_TIMEOUT_MS` | `10000` | Timeout per outbound HTTP request in milliseconds |

The plugin signs in with `POST /login`, shares the bearer token across requests and refreshes it once after HTTP 401. Tokens stay in memory. Both `/healthz` and `PluginService.HealthCheck` check authenticated access to `/languages`. A rate limit degrades health and pauses upstream requests until the retry deadline. An upstream outage makes the plugin unhealthy.

## Looking up metadata

Use a TVDB ID, an IMDb title ID or a numeric TMDB ID with a Show or Movie domain. Search also accepts an unspecified domain and an optional release year. Pass the returned page token with the same page size to fetch more results. Missing or deleted records return `not_found` for individual lookups and are omitted from batch responses.

Supply an ordered list of BCP 47 tags in `preferred_languages` for individual, batch and episode lookups. For shows and movies, matching titles and descriptions come first. For episodes, the plugin joins translated pages by TVDB episode ID and keeps the series’ default ordering. A missing translation falls back to the next language and then the base record. Season zero selects specials. Episodes without season or episode numbers are skipped.

Series details include the next air date from the extended record when available. A date alone leaves the episode number unknown. The plugin converts complete calendar dates to midnight UTC and omits invalid or missing dates. It uses the first suitable background for a series or film, keeps posters and banners separate, and maps episode images to stills.

## Verification

Run the Rust checks with a current stable toolchain and `cargo-deny`.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo deny check
```

The wire test starts a local HTTP provider and generates a temporary test credential. On Linux with rootless Podman it can exercise the same requests against the non-root image with a read-only filesystem.

```bash
podman build -t localhost/tvdb-test -f Dockerfile .
TVDB_TEST_IMAGE=localhost/tvdb-test cargo test --locked --test wire
```

See the [Suyori plugin contracts](https://github.com/suyori-project/contracts) and [operator guides](https://github.com/suyori-project/docs) for integration details. The plugin is licensed under `AGPL-3.0-or-later`.
