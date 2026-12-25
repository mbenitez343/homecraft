//! Loading the catalog's sources: repository indexes and projects, which mean
//! their latest release (see `homecraft_core::source`). Everything goes through
//! `Http`, so a source that stops answering keeps its apps.

use crate::http::{FetchError, Http};
use homecraft_core::config::Feed;
use homecraft_core::repo::{MAX_PACKAGES, Manifest, RepoIndex, parse_index, parse_manifest};
use homecraft_core::source::{self, Kind, Project, Release};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

const MAX_PAGES: usize = 20;
/// Sources loaded at once.
const WORKERS: usize = 6;
/// Manifests of one source fetched at once, and at most.
const MANIFEST_WORKERS: usize = 4;
const MAX_MANIFESTS: usize = 300;
/// A source that takes longer is left with what it answered so far.
const SOURCE_TIME: Duration = Duration::from_secs(45);
/// When some sources are slower than this, the others are shown without them.
const SLOW: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedState {
    Ok {
        apps: usize,
    },
    /// Not answering; its saved copy is shown.
    Stale {
        apps: usize,
    },
    Failed(FetchError),
}

/// What one source offers.
pub struct Fetched {
    pub url: String,
    pub index: RepoIndex,
}

pub struct Loaded {
    /// In the configured order, which decides ties between sources.
    pub repos: Vec<Fetched>,
    /// One per configured source, in the order asked for.
    pub status: Vec<(String, FeedState)>,
    /// Which reload this answers; older answers are dropped.
    pub generation: u64,
    /// Not the final answer: from the cache, for some sources or for all, while
    /// the network pass is still running.
    pub preliminary: bool,
    /// GitHub refused API calls during this pass.
    pub rate_limited: bool,
}

impl Loaded {
    pub fn stale(&self) -> usize {
        self.count(|s| matches!(s, FeedState::Stale { .. }))
    }

    pub fn failed(&self) -> usize {
        self.count(|s| matches!(s, FeedState::Failed(_)))
    }

    fn count(&self, f: impl Fn(&FeedState) -> bool) -> usize {
        self.status.iter().filter(|(_, s)| f(s)).count()
    }
}

type Answer = Result<(RepoIndex, bool), FetchError>;

/// Load every feed on worker threads and send the result. When some sources are
/// slow, a preliminary one goes first, with their saved copies in their place. A
/// preliminary (cache-only) pass logs nothing: the network pass that follows will.
pub fn fetch(
    http: Http,
    feeds: Vec<Feed>,
    generation: u64,
    preliminary: bool,
    done: Sender<Loaded>,
) {
    thread::spawn(move || {
        let mut answers: Vec<Option<Answer>> = feeds.iter().map(|_| None).collect();
        thread::scope(|s| {
            let (tx, rx) = channel();
            let (http, feeds) = (&http, &feeds);
            s.spawn(move || {
                par_map(feeds.iter().enumerate().collect(), WORKERS, |(i, f)| {
                    let _ = tx.send((i, load_safely(http, f)));
                });
            });
            let deadline = Instant::now() + SLOW;
            let mut told = preliminary;
            loop {
                let answer = if told {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                };
                match answer {
                    Ok((i, a)) => answers[i] = Some(a),
                    Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {
                        told = true;
                        let cache = http.cache_only();
                        let so_far = feeds.iter().zip(&answers).map(|(f, a)| match a {
                            Some(a) => a.clone(),
                            None => load_safely(&cache, f),
                        });
                        let (repos, status) = collect(feeds, so_far, true);
                        let _ = done.send(Loaded {
                            repos,
                            status,
                            generation,
                            preliminary: true,
                            rate_limited: false,
                        });
                    }
                }
            }
        });
        let answers = answers
            .into_iter()
            .map(|a| a.unwrap_or_else(|| Err(FetchError::Other("not loaded".into()))));
        let (repos, status) = collect(&feeds, answers, preliminary);
        let _ = done.send(Loaded {
            repos,
            status,
            generation,
            preliminary,
            rate_limited: http.rate_limited(),
        });
    });
}

