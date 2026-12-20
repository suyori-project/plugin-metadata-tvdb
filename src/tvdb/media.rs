//! Extended media records with translated fields and external identifiers.

use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::suyori::common::v1::{AnimeFormat, ExternalId, MediaDomain};
use suyori_contracts::suyori::plugin::v1::MediaMetadata;

use super::fields::*;
use super::transport::get_json_authed;
use super::wire::{StringOrU32, TvdbEnvelope, TvdbMovieExtended, TvdbSeriesExtended};
use super::{
    TVDB_PROVIDER, TvdbError, TvdbRequestContext, normalize_tvdb_language, resolve_tvdb_id,
};

/// Fetch extended series or movie metadata from TVDB v4 for a non-anime domain.
pub async fn fetch_media_metadata(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    external_id: &ExternalId,
) -> Result<MediaMetadata, TvdbError> {
    let tvdb_id = resolve_tvdb_id(ctx, domain, external_id).await?;

    let result = match domain {
        MediaDomain::MEDIA_DOMAIN_SHOW => {
            let path = format!("/series/{tvdb_id}/extended");
            let envelope: TvdbEnvelope<TvdbSeriesExtended> =
                get_json_authed(ctx, &path, &[("meta", "translations"), ("short", "false")])
                    .await?;
            let series = envelope.data.ok_or_else(|| {
                TvdbError::NotFound(format!("TVDB series `{tvdb_id}` returned null data"))
            })?;
            if series.id != tvdb_id {
                return Err(TvdbError::Upstream("series identifier mismatch".into()));
            }
            Ok(map_series_extended(&series))
        }
        MediaDomain::MEDIA_DOMAIN_MOVIE => {
            let path = format!("/movies/{tvdb_id}/extended");
            let envelope: TvdbEnvelope<TvdbMovieExtended> =
                get_json_authed(ctx, &path, &[("meta", "translations"), ("short", "false")])
                    .await?;
            let movie = envelope.data.ok_or_else(|| {
                TvdbError::NotFound(format!("TVDB movie `{tvdb_id}` returned null data"))
            })?;
            if movie.id != tvdb_id {
                return Err(TvdbError::Upstream("movie identifier mismatch".into()));
            }
            Ok(map_movie_extended(&movie))
        }
        MediaDomain::MEDIA_DOMAIN_ANIME | MediaDomain::MEDIA_DOMAIN_UNSPECIFIED => {
            Err(TvdbError::InvalidArgument(
                "metadata_tvdb only supports MEDIA_DOMAIN_SHOW and MEDIA_DOMAIN_MOVIE".into(),
            ))
        }
    }?;
    let requested = external_id.provider.trim();
    if (requested.eq_ignore_ascii_case("tmdb") || requested.eq_ignore_ascii_case("imdb"))
        && !result.external_ids.iter().any(|id| {
            id.provider.eq_ignore_ascii_case(requested) && id.value == external_id.value.trim()
        })
    {
        // /search/remoteid does not accept a source filter. A numeric ID can
        // belong to another provider even when the media domain matches.
        return Err(TvdbError::NotFound(
            "remote ID does not match the TVDB record".into(),
        ));
    }
    Ok(result)
}

