use super::*;

pub(super) async fn mock_series_extended(
    State(state): State<MockTvdbState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if id != 81189 {
        return (
            StatusCode::NOT_FOUND,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Not found" })),
        );
    }
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": {
                "id": 81189,
                "name": "Breaking Bad",
                "image": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg",
                "firstAired": "2008-01-20",
                "lastAired": "2013-09-29",
                "status": { "id": 2, "name": "Ended" },
                "originalLanguage": "eng",
                "overview": "A high school chemistry teacher turns to manufacturing.",
                "averageRuntime": 47,
                "score": 92.5,
                "year": "2008",
                "genres": [
                    { "id": 1, "name": "Drama" },
                    { "id": 2, "name": "Crime" }
                ],
                "tags": [
                    { "id": 10, "name": "Albuquerque" }
                ],
                "originalNetwork": { "id": 5, "name": "AMC" },
                "companies": [
                    { "id": 8, "name": "Sony Pictures Television" }
                ],
                "remoteIds": [
                    { "id": "tt0903747", "type": 2, "sourceName": "IMDB" },
                    { "id": "1396", "type": 12, "sourceName": "TheMovieDB.com" }
                ],
                "translations": {
                    "nameTranslations": [
                        { "name": "Breaking Bad", "language": "deu" }
                    ],
                    "overviewTranslations": [
                        { "overview": "Ein Chemielehrer gerät auf Abwege.", "language": "deu" }
                    ]
                },
                "artworks": [
                    {
                        "image": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg",
                        "type": 2,
                        "width": 680,
                        "height": 1000,
                        "language": "eng"
                    },
                    {
                        "image": "/banners/fanart/original/81189-1.jpg",
                        "type": 3,
                        "width": 1920,
                        "height": 1080,
                        "language": "eng"
                    }
                ]
            }
        })),
    )
}

pub(super) async fn mock_series_episodes(
    State(state): State<MockTvdbState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if id != 81189 {
        return (
            StatusCode::NOT_FOUND,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Not found" })),
        );
    }

    let page = query.get("page").map(String::as_str).unwrap_or("0");
    if page != "0" {
        return (
            StatusCode::OK,
            rate_limit_headers(),
            Json(json!({
                "status": "success",
                "data": { "episodes": [] },
                "links": { "next": null }
            })),
        );
    }

    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": {
                "episodes": [
                    {
                        "id": 400001,
                        "name": "Good Cop, Bad Cop",
                        "overview": "Webisode special.",
                        "aired": "2009-02-17",
                        "runtime": 4,
                        "image": "/banners/episodes/81189/400001.jpg",
                        "number": 1,
                        "absoluteNumber": 0,
                        "seasonNumber": 0
                    },
                    {
                        "id": 349232,
                        "name": "Pilot",
                        "overview": "Walter White begins a secret double life.",
                        "aired": "2008-01-20",
                        "runtime": 58,
                        "image": "https://artworks.thetvdb.com/banners/episodes/81189/349232.jpg",
                        "number": 1,
                        "absoluteNumber": 1,
                        "seasonNumber": 1
                    },
                    {
                        "id": 349233,
                        "name": "Cat's in the Bag...",
                        "overview": "Walt and Jesse clean up the aftermath.",
                        "aired": "2008-01-27",
                        "runtime": 48,
                        "image": "https://artworks.thetvdb.com/banners/episodes/81189/349233.jpg",
                        "number": 2,
                        "absoluteNumber": 2,
                        "seasonNumber": 1
                    }
                ]
            },
            "links": { "next": null }
        })),
    )
}

