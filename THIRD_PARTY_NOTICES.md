# Third-Party Notices

`suyori-project/plugin-metadata-tvdb` is licensed under `AGPL-3.0-or-later`.

The direct dependencies below are checked with `cargo-deny`.
- `suyori-contracts`, `suyori-plugin-sdk` (`MIT OR Apache-2.0`) — Generated Suyori v1 ConnectRPC contracts and plugin runtime SDK
- `reqwest`, `url` (`MIT OR Apache-2.0`) — Async HTTP/TLS client (using `rustls`) and URL handling
- `tokio`, `tracing`, `tracing-subscriber` (`MIT`) — Async runtime and structured logging
- `serde`, `serde_json`, `time`, `thiserror` (`MIT OR Apache-2.0`) — Serialization, calendar/timestamp conversions, and error types
- `httpdate` (`MIT OR Apache-2.0`) — HTTP Retry-After date parsing
- `isolang` (`Apache-2.0`) — ISO 639 language identifiers
- `axum` (`MIT`, dev-dependency) — Local TVDB HTTP test provider
- `http`, `tempfile` (`MIT OR Apache-2.0`, dev-dependencies) — Integration test requests and temporary fixtures

The [test fixtures](tests/fixtures/README.md) contain selected factual fields from responses shared on TheTVDB’s public v4 API issue tracker. They are excluded from the runtime container.