fn collect(
    feeds: &[Feed],
    answers: impl Iterator<Item = Answer>,
    quiet: bool,
) -> (Vec<Fetched>, Vec<(String, FeedState)>) {
    let mut repos = Vec::new();
    let mut status = Vec::new();
    for (feed, answer) in feeds.iter().zip(answers) {
        let state = match answer {
            Ok((index, stale)) => {
                for w in index.warnings.iter().filter(|_| !quiet) {
                    eprintln!("[repo] {}: {w}", feed.url);
                }
                let apps = index.packages.len();
                repos.push(Fetched {
                    url: feed.url.clone(),
                    index,
                });
                if stale {
                    FeedState::Stale { apps }
                } else {
                    FeedState::Ok { apps }
                }
            }
            Err(e) => FeedState::Failed(e),
        };
        status.push((feed.url.clone(), state));
    }
    (repos, status)
}

/// `load`, where a bug that one source sets off fails that source and no other.
fn load_safely(http: &Http, feed: &Feed) -> Answer {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(http, feed)))
        .unwrap_or_else(|_| Err(FetchError::Other("could not be read".into())))
}

/// Returns the index and whether any part of it came from a stale copy.
fn load(http: &Http, feed: &Feed) -> Answer {
    match &feed.kind {
        Kind::Project(p) => load_project(http, p),
        Kind::Index => load_index(http, &feed.url),
    }
}

