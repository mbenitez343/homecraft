//! GET with an on-disk copy of the last good answer and its ETag (or
//! Last-Modified). When a server stops answering, the copy is used and marked
//! stale: an outage, a deleted repo or an error page must not make its apps
//! vanish. Only an answer the caller can read replaces the copy.
//!
//! GitHub's API allows 60 requests an hour per IP without a token, and even a
//! 304 costs one, so `api.github.com` is asked at most every `API_MAX_AGE`, a
//! 404 is remembered for a day, and once GitHub refuses, no more API calls are
//! made that run. The offline preview reads the same cache from `fixtures/http/`.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const USER_AGENT: &str = concat!("homecraft/", env!("CARGO_PKG_VERSION"));

const MAX_BODY: u64 = 8 * 1024 * 1024;
const API_MAX_AGE: u64 = 6 * 3600;
const MISSING_MAX_AGE: u64 = 24 * 3600;
/// Saved answers nobody asked for in this long are deleted.
const UNUSED_MAX_AGE: u64 = 60 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// 404: deleted, renamed, or never there.
    NotFound,
    /// GitHub's API quota is spent for now.
    RateLimited,
    /// It answered, but there is nothing in it to install.
    NothingToInstall,
    /// Nothing saved, and this pass may not use the network.
    NotCached,
    /// Network, TLS, or a body that does not parse.
    Other(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FetchError::NotFound => f.write_str("not found"),
            FetchError::RateLimited => f.write_str("rate limited"),
            FetchError::NothingToInstall => f.write_str("no installable release"),
            FetchError::NotCached => f.write_str("no saved copy"),
            FetchError::Other(e) => f.write_str(e),
        }
    }
}

impl From<String> for FetchError {
    fn from(e: String) -> Self {
        FetchError::Other(e)
    }
}

pub struct Got {
    pub body: Vec<u8>,
    /// The server did not answer; this is the saved copy.
    pub stale: bool,
}

#[derive(Clone)]
pub struct Http {
    /// None: answer from the cache only.
    agent: Option<ureq::Agent>,
    dir: PathBuf,
    /// `GITHUB_TOKEN`, sent only to api.github.com (development).
    github_token: Option<String>,
    /// GitHub refused an API call during this run.
    rate_limited: Arc<AtomicBool>,
    /// Ask again even what the cache would still answer: the API's waiting
    /// time and remembered 404s. A spent quota is still respected.
    force: bool,
    /// The newest load, and the one this belongs to: an overtaken load stops
    /// asking. None outside a load.
    load: Option<(Arc<AtomicU64>, u64)>,
}

