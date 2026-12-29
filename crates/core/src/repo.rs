//! Reader for the webosbrew repository format (`paging` + `packages`).
//!
//! One malformed package must never take the whole index down: the old Homebrew
//! Channel goes black on a single repository entry without `url` (webos-homebrew-channel#247).
//! Packages that cannot be read are dropped and reported in `warnings`.

use crate::category::Category;
use crate::url::{resolve, resolve_http, resolve_trusted};
use serde_json::{Map, Value};
use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct RepoIndex {
    pub packages: Vec<Package>,
    /// Next page, already resolved against the index URL.
    pub next_url: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    pub id: String,
    pub title: String,
    pub icon_uri: Option<String>,
    pub short_description: Option<String>,
    pub full_description_url: Option<String>,
    /// Set when the manifest is not inlined and has to be fetched separately.
    pub manifest_url: Option<String>,
    pub manifest: Option<Manifest>,
    pub pool: Pool,
    /// Raw requirement such as `>=4.0`. Shown on the app's page, not enforced.
    pub webos_release: Option<String>,
    pub screenshots: Vec<Screenshot>,
    pub category: Option<Category>,
    /// What tells this package from another build of the same app, `1080p`.
    pub variant: Option<String>,
    /// Only the central repository says these; the app looks up the rest.
    pub downloads: Option<u64>,
    pub stars: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Screenshot {
    pub url: String,
    pub caption: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub app_type: String,
    pub title: String,
    pub app_description: Option<String>,
    pub ipk_url: String,
    pub sha256: String,
    pub ipk_size: Option<u64>,
    pub root_required: RootRequired,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pool {
    Main,
    NonFree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootRequired {
    No,
    Yes,
    Optional,
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    Json(String),
    /// Valid JSON, but not something that looks like a repository.
    NotARepo(&'static str),
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Json(e) => write!(f, "not valid JSON: {e}"),
            ParseError::NotARepo(why) => write!(f, "not a repository: {why}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Limits on what one source can make the TV hold in memory. The largest known
/// repository has under a hundred apps.
pub const MAX_PACKAGES: usize = 3000;
const MAX_SCREENSHOTS: usize = 20;
const MAX_TITLE: usize = 120;
const MAX_TEXT: usize = 4000;
const MAX_VARIANT: usize = 24;

/// Parse one page of a repository index fetched from `base_url`.
pub fn parse_index(bytes: &[u8], base_url: &str) -> Result<RepoIndex, ParseError> {
    // One stray byte in a title, or a BOM, must not cost the whole repository.
    let text = String::from_utf8_lossy(bytes);
    let root: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| ParseError::Json(e.to_string()))?;
    let (items, paging) = match &root {
        Value::Object(o) => match o.get("packages") {
            Some(Value::Array(a)) => (a, o.get("paging")),
            Some(_) => return Err(ParseError::NotARepo("`packages` is not an array")),
            // A bare app manifest (what most projects attach to a release) is a one-app repo.
            None if o.contains_key("ipkUrl") => {
                let package = package_from_manifest(&root, base_url)
                    .map_err(|_| ParseError::NotARepo("a manifest without a usable ipk"))?;
                return Ok(RepoIndex {
                    packages: vec![package],
                    next_url: None,
                    warnings: Vec::new(),
                });
            }
            None => return Err(ParseError::NotARepo("no `packages` key")),
        },
        Value::Array(a) => (a, None),
        _ => return Err(ParseError::NotARepo("top level is not an object")),
    };

    let mut warnings = Vec::new();
    if items.len() > MAX_PACKAGES {
        warnings.push(format!("only the first {MAX_PACKAGES} packages are read"));
    }
    let mut packages = Vec::new();
    for (i, item) in items.iter().take(MAX_PACKAGES).enumerate() {
        match parse_package(item, base_url, &mut warnings) {
            Ok(p) => packages.push(p),
            Err(why) => warnings.push(format!("package #{i} skipped: {why}")),
        }
    }

    let next_url = paging
        .and_then(|p| str_field(p.as_object()?, "nextUrl"))
        .and_then(|u| resolve_trusted(base_url, &u));

    Ok(RepoIndex {
        packages,
        next_url,
        warnings,
    })
}

fn parse_package(item: &Value, base: &str, warnings: &mut Vec<String>) -> Result<Package, String> {
    let o = item.as_object().ok_or("not an object")?;
    let id = str_field(o, "id").ok_or("no `id`")?;
    let title = short_field(o, "title", MAX_TITLE).unwrap_or_else(|| id.clone());

    let manifest = match o.get("manifest") {
        None | Some(Value::Null) => None,
        Some(m) => match parse_manifest(m, base) {
            Ok(m) if m.id != id => {
                warnings.push(format!("{id}: manifest ignored: it is for {}", m.id));
                None
            }
            Ok(m) => Some(m),
            Err(why) => {
                warnings.push(format!("{id}: manifest ignored: {why}"));
                None
            }
        },
    };
    let manifest_url = str_field(o, "manifestUrl").and_then(|u| resolve_trusted(base, &u));
    if manifest.is_none() && manifest_url.is_none() {
        return Err(format!("{id}: no manifest and no `manifestUrl`"));
    }

    let pool = match str_field(o, "pool").as_deref() {
        Some("non-free") => Pool::NonFree,
        _ => Pool::Main,
    };
    let webos_release = o
        .get("requirements")
        .and_then(Value::as_object)
        .and_then(|r| str_field(r, "webosRelease"));
    let stat = |key: &str| o.get("stats")?.get(key)?.as_u64();

    Ok(Package {
        title,
        icon_uri: str_field(o, "iconUri").map(|u| resolve(base, &u)),
        // Some third-party repos (the YouTube AdFree fork) write `description`.
        short_description: short_field(o, "shortDescription", MAX_TEXT)
            .or_else(|| short_field(o, "description", MAX_TEXT)),
        full_description_url: str_field(o, "fullDescriptionUrl").map(|u| resolve(base, &u)),
        manifest_url,
        manifest,
        pool,
        webos_release,
        screenshots: parse_screenshots(o.get("screenshots"), base),
        category: str_field(o, "category").and_then(|c| Category::from_slug(&c)),
        variant: short_field(o, "variant", MAX_VARIANT),
        downloads: stat("downloads"),
        stars: stat("stars"),
        id,
    })
}

/// Parse a package manifest, either inlined in the index or fetched from `manifestUrl`.
pub fn parse_manifest(v: &Value, base: &str) -> Result<Manifest, String> {
    let o = v.as_object().ok_or("not an object")?;
    let id = str_field(o, "id").ok_or("no `id`")?;
    let version = str_field(o, "version").ok_or("no `version`")?;
    let ipk_url = str_field(o, "ipkUrl").ok_or("no `ipkUrl`")?;
    let sha256 = o
        .get("ipkHash")
        .and_then(Value::as_object)
        .and_then(|h| str_field(h, "sha256"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("no valid `ipkHash.sha256`")?
        .to_ascii_lowercase();
    let root_required = match o.get("rootRequired") {
        Some(Value::Bool(true)) => RootRequired::Yes,
        Some(Value::Bool(false)) => RootRequired::No,
        Some(Value::String(s)) if s == "optional" => RootRequired::Optional,
        _ => RootRequired::Unknown,
    };
    Ok(Manifest {
        title: short_field(o, "title", MAX_TITLE).unwrap_or_else(|| id.clone()),
        app_type: str_field(o, "type").unwrap_or_else(|| "web".into()),
        app_description: short_field(o, "appDescription", MAX_TEXT),
        ipk_url: resolve_http(base, &ipk_url).ok_or("`ipkUrl` is not http(s)")?,
        sha256,
        ipk_size: o.get("ipkSize").and_then(Value::as_u64),
        root_required,
        source_url: str_field(o, "sourceUrl"),
        id,
        version,
    })
}

fn parse_screenshots(v: Option<&Value>, base: &str) -> Vec<Screenshot> {
    let Some(Value::Array(items)) = v else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|s| match s {
            Value::String(url) => Some(Screenshot {
                url: resolve(base, url),
                caption: None,
            }),
            Value::Object(o) => Some(Screenshot {
                url: resolve(base, &str_field(o, "url")?),
                caption: str_field(o, "caption"),
            }),
            _ => None,
        })
        .take(MAX_SCREENSHOTS)
        .collect()
}

/// A catalog entry made from a single app manifest (`<id>.manifest.json`), for
/// sources that publish no repository index.
pub fn package_from_manifest(v: &Value, base: &str) -> Result<Package, String> {
    let manifest = parse_manifest(v, base)?;
    let o = v.as_object().ok_or("not an object")?;
    Ok(Package {
        id: manifest.id.clone(),
        title: manifest.title.clone(),
        icon_uri: str_field(o, "iconUri").map(|u| resolve(base, &u)),
        short_description: manifest.app_description.clone(),
        full_description_url: None,
        manifest_url: None,
        pool: Pool::Main,
        webos_release: None,
        screenshots: Vec::new(),
        category: str_field(o, "category").and_then(|c| Category::from_slug(&c)),
        variant: None,
        downloads: None,
        stars: None,
        manifest: Some(manifest),
    })
}

/// A non-empty, trimmed string field. Anything else reads as absent.
fn str_field(o: &Map<String, Value>, key: &str) -> Option<String> {
    let s = o.get(key)?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

/// `str_field`, cut to `max` characters.
fn short_field(o: &Map<String, Value>, key: &str, max: usize) -> Option<String> {
    let mut s = str_field(o, key)?;
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
        s.push('…');
    }
    Some(s)
}