/// Run `f` over `items` on `n` threads. Results come back in input order.
fn par_map<T: Send, R: Send>(items: Vec<T>, n: usize, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let total = items.len();
    let queue = Mutex::new(items.into_iter().enumerate().collect::<VecDeque<_>>());
    let out = Mutex::new(Vec::with_capacity(total));
    thread::scope(|s| {
        for _ in 0..n.min(total).max(1) {
            s.spawn(|| {
                loop {
                    let Some((k, item)) = queue.lock().unwrap().pop_front() else {
                        return;
                    };
                    let r = f(item);
                    out.lock().unwrap().push((k, r));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort_by_key(|(k, _)| *k);
    out.into_iter().map(|(_, r)| r).collect()
}

/// A webosbrew index (all its pages), or a bare manifest.
///
/// Relative URLs in an index or manifest are resolved against the URL we
/// asked for, never the one we landed on after redirects: a GitHub release
/// asset lands on a signed CDN URL, and a sibling resolved there has no
/// signature ("Error 618 jwt:jwt-not-provided", Aurora 1.3.5). HBC does the
/// same.
fn load_index(http: &Http, url: &str) -> Answer {
    let started = Instant::now();
    let read = |url: &str| {
        http.get_parsed(url, |body| {
            parse_index(body, url).map_err(|e| e.to_string())
        })
    };
    let (mut index, mut stale) = read(url)?;
    let mut next = index.next_url.take();
    for _ in 1..MAX_PAGES {
        let Some(u) = next.take() else { break };
        if index.packages.len() >= MAX_PACKAGES || started.elapsed() > SOURCE_TIME {
            index
                .warnings
                .push("too big or too slow: not read to the end".into());
            break;
        }
        // The pages read so far are worth keeping.
        let (mut page, page_stale) = match read(&u) {
            Ok(page) => page,
            Err(e) => {
                index.warnings.push(format!("{u}: {e}"));
                stale = true;
                break;
            }
        };
        stale |= page_stale;
        next = page.next_url.take();
        index.packages.append(&mut page.packages);
        index.warnings.append(&mut page.warnings);
    }
    stale |= fill_manifests(http, &mut index, started);
    Ok((index, stale))
}

/// Fetch the manifest of the packages that only carry `manifestUrl` (Aurora).
/// Returns true if any came from a stale copy.
fn fill_manifests(http: &Http, index: &mut RepoIndex, started: Instant) -> bool {
    let wanted: Vec<(usize, String)> = index
        .packages
        .iter()
        .enumerate()
        .filter(|(_, p)| p.manifest.is_none())
        .filter_map(|(i, p)| Some((i, p.manifest_url.clone()?)))
        .take(MAX_MANIFESTS)
        .collect();
    let got = par_map(wanted, MANIFEST_WORKERS, |(i, url)| {
        if started.elapsed() > SOURCE_TIME {
            return (i, Err(FetchError::Other("the source is too slow".into())));
        }
        let manifest = http.get_parsed(&url, |body| {
            let v: serde_json::Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
            parse_manifest(&v, &url)
        });
        (i, manifest)
    });
    let mut stale = false;
    for (i, manifest) in got {
        let p = &mut index.packages[i];
        match manifest {
            Ok((m, _)) if m.id != p.id => index
                .warnings
                .push(format!("{}: manifest ignored: it is for {}", p.id, m.id)),
            Ok((m, s)) => {
                stale |= s;
                p.manifest = Some(m);
            }
            Err(e) => index.warnings.push(format!("{}: manifest: {e}", p.id)),
        }
    }
    stale
}

/// What a project's latest release offers.
fn load_project(http: &Http, p: &Project) -> Answer {
    let (release, release_stale) = match web_release(http, p)? {
        Some(r) => r,
        None => {
            let g = http.get(&p.latest_release_api())?;
            (source::parse_release(&g.body)?, g.stale)
        }
    };
    let (index, stale) = packages_of(http, p, &release)?;
    Ok((index, stale || release_stale))
}

/// What one release offers, read as its repo.json if it has one, else its app
/// manifests, else its IPKs.
fn packages_of(http: &Http, p: &Project, release: &Release) -> Answer {
    if release.is_empty() {
        return Err(FetchError::NothingToInstall);
    }
    if let Some(url) = &release.repo_json {
        return load_index(http, url);
    }
    let mut stale = false;
    let mut index = RepoIndex {
        packages: Vec::new(),
        next_url: None,
        warnings: Vec::new(),
    };
    for url in &release.manifests {
        let parsed = http.get_parsed(url, |body| {
            parse_index(body, url).map_err(|e| e.to_string())
        });
        match parsed {
            Ok((mut i, s)) => {
                stale |= s;
                index.packages.append(&mut i.packages);
            }
            Err(e) => index.warnings.push(format!("{url}: {e}")),
        }
    }
    if index.packages.is_empty() {
        add_bare_ipks(http, p, release, &mut index);
    }
    if index.packages.is_empty() {
        return Err(FetchError::NothingToInstall);
    }
    Ok((index, stale))
}

/// A release with only IPKs: describe each app from the project page, and look
/// for its hash in the release's checksum files if GitHub gave none.
fn add_bare_ipks(http: &Http, p: &Project, release: &Release, index: &mut RepoIndex) {
    let mut info = http
        .get(&p.info_api())
        .map(|g| source::parse_info(&g.body))
        .unwrap_or_default();
    info.avatar = info.avatar.or_else(|| p.avatar_web());
    let sums: Vec<(&String, String)> = if release.ipks.iter().any(|i| i.sha256.is_none()) {
        release
            .checksums
            .iter()
            .filter_map(|u| Some((u, http.get(u).ok()?)))
            .map(|(u, g)| (u, String::from_utf8_lossy(&g.body).into_owned()))
            .collect()
    } else {
        Vec::new()
    };
    for ipk in &release.ipks {
        let sha = ipk.sha256.clone().or_else(|| {
            sums.iter().find_map(|(url, text)| {
                let for_this = url.ends_with(&format!("/{}.sha256", ipk.name));
                source::find_checksum(text, &ipk.name, for_this || release.ipks.len() == 1)
            })
        });
        if sha.is_none() {
            index.warnings.push(format!(
                "{}: no sha256, listed but not installable",
                ipk.name
            ));
        }
        if let Some(pkg) = source::package_from_ipk(p, ipk, sha, &info) {
            index.packages.push(pkg);
        }
    }
}

/// The manifest of `id` in the release tagged `tag`, for installing a
/// version other than the newest. GitHub only, from the web pages (no quota).
pub fn manifest_at(http: &Http, p: &Project, tag: &str, id: &str) -> Result<Manifest, String> {
    let page = http
        .get(&p.release_assets_web(tag))
        .map_err(|e| e.to_string())?;
    let html = String::from_utf8_lossy(&page.body);
    let release = source::parse_release_html(&html, tag);
    let (index, _) = packages_of(http, p, &release).map_err(|e| e.to_string())?;
    index
        .packages
        .into_iter()
        .find(|pkg| pkg.id == id)
        .and_then(|pkg| pkg.manifest)
        .ok_or_else(|| format!("{tag} has no installable package for {id}"))
}

/// A GitHub release read from the web pages, which cost no API quota.
/// `None` means "ask the API": not GitHub, or a page this code no longer
/// understands.
fn web_release(http: &Http, p: &Project) -> Result<Option<(Release, bool)>, FetchError> {
    let Some(url) = p.latest_release_web() else {
        return Ok(None);
    };
    let got = http.location(&url)?;
    let location = String::from_utf8_lossy(&got.body);
    let Some(tag) = source::tag_from_location(&location) else {
        // No release at all redirects to the release list.
        return if location.ends_with("/releases") {
            Err(FetchError::NothingToInstall)
        } else {
            Ok(None)
        };
    };
    let page = http.get(&p.release_assets_web(&tag))?;
    let html = String::from_utf8_lossy(&page.body);
    let release = source::parse_release_html(&html, &tag);
    // Every release lists its source archives; without them the markup changed.
    if release.is_empty() && !html.contains("/archive/") {
        return Ok(None);
    }
    Ok(Some((release, got.stale || page.stale)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &std::path::Path, request: &str, body: &str) {
        let key = format!("{:016x}", crate::icons::fnv(request));
        std::fs::write(dir.join(format!("{key}.body")), body).unwrap();
        let meta = serde_json::json!({"request": request});
        std::fs::write(dir.join(format!("{key}.meta.json")), meta.to_string()).unwrap();
    }

    /// Aurora 1.3.5: the manifest is a release asset with a relative `ipkUrl`.
    /// GitHub redirects it to a signed CDN URL; the IPK must be resolved
    /// against the URL asked for, or it loses the signature (jwt-not-provided).
    #[test]
    fn relative_ipk_url_resolves_against_the_requested_url() {
        let dir = std::env::temp_dir().join(format!("homecraft-repos-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let repo = "https://raw.githubusercontent.com/o/aurora-tv/main/repo.json";
        let manifest = "https://github.com/o/aurora-tv/releases/latest/download/a.manifest.json";
        put(
            &dir,
            repo,
            &serde_json::json!({"packages": [{"id": "com.aurora.gamestream", "title": "Aurora",
                "manifestUrl": manifest}]})
            .to_string(),
        );
        put(
            &dir,
            manifest,
            &serde_json::json!({"id": "com.aurora.gamestream", "version": "1.3.5", "type": "native",
                "title": "Aurora", "ipkUrl": "a_1.3.5_arm.ipk",
                "ipkHash": {"sha256": "6d4540b20ecf5362f810de1432676a948b8b6ba28f326597ee7ea4423c2487c8"}})
            .to_string(),
        );
        let (index, _) = load_index(&Http::offline(dir.clone()), repo).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(index.warnings.is_empty(), "{:?}", index.warnings);
        let m = index.packages[0].manifest.as_ref().unwrap();
        assert_eq!(
            m.ipk_url,
            "https://github.com/o/aurora-tv/releases/latest/download/a_1.3.5_arm.ipk"
        );
    }

    /// Two sources, one that answers and one that accepts and says nothing.
    #[test]
    fn a_silent_source_does_not_hold_back_the_others() {
        use std::io::{Read, Write};
        let feed = |port: u16| Feed {
            url: format!("http://127.0.0.1:{port}/r.json"),
            kind: Kind::Index,
        };
        let good = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let feeds = vec![
            feed(silent.local_addr().unwrap().port()),
            feed(good.local_addr().unwrap().port()),
        ];
        thread::spawn(move || {
            let mut c = good.accept().unwrap().0;
            let _ = c.read(&mut [0; 2048]);
            let body = r#"{"packages":[{"id":"a.b","title":"A","manifestUrl":"file:///x"},
                {"id":"c.d","title":"C","manifest":{"id":"c.d","version":"1","ipkUrl":"c.ipk","ipkHash":{"sha256":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"}}}]}"#;
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        let dir = std::env::temp_dir().join(format!("homecraft-slow-{}", std::process::id()));
        let (tx, rx) = channel();
        fetch(Http::live(dir.clone()), feeds, 7, false, tx);
        let first = rx.recv_timeout(Duration::from_secs(8)).unwrap();
        assert!(first.preliminary);
        assert_eq!(first.repos.len(), 1);
        // A package whose only manifest is not on the web is dropped.
        assert_eq!(first.repos[0].index.packages.len(), 1);
        drop(silent);
        let _ = std::fs::remove_dir_all(dir);
    }
}
