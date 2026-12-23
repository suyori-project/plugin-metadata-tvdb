//! Exercise the standalone ConnectRPC service over HTTP against the local provider.

#[path = "wire/host.rs"]
mod host;
#[path = "wire/provider.rs"]
mod provider;

use host::Host;
use provider::Provider;
use serde_json::{Value, json};

const SINGLE: &str = "MetadataPluginService/GetMediaMetadata";
const BATCH: &str = "MetadataPluginService/BatchGetMediaMetadata";
const EPISODES: &str = "MetadataPluginService/GetEpisodesMetadata";
const SEARCH: &str = "MetadataPluginService/SearchMediaMetadata";
const SHOW: &str = "MEDIA_DOMAIN_SHOW";
const MOVIE: &str = "MEDIA_DOMAIN_MOVIE";
const ANIME: &str = "MEDIA_DOMAIN_ANIME";

fn external(domain: &str, id: u64) -> Value {
    json!({"domain":domain,"provider":"tvdb","value":id.to_string()})
}

fn show(id: u64) -> Value {
    json!({"externalId":external(SHOW,id)})
}

#[tokio::test]
async fn standalone_metadata_recovery_and_restart() {
    let provider = Provider::start().await;
    {
        let host = Host::start(&provider.base).await;
        host.health("HEALTH_STATE_HEALTHY").await;
        let manifest = host.rpc("PluginService/GetManifest", json!({})).await;
        assert_eq!(manifest["manifest"]["id"], "metadata_tvdb");
        let result = host
            .rpc("MetadataPluginService/GetMetadataCapabilities", json!({}))
            .await;
        let caps = &result["capabilities"];
        assert_eq!(caps["supportedDomains"], json!([SHOW, MOVIE]));
        assert_eq!(caps["nativeIdProvider"], "tvdb");
        assert_eq!(caps["maxBatchSize"], 20);
        assert_eq!(caps["supportsEpisodes"], true);
        assert_eq!(caps["supportsSearch"], true);
        assert_eq!(provider.logins(), 1);
        check_media(&host).await;
        check_episodes(&host, &provider).await;
        check_search(&host).await;
        check_validation(&host, &provider).await;
        assert_eq!(provider.logins(), 1);
        check_recovery(&host, &provider).await;
    }
    let before = provider.logins();
    let host = Host::start(&provider.base).await;
    host.health("HEALTH_STATE_HEALTHY").await;
    let response = host.rpc(SINGLE, show(390647)).await;
    assert_eq!(response["metadata"]["releaseYear"], 2020);
    assert_eq!(provider.logins(), before + 1);
}

