//! Follows Omarchy's chosen UI language. Catalogs are compiled into the
//! binary; a missing translation falls back from `pt-BR` to `pt` to English.
//! Strings use `%1`, `%2` placeholders, the same convention as Omarchy's own
//! apps, so a catalog can be translated without touching code.

use std::collections::HashMap;

pub const CATALOGS: &[(&str, &str)] = &[
    ("en", include_str!("i18n/en.json")),
    ("da", include_str!("i18n/da.json")),
    ("pl", include_str!("i18n/pl.json")),
];

#[derive(Clone, Debug)]
pub struct Translator {
    strings: HashMap<String, String>,
    english: HashMap<String, String>,
}

impl Translator {
    pub fn load(language: Option<String>) -> Self {
        let language = language.unwrap_or_else(|| "en".to_string());
        let english = catalog("en").unwrap_or_default();
        let mut strings = english.clone();
        // Least specific first, so an exact catalog wins over its base.
        for code in language_chain(&language).into_iter().rev() {
            if let Some(catalog) = catalog(&code) {
                strings.extend(catalog);
            }
        }
        Self { strings, english }
    }

    pub fn t(&self, key: &str) -> String {
        self.strings
            .get(key)
            .or_else(|| self.english.get(key))
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }

    pub fn t1(&self, key: &str, arg: &str) -> String {
        self.t(key).replace("%1", arg)
    }
}

/// `pt-BR` tries `pt` after `pt-BR`; every language ends at English.
pub fn language_chain(language: &str) -> Vec<String> {
    let normalized = language.trim().replace('_', "-");
    let base = normalized.split('-').next().unwrap_or("en");
    let mut chain = vec![normalized.to_lowercase()];
    if base.to_lowercase() != chain[0] {
        chain.push(base.to_lowercase());
    }
    chain
}

fn catalog(code: &str) -> Option<HashMap<String, String>> {
    let code = code.to_lowercase();
    let (_, text) = CATALOGS.iter().find(|(c, _)| *c == code)?;
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_fall_back_to_the_base_language() {
        assert_eq!(language_chain("pt-BR"), vec!["pt-br", "pt"]);
        assert_eq!(language_chain("da"), vec!["da"]);
        assert_eq!(language_chain("zh_Hans"), vec!["zh-hans", "zh"]);
    }

    #[test]
    fn unknown_languages_use_english() {
        let translator = Translator::load(Some("xx".into()));
        assert_eq!(translator.t("state.ready"), "Ready");
    }

    #[test]
    fn catalogs_translate_the_same_keys_with_the_same_placeholders() {
        let english = catalog("en").expect("en.json");
        for (code, _) in CATALOGS {
            let catalog = catalog(code).unwrap_or_else(|| panic!("{code}.json"));
            for (key, value) in &english {
                let translated = catalog.get(key).unwrap_or_else(|| {
                    panic!("{code}.json is missing {key}")
                });
                for placeholder in ["%1", "%2"] {
                    assert_eq!(
                        value.contains(placeholder),
                        translated.contains(placeholder),
                        "{code}.json: {key} uses placeholders differently"
                    );
                }
            }
            for key in catalog.keys() {
                assert!(english.contains_key(key), "{code}.json has unknown key {key}");
            }
        }
    }

    #[test]
    fn fills_placeholders_in_order() {
        let translator = Translator::load(Some("pl".into()));
        assert!(translator.t1("status.saved", "x.wav").contains("x.wav"));
    }
}