impl Http {
    pub fn live(dir: PathBuf) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .user_agent(USER_AGENT)
            .build()
            .into();
        Http {
            agent: Some(agent),
            dir,
            github_token: std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty()),
            rate_limited: Default::default(),
            force: false,
            load: None,
        }
    }

    pub fn offline(dir: PathBuf) -> Self {
        Http {
            agent: None,
            dir,
            github_token: None,
            rate_limited: Default::default(),
            force: false,
            load: None,
        }
    }

    /// "Check for updates" pressed: the same cache, asked again in full.
    pub fn forced(&self) -> Self {
        Http {
            force: true,
            ..self.clone()
        }
    }

    /// For load number `mine`, which stops once `newest` has moved on.
    pub fn for_load(&self, newest: &Arc<AtomicU64>, mine: u64) -> Self {
        Http {
            load: Some((newest.clone(), mine)),
            ..self.clone()
        }
    }

    /// The same cache without the network: what the screen can show before
    /// any request answers.
    pub fn cache_only(&self) -> Self {
        Http::offline(self.dir.clone())
    }

    pub fn is_live(&self) -> bool {
        self.agent.is_some()
    }

    pub fn rate_limited(&self) -> bool {
        self.rate_limited.load(Ordering::Relaxed)
    }

    pub fn get(&self, url: &str) -> Result<Got, FetchError> {
        self.request(url, true, |_| Ok(())).map(|(_, got)| got)
    }

    /// `get`, read by `parse`. An answer it cannot read (an error page, a file
    /// broken upstream) counts as no answer: the saved copy stays and is used.
    /// Returns what was read and whether it is stale.
    pub fn get_parsed<T>(
        &self,
        url: &str,
        parse: impl Fn(&[u8]) -> Result<T, String>,
    ) -> Result<(T, bool), FetchError> {
        self.request(url, true, parse)
            .map(|(t, got)| (t, got.stale))
    }

    /// Where `url` redirects to, without following it: the body is the
    /// `Location` header.
    pub fn location(&self, url: &str) -> Result<Got, FetchError> {
        self.request(url, false, |_| Ok(())).map(|(_, got)| got)
    }

    /// How long the file at `url` is, without downloading it. `sha256` is what
    /// it has to be, so an answer is good for ever.
    pub fn length(&self, url: &str, sha256: &str) -> Option<u64> {
        let key = format!("length:{sha256}");
        if let Some((body, _)) = self.cached(&key) {
            return String::from_utf8(body).ok()?.parse().ok();
        }
        if self.overtaken() {
            return None;
        }
        let resp = self
            .agent
            .as_ref()?
            .head(url)
            .config()
            .https_only(url.starts_with("https://"))
            .build()
            .call()
            .ok()?;
        let length = resp.headers().get("content-length")?.to_str().ok()?;
        let length: u64 = length.parse().ok().filter(|n| *n > 0)?;
        self.store(&key, length.to_string().as_bytes(), None, None);
        Some(length)
    }

    /// Whether this belongs to a load that a newer one replaced.
    fn overtaken(&self) -> bool {
        self.load
            .as_ref()
            .is_some_and(|(newest, mine)| newest.load(Ordering::Relaxed) != *mine)
    }

    fn request<T>(
        &self,
        url: &str,
        follow: bool,
        parse: impl Fn(&[u8]) -> Result<T, String>,
    ) -> Result<(T, Got), FetchError> {
        // A copy that cannot be read is no copy, and its ETag must not be sent:
        // a "not modified" would keep it broken for good.
        let cached = self
            .cached(url)
            .and_then(|(body, meta)| Some((parse(&body).ok()?, body, meta)));
        let meta = cached.as_ref().map(|(_, _, meta)| meta.clone());
        let saved = |stale| cached.map(|(t, body, _)| (t, Got { body, stale }));
        if !self.force
            && self
                .missing_since(url)
                .is_some_and(|at| now().saturating_sub(at) < MISSING_MAX_AGE)
        {
            return saved(true).ok_or(FetchError::NotFound);
        }
        let Some(agent) = &self.agent else {
            return saved(false).ok_or(FetchError::NotCached);
        };
        let api = is_api(url);
        // Searches have a quota of their own.
        let search = url.starts_with("https://api.github.com/search/");
        if api {
            let fresh = meta
                .as_ref()
                .and_then(|m| m["fetchedAt"].as_u64())
                .is_some_and(|t| now().saturating_sub(t) < API_MAX_AGE)
                && !self.force;
            if fresh {
                return saved(false).ok_or(FetchError::NotCached);
            }
            if self.rate_limited() && !search {
                return saved(true).ok_or(FetchError::RateLimited);
            }
        }

        if self.overtaken() {
            return Err(FetchError::Other("a newer load took over".into()));
        }
        // The hashes that vouch for a download travel in these answers: an
        // https source must not be sent on to plain http.
        let config = agent
            .get(url)
            .config()
            .https_only(url.starts_with("https://"));
        let mut req = if follow {
            config.build()
        } else {
            config.max_redirects(0).build()
        };
        if let Some(m) = &meta {
            // Some raw file hosts give no ETag but do answer If-Modified-Since.
            if let Some(etag) = m["etag"].as_str() {
                req = req.header("If-None-Match", etag);
            } else if let Some(lm) = m["lastModified"].as_str() {
                req = req.header("If-Modified-Since", lm);
            }
        }
        if api {
            req = req.header("Accept", "application/vnd.github+json");
            if let Some(t) = &self.github_token {
                req = req.header("Authorization", &format!("Bearer {t}"));
            }
        }
        let mut resp = match req.call() {
            Ok(r) => r,
            Err(e) => {
                let e = match e {
                    ureq::Error::StatusCode(404) => {
                        self.remember_missing(url);
                        FetchError::NotFound
                    }
                    ureq::Error::StatusCode(403 | 429) if api => {
                        if !search {
                            self.rate_limited.store(true, Ordering::Relaxed);
                        }
                        FetchError::RateLimited
                    }
                    e => FetchError::Other(e.to_string()),
                };
                return saved(true).ok_or(e);
            }
        };
        if resp.status() == 304 {
            self.touch(url);
            return saved(false).ok_or(FetchError::NotCached);
        }
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let (etag, last_modified) = (header("etag"), header("last-modified"));
        let body = if follow {
            match resp.body_mut().with_config().limit(MAX_BODY).read_to_vec() {
                Ok(b) => b,
                Err(e) => return saved(true).ok_or(FetchError::Other(e.to_string())),
            }
        } else {
            header("location").unwrap_or_default().into_bytes()
        };
        match parse(&body) {
            Ok(t) => {
                self.store(url, &body, etag.as_deref(), last_modified.as_deref());
                Ok((t, Got { body, stale: false }))
            }
            Err(e) => saved(true).ok_or(FetchError::Other(e)),
        }
    }

    fn paths(&self, url: &str) -> (PathBuf, PathBuf) {
        let key = format!("{:016x}", crate::icons::fnv(url));
        (
            self.dir.join(format!("{key}.body")),
            self.dir.join(format!("{key}.meta.json")),
        )
    }

    /// The saved answer to `url`. File names are short hashes that anyone can
    /// make collide, so the address inside must match, or one source could pass
    /// its answer off as another's. A body of another length was cut short.
    fn cached(&self, url: &str) -> Option<(Vec<u8>, serde_json::Value)> {
        let (body, meta) = self.paths(url);
        let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(meta).ok()?).ok()?;
        if meta["request"].as_str() != Some(url) {
            return None;
        }
        let body = std::fs::read(body).ok()?;
        let whole = meta["length"]
            .as_u64()
            .is_none_or(|n| n == body.len() as u64);
        whole.then_some((body, meta))
    }

    fn store(&self, url: &str, bytes: &[u8], etag: Option<&str>, last_modified: Option<&str>) {
        let (body, meta) = self.paths(url);
        let _ = std::fs::remove_file(self.missing_path(url));
        let meta_json = serde_json::json!({
            "request": url, "etag": etag, "lastModified": last_modified,
            "fetchedAt": now(), "length": bytes.len(),
        });
        // Body first: a meta file never points at a body that is not there.
        if write_whole(&body, bytes).is_ok() {
            let _ = write_whole(&meta, meta_json.to_string().as_bytes());
        }
    }

    #[cfg(test)]
    pub fn save_for_test(&self, url: &str, body: &str) {
        self.store(url, body.as_bytes(), None, None);
    }

    /// A 304 confirms the saved copy: it counts as fetched now.
    fn touch(&self, url: &str) {
        if let Some((_, mut m)) = self.cached(url) {
            m["fetchedAt"] = now().into();
            let _ = write_whole(&self.paths(url).1, m.to_string().as_bytes());
        }
    }

    /// Delete the answers nobody asked for in two months: each release of each
    /// app leaves a few behind.
    pub fn prune(&self) {
        if self.is_live() {
            prune(&self.dir, |name| {
                name.strip_suffix(".meta.json")
                    .map(|key| vec![format!("{key}.meta.json"), format!("{key}.body")])
                    .or_else(|| name.ends_with(".missing").then(|| vec![name.to_owned()]))
                    .unwrap_or_default()
            });
        }
    }

    fn missing_path(&self, url: &str) -> PathBuf {
        self.dir
            .join(format!("{:016x}.missing", crate::icons::fnv(url)))
    }

    fn missing_since(&self, url: &str) -> Option<u64> {
        std::fs::read_to_string(self.missing_path(url))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    fn remember_missing(&self, url: &str) {
        let _ = write_whole(&self.missing_path(url), now().to_string().as_bytes());
    }
}

