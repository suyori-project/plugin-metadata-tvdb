//! Map BCP 47 preferences to TVDB language IDs without using caller text in URL paths.

use isolang::Language;
use suyori_contracts::suyori::plugin::v1::MediaMetadata;

fn lookup(code: &str) -> Option<Language> {
    let normalized = match code {
        "fre" => "fra",
        "ger" => "deu",
        "chi" => "zho",
        "dut" => "nld",
        "cze" => "ces",
        "gre" => "ell",
        "rum" => "ron",
        "slo" => "slk",
        other => other,
    };
    match normalized.len() {
        2 => Language::from_639_1(normalized),
        3 => Language::from_639_3(normalized),
        _ => None,
    }
}

/// Normalize TVDB ISO language identifiers and regional overrides to BCP 47.
pub fn normalize_tvdb_language(raw: &str) -> String {
    let lowercase = raw.trim().to_ascii_lowercase();
    match lowercase.as_str() {
        "pt" => "pt-BR".to_owned(),
        "zhtw" => "zh-TW".to_owned(),
        other => lookup(other)
            .and_then(|language| language.to_639_1())
            .unwrap_or(other)
            .to_owned(),
    }
}

fn provider_code(preference: &str) -> Option<&'static str> {
    let input = preference.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = input.split('-');
    let primary = parts.next()?;
    if parts.any(|part| {
        part.is_empty() || part.len() > 8 || !part.bytes().all(|b| b.is_ascii_alphanumeric())
    }) {
        return None;
    }
    match input.as_str() {
        "pt-br" => Some("pt"),
        "zh-hk" => Some("yue"),
        "zh-tw" | "zh-hant" | "zh-hant-tw" | "zhtw" => Some("zhtw"),
        _ => lookup(primary)
            .map(|language| language.to_639_3())
            .filter(|code| *code != "und"),
    }
}

pub(super) fn preferences(languages: &[String]) -> Vec<&'static str> {
    let mut seen = std::collections::HashSet::new();
    languages
        .iter()
        .filter_map(|raw| provider_code(raw))
        .filter(|code| seen.insert(*code))
        .collect()
}

/// The preferred title and synopsis come first. Keep alternatives in provider order.
pub(crate) fn prioritize(metadata: &mut MediaMetadata, languages: &[String]) {
    let tags: Vec<_> = preferences(languages)
        .into_iter()
        .map(normalize_tvdb_language)
        .collect();
    if tags.is_empty() {
        return;
    }
    for texts in [&mut metadata.titles, &mut metadata.synopses] {
        texts.sort_by_key(|text| {
            tags.iter()
                .position(|tag| tag.eq_ignore_ascii_case(&text.language))
                .unwrap_or(tags.len())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_supported_codes_reach_the_provider_in_preference_order() {
        let tags = [
            "de-DE",
            "ger",
            "fr_CA",
            "zh-Hant-TW",
            "pt-BR",
            "pt-PT",
            "en/../../login",
            "xyz!!",
            "tr",
            "und",
        ];
        assert_eq!(
            preferences(&tags.map(String::from)),
            ["deu", "fra", "zhtw", "pt", "por", "tur"]
        );
        assert_eq!(normalize_tvdb_language("zhtw"), "zh-TW");
        assert_eq!(normalize_tvdb_language("deu"), "de");
        assert_eq!(normalize_tvdb_language("tur"), "tr");
    }
}