async fn check_media(host: &Host) {
    let detail = host
        .rpc(
            SINGLE,
            json!({
                "externalId":{"domain":SHOW,"provider":"imdb","value":"tt12434578"}
            }),
        )
        .await;
    assert_eq!(detail["metadata"]["externalIds"][0]["value"], "390647");
    assert_eq!(detail["metadata"]["titles"][0]["value"], "Save This Shark");
    host.error(
        SINGLE,
        json!({"externalId":{"domain":SHOW,"provider":"tmdb","value":"123"}}),
        "not_found",
    )
    .await;
    let sparse = host.rpc(SINGLE, show(454944)).await;
    assert!(sparse["metadata"].get("totalEpisodes").is_none());
    assert!(sparse["metadata"].get("backdropUrl").is_none());
    let airing = host.rpc(SINGLE, show(400879)).await;
    let metadata = &airing["metadata"];
    assert_eq!(metadata["nextAiringAt"], "2023-07-03T00:00:00Z");
    assert!(metadata.get("nextAiringEpisode").is_none());
    assert!(metadata.get("backdropUrl").is_none());
    let gallery = host.rpc(SINGLE, show(710)).await;
    assert_eq!(
        gallery["metadata"]["backdropUrl"],
        "https://artworks.thetvdb.com/banners/sky.jpg"
    );
    assert!(gallery["metadata"].get("nextAiringAt").is_none());
    let translated = host
        .rpc(
            SINGLE,
            json!({
                "externalId":external(SHOW,700),"preferredLanguages":["fr","tr-TR","de"]
            }),
        )
        .await;
    assert_eq!(translated["metadata"]["titles"][0]["value"], "Türkçe");
    assert_eq!(translated["metadata"]["titles"][1]["language"], "de");
    assert_eq!(translated["metadata"]["synopses"][0]["value"], "Özet");
    let batch=host.rpc(BATCH,json!({
        "externalIds":[external(SHOW,700),external(SHOW,707),external(SHOW,708),external(SHOW,709),
                        external(SHOW,404),external(MOVIE,701),external(SHOW,702)],
        "preferredLanguages":["tr"]
    })).await;
    assert_eq!(batch["items"].as_array().expect("batch items").len(), 3);
    assert_eq!(batch["items"][0]["titles"][0]["language"], "tr");
    assert_eq!(batch["items"][1]["domain"], MOVIE);
    assert_eq!(batch["items"][1]["titles"][0]["language"], "tr");
    assert_eq!(
        batch["items"][1]["backdropUrl"],
        "https://artworks.thetvdb.com/film/backdrop.jpg"
    );
    assert!(batch["items"][1].get("nextAiringAt").is_none());
    assert!(batch["items"][2].get("nextAiringAt").is_none());
    for id in [404, 707, 708, 709] {
        host.error(SINGLE, show(id), "not_found").await;
    }
    for id in [703, 704, 705, 706] {
        host.error(SINGLE, show(id), "unavailable").await;
    }
    host.error(
        SINGLE,
        json!({"externalId":{"domain":SHOW,"provider":"imdb","value":"tt99"}}),
        "not_found",
    )
    .await;
}

async fn check_episodes(host: &Host, provider: &Provider) {
    let before = provider.calls();
    let listing = host
        .rpc(
            EPISODES,
            json!({
                "externalId":external(SHOW,70369),"seasonNumber":1,
                "preferredLanguages":["fr","de-DE","ger","tr","en","en/../../login"]
            }),
        )
        .await;
    // Two base pages, a missing locale, two German pages, Turkish and English.
    assert_eq!(provider.calls() - before, 7);
    let rows = listing["episodes"].as_array().expect("episode list");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["episodeRef"]["externalIds"][0]["value"], "5705");
    assert_eq!(
        rows[0]["episodeRef"]["externalIds"][0]["globallyUniqueEpisodeId"],
        true
    );
    assert_eq!(rows[0]["titles"][0]["value"], "Folge eins");
    assert_eq!(rows[0]["titles"][0]["language"], "de");
    assert_eq!(rows[0]["titles"][1]["value"], "Bir");
    assert_eq!(rows[0]["titles"][2]["value"], "Prescription: Murder");
    assert_eq!(rows[0]["synopses"][0]["language"], "tr");
    assert_eq!(rows[0]["runtimeSeconds"], 5400);
    for (ep, date, id) in [
        (&rows[0], "1968-02-20", 5705),
        (&rows[1], "1971-03-01", 5706),
    ] {
        assert_eq!(ep["airedAt"], format!("{date}T00:00:00Z"));
        assert_eq!(
            ep["stillUrl"],
            format!("https://artworks.thetvdb.com/banners/episodes/70369/{id}.jpg")
        );
        assert_eq!(ep["artwork"][0]["url"], ep["stillUrl"]);
    }
    assert_eq!(rows[1]["titles"][0]["value"], "Folge zwei");
    let specials = host
        .rpc(
            EPISODES,
            json!({"externalId":external(SHOW,753),"seasonNumber":0}),
        )
        .await;
    assert_eq!(specials["episodes"].as_array().expect("specials").len(), 1);
    assert_eq!(
        specials["episodes"][0]["episodeRef"]["kind"],
        "EPISODE_KIND_SPECIAL"
    );
    assert_eq!(specials["episodes"][0]["titles"][0]["language"], "de");
    assert!(specials["episodes"][0].get("airedAt").is_none());
    assert!(specials["episodes"][0].get("stillUrl").is_none());
    for id in [752, 108151] {
        let result = host.rpc(EPISODES, show(id)).await;
        assert!(result["episodes"].as_array().is_none_or(Vec::is_empty));
    }
    for id in [750, 751, 754, 755] {
        host.error(EPISODES, show(id), "unavailable").await;
    }
    host.error(EPISODES, show(404), "not_found").await;
}

