//! TVDB v4 wire types. Omitted and explicitly null collections have the same meaning.

use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Serialize)]
pub(super) struct LoginRequest<'a> {
    pub(super) apikey: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) pin: Option<&'a str>,
}

#[derive(Deserialize)]
pub(super) struct LoginData {
    pub(super) token: String,
}

#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub(super) struct TvdbEnvelope<T> {
    pub(super) status: String,
    pub(super) message: Option<String>,
    pub(super) data: Option<T>,
    pub(super) links: Option<TvdbLinks>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbLinks {
    pub(super) next: Option<String>,
    pub(super) total_items: Option<u64>,
    pub(super) page_size: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum StringOrU32 {
    Num(u32),
    Text(String),
}

impl StringOrU32 {
    pub(super) fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Text(s) => s.trim().parse().ok(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbNamed {
    pub(super) name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbTag {
    pub(super) name: Option<String>,
    #[serde(rename = "tagName", default)]
    pub(super) tag_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbStatus {
    pub(super) name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbRemoteId {
    pub(super) id: String,
    #[serde(rename = "type", default)]
    pub(super) id_type: Option<u32>,
    pub(super) source_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbTranslationItem {
    pub(super) name: Option<String>,
    pub(super) overview: Option<String>,
    pub(super) language: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbTranslationsContainer {
    #[serde(default, deserialize_with = "null_default")]
    pub(super) name_translations: Vec<TvdbTranslationItem>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) overview_translations: Vec<TvdbTranslationItem>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbArtworkNode {
    pub(super) image: Option<String>,
    #[serde(rename = "type", default)]
    pub(super) artwork_type: Option<u32>,
    pub(super) width: Option<u32>,
    pub(super) height: Option<u32>,
    pub(super) language: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbCompanies {
    #[serde(default, deserialize_with = "null_default")]
    pub(super) studio: Vec<TvdbNamed>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) network: Vec<TvdbNamed>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) production: Vec<TvdbNamed>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbSeriesExtended {
    pub(super) id: u64,
    pub(super) name: Option<String>,
    pub(super) image: Option<String>,
    pub(super) first_aired: Option<String>,
    pub(super) last_aired: Option<String>,
    pub(super) next_aired: Option<String>,
    pub(super) status: Option<TvdbStatus>,
    pub(super) original_language: Option<String>,
    pub(super) overview: Option<String>,
    pub(super) average_runtime: Option<u32>,
    pub(super) score: Option<f32>,
    pub(super) year: Option<StringOrU32>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) genres: Vec<TvdbNamed>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) tags: Vec<TvdbTag>,
    pub(super) original_network: Option<TvdbNamed>,
    pub(super) latest_network: Option<TvdbNamed>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) companies: Vec<TvdbNamed>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) remote_ids: Vec<TvdbRemoteId>,
    pub(super) translations: Option<TvdbTranslationsContainer>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) artworks: Vec<TvdbArtworkNode>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) episodes: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbMovieRelease {
    pub(super) date: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbMovieExtended {
    pub(super) id: u64,
    pub(super) name: Option<String>,
    pub(super) image: Option<String>,
    pub(super) year: Option<StringOrU32>,
    pub(super) status: Option<TvdbStatus>,
    pub(super) original_language: Option<String>,
    pub(super) overview: Option<String>,
    pub(super) runtime: Option<u32>,
    pub(super) score: Option<f32>,
    #[serde(rename = "first_release", alias = "firstRelease", default)]
    pub(super) first_release: Option<TvdbMovieRelease>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) releases: Vec<TvdbMovieRelease>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) genres: Vec<TvdbNamed>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) studios: Vec<TvdbNamed>,
    pub(super) companies: Option<TvdbCompanies>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) remote_ids: Vec<TvdbRemoteId>,
    pub(super) translations: Option<TvdbTranslationsContainer>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) artworks: Vec<TvdbArtworkNode>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbSeriesEpisodesData {
    pub(super) id: Option<u64>,
    pub(super) original_language: Option<String>,
    pub(super) series: Option<TvdbSeriesHeader>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) episodes: Vec<TvdbEpisodeNode>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbSeriesHeader {
    pub(super) id: Option<u64>,
    pub(super) original_language: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) episodes: Vec<TvdbEpisodeNode>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TvdbEpisodeNode {
    pub(super) series_id: Option<u64>,
    pub(super) id: u64,
    pub(super) name: Option<String>,
    pub(super) overview: Option<String>,
    pub(super) aired: Option<String>,
    pub(super) runtime: Option<u32>,
    pub(super) image: Option<String>,
    pub(super) number: Option<u32>,
    pub(super) absolute_number: Option<u32>,
    pub(super) season_number: Option<u32>,
    #[serde(default, alias = "remoteIds", deserialize_with = "null_default")]
    pub(super) remote_ids: Vec<TvdbRemoteId>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(super) enum TvdbStatusOrString {
    Text(String),
    Obj(TvdbStatus),
}

impl TvdbStatusOrString {
    pub(super) fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            Self::Obj(o) => o.name.as_deref(),
        }
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbSearchNode {
    pub(super) tvdb_id: Option<String>,
    pub(super) id: Option<String>,
    #[serde(rename = "objectID", default)]
    pub(super) object_id: Option<String>,
    pub(super) name: Option<String>,
    #[serde(rename = "type", default)]
    pub(super) record_type: Option<String>,
    pub(super) year: Option<StringOrU32>,
    pub(super) first_air_time: Option<String>,
    pub(super) overview: Option<String>,
    #[serde(alias = "imageUrl")]
    pub(super) image_url: Option<String>,
    #[serde(alias = "primaryLanguage")]
    pub(super) primary_language: Option<String>,
    pub(super) status: Option<TvdbStatusOrString>,
    pub(super) network: Option<String>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) genres: Vec<String>,
    #[serde(default, alias = "remoteIds", deserialize_with = "null_default")]
    pub(super) remote_ids: Vec<TvdbRemoteId>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) translations: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "null_default")]
    pub(super) overviews: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbRemoteIdMatch {
    pub(super) series: Option<TvdbIdOnly>,
    pub(super) movie: Option<TvdbIdOnly>,
}