/// Write a file under another name and rename it, so that leaving the app, or
/// two loads at once, never leave half a file.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{n}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// Delete old files in `dir`. `group` names the files that go with an old one,
/// itself included; none keeps it. Unfinished `.tmp` files always go.
pub fn prune(dir: &Path, group: impl Fn(&str) -> Vec<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let age = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map_or(0, |d| d.as_secs());
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".tmp") && age > 3600 {
            let _ = std::fs::remove_file(entry.path());
        } else if age > UNUSED_MAX_AGE {
            for f in group(&name) {
                let _ = std::fs::remove_file(dir.join(f));
            }
        }
    }
}

/// Where the offline preview reads from, and `--record` writes to.
pub fn fixtures_cache(root: &Path) -> PathBuf {
    root.join("fixtures/http")
}

fn is_api(url: &str) -> bool {
    url.starts_with("https://api.github.com/")
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// A server that gives these answers (status, ETag, body) in order and then
    /// hangs up, and the requests it got.
    fn server(
        answers: Vec<(&'static str, &'static str, &'static str)>,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/repo.json", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for (status, etag, body) in answers {
                let mut c = listener.accept().unwrap().0;
                let mut buf = [0; 4096];
                let n = c.read(&mut buf).unwrap();
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).into_owned());
                let _ = write!(
                    c,
                    "HTTP/1.1 {status}\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (url, seen)
    }

    fn json(b: &[u8]) -> Result<String, String> {
        serde_json::from_slice::<serde_json::Value>(b)
            .map(|v| v.to_string())
            .map_err(|e| e.to_string())
    }

    fn cache(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("homecraft-http-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_deleted_repo_keeps_its_saved_copy() {
        let (url, _) = server(vec![("200 OK", "a", "[1]"), ("404 Not Found", "", "")]);
        let http = Http::live(cache("deleted"));
        assert!(!http.get(&url).unwrap().stale);
        // The 404 itself, the remembered one, and the cache-only pass.
        for http in [&http, &http, &http.cache_only()] {
            let got = http.get(&url).unwrap();
            assert_eq!((got.body.as_slice(), got.stale), (&b"[1]"[..], true));
        }
        assert_eq!(
            http.get("http://127.0.0.1:1/never")
                .err()
                .map(|e| e.to_string().is_empty()),
            Some(false)
        );
    }

    #[test]
    fn an_error_page_does_not_replace_the_copy() {
        let (url, seen) = server(vec![
            ("200 OK", "a", "[1]"),
            ("200 OK", "b", "<html>Back soon"),
            ("200 OK", "c", "[2]"),
        ]);
        let http = Http::live(cache("page"));
        assert_eq!(http.get_parsed(&url, json).unwrap(), ("[1]".into(), false));
        assert_eq!(http.get_parsed(&url, json).unwrap(), ("[1]".into(), true));
        assert_eq!(http.get_parsed(&url, json).unwrap(), ("[2]".into(), false));
        let last = seen.lock().unwrap()[2].to_ascii_lowercase();
        assert!(last.contains("if-none-match: a"), "{last}");
    }

    #[test]
    fn a_copy_of_another_address_or_cut_short_is_not_used() {
        let dir = cache("forged");
        let http = Http::offline(dir.clone());
        // These two really do have the same FNV-1a hash.
        let real = "https://repo.webosbrew.org/api/apps.json";
        let forged = "https://evil.example/m/Qj1GyASIaAy7SXZ-";
        assert_eq!(http.paths(real), http.paths(forged));
        http.store(forged, b"[666]", None, None);
        assert!(http.get(real).is_err());
        http.store(real, b"[1]", None, None);
        assert_eq!(http.get(real).unwrap().body, b"[1]");
        std::fs::write(http.paths(real).0, b"[").unwrap();
        assert!(http.get(real).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_length_of_a_file_is_asked_once() {
        let (url, seen) = server(vec![("200 OK", "a", "12345")]);
        let http = Http::live(cache("length"));
        assert_eq!(http.length(&url, "aa"), Some(5));
        assert_eq!(http.length(&url, "aa"), Some(5), "the server hung up");
        assert_eq!(http.cache_only().length(&url, "aa"), Some(5));
        assert_eq!(http.length(&url, "bb"), None, "another file");
        assert!(seen.lock().unwrap()[0].starts_with("HEAD "));
    }

    #[test]
    fn an_overtaken_load_stops_asking() {
        let newest = Arc::new(AtomicU64::new(2));
        let old = Http::live(cache("old")).for_load(&newest, 1);
        assert_eq!(
            old.get("http://127.0.0.1:1/x").err(),
            Some(FetchError::Other("a newer load took over".into()))
        );
    }
}
