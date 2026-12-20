//! Local TVDB v4 test protocol, including authentication and provider failures.

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU16, AtomicUsize, Ordering::SeqCst},
    },
};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};

#[derive(Default)]
struct Counters {
    logins: AtomicUsize,
    calls: AtomicUsize,
    status: AtomicU16,
}

pub struct Provider {
    counts: Arc<Counters>,
    task: tokio::task::JoinHandle<()>,
    pub base: String,
}

impl Provider {
    pub async fn start() -> Self {
        let counts = Arc::new(Counters::default());
        let service = Router::new()
            .route("/v4/login", post(login))
            .route("/v4/{*path}", get(get_record))
            .with_state(counts.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("fixture socket");
        let base = format!("http://{}/v4", listener.local_addr().expect("address"));
        let task = tokio::spawn(async move {
            axum::serve(listener, service)
                .await
                .expect("fixture provider");
        });
        Self { counts, task, base }
    }
    pub fn logins(&self) -> usize {
        self.counts.logins.load(SeqCst)
    }
    pub fn calls(&self) -> usize {
        self.counts.calls.load(SeqCst)
    }
    pub fn status(&self, code: u16) {
        self.counts.status.store(code, SeqCst)
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn success(data: Value) -> Response {
    Json(json!({"status":"success","data":data})).into_response()
}

fn sample(raw: &str) -> Value {
    serde_json::from_str(raw).expect("published sample JSON")
}

async fn login(State(counts): State<Arc<Counters>>, Json(body): Json<Value>) -> Response {
    if body != json!({"apikey":"fixture-only"}) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let generation = counts.logins.fetch_add(1, SeqCst) + 1;
    success(json!({"token":format!("fixture-only-{generation}")}))
}

async fn get_record(
    State(counts): State<Arc<Counters>>,
    Path(path): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    counts.calls.fetch_add(1, SeqCst);
    let expected = format!("Bearer fixture-only-{}", counts.logins.load(SeqCst));
    if headers.get("authorization").and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match counts.status.load(SeqCst) {
        0 => {}
        302 => return (StatusCode::FOUND, [("location", "/v4/languages")]).into_response(),
        429 => return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "1")]).into_response(),
        code => {
            return (StatusCode::from_u16(code).expect("status"), "fixture-only").into_response();
        }
    }
    if path.ends_with("/extended")
        && (param(&params, "meta") != "translations" || param(&params, "short") != "false")
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match path.as_str() {
        "languages" => success(json!([{"id":"eng"},{"id":"deu"},{"id":"tur"}])),
        "series/390647/extended" => {
            Json(sample(include_str!("../fixtures/series-18.json"))).into_response()
        }
        "series/454944/extended" => {
            Json(sample(include_str!("../fixtures/series-354.json"))).into_response()
        }
        "series/400879/extended" => {
            Json(sample(include_str!("../fixtures/series-301.json"))).into_response()
        }
        "series/710/extended" => success(json!({
            "id":710, "name":"Gallery", "nextAired":"2027-02-29",
            "artworks":[
                {"type":1,"image":"/banners/top.jpg"},
                {"type":3,"image":"/banners/wrong.jpg","width":350,"height":480},
                {"type":3,"image":"/banners/sky.jpg","width":1920,"height":1080},
                {"type":3,"image":"/banners/second.jpg"}
            ]
        })),
        "series/700/extended" => success(json!({
            "id":700,"name":"Original","originalLanguage":"eng","overview":"English",
            "genres":null,"tags":null,"artworks":null,"remoteIds":null,"companies":null,"episodes":null,
            "translations":{"nameTranslations":[{"name":"Deutsch","language":"deu"},{"name":"Türkçe","language":"tur"}],
                "overviewTranslations":[{"overview":"Özet","language":"tur"}]}
        })),
        "movies/701/extended" => success(json!({
            "id":701,"name":"Original","originalLanguage":"eng","artworks":[
                {"type":14,"image":"/film/poster.jpg"},
                {"type":15,"image":"/film/backdrop.jpg"}],"remoteIds":null,
            "genres":null,"releases":null,"studios":null,
            "companies":{"production":null,"studio":null,"network":null},
            "translations":{"nameTranslations":[{"name":"Türkçe","language":"tur"}],"overviewTranslations":null}
        })),
        "series/702/extended" => success(
            json!({"id":702,"nextAired":"","translations":{"nameTranslations":null,"overviewTranslations":null}}),
        ),
        "series/703/extended" => success(json!({"id":703,"episodes":{}})),
        "series/704/extended" => success(json!({"id":705})),
        "series/705/extended" => {
            Json(json!({"status":"failure","message":"fixture-only"})).into_response()
        }
        "series/706/extended" => "fixture-only".into_response(),
        "series/707/extended" => success(Value::Null),
        "series/708/extended" => StatusCode::GONE.into_response(),
        "series/709/extended" => {
            Json(sample(include_str!("../fixtures/failure-291.json"))).into_response()
        }
        "search/remoteid/tt12434578" => {
            success(json!([{"movie":{"id":701}},{"series":{"id":390647}}]))
        }
        "search/remoteid/123" => success(json!([{"series":{"id":390647}}])),
        "search/remoteid/tt99" => success(json!([{"movie":{"id":701}}])),
        "search" => search(&params),
        _ if path.contains("/episodes/") => episodes(&path, &params),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn param<'a>(params: &'a HashMap<String, String>, name: &str) -> &'a str {
    params.get(name).map(String::as_str).unwrap_or_default()
}

