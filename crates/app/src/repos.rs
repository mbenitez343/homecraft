//! Loading the catalog's sources: repository indexes and projects, which mean
//! their latest release (see `homecraft_core::source`). Everything goes through
//! `Http`, so a source that stops answering keeps its apps.

use crate::http::{FetchError, Http};
use homecraft_core::catalog::variants_of;
use homecraft_core::config::Feed;
use homecraft_core::repo::{
    MAX_PACKAGES, Manifest, Package, RepoIndex, parse_index, parse_manifest,
};
use homecraft_core::source::{self, Asset, Kind, Project, Release};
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
pub fn par_map<T: Send, R: Send>(items: Vec<T>, n: usize, f: impl Fn(T) -> R + Sync) -> Vec<R> {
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
    // A hash that names no file is of the IPK only if there is no other.
    let only = release.ipks.len() + release.spare.len() == 1;
    for ipk in &release.ipks {
        let sha = ipk.sha256.clone().or_else(|| {
            let own = format!("/{}.sha256", ipk.name);
            let named_after_a_file = |url: &str| {
                let stem = url.strip_suffix(".sha256").unwrap_or("");
                let kinds = [".ipk", ".tpk", ".wgt", ".apk", ".zip", ".gz", ".json"];
                kinds.iter().any(|k| stem.ends_with(k))
            };
            // The file for this IPK before any other.
            let (mine, others): (Vec<_>, Vec<_>) =
                sums.iter().partition(|(u, _)| u.ends_with(&own));
            let mine = mine.iter().map(|(_, text)| (text, true));
            let others = others
                .iter()
                .map(|(url, text)| (text, only && !named_after_a_file(url)));
            mine.chain(others)
                .find_map(|(text, bare)| source::find_checksum(text, &ipk.name, bare))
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

/// The builds an app comes in, for finding the right one in a release.
pub struct Builds {
    /// The one to install; None when nobody has said which.
    pub wanted: Option<String>,
    pub names: Vec<String>,
}

/// The manifest of `id` in the release tagged `tag`, for installing a version
/// other than the newest. GitHub only, from the web pages (no quota). With
/// `builds`, it is of the build wanted, whose name comes back, or an error if it
/// cannot be told which file that is.
pub fn manifest_at(
    http: &Http,
    p: &Project,
    tag: &str,
    id: &str,
    builds: Option<&Builds>,
) -> Result<(Manifest, Option<String>), String> {
    let page = http
        .get(&p.release_assets_web(tag))
        .map_err(|e| e.to_string())?;
    let html = String::from_utf8_lossy(&page.body);
    let release = source::parse_release_html(&html, tag);
    let none = || format!("{tag} has no installable package for {id}");
    let of_app = |release: &Release| -> Result<Vec<Package>, String> {
        let (index, _) = packages_of(http, p, release).map_err(|e| e.to_string())?;
        let packages = index.packages.into_iter();
        Ok(packages.filter(|pkg| pkg.id == id).collect())
    };
    let Some(builds) = builds else {
        let first = of_app(&release)?.into_iter().next();
        return Ok((first.and_then(|pkg| pkg.manifest).ok_or_else(none)?, None));
    };
    let unsure = || format!("{tag} has several builds and it can't be told which is yours");
    let wanted = builds.wanted.as_ref().ok_or_else(unsure)?;
    let files: Vec<Asset> = release.ipks.iter().chain(&release.spare).cloned().collect();
    if files.is_empty() {
        // Its files are elsewhere: only the names in its repo.json can tell.
        let packages = of_app(&release)?;
        let found = variants_of(&packages)
            .into_iter()
            .find(|(n, _)| n == wanted);
        let manifest = found.and_then(|(_, pkg)| pkg.manifest.clone());
        return Ok((manifest.ok_or_else(unsure)?, Some(wanted.clone())));
    }
    let names: Vec<&str> = files.iter().map(|a| a.name.as_str()).collect();
    let k = source::file_of_build(&names, id, wanted, &builds.names).ok_or_else(unsure)?;
    // The others stay known, for reading the checksum files.
    let mut spare = files;
    let file = spare.swap_remove(k);
    let release = Release {
        ipks: vec![file.clone()],
        spare,
        ..release
    };
    let mut manifests: Vec<Manifest> = of_app(&release)?
        .into_iter()
        .filter_map(|pkg| pkg.manifest)
        .collect();
    let own = manifests.iter().position(|m| m.ipk_url == file.url);
    let manifest = match own {
        Some(k) => manifests.swap_remove(k),
        // The release describes another build of the app: this one is the same
        // but for its file, whose name says that it is of this app.
        None => {
            let m = manifests.into_iter().next().ok_or_else(none)?;
            let version = source::ipk_id_version(&file.name).map(|(_, v)| v);
            Manifest {
                sha256: file
                    .sha256
                    .ok_or_else(|| format!("{}: no digest", file.name))?,
                ipk_url: file.url,
                ipk_size: file.size,
                version: version.unwrap_or(m.version),
                ..m
            }
        }
    };
    Ok((manifest, Some(wanted.clone())))
}

/// Whether the release tagged `tag` has anything for this TV: some projects
/// publish for others too. A page that cannot be read gets the benefit of the
/// doubt.
///
/// With `builds`, whether it has the one wanted of the app `id`: one that cannot
/// be told from the others would be refused later (`manifest_at`).
pub fn is_installable(
    http: &Http,
    p: &Project,
    tag: &str,
    id: &str,
    builds: Option<&Builds>,
) -> bool {
    let Ok(page) = http.get(&p.release_assets_web(tag)) else {
        return true;
    };
    let html = String::from_utf8_lossy(&page.body);
    // Every release lists its source archives; without them the markup changed.
    let release = source::parse_release_html(&html, tag);
    if release.is_empty() {
        return !html.contains("/archive/");
    }
    let files = release.ipks.iter().chain(&release.spare);
    let files: Vec<&str> = files.map(|a| a.name.as_str()).collect();
    let Some(builds) = builds.filter(|_| !files.is_empty()) else {
        return true;
    };
    let wanted = builds.wanted.as_ref();
    wanted.is_some_and(|w| source::file_of_build(&files, id, w, &builds.names).is_some())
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

    /// A release whose manifest is for one build and has another one beside it,
    /// as Nuvio Legacy's.
    #[test]
    fn an_older_version_is_of_the_build_that_was_picked() {
        let dir = std::env::temp_dir().join(format!("homecraft-older-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = source::project("https://github.com/o/r").unwrap();
        let base = "/o/r/releases/download/v1";
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let html = format!(
            r#"<a href="{base}/a.b_1.0_arm.ipk">sha256:{a} <a href="{base}/a.b_1.0_arm-highcache.ipk">sha256:{b}
            <a href="{base}/a.b.manifest.json"> <a href="/o/r/archive/v1.zip">"#
        );
        put(&dir, &p.release_assets_web("v1"), &html);
        let manifest = serde_json::json!({"id": "a.b", "version": "1.0", "ipkUrl": "a.b_1.0_arm.ipk",
            "ipkHash": {"sha256": a}});
        put(
            &dir,
            &format!("https://github.com{base}/a.b.manifest.json"),
            &manifest.to_string(),
        );
        let http = Http::offline(dir.clone());
        let of = |wanted: Option<&str>| {
            let builds = Builds {
                wanted: wanted.map(str::to_owned),
                names: vec!["standard".into(), "high cache".into()],
            };
            manifest_at(&http, &p, "v1", "a.b", Some(&builds))
        };
        let (m, name) = of(Some("high cache")).unwrap();
        assert!(
            m.ipk_url.ends_with("highcache.ipk") && m.sha256 == b,
            "{m:?}"
        );
        assert_eq!(name.as_deref(), Some("high cache"));
        let (m, _) = of(Some("standard")).unwrap();
        assert!(m.ipk_url.ends_with("_arm.ipk") && m.sha256 == a, "{m:?}");
        assert!(of(None).is_err(), "nobody said which");
        // Before the variants had names, and with a file of who knows what.
        let html = format!(r#"<a href="{base}/a.b_1.0_arm-other.ipk">sha256:{a}"#);
        put(&dir, &p.release_assets_web("v0"), &html);
        let builds = Builds {
            wanted: Some("standard".into()),
            names: vec!["standard".into(), "high cache".into()],
        };
        assert!(manifest_at(&http, &p, "v0", "a.b", Some(&builds)).is_err());
        // Bare checksums, each in the file named after its IPK.
        let html = format!(
            r#"<a href="{base}/a.b_1.0_arm.ipk"> <a href="{base}/a.b_1.0_arm-highcache.ipk">
            <a href="{base}/sha256sums">"#
        );
        put(&dir, &p.release_assets_web("v2"), &html);
        put(&dir, &format!("https://github.com{base}/sha256sums"), &a);
        let builds = Builds {
            wanted: Some("high cache".into()),
            ..builds
        };
        let got = manifest_at(&http, &p, "v2", "a.b", Some(&builds));
        assert!(got.is_err(), "whose hash it is, nobody says: {got:?}");
        // The manifest is for the other build, and this one has no digest.
        let html = format!(
            r#"<a href="{base}/a.b_1.0_arm.ipk"> <a href="{base}/a.b_1.0_arm-highcache.ipk">
            <a href="{base}/a.b.manifest.json">"#
        );
        put(&dir, &p.release_assets_web("v3"), &html);
        let got = manifest_at(&http, &p, "v3", "a.b", Some(&builds));
        assert!(got.is_err(), "the hash is of the other one: {got:?}");
        // Files kept elsewhere: by the names in the repo.json.
        let html = format!(r#"<a href="{base}/repo.json">"#);
        put(&dir, &p.release_assets_web("v4"), &html);
        let index = serde_json::json!({"packages": [{"id": "a.b", "title": "x (slim)",
            "manifest": manifest}]});
        put(
            &dir,
            &format!("https://github.com{base}/repo.json"),
            &index.to_string(),
        );
        let got = manifest_at(&http, &p, "v4", "a.b", Some(&builds));
        assert!(got.is_err(), "{got:?}");
        let builds = Builds {
            wanted: Some("slim".into()),
            ..builds
        };
        assert!(manifest_at(&http, &p, "v4", "a.b", Some(&builds)).is_ok());
        // A bare hash next to another file's: each to its own.
        let html = format!(
            r#"<a href="{base}/a.b_1.0_aarch64.ipk"> <a href="{base}/a.b_1.0_arm.ipk">
            <a href="{base}/a.b_1.0_aarch64.ipk.sha256"> <a href="{base}/a.b_1.0_arm.ipk.sha256">"#
        );
        put(&dir, &p.release_assets_web("v5"), &html);
        for (file, hash) in [("aarch64", &a), ("arm", &b)] {
            let url = format!("https://github.com{base}/a.b_1.0_{file}.ipk.sha256");
            put(&dir, &url, hash);
        }
        let (m, _) = manifest_at(&http, &p, "v5", "a.b", None).unwrap();
        assert_eq!(m.sha256, b);
        // An app without variants is as before.
        assert!(manifest_at(&http, &p, "v1", "a.b", None).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_release_for_other_tvs_is_not_installable() {
        let dir = std::env::temp_dir().join(format!("homecraft-tpk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = source::project("https://github.com/o/r").unwrap();
        let page = |tag: &str, file: &str| {
            let html = format!(
                r#"<a href="/o/r/releases/download/{tag}/{file}"><a href="/o/r/archive/{tag}.zip">"#
            );
            put(&dir, &p.release_assets_web(tag), &html);
        };
        page("v2.1.0", "Nuvio.tpk");
        page("v2.0.8", "a.b_2.0.8_arm.ipk");
        let http = Http::offline(dir.clone());
        assert!(!is_installable(&http, &p, "v2.1.0", "a.b", None));
        assert!(is_installable(&http, &p, "v2.0.8", "a.b", None));
        // Of an app with variants, only what is known to be the right one.
        let builds = |wanted: Option<&str>| Builds {
            wanted: wanted.map(str::to_owned),
            names: vec!["standard".into(), "eARC".into()],
        };
        for (wanted, ok) in [
            (Some("standard"), true),
            (Some("eARC"), false),
            (None, false),
        ] {
            let builds = builds(wanted);
            assert_eq!(
                is_installable(&http, &p, "v2.0.8", "a.b", Some(&builds)),
                ok
            );
        }
        assert!(
            is_installable(&http, &p, "v1", "a.b", None),
            "its page cannot be read"
        );
        let _ = std::fs::remove_dir_all(&dir);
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
