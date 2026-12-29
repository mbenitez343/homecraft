//! UI strings, keyed. A missing key falls back
//! to English and then to the key itself, so a gap shows up instead of crashing.

use serde_json::Value;
use std::collections::HashMap;

pub struct Strings {
    table: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

fn parse(json: &str) -> HashMap<String, String> {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(o)) => o
            .into_iter()
            .filter_map(|(k, v)| Some((k, v.as_str()?.to_owned())))
            .collect(),
        _ => HashMap::new(),
    }
}

/// The languages there are. To add one: translate `en.json` into another file
/// of `assets/i18n` and list it here. The tests check it.
pub const LANGUAGES: &[Language] = &[
    Language {
        code: "en",
        name: "English",
        json: include_str!("../../../assets/i18n/en.json"),
    },
    Language {
        code: "es",
        name: "Español",
        json: include_str!("../../../assets/i18n/es.json"),
    },
    Language {
        code: "de",
        name: "Deutsch",
        json: include_str!("../../../assets/i18n/de.json"),
    },
    Language {
        code: "fr",
        name: "Français",
        json: include_str!("../../../assets/i18n/fr.json"),
    },
    Language {
        code: "it",
        name: "Italiano",
        json: include_str!("../../../assets/i18n/it.json"),
    },
    Language {
        code: "pt",
        name: "Português (Brasil)",
        json: include_str!("../../../assets/i18n/pt.json"),
    },
    Language {
        code: "nl",
        name: "Nederlands",
        json: include_str!("../../../assets/i18n/nl.json"),
    },
    Language {
        code: "pl",
        name: "Polski",
        json: include_str!("../../../assets/i18n/pl.json"),
    },
    Language {
        code: "tr",
        name: "Türkçe",
        json: include_str!("../../../assets/i18n/tr.json"),
    },
    Language {
        code: "ru",
        name: "Русский",
        json: include_str!("../../../assets/i18n/ru.json"),
    },
];

pub struct Language {
    /// Two letters, ISO 639-1.
    pub code: &'static str,
    /// Its name for itself.
    pub name: &'static str,
    json: &'static str,
}

impl Strings {
    /// `lang` is a locale such as `es-ES` or `en_GB.UTF-8`; only the language
    /// matters. English when there is no translation.
    pub fn new(lang: &str) -> Self {
        let english = &LANGUAGES[0];
        let code = lang.get(..2).unwrap_or("").to_ascii_lowercase();
        let found = LANGUAGES.iter().find(|l| l.code == code);
        Strings {
            table: parse(found.unwrap_or(english).json),
            fallback: parse(english.json),
        }
    }

    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        self.table
            .get(key)
            .or_else(|| self.fallback.get(key))
            .map_or(key, String::as_str)
    }

    /// `get` with `{name}` placeholders replaced.
    pub fn fmt(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut s = self.get(key).to_owned();
        for (k, v) in args {
            s = s.replace(&format!("{{{k}}}"), v);
        }
        s
    }

    /// `text` in capitals, for headings. Turkish has a dotted capital İ.
    pub fn upper(&self, text: &str) -> String {
        if self.get("add.page_lang") == "tr" {
            text.replace('i', "İ").to_uppercase()
        } else {
            text.to_uppercase()
        }
    }

    /// `YYYY-MM-DD` as the language writes a date: "24 oct 2026", "Oct 24, 2026".
    pub fn date(&self, ymd: &str) -> Option<String> {
        let mut it = ymd.split('-');
        let (y, m, d) = (it.next()?, it.next()?, it.next()?);
        let month: usize = m.parse().ok()?;
        let day: u32 = d.parse().ok()?;
        if !(1..=31).contains(&day) {
            return None;
        }
        let name = self
            .get("date.months")
            .split(' ')
            .nth(month.checked_sub(1)?)?;
        Some(self.fmt(
            "date.format",
            &[("d", &day.to_string()), ("m", name), ("y", y)],
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_the_same_keys_and_placeholders() {
        let en = parse(LANGUAGES[0].json);
        assert!(en.len() > 100);
        // `{n}` and the like, in any order.
        let placeholders = |s: &str| {
            let mut v: Vec<String> = s
                .split('{')
                .skip(1)
                .filter_map(|p| Some(p.split_once('}')?.0.to_owned()))
                .collect();
            v.sort();
            v
        };
        for lang in LANGUAGES {
            let table = parse(lang.json);
            for (k, v) in &en {
                let t = table
                    .get(k)
                    .unwrap_or_else(|| panic!("{}: no {k}", lang.code));
                assert_eq!(placeholders(v), placeholders(t), "{}: {k}", lang.code);
            }
            assert_eq!(table.len(), en.len(), "{}: keys nobody uses", lang.code);
            let months = table["date.months"].split(' ').count();
            assert_eq!(months, 12, "{}", lang.code);
        }
    }

    #[test]
    fn placeholders_and_fallback() {
        let s = Strings::new("es_ES.UTF-8");
        assert_eq!(s.fmt("card.update", &[("v", "2.0")]), "Actualizar a 2.0");
        assert_eq!(s.get("no.such.key"), "no.such.key");
        assert_eq!(Strings::new("pt-BR").get("filter.all"), "Todos");
        assert_eq!(Strings::new("xx").get("filter.all"), "All");
    }

    #[test]
    fn turkish_capitals() {
        assert_eq!(Strings::new("tr").upper("Bilgi ısı"), "BİLGİ ISI");
        assert_eq!(Strings::new("en").upper("Categories"), "CATEGORIES");
    }

    #[test]
    fn dates() {
        assert_eq!(Strings::new("es").date("2026-10-04").unwrap(), "4 oct 2026");
        assert_eq!(
            Strings::new("en").date("2026-01-24").unwrap(),
            "Jan 24, 2026"
        );
        assert_eq!(Strings::new("en").date("2026-13-01"), None);
        assert_eq!(Strings::new("en").date("2026-00-01"), None);
        assert_eq!(Strings::new("en").date("soon"), None);
    }
}
