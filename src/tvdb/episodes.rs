//! TVDB episode listings, pagination and per-episode localization.

use std::collections::{HashMap, HashSet};

use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::suyori::common::v1::{
    Artwork, EpisodeKind, EpisodeRef, ExternalId, MediaDomain,
};
use suyori_contracts::suyori::plugin::v1::EpisodeMetadata;

use super::fields::{
    append_episode_remote_ids, make_episode_external_id, parse_iso_date, push_unique_localized,
    resolve_artwork_url,
};
use super::language::preferences;
use super::transport::get_json_authed;
use super::wire::{TvdbEnvelope, TvdbEpisodeNode, TvdbSeriesEpisodesData};
use super::{
    TVDB_PROVIDER, TvdbError, TvdbRequestContext, normalize_tvdb_language, resolve_tvdb_id,
};
use crate::service::PLUGIN_ID;

const MAX_EPISODE_PAGES: u32 = 25;

/// Fetch default-order episode metadata from `/series/{id}/episodes/default`.
pub async fn fetch_episodes_metadata(
    ctx: &TvdbRequestContext<'_>,
    external_id: &ExternalId,
    season_number: Option<u32>,
) -> Result<Vec<EpisodeMetadata>, TvdbError> {
    fetch_localized_episodes(ctx, external_id, season_number, &[]).await
}

/// Fetch default-order episodes and join translations by immutable episode ID.
/// Only the unlocalized endpoint supports a season filter. Its ordering and
/// episode identities remain authoritative even if a translation page is stale.
pub async fn fetch_localized_episodes(
    ctx: &TvdbRequestContext<'_>,
    external_id: &ExternalId,
    season_number: Option<u32>,
    languages: &[String],
) -> Result<Vec<EpisodeMetadata>, TvdbError> {
    let id = resolve_tvdb_id(ctx, MediaDomain::MEDIA_DOMAIN_SHOW, external_id).await?;
    let base = list(ctx, id, season_number, None).await?;
    let mut result = Vec::new();
    let mut positions = HashMap::new();
    for episode in &base.records {
        // Records without ordering information are not specials.
        let (Some(season), Some(number)) = (episode.season_number, episode.number) else {
            continue;
        };
        if season_number.is_some_and(|requested| requested != season) {
            continue;
        }
        positions.insert(episode.id, result.len());
        result.push(map_episode_node(episode, season, number));
    }
    if result.is_empty() {
        return Ok(result);
    }
    for code in preferences(languages) {
        let translated = list(ctx, id, None, Some(code)).await?;
        add_text(&mut result, &positions, &translated);
    }
    add_text(&mut result, &positions, &base);
    Ok(result)
}

struct Listing {
    records: Vec<TvdbEpisodeNode>,
    language: String,
}

fn add_text(result: &mut [EpisodeMetadata], positions: &HashMap<u64, usize>, listing: &Listing) {
    for episode in &listing.records {
        let Some(&index) = positions.get(&episode.id) else {
            continue;
        };
        let output = &mut result[index];
        push_unique_localized(
            &mut output.titles,
            &listing.language,
            episode.name.as_deref(),
        );
        push_unique_localized(
            &mut output.synopses,
            &listing.language,
            episode.overview.as_deref(),
        );
    }
}

