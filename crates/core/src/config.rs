//! Sources and settings, kept in `<dir>/config.json`.
//!
//! The Homebrew Channel loses its repositories because it keeps them in
//! WebAppMgr's localStorage, which WAM recreates at will. This file is written
//! atomically, and the previous good copy is kept as `config.json.bak`.

use crate::catalog::Picked;
use crate::source::{self, Kind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const DEFAULT_REPO: &str = "https://repo.webosbrew.org/api/apps.json";
pub const NON_FREE_REPO: &str = "https://repo.webosbrew.org/api/non-free/apps.json";

/// A source Homecraft ships with. Switching one off is stored by id, so the
/// list can grow in an update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Builtin {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub on_by_default: bool,
}

pub const BUILTINS: &[Builtin] = &[
    Builtin {
        id: "webosbrew",
        name: "webosbrew",
        url: DEFAULT_REPO,
        on_by_default: true,
    },
    Builtin {
        id: "luma",
        name: "Luma",
        url: "https://github.com/ecklf/lg-luma",
        on_by_default: true,
    },
    Builtin {
        id: "glasshouse",
        name: "Glasshouse",
        url: "https://github.com/rorygallagher2024/glasshouse",
        on_by_default: true,
    },
    Builtin {
        id: "awesome-webos",
        name: "Awesome webOS",
        // Its own catalogue in the webosbrew format (sha256, categories, rebuilt
        // weekly), not the README: one request instead of one per project.
        url: "https://tolgakurtuluss.github.io/awesome-webos/apps.json",
        on_by_default: true,
    },
    Builtin {
        id: "webosbrew-nonfree",
        name: "webosbrew non-free",
        url: NON_FREE_REPO,
        on_by_default: false,
    },
];

impl Builtin {
    pub fn kind(&self) -> Kind {
        Kind::of(self.url)
    }

    fn by_id(id: &str) -> Option<&'static Builtin> {
        BUILTINS.iter().find(|b| b.id == id)
    }
}

/// One source to fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub url: String,
    pub kind: Kind,
}

/// How a source is named when it is switched on, off or removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceKey {
    Builtin(String),
    /// Added by hand or imported from the Homebrew Channel.
    User(String),
    /// Listed in a `repos.d/` file: switched here, removed by deleting the file.
    File(String),
}

/// A source as the settings page lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub key: SourceKey,
    pub url: String,
    /// Built-ins have a name; the rest are named after their URL.
    pub name: Option<&'static str>,
    pub origin: Origin,
    pub kind: Kind,
    pub enabled: bool,
}

const FILE: &str = "config.json";
const BACKUP: &str = "config.json.bak";
/// A file that could not be read is moved here before a new one is written.
const UNREADABLE: &str = "config.json.bad";
const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub format: u32,
    pub repositories: Vec<RepoEntry>,
    /// Built-ins switched away from their default, by id.
    #[serde(default)]
    pub builtins: BTreeMap<String, bool>,
    #[serde(default)]
    pub settings: Settings,
    /// Which source each app was installed from (app id → URL), so its updates
    /// come from there and not from a fork with the same id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub installed_from: BTreeMap<String, String>,
    /// Which build of an app is installed, when its source has several (by app
    /// id), so its updates bring the same one.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, Picked>,
    /// Sources from `repos.d/`, re-read on every reload and never written here:
    /// the files are their own record.
    #[serde(skip)]
    pub files: Vec<RepoEntry>,
    /// `repos.d/` URLs switched off in the UI.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub files_off: BTreeSet<String>,
    /// The version that ran last, to say "updated" after a self-update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_version: Option<String>,
    /// The Homebrew Channel's repositories are still to be taken over: how many
    /// starts may try. None once done, or given up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hbc_import: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Pure black, and the screen dims when the remote is left alone.
    pub oled: bool,
    /// After each check, install the new versions without asking.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto_update: bool,
    /// `es`, `en`; None follows the TV.
    pub language: Option<String>,
    /// A colour theme id; None is the default theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// List order, an `Order::slug`: None is by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sort: Option<String>,
    /// That order the other way round.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sort_reversed: bool,
    /// App ids shown before all others, in the order they were pinned.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pinned: Vec<String>,
    /// Apps kept at an older version: app id → that version.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub held: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoEntry {
    pub url: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    #[default]
    User,
    /// Copied from the Homebrew Channel's own list on first start.
    Hbc,
    /// Listed in a file under `repos.d/`.
    File,
    /// One of `BUILTINS`. Never stored.
    #[serde(skip)]
    Builtin,
}

