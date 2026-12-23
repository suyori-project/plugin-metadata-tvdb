use super::*;
type Client = MetadataPluginServiceClient<ServiceTransport<ConnectRpcService>>;

pub(super) async fn series(meta_client: &Client) {
    let show = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                value: "81189".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("get series metadata")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("series present");

    assert_eq!(show.domain, EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW));
    assert_eq!(
        show.release_status,
        EnumValue::from(ReleaseStatus::RELEASE_STATUS_FINISHED)
    );
    assert_eq!(show.release_year, Some(2008));
    assert_eq!(show.runtime_seconds, Some(47 * 60));
    assert_eq!(show.genres, vec!["Drama", "Crime"]);
    assert_eq!(show.studios, vec!["AMC", "Sony Pictures Television"]);
    assert!(
        show.titles
            .iter()
            .any(|t| t.language == "en" && t.value == "Breaking Bad")
    );
    assert!(
        show.synopses
            .iter()
            .any(|s| s.language == "de" && s.value.contains("Chemielehrer"))
    );
    assert!(
        show.external_ids
            .iter()
            .any(|e| e.provider == "tvdb" && e.value == "81189")
    );
    assert!(
        show.external_ids
            .iter()
            .any(|e| e.provider == "imdb" && e.value == "tt0903747")
    );
    assert!(
        show.external_ids
            .iter()
            .any(|e| e.provider == "tmdb" && e.value == "1396")
    );
    assert_eq!(
        show.backdrop_url.as_deref(),
        Some("https://artworks.thetvdb.com/banners/fanart/original/81189-1.jpg")
    );
    assert!(show.artwork.iter().any(|a| a.kind == "poster"));
    assert!(
        show.artwork
            .iter()
            .any(|a| a.kind == "backdrop" && a.url.starts_with("https://artworks.thetvdb.com/"))
    );
}

pub(super) async fn episodes(meta_client: &Client) {
    let all_episodes = meta_client
        .get_episodes_metadata(GetEpisodesMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                value: "81189".into(),
                ..Default::default()
            }),
            season_number: None,
            ..Default::default()
        })
        .await
        .expect("get all episodes")
        .into_view()
        .to_owned_message();
    assert_eq!(all_episodes.episodes.len(), 3);
    assert_eq!(
        all_episodes.episodes[0]
            .episode_ref
            .as_option()
            .expect("ep0 ref")
            .kind,
        EnumValue::from(EpisodeKind::EPISODE_KIND_SPECIAL)
    );

    let season_one = meta_client
        .get_episodes_metadata(GetEpisodesMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                value: "81189".into(),
                ..Default::default()
            }),
            season_number: Some(1),
            ..Default::default()
        })
        .await
        .expect("get season 1 episodes")
        .into_view()
        .to_owned_message();
    assert_eq!(season_one.episodes.len(), 2);
    let ep1 = &season_one.episodes[0];
    let ep1_ref = ep1.episode_ref.as_option().expect("ep1 ref");
    assert_eq!(ep1_ref.season_number, Some(1));
    assert_eq!(ep1_ref.episode_number, Some(1));
    assert!(
        ep1_ref
            .external_ids
            .iter()
            .any(|e| e.provider == "tvdb" && e.globally_unique_episode_id)
    );
    assert_eq!(ep1_ref.absolute_number, Some(1));
    assert_eq!(ep1.runtime_seconds, Some(58 * 60));
    assert!(ep1.aired_at.is_set());
    assert_eq!(
        ep1.still_url.as_deref(),
        Some("https://artworks.thetvdb.com/banners/episodes/81189/349232.jpg")
    );
    assert!(ep1.artwork.iter().any(|a| a.kind == "still"));
}