fn map_series_extended(series: &TvdbSeriesExtended) -> MediaMetadata {
    let domain = MediaDomain::MEDIA_DOMAIN_SHOW;
    let mut external_ids = vec![make_external_id(
        TVDB_PROVIDER,
        domain,
        series.id.to_string(),
        1.0,
    )];
    append_remote_ids(&mut external_ids, &series.remote_ids, domain);

    let orig_lang = normalize_tvdb_language(series.original_language.as_deref().unwrap_or("und"));
    let mut titles = Vec::new();
    push_unique_localized(&mut titles, &orig_lang, series.name.as_deref());
    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, &orig_lang, series.overview.as_deref());

    if let Some(translations) = &series.translations {
        for item in &translations.name_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut titles, &lang, item.name.as_deref());
        }
        for item in &translations.overview_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut synopses, &lang, item.overview.as_deref());
        }
    }

    let release_year = series
        .year
        .as_ref()
        .and_then(StringOrU32::as_u32)
        .or_else(|| series.first_aired.as_deref().and_then(parse_year_prefix));
    let started_at = series.first_aired.as_deref().and_then(parse_iso_date);
    let ended_at = series.last_aired.as_deref().and_then(parse_iso_date);
    let next_airing_at = series.next_aired.as_deref().and_then(parse_iso_date);

    let genres = dedup_names(series.genres.iter().filter_map(|g| g.name.as_deref()));
    let tags = dedup_names(
        series
            .tags
            .iter()
            .filter_map(|t| t.name.as_deref().or(t.tag_name.as_deref())),
    );
    let studios = dedup_names(
        series
            .original_network
            .iter()
            .chain(series.latest_network.iter())
            .chain(series.companies.iter())
            .filter_map(|c| c.name.as_deref()),
    );

    let artwork = map_artworks(&series.artworks, series.image.as_deref(), false);
    let total_episodes = if series.episodes.is_empty() {
        None
    } else {
        u32::try_from(series.episodes.len()).ok()
    };

    MediaMetadata {
        domain: EnumValue::from(domain),
        external_ids,
        anime_format: EnumValue::from(AnimeFormat::ANIME_FORMAT_UNSPECIFIED),
        release_status: EnumValue::from(map_tvdb_status(
            series.status.as_ref().and_then(|s| s.name.as_deref()),
        )),
        titles,
        synopses,
        release_year,
        started_at: started_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        ended_at: ended_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        total_episodes,
        runtime_seconds: series.average_runtime.map(|m| m.saturating_mul(60)),
        genres,
        tags,
        studios,
        community_score: series.score,
        next_airing_at: next_airing_at.into(),
        backdrop_url: backdrop(&artwork),
        artwork,
        relations: Vec::new(),
        is_adult: false,
        ..Default::default()
    }
}

fn map_movie_extended(movie: &TvdbMovieExtended) -> MediaMetadata {
    let domain = MediaDomain::MEDIA_DOMAIN_MOVIE;
    let mut external_ids = vec![make_external_id(
        TVDB_PROVIDER,
        domain,
        movie.id.to_string(),
        1.0,
    )];
    append_remote_ids(&mut external_ids, &movie.remote_ids, domain);

    let orig_lang = normalize_tvdb_language(movie.original_language.as_deref().unwrap_or("und"));
    let mut titles = Vec::new();
    push_unique_localized(&mut titles, &orig_lang, movie.name.as_deref());
    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, &orig_lang, movie.overview.as_deref());

    if let Some(translations) = &movie.translations {
        for item in &translations.name_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut titles, &lang, item.name.as_deref());
        }
        for item in &translations.overview_translations {
            let lang = normalize_tvdb_language(item.language.as_deref().unwrap_or_default());
            push_unique_localized(&mut synopses, &lang, item.overview.as_deref());
        }
    }

    let first_release_date = movie
        .first_release
        .as_ref()
        .and_then(|r| r.date.as_deref())
        .or_else(|| movie.releases.iter().find_map(|r| r.date.as_deref()));
    let release_year = movie
        .year
        .as_ref()
        .and_then(StringOrU32::as_u32)
        .or_else(|| first_release_date.and_then(parse_year_prefix));
    let started_at = first_release_date.and_then(parse_iso_date);

    let genres = dedup_names(movie.genres.iter().filter_map(|g| g.name.as_deref()));

    let company_names = movie.companies.as_ref().map(|c| {
        c.studio
            .iter()
            .chain(c.production.iter())
            .chain(c.network.iter())
            .filter_map(|n| n.name.as_deref())
            .collect::<Vec<_>>()
    });
    let studios = dedup_names(
        movie
            .studios
            .iter()
            .filter_map(|s| s.name.as_deref())
            .chain(company_names.into_iter().flatten()),
    );

    let artwork = map_artworks(&movie.artworks, movie.image.as_deref(), true);

    MediaMetadata {
        domain: EnumValue::from(domain),
        external_ids,
        anime_format: EnumValue::from(AnimeFormat::ANIME_FORMAT_UNSPECIFIED),
        release_status: EnumValue::from(map_tvdb_status(
            movie.status.as_ref().and_then(|s| s.name.as_deref()),
        )),
        titles,
        synopses,
        release_year,
        started_at: started_at
            .clone()
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        ended_at: started_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        total_episodes: None,
        runtime_seconds: movie.runtime.map(|m| m.saturating_mul(60)),
        genres,
        tags: Vec::new(),
        studios,
        community_score: movie.score,
        backdrop_url: backdrop(&artwork),
        artwork,
        relations: Vec::new(),
        is_adult: false,
        ..Default::default()
    }
}