fn yes() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Config {
            format: FORMAT,
            repositories: Vec::new(),
            builtins: BTreeMap::new(),
            settings: Settings::default(),
            installed_from: BTreeMap::new(),
            variants: BTreeMap::new(),
            last_run_version: None,
            hbc_import: None,
            files: Vec::new(),
            files_off: BTreeSet::new(),
        }
    }
}

impl Config {
    /// A first start: everything by default, and the Homebrew Channel's
    /// repositories to take over.
    pub fn fresh() -> Self {
        Config {
            hbc_import: Some(3),
            ..Config::default()
        }
    }

    /// Every source, in priority order: the user's and `repos.d/`'s first, then
    /// the built-ins.
    pub fn listed(&self) -> Vec<Listed> {
        let entries = self.repositories.iter().chain(&self.files).map(|r| {
            let key = match r.origin {
                Origin::File => SourceKey::File(r.url.clone()),
                _ => SourceKey::User(r.url.clone()),
            };
            Listed {
                enabled: self.is_enabled(&key),
                key,
                url: r.url.clone(),
                name: None,
                origin: r.origin,
                kind: Kind::of(&r.url),
            }
        });
        let builtins = BUILTINS.iter().map(|b| Listed {
            key: SourceKey::Builtin(b.id.to_owned()),
            url: b.url.to_owned(),
            name: Some(b.name),
            origin: Origin::Builtin,
            kind: b.kind(),
            enabled: self.builtin_enabled(b.id),
        });
        entries.chain(builtins).collect()
    }

    /// The enabled sources, in priority order. A URL listed twice (a user entry
    /// for a built-in) is fetched once.
    pub fn feeds(&self) -> Vec<Feed> {
        let mut out: Vec<Feed> = Vec::new();
        for l in self.listed().into_iter().filter(|l| l.enabled) {
            if !out.iter().any(|f| f.url == l.url) {
                out.push(Feed {
                    url: l.url,
                    kind: l.kind,
                });
            }
        }
        out
    }

    pub fn is_enabled(&self, key: &SourceKey) -> bool {
        match key {
            SourceKey::Builtin(id) => self.builtin_enabled(id),
            SourceKey::User(url) => self.repositories.iter().any(|r| &r.url == url && r.enabled),
            SourceKey::File(url) => {
                !self.files_off.contains(url) && self.files.iter().any(|r| &r.url == url)
            }
        }
    }

    /// Switch a source on or off. Built-ins store only a choice that differs
    /// from their default; `repos.d/` files are never touched.
    pub fn set_enabled(&mut self, key: &SourceKey, on: bool) {
        match key {
            SourceKey::Builtin(id) => match Builtin::by_id(id) {
                Some(b) if b.on_by_default == on => {
                    self.builtins.remove(id);
                }
                Some(_) => {
                    self.builtins.insert(id.clone(), on);
                }
                None => {}
            },
            SourceKey::User(url) => {
                if let Some(r) = self.repositories.iter_mut().find(|r| &r.url == url) {
                    r.enabled = on;
                }
            }
            SourceKey::File(url) => {
                if on {
                    self.files_off.remove(url);
                } else {
                    self.files_off.insert(url.clone());
                }
            }
        }
    }