pub(super) async fn movie(meta_client: &Client) {
    let movie = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "tvdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                value: "169".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("get movie metadata")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("movie present");
    assert_eq!(
        movie.backdrop_url.as_deref(),
        Some("https://artworks.thetvdb.com/banners/movies/169/backgrounds/169.jpg")
    );
    assert_eq!(
        movie.domain,
        EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE)
    );
    assert_eq!(movie.release_year, Some(1999));
    assert_eq!(movie.runtime_seconds, Some(136 * 60));
    assert_eq!(movie.studios, vec!["Warner Bros. Pictures"]);
    assert!(
        movie
            .titles
            .iter()
            .any(|t| t.language == "es" && t.value == "Matrix")
    );
    assert!(
        movie
            .external_ids
            .iter()
            .any(|e| e.provider == "imdb" && e.value == "tt0133093")
    );
    assert!(
        movie
            .external_ids
            .iter()
            .any(|e| e.provider == "tmdb" && e.value == "603")
    );

    let movie_via_imdb = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(ExternalId {
                provider: "imdb".into(),
                domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                value: "tt0133093".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("get movie by imdb remoteid")
        .into_view()
        .to_owned_message()
        .metadata
        .into_option()
        .expect("movie present");
    assert!(
        movie_via_imdb
            .external_ids
            .iter()
            .any(|e| e.provider == "tvdb" && e.value == "169")
    );
}

pub(super) async fn batch(meta_client: &Client) {
    let batch = meta_client
        .batch_get_media_metadata(BatchGetMediaMetadataRequest {
            external_ids: vec![
                ExternalId {
                    provider: "tvdb".into(),
                    domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
                    value: "81189".into(),
                    ..Default::default()
                },
                ExternalId {
                    provider: "tvdb".into(),
                    domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_MOVIE),
                    value: "169".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        })
        .await
        .expect("batch get metadata")
        .into_view()
        .to_owned_message();
    assert_eq!(batch.items.len(), 2);
}

pub(super) async fn search(meta_client: &Client) {
    let search_show = meta_client
        .search_media_metadata(SearchMediaMetadataRequest {
            domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW),
            query: "Breaking Bad".into(),
            release_year: Some(2008),
            page: MessageField::some(PageRequest {
                page_size: 10,
                page_token: "0".into(),
                ..Default::default()
            }),
            ..Default::default()
        })
        .await
        .expect("search series")
        .into_view()
        .to_owned_message();
    assert_eq!(search_show.items.len(), 1);
    assert_eq!(
        search_show.items[0].domain,
        EnumValue::from(MediaDomain::MEDIA_DOMAIN_SHOW)
    );
    let search_page = search_show.page.into_option().expect("page response");
    assert_eq!(search_page.next_page_token, "1");
    assert_eq!(search_page.total_size, Some(15));

    let search_multi = meta_client
        .search_media_metadata(SearchMediaMetadataRequest {
            domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_UNSPECIFIED),
            query: "Matrix".into(),
            ..Default::default()
        })
        .await
        .expect("search multi")
        .into_view()
        .to_owned_message();
    // Person item must be filtered out; series + movie remain.
    assert_eq!(search_multi.items.len(), 2);
}

pub(super) async fn anime_rejected(meta_client: &Client) {
    let anime_ext = ExternalId {
        provider: "tvdb".into(),
        domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
        value: "81189".into(),
        ..Default::default()
    };

    let err_get = meta_client
        .get_media_metadata(GetMediaMetadataRequest {
            external_id: MessageField::some(anime_ext.clone()),
            ..Default::default()
        })
        .await
        .expect_err("must reject anime GetMediaMetadata");
    assert_eq!(err_get.code, ErrorCode::InvalidArgument);

    let err_batch = meta_client
        .batch_get_media_metadata(BatchGetMediaMetadataRequest {
            external_ids: vec![anime_ext.clone()],
            ..Default::default()
        })
        .await
        .expect_err("must reject anime BatchGetMediaMetadata");
    assert_eq!(err_batch.code, ErrorCode::InvalidArgument);

    let err_eps = meta_client
        .get_episodes_metadata(GetEpisodesMetadataRequest {
            external_id: MessageField::some(anime_ext),
            ..Default::default()
        })
        .await
        .expect_err("must reject anime GetEpisodesMetadata");
    assert_eq!(err_eps.code, ErrorCode::InvalidArgument);

    let err_search = meta_client
        .search_media_metadata(SearchMediaMetadataRequest {
            domain: EnumValue::from(MediaDomain::MEDIA_DOMAIN_ANIME),
            query: "Frieren".into(),
            ..Default::default()
        })
        .await
        .expect_err("must reject anime SearchMediaMetadata");
    assert_eq!(err_search.code, ErrorCode::InvalidArgument);
}
