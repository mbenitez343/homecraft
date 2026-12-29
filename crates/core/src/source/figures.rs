//! The stars and downloads that a source leaves out of its index.

use super::{Forge, Project};
use serde_json::Value;
use std::collections::HashMap;

/// By app, under the name of its directory in the index.
pub type Counts = HashMap<String, u64>;

/// What Awesome webOS publishes beside its index: `stats.json` has a number for
/// each app (its downloads), `store.json` an object with its `stars`.
pub fn parse_counts(body: &[u8]) -> Result<Counts, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let apps = v["apps"].as_object().ok_or("no `apps`")?;
    let count = |v: &Value| v.as_u64().or_else(|| v["stars"].as_u64());
    Ok(apps
        .iter()
        .filter_map(|(slug, v)| Some((slug.clone(), count(v)?)))
        .collect())
}

/// The day (`YYYY-MM-DD`) each app in `store.json` had its last release.
pub fn parse_released(body: &[u8]) -> Result<HashMap<String, String>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let apps = v["apps"].as_object().ok_or("no `apps`")?;
    let day = |v: &Value| v["released"].as_str()?.get(..10).map(str::to_owned);
    Ok(apps
        .iter()
        .filter_map(|(slug, v)| Some((slug.clone(), day(v)?)))
        .collect())
}

/// One question to GitHub for the stars of all `projects`, at most 100. Forks
/// are left out of a search unless asked for.
pub fn stars_search(projects: &[Project]) -> String {
    let mut url = "https://api.github.com/search/repositories?per_page=100&q=fork:true".to_owned();
    for p in projects.iter().filter(|p| p.forge == Forge::GitHub) {
        url.push_str(&format!("+repo:{}/{}", p.owner, p.repo));
    }
    url
}

/// The answer to that: `owner/repo` in lower case, and its stars.
pub fn parse_stars(body: &[u8]) -> Result<Counts, String> {
    let v: Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
    let items = v["items"].as_array().ok_or("no `items`")?;
    Ok(items
        .iter()
        .filter_map(|r| {
            let name = r["full_name"].as_str()?.to_ascii_lowercase();
            Some((name, r["stargazers_count"].as_u64()?))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::project;

    #[test]
    fn counts_beside_an_index() {
        let stats = br#"{"updated":"2026-12-29","apps":{"a.b-4k":66,"c":null},"total":66}"#;
        assert_eq!(parse_counts(stats).unwrap(), [("a.b-4k".into(), 66)].into());
        let store = br#"{"apps":{"a.b-4k":{"repo":"o/r","stars":7},"c":{"stars":null}}}"#;
        assert_eq!(parse_counts(store).unwrap(), [("a.b-4k".into(), 7)].into());
        let store = br#"{"apps":{"a":{"released":"2026-12-28"},"b":{"released":null},"c":3}}"#;
        let released = parse_released(store).unwrap();
        assert_eq!(released, [("a".into(), "2026-12-28".into())].into());
        assert!(parse_counts(b"<html>").is_err() && parse_counts(b"{}").is_err());
    }

    #[test]
    fn stars_of_several_projects() {
        let of = |url| project(url).unwrap();
        let url = stars_search(&[
            of("https://github.com/O/r.x"),
            of("https://codeberg.org/a/b"),
            of("https://github.com/c/d"),
        ]);
        assert!(url.ends_with("q=fork:true+repo:O/r.x+repo:c/d"), "{url}");
        let body = br#"{"total_count":1,"items":[{"full_name":"O/r.x","stargazers_count":3}]}"#;
        assert_eq!(parse_stars(body).unwrap(), [("o/r.x".into(), 3)].into());
        assert!(parse_stars(br#"{"message":"no"}"#).is_err());
    }
}