    pub fn url_of(key: &SourceKey) -> &str {
        match key {
            SourceKey::Builtin(id) => Builtin::by_id(id).map_or("", |b| b.url),
            SourceKey::User(url) | SourceKey::File(url) => url,
        }
    }

    fn builtin_enabled(&self, id: &str) -> bool {
        self.builtins
            .get(id)
            .copied()
            .unwrap_or_else(|| Builtin::by_id(id).is_some_and(|b| b.on_by_default))
    }

    /// Add a repository or project. False when the URL is invalid, already
    /// present, or a built-in.
    pub fn add(&mut self, url: &str, origin: Origin) -> bool {
        let Some(url) = normalize_url(url) else {
            return false;
        };
        let known = BUILTINS.iter().any(|b| b.url == url)
            || self
                .repositories
                .iter()
                .chain(&self.files)
                .any(|r| r.url == url);
        if !known {
            self.repositories.push(RepoEntry {
                url,
                enabled: true,
                origin,
            });
        }
        !known
    }

    /// Take over the Homebrew Channel's settings (its `repositoriesConfig`):
    /// its repositories, and its switches for the default and non-free repos.
    /// Returns how many repositories were new.
    pub fn import_hbc(&mut self, json: &str) -> usize {
        let added = parse_hbc_repositories(json)
            .iter()
            .filter(|u| self.add(u, Origin::Hbc))
            .count();
        let v: Value = serde_json::from_str(json).unwrap_or_default();
        for (key, id, on_when_true) in [
            ("disableDefault", "webosbrew", false),
            ("enableNonfree", "webosbrew-nonfree", true),
        ] {
            if let Some(b) = v.get(key).and_then(Value::as_bool) {
                self.set_enabled(&SourceKey::Builtin(id.into()), b == on_when_true);
            }
        }
        added
    }

    /// Remove a source added by hand. False if there was none with that URL.
    pub fn remove(&mut self, url: &str) -> bool {
        let before = self.repositories.len();
        self.repositories.retain(|r| r.url != url);
        self.repositories.len() != before
    }
}

/// Accept http(s) URLs only, trimmed. Project URLs take their canonical form.
pub fn normalize_url(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    (!rest.is_empty() && !url.contains(char::is_whitespace)).then(|| source::canonical(url))
}

#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub from: LoadedFrom,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadedFrom {
    Main,
    Backup,
    /// Nothing on disk yet: first start.
    Fresh,
    /// There are files and none could be read. Saving keeps the main one aside.
    Unreadable,
}

pub struct ConfigStore {
    dir: PathBuf,
}

impl ConfigStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        ConfigStore { dir: dir.into() }
    }

    pub fn load(&self) -> Loaded {
        let mut warnings = Vec::new();
        let main = self.dir.join(FILE);
        let backup = self.dir.join(BACKUP);
        let main_exists = main.exists();
        let backup_exists = backup.exists();
        if main_exists {
            match read(&main, &mut warnings) {
                Ok(config) => {
                    return Loaded {
                        config,
                        from: LoadedFrom::Main,
                        warnings,
                    };
                }
                Err(e) => warnings.push(format!("{FILE} unreadable ({e}), trying backup")),
            }
        }
        if backup_exists {
            match read(&backup, &mut warnings) {
                Ok(config) => {
                    return Loaded {
                        config,
                        from: LoadedFrom::Backup,
                        warnings,
                    };
                }
                Err(e) => warnings.push(format!("{BACKUP} unreadable ({e})")),
            }
        }
        let from = if main_exists || backup_exists {
            LoadedFrom::Unreadable
        } else {
            LoadedFrom::Fresh
        };
        Loaded {
            config: Config::default(),
            from,
            warnings,
        }
    }

    /// Write `config` atomically and keep the previous file as the backup.
    pub fn save(&self, config: &Config) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let main = self.dir.join(FILE);
        let tmp = self.dir.join(format!("{FILE}.tmp"));
        let json = serde_json::to_vec_pretty(config).map_err(io::Error::other)?;
        write_synced(&tmp, &json)?;
        // Only a file that still parses becomes the backup.
        if main.exists() && read(&main, &mut Vec::new()).is_err() {
            fs::rename(&main, self.dir.join(UNREADABLE))?;
        } else if main.exists() {
            let bak_tmp = self.dir.join(format!("{BACKUP}.tmp"));
            fs::copy(&main, &bak_tmp)?;
            File::open(&bak_tmp)?.sync_all()?;
            fs::rename(&bak_tmp, self.dir.join(BACKUP))?;
        }
        fs::rename(&tmp, &main)?;
        sync_dir(&self.dir);
        Ok(())
    }
}

