//! Provider search with TVDB's offset/limit and Suyori's zero-based page tokens.

use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::suyori::common::v1::{AnimeFormat, Artwork, MediaDomain};
use suyori_contracts::suyori::plugin::v1::MediaMetadata;

use super::fields::*;
use super::transport::get_json_authed;
use super::wire::{StringOrU32, TvdbEnvelope, TvdbSearchNode, TvdbStatusOrString};
use super::{
    PageMeta, TVDB_PROVIDER, TvdbError, TvdbRequestContext, normalize_tvdb_language,
    parse_provider_id,
};
use crate::service::PLUGIN_ID;

const MAX_RESULTS: u32 = 5000;

/// Search TVDB v4 `/search` for non-anime TV series and/or movies.
pub async fn search_media(
    ctx: &TvdbRequestContext<'_>,
    domain: MediaDomain,
    query_text: &str,
    release_year: Option<u32>,
    page_index: u32,
    page_size: u32,
) -> Result<(Vec<MediaMetadata>, PageMeta), TvdbError> {
    let trimmed = query_text.trim();
    if trimmed.is_empty() {
        return Err(TvdbError::InvalidArgument(
            "search query must not be empty".into(),
        ));
    }

    let offset = page_index
        .checked_mul(page_size)
        .filter(|&n| n < MAX_RESULTS && (1..=50).contains(&page_size))
        .ok_or_else(|| {
            TvdbError::InvalidArgument(
                "search exceeds TVDB's 5,000-result limit or page bounds".into(),
            )
        })?;
    let page_size = page_size.min(MAX_RESULTS - offset);
    let page_str = offset.to_string();
    let limit_str = page_size.to_string();
    let year_str = release_year.map(|y| y.to_string());

    let mut params = vec![
        ("query", trimmed),
        ("offset", page_str.as_str()),
        ("limit", limit_str.as_str()),
    ];
    match domain {
        MediaDomain::MEDIA_DOMAIN_SHOW => params.push(("type", "series")),
        MediaDomain::MEDIA_DOMAIN_MOVIE => params.push(("type", "movie")),
        MediaDomain::MEDIA_DOMAIN_UNSPECIFIED => {}
        MediaDomain::MEDIA_DOMAIN_ANIME => {
            return Err(TvdbError::InvalidArgument(
                "metadata_tvdb strictly rejects MEDIA_DOMAIN_ANIME".into(),
            ));
        }
    }
    if let Some(ref yr) = year_str {
        params.push(("year", yr.as_str()));
    }

    let envelope: TvdbEnvelope<Vec<TvdbSearchNode>> =
        get_json_authed(ctx, "/search", &params).await?;

    let mut items = Vec::new();
    for node in envelope.data.unwrap_or_default() {
        if let Some(mapped) = map_search_node(&node, domain)
            && release_year.is_none_or(|year| mapped.release_year == Some(year))
        {
            items.push(mapped);
        }
    }

    let has_next = envelope
        .links
        .as_ref()
        .and_then(|l| l.next.as_deref())
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let total_size = envelope
        .links
        .and_then(|l| l.total_items)
        .map(|n| n.min(u64::from(MAX_RESULTS)));
    let end = offset + page_size;
    let more = total_size.map(|n| u64::from(end) < n).unwrap_or(has_next);
    let next_page_token = if end < MAX_RESULTS && more {
        page_index.saturating_add(1).to_string()
    } else {
        String::new()
    };

    Ok((
        items,
        PageMeta {
            next_page_token,
            total_size,
        },
    ))
}

fn map_search_node(node: &TvdbSearchNode, requested: MediaDomain) -> Option<MediaMetadata> {
    let domain = match node
        .record_type
        .as_deref()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("series") => MediaDomain::MEDIA_DOMAIN_SHOW,
        Some("movie") => MediaDomain::MEDIA_DOMAIN_MOVIE,
        _ => return None,
    };

    if requested != MediaDomain::MEDIA_DOMAIN_UNSPECIFIED && domain != requested {
        return None;
    }

    let tvdb_id = extract_search_tvdb_id(node)?;
    let mut external_ids = vec![make_external_id(TVDB_PROVIDER, domain, tvdb_id, 1.0)];
    append_remote_ids(&mut external_ids, &node.remote_ids, domain);

    let primary_lang = normalize_tvdb_language(node.primary_language.as_deref().unwrap_or("und"));
    let mut titles = Vec::new();
    push_unique_localized(&mut titles, &primary_lang, node.name.as_deref());
    for (lang, val) in &node.translations {
        let normalized = normalize_tvdb_language(lang);
        push_unique_localized(&mut titles, &normalized, Some(val.as_str()));
    }

    let mut synopses = Vec::new();
    push_unique_localized(&mut synopses, &primary_lang, node.overview.as_deref());
    for (lang, val) in &node.overviews {
        let normalized = normalize_tvdb_language(lang);
        push_unique_localized(&mut synopses, &normalized, Some(val.as_str()));
    }

    let release_year = node
        .year
        .as_ref()
        .and_then(StringOrU32::as_u32)
        .or_else(|| node.first_air_time.as_deref().and_then(parse_year_prefix));
    let started_at = node.first_air_time.as_deref().and_then(parse_iso_date);

    let mut artwork = Vec::new();
    if let Some(url) = resolve_artwork_url(node.image_url.as_deref()) {
        artwork.push(Artwork {
            kind: "poster".to_owned(),
            url,
            language: String::new(),
            source_plugin_id: PLUGIN_ID.to_owned(),
            ..Default::default()
        });
    }

    let studios = dedup_names(node.network.as_deref().into_iter());
    let genres = dedup_names(node.genres.iter().map(String::as_str));

    Some(MediaMetadata {
        domain: EnumValue::from(domain),
        external_ids,
        anime_format: EnumValue::from(AnimeFormat::ANIME_FORMAT_UNSPECIFIED),
        release_status: EnumValue::from(map_tvdb_status(
            node.status.as_ref().and_then(TvdbStatusOrString::as_str),
        )),
        titles,
        synopses,
        release_year,
        started_at: started_at
            .map(MessageField::some)
            .unwrap_or_else(MessageField::none),
        ended_at: MessageField::none(),
        genres,
        studios,
        artwork,
        ..Default::default()
    })
}

fn extract_search_tvdb_id(node: &TvdbSearchNode) -> Option<String> {
    let id = node.tvdb_id.as_deref().and_then(parse_provider_id);
    let mut parsed = id;
    for raw in [node.id.as_deref(), node.object_id.as_deref()]
        .into_iter()
        .flatten()
    {
        let stripped = match raw.trim().split_once('-') {
            Some((kind, value))
                if node
                    .record_type
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(kind)) =>
            {
                value
            }
            Some(_) => return None,
            None => raw.trim(),
        };
        if let Some(other) = parse_provider_id(stripped) {
            if parsed.is_some_and(|id| id != other) {
                return None;
            }
            parsed = Some(other);
        }
    }
    parsed.map(|id| id.to_string())
}