#[derive(Debug, Deserialize)]
pub(super) struct TvdbIdOnly {
    pub(super) id: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_movie_keeps_release_while_studios_are_null() {
        let envelope: TvdbEnvelope<TvdbMovieExtended> =
            serde_json::from_str(include_str!("../../tests/fixtures/movie-292.json"))
                .expect("published movie response");
        let movie = envelope.data.expect("movie");
        assert_eq!(movie.id, 3862);
        assert!(movie.studios.is_empty());
        assert_eq!(movie.companies.expect("company groups").production.len(), 2);
        assert_eq!(
            movie.first_release.expect("first release").date.as_deref(),
            Some("2003-05-28")
        );
        assert_eq!(movie.runtime, Some(68));
    }

    #[test]
    fn explicitly_null_collections_match_omitted_values_without_silencing_type_errors() {
        let null: TvdbSeriesExtended = serde_json::from_str(
            r#"{"id":1,"episodes":null,"companies":null,"translations":{"nameTranslations":null}}"#,
        )
        .expect("nullable fields");
        let missing: TvdbSeriesExtended =
            serde_json::from_str(r#"{"id":1,"translations":{}}"#).expect("optional fields");
        for record in [null, missing] {
            assert!(record.episodes.is_empty());
            assert!(record.companies.is_empty());
            assert!(
                record
                    .translations
                    .expect("translations")
                    .name_translations
                    .is_empty()
            );
        }
        assert!(serde_json::from_str::<TvdbSeriesExtended>(r#"{"id":1,"genres":{}}"#).is_err());
        assert!(serde_json::from_str::<TvdbSearchNode>(r#"{"translations":[]}"#).is_err());
    }
}