async fn check_search(host: &Host) {
    let query = |token: &str| json!({"domain":SHOW,"query":"clone","releaseYear":2008,"page":{"pageToken":token,"pageSize":2}});
    let result = host.rpc(SEARCH, query("")).await;
    assert_eq!(result["items"].as_array().expect("items").len(), 1);
    assert_eq!(result["items"][0]["externalIds"][0]["value"], "83268");
    assert_eq!(result["items"][0]["titles"][1]["language"], "de");
    assert_eq!(result["page"]["nextPageToken"], "1");
    let result = host.rpc(SEARCH, query("1")).await;
    assert_eq!(result["items"].as_array().expect("items").len(), 1);
    assert_eq!(result["items"][0]["titles"][0]["value"], "Page two");
    assert!(result["page"].get("nextPageToken").is_none());
    host.error(SEARCH, query("2500"), "invalid_argument").await;
    host.error(SEARCH, query("4294967295"), "invalid_argument")
        .await;
}

async fn check_validation(host: &Host, provider: &Provider) {
    let before = provider.calls();
    for (method, body) in [
        (SINGLE, json!({"externalId":external(ANIME,700)})),
        (SINGLE, show(0)),
        (
            SINGLE,
            json!({"externalId":{"provider":"imdb","value":"tt1/../../login","domain":SHOW}}),
        ),
        (
            BATCH,
            json!({"externalIds":[external(SHOW,700),external(ANIME,700)]}),
        ),
        (
            BATCH,
            json!({"externalIds":[external(SHOW,700),external(SHOW,0)]}),
        ),
        (BATCH, json!({"externalIds":vec![external(SHOW,700);21]})),
        (EPISODES, json!({"externalId":external(MOVIE,701)})),
        (EPISODES, json!({"externalId":external(ANIME,700)})),
        (SEARCH, json!({"domain":ANIME,"query":"clone"})),
    ] {
        host.error(method, body, "invalid_argument").await;
    }
    assert_eq!(provider.calls(), before);
}

async fn check_recovery(host: &Host, provider: &Provider) {
    provider.status(429);
    host.error(SINGLE, show(700), "resource_exhausted").await;
    let before = provider.calls();
    provider.status(0);
    host.health("HEALTH_STATE_DEGRADED").await;
    host.error(SINGLE, show(700), "resource_exhausted").await;
    let limits = host
        .rpc("PluginService/GetRateLimitStatus", json!({}))
        .await;
    assert!(limits["buckets"][0]["resetAt"].is_string());
    assert_eq!(provider.calls(), before);
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    host.health("HEALTH_STATE_HEALTHY").await;
    provider.status(503);
    host.health("HEALTH_STATE_UNHEALTHY").await;
    host.error(SINGLE, show(700), "unavailable").await;
    provider.status(302);
    host.error(SINGLE, show(700), "unavailable").await;
    provider.status(403);
    host.error(SINGLE, show(700), "permission_denied").await;
    assert_eq!(provider.logins(), 1);
    provider.status(401);
    host.error(SINGLE, show(700), "unauthenticated").await;
    assert_eq!(provider.logins(), 2);
    provider.status(0);
    host.health("HEALTH_STATE_HEALTHY").await;
    host.rpc(SINGLE, show(700)).await;
    assert_eq!(provider.logins(), 3);
}
