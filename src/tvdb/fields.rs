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
        if let Some(prov) = provider {
            let normalized = if prov == IMDB_PROVIDER {
                value.to_ascii_lowercase()
            } else {
                parse_provider_id(value)
                    .map(|id| id.to_string())
                    .unwrap_or_else(|| value.to_owned())
            };
            if seen.insert((prov, normalized.clone())) {
                out.push(make_external_id(prov, domain, normalized, 0.95));
            }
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

/// The provider orders its art. Only a domain-specific background can be
/// a backdrop. Skip mislabeled portraits and leave the poster list intact.
pub(super) fn backdrop(artwork: &[Artwork]) -> Option<String> {
    artwork
        .iter()
        .find(|a| a.kind == "backdrop" && a.width.zip(a.height).is_none_or(|(w, h)| w > h))
        .map(|a| a.url.clone())
}

pub(super) fn resolve_artwork_url(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.contains('\\') {
        return None;
    }
    let url = if let Ok(absolute) = url::Url::parse(trimmed) {
        absolute
    } else {
        url::Url::parse(DEFAULT_ARTWORK_HOST)
            .ok()?
            .join(trimmed)
            .ok()?
    };
    (matches!(url.scheme(), "https" | "http")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().len() > 1)
        .then(|| url.to_string())
}

pub(super) fn append_episode_remote_ids(
    out: &mut Vec<ExternalId>,
    remotes: &[TvdbRemoteId],
    domain: MediaDomain,
) {
    let mut seen = BTreeSet::new();
    for remote in remotes {
        let value = remote.id.trim().to_ascii_lowercase();
        let source = remote
            .source_name
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let is_imdb = value
            .strip_prefix("tt")
            .and_then(parse_provider_id)
            .is_some()
            && (source.contains("imdb") || remote.id_type == Some(2));
        if is_imdb && seen.insert(value.clone()) {
            out.push(make_episode_external_id(IMDB_PROVIDER, domain, value, 0.95));
        }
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

pub(super) fn make_episode_external_id(
    provider: &str,
    domain: MediaDomain,
    value: String,
    confidence: f32,
) -> ExternalId {
    ExternalId {
        globally_unique_episode_id: true,
        ..make_external_id(provider, domain, value, confidence)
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
    // v4 supplies calendar dates, not local airtimes. Reject placeholders
    // and ambiguous values instead of returning an invented instant.
    let raw = raw.trim();
    if raw.len() != 10
        || !raw.bytes().enumerate().all(|(n, b)| {
            if matches!(n, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let mut parts = raw.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    if year == 0 {
        return None;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn air_dates_use_utc_with_no_partial_dates_or_guessing() {
        assert_eq!(parse_iso_date("2024-02-29").unwrap().seconds, 1_709_164_800);
        for invalid in [
            "",
            "TBA",
            "0000-01-01",
            "2023-02-29",
            "2027-04",
            "2023-01-01-x",
            "2023-01-01Z",
        ] {
            assert!(parse_iso_date(invalid).is_none(), "{invalid}");
        }
    }

    #[test]
    fn art_rejects_missing_and_ambiguous_locations() {
        for invalid in [
            "",
            " ",
            "//elsewhere.invalid/x",
            "file:///tmp/art",
            "/",
            "data:text/plain,a",
        ] {
            assert!(resolve_artwork_url(Some(invalid)).is_none());
        }
    }

    #[test]
    fn episode_remote_ids_emit_normalized_globally_unique_imdb() {
        let mut out = vec![make_episode_external_id(
            "tvdb",
            MediaDomain::MEDIA_DOMAIN_SHOW,
            "5705".to_owned(),
            1.0,
        )];
        append_episode_remote_ids(
            &mut out,
            &[
                TvdbRemoteId {
                    id: " TT0959621 ".to_owned(),
                    id_type: Some(2),
                    source_name: Some("IMDB".to_owned()),
                },
                TvdbRemoteId {
                    id: "tt0959621".to_owned(),
                    id_type: Some(2),
                    source_name: Some("IMDB".to_owned()),
                },
            ],
            MediaDomain::MEDIA_DOMAIN_SHOW,
        );
        assert_eq!(out.len(), 2);
        assert!(out[0].globally_unique_episode_id);
        assert_eq!(out[1].provider, "imdb");
        assert_eq!(out[1].value, "tt0959621");
        assert!(out[1].globally_unique_episode_id);
    }
}