fn search(params: &HashMap<String, String>) -> Response {
    if param(params, "query") != "clone"
        || param(params, "year") != "2008"
        || param(params, "type") != "series"
        || param(params, "limit") != "2"
        || params.contains_key("page")
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let rows = match param(params, "offset") {
        "0" => {
            json!([sample(include_str!("../fixtures/search-136.json")),{"type":"movie","tvdb_id":"199","year":2008}])
        }
        "2" => json!([{"tvdb_id":"710","name":"Page two","type":"series","year":2008,
                      "genres":null,"remote_ids":null,"translations":null,"overviews":null},
                     {"type":"series","tvdb_id":"711","year":2009}]),
        _ => return StatusCode::BAD_REQUEST.into_response(),
    };
    Json(
        json!({"status":"success","data":rows,"links":{"next":null,"total_items":4,"page_size":2}}),
    )
    .into_response()
}

fn page(data: Value, next: bool) -> Response {
    // Untrusted link URLs are never followed. The client increments a local page number.
    let next = next.then_some("https://example.invalid/next");
    Json(json!({"status":"success","data":data,"links":{"next":next,"page_size":1}}))
        .into_response()
}

fn episodes(path: &str, params: &HashMap<String, String>) -> Response {
    let Ok(number) = param(params, "page").parse::<u32>() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if !path.ends_with("/default") && params.contains_key("season") {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let data = sample(include_str!("../fixtures/episodes-241.json"));
    match path {
        "series/70369/episodes/default" if param(params, "season") == "1" && number < 2 => {
            let record = &data["episodes"][number as usize];
            page(
                json!({"series":{"id":70369,"originalLanguage":"eng"},"episodes":[record]}),
                number == 0,
            )
        }
        "series/70369/episodes/default/eng" => success(data),
        "series/70369/episodes/default/deu" if number < 2 => {
            let row = if number == 0 {
                json!({"id":5706,"name":"Folge zwei","overview":"Inhalt"})
            } else {
                json!({"id":5705,"name":"Folge eins","overview":null})
            };
            page(
                json!({"id":70369,"episodes":[row,row,{"id":90123,"name":"Other season"}]}),
                number == 0,
            )
        }
        "series/70369/episodes/default/tur" => success(json!({"series":{"id":70369,"episodes":[
            {"id":5705,"name":"Bir","overview":"Özet"}
        ]}})),
        "series/70369/episodes/default/fra" => StatusCode::BAD_REQUEST.into_response(),
        "series/108151/episodes/default" => {
            success(json!({"episodes":[sample(include_str!("../fixtures/episode-364.json"))]}))
        }
        "series/750/episodes/default" => page(
            json!({"episodes":[{"id":1,"seasonNumber":1,"number":1}]}),
            true,
        ),
        "series/751/episodes/default" => page(
            json!({"episodes":[{"id":number+1,"seasonNumber":1,"number":number+1}]}),
            true,
        ),
        "series/752/episodes/default" => success(json!({"episodes":null})),
        "series/753/episodes/default" if param(params, "season") == "0" => success(json!({
            "series":{"id":753,"originalLanguage":"deu"},
            "episodes":[{"id":11,"seasonNumber":0,"number":1,"name":"Sonderfolge"},{"id":12,"seasonNumber":1,"number":1}]
        })),
        "series/754/episodes/default" if number == 0 => page(
            json!({"episodes":[{"id":1,"seasonNumber":1,"number":1}]}),
            true,
        ),
        "series/754/episodes/default" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "series/755/episodes/default" => {
            success(json!({"episodes":[{"id":1,"seriesId":754,"seasonNumber":1,"number":1}]}))
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}