pub(super) async fn mock_movie_extended(
    State(state): State<MockTvdbState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if id != 169 {
        return (
            StatusCode::NOT_FOUND,
            rate_limit_headers(),
            Json(json!({ "status": "failure", "message": "Not found" })),
        );
    }
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": {
                "id": 169,
                "name": "The Matrix",
                "image": "https://artworks.thetvdb.com/banners/movies/169/posters/169.jpg",
                "year": "1999",
                "status": { "id": 5, "name": "Released" },
                "originalLanguage": "eng",
                "overview": "A computer hacker learns the truth about reality.",
                "runtime": 136,
                "score": 88.0,
                "first_release": { "date": "1999-03-31", "country": "usa" },
                "genres": [
                    { "id": 1, "name": "Action" },
                    { "id": 2, "name": "Science Fiction" }
                ],
                "studios": [
                    { "id": 10, "name": "Warner Bros. Pictures" }
                ],
                "remoteIds": [
                    { "id": "tt0133093", "type": 2, "sourceName": "IMDB" },
                    { "id": "603", "type": 10, "sourceName": "TheMovieDB.com" }
                ],
                "translations": {
                    "nameTranslations": [
                        { "name": "Matrix", "language": "spa" }
                    ],
                    "overviewTranslations": [
                        { "overview": "Un programador descubre la verdad.", "language": "spa" }
                    ]
                },
                "artworks": [
                    {
                        "image": "https://artworks.thetvdb.com/banners/movies/169/posters/169.jpg",
                        "type": 14,
                        "width": 1000,
                        "height": 1500,
                        "language": "eng"
                    },
                    {
                        "image": "https://artworks.thetvdb.com/banners/movies/169/backgrounds/169.jpg",
                        "type": 15,
                        "width": 1920,
                        "height": 1080,
                        "language": "eng"
                    }
                ]
            }
        })),
    )
}

pub(super) async fn mock_search(
    State(state): State<MockTvdbState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }

    let filter_type = query.get("type").map(String::as_str);
    let data = match filter_type {
        Some("series") => json!([
            {
                "objectID": "series-81189",
                "tvdb_id": "81189",
                "name": "Breaking Bad",
                "type": "series",
                "year": "2008",
                "first_air_time": "2008-01-20",
                "overview": "Drama series.",
                "image_url": "https://artworks.thetvdb.com/banners/posters/81189-10.jpg",
                "primary_language": "eng",
                "status": "Ended",
                "network": "AMC",
                "remote_ids": [{ "id": "tt0903747", "type": 2, "sourceName": "IMDB" }]
            }
        ]),
        Some("movie") => json!([
            {
                "objectID": "movie-169",
                "tvdb_id": "169",
                "name": "The Matrix",
                "type": "movie",
                "year": "1999",
                "first_air_time": "1999-03-31",
                "overview": "Sci-fi classic.",
                "image_url": "https://artworks.thetvdb.com/banners/movies/169/posters/169.jpg",
                "primary_language": "eng",
                "status": "Released"
            }
        ]),
        _ => json!([
            {
                "objectID": "series-81189",
                "tvdb_id": "81189",
                "name": "Breaking Bad",
                "type": "series",
                "year": "2008"
            },
            {
                "objectID": "movie-169",
                "tvdb_id": "169",
                "name": "The Matrix",
                "type": "movie",
                "year": "1999"
            },
            {
                "objectID": "person-999",
                "tvdb_id": "999",
                "name": "Some Actor",
                "type": "person"
            }
        ]),
    };

    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({
            "status": "success",
            "data": data,
            "links": {
                "next": "https://api4.thetvdb.com/v4/search?page=1",
                "total_items": 15
            }
        })),
    )
}

pub(super) async fn mock_remote_id(
    State(state): State<MockTvdbState>,
    Path(remote_id): Path<String>,
    headers: HeaderMap,
) -> (StatusCode, HeaderMap, Json<Value>) {
    if let Err(err) = verify_bearer(&state, &headers) {
        return err;
    }
    if remote_id == "tt0133093" {
        return (
            StatusCode::OK,
            rate_limit_headers(),
            Json(json!({
                "status": "success",
                "data": [{ "movie": { "id": 169 } }]
            })),
        );
    }
    (
        StatusCode::OK,
        rate_limit_headers(),
        Json(json!({ "status": "success", "data": [] })),
    )
}