async fn list(
    ctx: &TvdbRequestContext<'_>,
    id: u64,
    season: Option<u32>,
    locale: Option<&str>,
) -> Result<Listing, TvdbError> {
    let mut path = format!("/series/{id}/episodes/default");
    if let Some(code) = locale {
        path.push('/');
        path.push_str(code);
    }
    let season = season.map(|n| n.to_string());
    let mut seen = HashSet::new();
    let mut listing = Listing {
        records: Vec::new(),
        language: normalize_tvdb_language(locale.unwrap_or("und")),
    };
    let mut received = 0_u64;
    for page in 0..MAX_EPISODE_PAGES {
        let page_string = page.to_string();
        let mut query = vec![("page", page_string.as_str())];
        if let Some(filter) = season.as_deref() {
            query.push(("season", filter));
        }
        let envelope: TvdbEnvelope<TvdbSeriesEpisodesData> =
            match get_json_authed(ctx, &path, &query).await {
                // Some supported ISO codes have no TVDB language record.
                Err(TvdbError::NotFound(_) | TvdbError::InvalidArgument(_))
                    if page == 0 && locale.is_some() =>
                {
                    return Ok(listing);
                }
                other => other?,
            };
        let Some(data) = envelope.data else {
            if page > 0 {
                return Err(TvdbError::Upstream("missing episode page".into()));
            }
            if locale.is_some() {
                return Ok(listing);
            }
            return Err(TvdbError::NotFound("series has no episode record".into()));
        };
        if data.id.is_some_and(|value| value != id)
            || data
                .series
                .as_ref()
                .and_then(|s| s.id)
                .is_some_and(|value| value != id)
        {
            return Err(TvdbError::Upstream(
                "episode response series mismatch".into(),
            ));
        }
        if locale.is_none()
            && let Some(original) = data
                .original_language
                .as_deref()
                .or_else(|| data.series.as_ref()?.original_language.as_deref())
                .filter(|s| !s.trim().is_empty())
        {
            listing.language = normalize_tvdb_language(original);
        }

        // TVDB returns data.episodes on the wire, while some versions of its
        // localized schema place the embedded episodes on data.series.
        let records = if data.episodes.is_empty() {
            data.series.map(|s| s.episodes).unwrap_or_default()
        } else {
            data.episodes
        };
        let before = seen.len();
        let count = records.len();
        received = received.saturating_add(count as u64);
        for row in records {
            if row.series_id.is_some_and(|series| series != id) {
                return Err(TvdbError::Upstream(
                    "episode refers to another series".into(),
                ));
            }
            if row.id > 0 && seen.insert(row.id) {
                listing.records.push(row);
            }
        }
        if page > 0 && count > 0 && seen.len() == before {
            return Err(TvdbError::Upstream("TVDB repeated an episode page".into()));
        }
        let Some(links) = envelope.links else {
            return Ok(listing);
        };
        let reached_end = links.total_items.is_some_and(|total| received >= total);
        let has_next = links
            .next
            .as_deref()
            .is_some_and(|next| !next.trim().is_empty());
        let has_more = links.total_items.is_some_and(|total| received < total)
            && links
                .page_size
                .is_some_and(|size| size > 0 && count >= size as usize);
        if reached_end || (!has_next && !has_more) {
            return Ok(listing);
        }
    }
    Err(TvdbError::Upstream(
        "TVDB episode page limit reached".into(),
    ))
}

fn map_episode_node(ep: &TvdbEpisodeNode, season: u32, number: u32) -> EpisodeMetadata {
    let kind = if season == 0 {
        EpisodeKind::EPISODE_KIND_SPECIAL
    } else {
        EpisodeKind::EPISODE_KIND_REGULAR
    };

    let aired_at = ep.aired.as_deref().and_then(parse_iso_date);

    let mut artwork = Vec::new();
    let still_url = resolve_artwork_url(ep.image.as_deref());
    if let Some(url) = &still_url {
        artwork.push(Artwork {
            kind: "still".to_owned(),
            url: url.clone(),
            language: String::new(),
            source_plugin_id: PLUGIN_ID.to_owned(),
            ..Default::default()
        });
    }

    let mut external_ids = vec![make_episode_external_id(
        TVDB_PROVIDER,
        MediaDomain::MEDIA_DOMAIN_SHOW,
        ep.id.to_string(),
        1.0,
    )];
    append_episode_remote_ids(
        &mut external_ids,
        &ep.remote_ids,
        MediaDomain::MEDIA_DOMAIN_SHOW,
    );

    EpisodeMetadata {
        episode_ref: MessageField::some(EpisodeRef {
            canonical_episode_id: String::new(),
            canonical_media_id: String::new(),
            kind: EnumValue::from(kind),
            season_number: Some(season),
            episode_number: Some(number),
            absolute_number: ep.absolute_number.filter(|&n| n > 0),
            external_ids,
            ..Default::default()
        }),
        titles: Vec::new(),
        synopses: Vec::new(),
        aired_at: aired_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        runtime_seconds: ep.runtime.map(|m| m.saturating_mul(60)),
        artwork,
        still_url,
        ..Default::default()
    }
}
