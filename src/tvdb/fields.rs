//! Common metadata mapping for search, extended records and episode lists.

use std::collections::BTreeSet;

use suyori_contracts::buffa::EnumValue;
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::suyori::common::v1::{
    Artwork, ExternalId, LocalizedText, MediaDomain, ReleaseStatus,
};
use time::{Date, Month};

use super::wire::{TvdbArtworkNode, TvdbRemoteId};
use super::{IMDB_PROVIDER, TMDB_PROVIDER, normalize_tvdb_language, parse_provider_id};
use crate::service::PLUGIN_ID;

const DEFAULT_ARTWORK_HOST: &str = "https://artworks.thetvdb.com";

pub(super) fn append_remote_ids(
    out: &mut Vec<ExternalId>,
    remotes: &[TvdbRemoteId],
    domain: MediaDomain,
) {
    let mut seen = BTreeSet::new();
    for remote in remotes {
        let value = remote.id.trim();
        if value.is_empty() {
            continue;
        }
        let source = remote
            .source_name
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let imdb_title = value
            .strip_prefix("tt")
            .and_then(parse_provider_id)
            .is_some();
        let tmdb_source = source.contains("themoviedb")
            || source.contains("tmdb")
            || matches!(remote.id_type, Some(10 | 12));
        let mismatched_kind = matches!(
            (domain, remote.id_type),
            (MediaDomain::MEDIA_DOMAIN_SHOW, Some(10))
                | (MediaDomain::MEDIA_DOMAIN_MOVIE, Some(12))
        );
        let provider = if imdb_title && (source.contains("imdb") || remote.id_type == Some(2)) {
            Some(IMDB_PROVIDER)
        } else if tmdb_source && !mismatched_kind && parse_provider_id(value).is_some() {
            Some(TMDB_PROVIDER)
        } else {
            None
        };
        if let Some(prov) = provider
            && seen.insert((prov, value.to_owned()))
        {
            out.push(make_external_id(prov, domain, value.to_owned(), 0.95));
        }
    }
}

pub(super) fn map_artworks(
    nodes: &[TvdbArtworkNode],
    fallback_poster: Option<&str>,
    is_movie: bool,
) -> Vec<Artwork> {
    let mut out = Vec::new();
    let mut seen_urls = BTreeSet::new();
    let mut has_poster = false;

    for node in nodes {
        let Some(url) = resolve_artwork_url(node.image.as_deref()) else {
            continue;
        };
        let kind = match (is_movie, node.artwork_type) {
            (false, Some(2)) | (true, Some(14)) => "poster",
            (false, Some(3)) | (true, Some(15)) => "backdrop",
            (false, Some(1)) | (true, Some(16)) => "banner",
            (false, Some(23)) | (true, Some(25)) => "clearlogo",
            _ => continue,
        };
        if kind == "poster" {
            has_poster = true;
        }
        if seen_urls.insert(url.clone()) {
            out.push(Artwork {
                kind: kind.to_owned(),
                url,
                width: node.width.filter(|&w| w > 0),
                height: node.height.filter(|&h| h > 0),
                language: node
                    .language
                    .as_deref()
                    .map(normalize_tvdb_language)
                    .unwrap_or_default(),
                source_plugin_id: PLUGIN_ID.to_owned(),
                ..Default::default()
            });
        }
    }

    if !has_poster
        && let Some(url) = resolve_artwork_url(fallback_poster)
        && seen_urls.insert(url.clone())
    {
        out.push(Artwork {
            kind: "poster".to_owned(),
            url,
            language: String::new(),
            source_plugin_id: PLUGIN_ID.to_owned(),
            ..Default::default()
        });
    }

    out
}

pub(super) fn resolve_artwork_url(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_owned());
    }
    if trimmed.starts_with('/') {
        Some(format!("{DEFAULT_ARTWORK_HOST}{trimmed}"))
    } else {
        Some(format!("{DEFAULT_ARTWORK_HOST}/{trimmed}"))
    }
}

pub(super) fn make_external_id(
    provider: &str,
    domain: MediaDomain,
    value: String,
    confidence: f32,
) -> ExternalId {
    ExternalId {
        provider: provider.to_owned(),
        domain: EnumValue::from(domain),
        value,
        confidence,
        source_plugin_id: PLUGIN_ID.to_owned(),
        ..Default::default()
    }
}

pub(super) fn dedup_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in names {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_owned()) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

pub(super) fn push_unique_localized(
    out: &mut Vec<LocalizedText>,
    language: &str,
    value: Option<&str>,
) {
    let Some(val) = value.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let lang = language.trim();
    if out
        .iter()
        .any(|existing| existing.language.eq_ignore_ascii_case(lang) && existing.value == val)
    {
        return;
    }
    out.push(LocalizedText {
        language: lang.to_owned(),
        value: val.to_owned(),
        ..Default::default()
    });
}

/// Map a TVDB v4 series or movie status string to Suyori's [`ReleaseStatus`].
pub fn map_tvdb_status(raw: Option<&str>) -> ReleaseStatus {
    match raw.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "continuing" | "releasing" => ReleaseStatus::RELEASE_STATUS_RELEASING,
        "ended" | "released" => ReleaseStatus::RELEASE_STATUS_FINISHED,
        "upcoming" | "announced" | "pre-production" | "filming / post-production" => {
            ReleaseStatus::RELEASE_STATUS_NOT_YET_RELEASED
        }
        "canceled" | "cancelled" => ReleaseStatus::RELEASE_STATUS_CANCELLED,
        "hiatus" => ReleaseStatus::RELEASE_STATUS_HIATUS,
        _ => ReleaseStatus::RELEASE_STATUS_UNSPECIFIED,
    }
}

pub(super) fn parse_year_prefix(date: &str) -> Option<u32> {
    let year_part = date.trim().split('-').next()?;
    if year_part.len() != 4 {
        return None;
    }
    year_part.parse().ok()
}

pub(super) fn parse_iso_date(raw: &str) -> Option<Timestamp> {
    let mut parts = raw.trim().split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month_num: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    let month = Month::try_from(month_num).ok()?;
    let date = Date::from_calendar_date(year, month, day).ok()?;
    let dt = date.midnight().assume_utc();
    Some(Timestamp {
        seconds: dt.unix_timestamp(),
        nanos: 0,
        ..Default::default()
    })
}