/// Read a config file field by field, so one bad value costs only itself.
/// Only a file that is not a JSON object at all counts as unreadable.
fn read(path: &Path, warnings: &mut Vec<String>) -> Result<Config, String> {
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let o = v.as_object().ok_or("not a JSON object")?;
    let mut config = Config::default();
    let object = |key: &str| o.get(key).and_then(Value::as_object).into_iter().flatten();
    let array = |key: &str| o.get(key).and_then(Value::as_array).into_iter().flatten();
    // Written before the built-in list existed.
    for (key, id) in [
        ("defaultRepo", "webosbrew"),
        ("nonFree", "webosbrew-nonfree"),
    ] {
        if let Some(on) = o.get(key).and_then(Value::as_bool) {
            config.set_enabled(&SourceKey::Builtin(id.into()), on);
        }
    }
    for (id, on) in object("builtins") {
        match on.as_bool() {
            Some(on) => config.set_enabled(&SourceKey::Builtin(id.clone()), on),
            None => warnings.push(format!("builtins.{id}: not true/false, ignored")),
        }
    }
    for (id, url) in object("installedFrom") {
        if let Some(u) = url.as_str() {
            config.installed_from.insert(id.clone(), u.to_owned());
        }
    }
    for (id, name) in object("variants") {
        match serde_json::from_value(name.clone()) {
            Ok(picked) => {
                config.variants.insert(id.clone(), picked);
            }
            Err(e) => warnings.push(format!("variants.{id} ignored: {e}")),
        }
    }
    config.last_run_version = o
        .get("lastRunVersion")
        .and_then(Value::as_str)
        .map(str::to_owned);
    config.hbc_import = o
        .get("hbcImport")
        .and_then(Value::as_u64)
        .and_then(|n| u8::try_from(n).ok());
    config.files_off = array("filesOff")
        .filter_map(|u| Some(u.as_str()?.to_owned()))
        .collect();
    if let Some(s) = o.get("settings") {
        config.settings = read_settings(s, warnings);
    }
    for (i, item) in array("repositories").enumerate() {
        match serde_json::from_value::<RepoEntry>(item.clone()) {
            Ok(entry) => match normalize_url(&entry.url) {
                Some(url) if !config.repositories.iter().any(|r| r.url == url) => {
                    config.repositories.push(RepoEntry { url, ..entry });
                }
                Some(_) => warnings.push(format!("repository #{i}: duplicate, skipped")),
                None => warnings.push(format!("repository #{i}: invalid URL, skipped")),
            },
            Err(e) => warnings.push(format!("repository #{i} skipped: {e}")),
        }
    }
    Ok(config)
}

/// One setting at a time: a bad value must not reset the others, least of all
/// `held`, which keeps apps from being updated.
fn read_settings(v: &Value, warnings: &mut Vec<String>) -> Settings {
    let mut good = serde_json::Map::new();
    let mut settings = Settings::default();
    for (key, value) in v.as_object().into_iter().flatten() {
        good.insert(key.clone(), value.clone());
        match serde_json::from_value(Value::Object(good.clone())) {
            Ok(s) => settings = s,
            Err(e) => {
                good.remove(key);
                warnings.push(format!("settings.{key} ignored: {e}"));
            }
        }
    }
    settings
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

fn sync_dir(dir: &Path) {
    // Best effort: makes the renames durable on ext4. Not every platform allows it.
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Read every `*.json` in a `repos.d/` directory, in file-name order, so a
/// source can be added from SSH, a script or dev-manager without the remote.
/// A file can hold a URL string, `{"url": …}`,
/// `{"urls": […]}`, `{"repositories": […]}` with strings or `{url}` objects,
/// or a plain array of any of those. A missing directory is not an error.
pub fn read_repos_d(dir: &Path) -> (Vec<RepoEntry>, Vec<String>) {
    let mut warnings = Vec::new();
    let mut files: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(d) => d
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension().is_some_and(|x| x == "json")
                    && !p
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect(),
        Err(_) => return (Vec::new(), warnings),
    };
    files.sort();
    let mut out: Vec<RepoEntry> = Vec::new();
    for f in files {
        let name = f
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let v: Value = match fs::read(&f)
            .map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
        {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("repos.d/{name}: {e}"));
                continue;
            }
        };
        let mut urls = Vec::new();
        collect_urls(&v, &mut urls);
        if urls.is_empty() {
            warnings.push(format!("repos.d/{name}: no URL in it"));
        }
        for u in urls {
            match normalize_url(&u) {
                Some(url) if !out.iter().any(|r| r.url == url) => out.push(RepoEntry {
                    url,
                    enabled: true,
                    origin: Origin::File,
                }),
                Some(_) => {}
                None => warnings.push(format!("repos.d/{name}: not an http(s) URL: {u}")),
            }
        }
    }
    (out, warnings)
}

fn collect_urls(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_urls(x, out)),
        Value::Object(o) => {
            for k in ["url", "urls", "repositories"] {
                if let Some(x) = o.get(k) {
                    collect_urls(x, out);
                }
            }
        }
        _ => {}
    }
}

/// Read the Homebrew Channel's `repositoriesConfig` value (the JSON string it
/// keeps in localStorage) into repository URLs. Entries without a usable `url`
/// are skipped: that is what blanks the old UI (webos-homebrew-channel#247).
pub fn parse_hbc_repositories(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    v.get("repositories")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| match r {
            Value::String(s) => normalize_url(s),
            Value::Object(o) => o.get("url").and_then(Value::as_str).and_then(normalize_url),
            _ => None,
        })
        .collect()
}

/// Where the Homebrew Channel keeps `repositoriesConfig` in WebAppMgr's
/// localStorage: Chromium's `_<origin>\0\1<key>`.
const HBC_KEY: &[u8] = b"_file://org.webosbrew.hbchannel-webos\x00\x01repositoriesConfig";

/// The Homebrew Channel's `repositoriesConfig` JSON, from a copy of
/// WebAppMgr's localStorage leveldb (`/var/lib/wam/Default/Local
/// Storage/leveldb`). Open only a copy: leveldb writes to the directory it
/// opens. None when the Homebrew Channel never stored one.
pub fn read_hbc_leveldb(dir: &Path) -> Result<Option<String>, String> {
    let opts = rusty_leveldb::Options {
        create_if_missing: false,
        ..Default::default()
    };
    let mut db = rusty_leveldb::DB::open(dir, opts).map_err(|e| e.to_string())?;
    Ok(db.get(HBC_KEY).map(|v| localstorage_text(&v)))
}

/// Chromium stores a localStorage value as a format byte and then the text:
/// 1 is Latin-1, 0 is UTF-16LE.
fn localstorage_text(v: &[u8]) -> String {
    match v.split_first() {
        Some((1, rest)) => rest.iter().map(|&b| char::from(b)).collect(),
        Some((0, rest)) => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| u16::from_le_bytes(c))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::new(),
    }
}
