//! The stars, downloads and sizes that a source does not give. They are looked
//! up on a worker thread once the list is on screen, and fill in as they come:
//! first what an earlier run saved, then the network.

use super::State;
use super::releases::may_ask;
use crate::http::Http;
use crate::repos::{self, Fetched};
use homecraft_core::catalog::project_of;
use homecraft_core::repo::Package;
use homecraft_core::source::{self, Counts, Forge, Project};
use homecraft_core::url;
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

/// Awesome webOS counts stars and downloads in two files beside its index.
const AWESOME: &str = "https://tolgakurtuluss.github.io/awesome-webos/";
/// Projects in one search, and searches in one load: GitHub answers ten a minute.
const SEARCH: usize = 50;
const MAX_SEARCHES: usize = 6;
/// Projects a search did not find, looked for under a new name.
const MAX_RENAMED: usize = 40;
const MAX_SIZES: usize = 200;
const WORKERS: usize = 4;

#[derive(Default)]
struct Found {
    /// By `key` of the project.
    stars: HashMap<String, u64>,
    /// By the address of the app's description, which tells its builds apart.
    downloads: HashMap<String, u64>,
    /// By sha256.
    sizes: HashMap<String, u64>,
    /// Release days, by app id and version.
    dates: Vec<((String, String), String)>,
    /// That was all, of a look-up with the network or without.
    done: Option<bool>,
}

impl Found {
    fn is_empty(&self) -> bool {
        self.stars.is_empty()
            && self.downloads.is_empty()
            && self.sizes.is_empty()
            && self.dates.is_empty()
    }
}

pub(super) struct Figures {
    tx: Sender<Found>,
    rx: Receiver<Found>,
    known: Found,
}

impl Figures {
    pub(super) fn new() -> Self {
        let (tx, rx) = channel();
        Figures {
            tx,
            rx,
            known: Found::default(),
        }
    }
}

/// An app of Awesome webOS.
struct Awesome {
    /// Its name in the files beside the index.
    directory: String,
    /// The address of its description.
    page: String,
    project: Option<String>,
    offer: Option<(String, String)>,
}

/// What is missing, in an order that does not change between runs: the same
/// questions find their saved answers.
#[derive(Default)]
struct Missing {
    awesome: Vec<Awesome>,
    projects: BTreeMap<String, Project>,
    /// sha256 → address.
    sizes: BTreeMap<String, String>,
}

/// GitHub does not mind the case of its names.
fn key(p: &Project) -> String {
    p.web_url().to_ascii_lowercase()
}

/// The directory an app has in its index: `…/apps/<this>/full_description.html`.
fn directory(p: &Package) -> Option<&str> {
    p.full_description_url.as_deref()?.rsplit('/').nth(1)
}

fn missing(repos: &[Fetched]) -> Missing {
    let mut w = Missing::default();
    for f in repos {
        for p in &f.index.packages {
            let project = project_of(&f.url, p).filter(|project| may_ask(project, &f.url));
            if f.url.starts_with(AWESOME)
                && let (Some(dir), Some(page)) = (directory(p), &p.full_description_url)
            {
                let project = project.as_ref().map(key);
                let version = p.manifest.as_ref().map(|m| m.version.clone());
                w.awesome.push(Awesome {
                    directory: dir.to_owned(),
                    page: page.clone(),
                    project,
                    offer: version.map(|v| (p.id.clone(), v)),
                });
            }
            if p.stars.is_none()
                && let Some(project) = project
            {
                w.projects.insert(key(&project), project);
            }
            if let Some(m) = p.manifest.as_ref().filter(|m| m.ipk_size.is_none())
                && (url::is_public(&m.ipk_url) || same_host(&m.ipk_url, &f.url))
            {
                w.sizes.insert(m.sha256.clone(), m.ipk_url.clone());
            }
        }
    }
    w
}

fn same_host(a: &str, b: &str) -> bool {
    let host = |url: &str| url.split('/').nth(2).map(str::to_ascii_lowercase);
    host(a).is_some() && host(a) == host(b)
}

/// The counts beside the index of Awesome webOS.
fn read_awesome(http: &Http, w: &Missing) -> Found {
    let mut found = Found::default();
    if w.awesome.is_empty() {
        return found;
    }
    let store = |body: &[u8]| Ok((source::parse_counts(body)?, source::parse_released(body)?));
    let ((stars, released), _) = http
        .get_parsed(&format!("{AWESOME}store.json"), store)
        .unwrap_or_default();
    let (downloads, _): (Counts, _) = http
        .get_parsed(&format!("{AWESOME}stats.json"), source::parse_counts)
        .unwrap_or_default();
    for app in &w.awesome {
        if let (Some(n), Some(project)) = (stars.get(&app.directory), &app.project) {
            found.stars.insert(project.clone(), *n);
        }
        if let Some(n) = downloads.get(&app.directory) {
            found.downloads.insert(app.page.clone(), *n);
        }
        if let (Some(day), Some(offer)) = (released.get(&app.directory), &app.offer) {
            found.dates.push((offer.clone(), day.clone()));
        }
    }
    found
}

/// Ask GitHub about `projects`, many at a time. What it answers leaves the list.
fn search(http: &Http, projects: &mut Vec<Project>) -> HashMap<String, u64> {
    let mut stars = HashMap::new();
    for batch in projects.chunks(SEARCH).take(MAX_SEARCHES) {
        let url = source::stars_search(batch);
        let Ok((counts, _)) = http.get_parsed(&url, source::parse_stars) else {
            break;
        };
        for p in batch {
            let name = format!("{}/{}", p.owner, p.repo).to_ascii_lowercase();
            if let Some(n) = counts.get(&name) {
                stars.insert(key(p), *n);
            }
        }
    }
    projects.retain(|p| !stars.contains_key(&key(p)));
    stars
}

fn read_stars(http: &Http, projects: Vec<Project>) -> HashMap<String, u64> {
    let (mut github, others): (Vec<_>, Vec<_>) =
        projects.into_iter().partition(|p| p.forge == Forge::GitHub);
    let mut stars = search(http, &mut github);
    // A search does not know old names; the web page redirects to the new one.
    // With nothing found the search failed, and the names say nothing.
    if !stars.is_empty() {
        github.truncate(MAX_RENAMED);
        let renamed = repos::par_map(github, WORKERS, |old| {
            let to = http.location(&old.web_url()).ok()?;
            let new = source::project(&String::from_utf8_lossy(&to.body))?;
            (new.forge == Forge::GitHub).then_some((old, new))
        });
        let renamed: Vec<(Project, Project)> = renamed.into_iter().flatten().collect();
        if !renamed.is_empty() {
            let found = search(
                http,
                &mut renamed.iter().map(|(_, new)| new.clone()).collect(),
            );
            for (old, new) in &renamed {
                if let Some(n) = found.get(&key(new)) {
                    stars.insert(key(old), *n);
                }
            }
        }
    }
    let others = repos::par_map(others, WORKERS, |p| {
        let got = http.get(&p.info_api()).ok()?;
        let info: serde_json::Value = serde_json::from_slice(&got.body).ok()?;
        Some((key(&p), info["stars_count"].as_u64()?))
    });
    stars.extend(others.into_iter().flatten());
    stars
}

/// Look for everything in `w`, telling each part as soon as it is there.
fn look_up(http: &Http, mut w: Missing, tx: &Sender<Found>) {
    let tell = |found: Found| {
        if !found.is_empty() {
            let _ = tx.send(found);
        }
    };
    let found = read_awesome(http, &w);
    w.projects.retain(|k, _| !found.stars.contains_key(k));
    tell(found);
    if !w.projects.is_empty() {
        let stars = read_stars(http, w.projects.values().cloned().collect());
        tell(Found {
            stars,
            ..Found::default()
        });
    }
    let files: Vec<(String, String)> = w.sizes.into_iter().take(MAX_SIZES).collect();
    let sizes = repos::par_map(files, WORKERS, |(sha, url)| {
        Some((sha.clone(), http.length(&url, &sha)?))
    });
    tell(Found {
        sizes: sizes.into_iter().flatten().collect(),
        ..Found::default()
    });
}

impl State {
    /// The sources, with what is known in the apps they do not say it of. They
    /// stay as they came, so a newer answer can take the place of an older one.
    pub(super) fn with_figures(&self) -> Vec<Fetched> {
        let known = &self.figures.known;
        let fill = |f: &Fetched| {
            let mut index = f.index.clone();
            for p in &mut index.packages {
                if p.stars.is_none() {
                    let project = project_of(&f.url, p);
                    p.stars = project.and_then(|p| known.stars.get(&key(&p)).copied());
                }
                if let (None, Some(page)) = (p.downloads, &p.full_description_url) {
                    p.downloads = known.downloads.get(page).copied();
                }
                if let Some(m) = p.manifest.as_mut().filter(|m| m.ipk_size.is_none()) {
                    m.ipk_size = known.sizes.get(&m.sha256).copied();
                }
            }
            Fetched {
                url: f.url.clone(),
                index,
            }
        };
        self.repos.iter().map(fill).collect()
    }

    /// Look up what the sources just loaded leave out: in the saved answers,
    /// and with `network` also outside.
    pub(super) fn ask_figures(&mut self, network: bool) {
        let w = missing(&self.repos);
        let http = if network {
            self.http.for_load(&self.newest_load, self.generation)
        } else {
            self.http.cache_only()
        };
        let tx = self.figures.tx.clone();
        thread::spawn(move || {
            look_up(&http, w, &tx);
            let _ = tx.send(Found {
                done: Some(network),
                ..Found::default()
            });
        });
    }

    /// Take in what the worker found. Returns true if anything changed.
    pub(super) fn pump_figures(&mut self) -> bool {
        let mut changed = false;
        while let Ok(found) = self.figures.rx.try_recv() {
            changed |= !found.is_empty();
            // The dates still missing are in the feed of each project.
            if let Some(network) = found.done {
                self.ask_dates(network);
            }
            if !found.dates.is_empty() {
                self.app.add_release_dates(found.dates);
            }
            let known = &mut self.figures.known;
            known.stars.extend(found.stars);
            known.downloads.extend(found.downloads);
            known.sizes.extend(found.sizes);
        }
        if changed {
            self.rebuild();
        }
        changed
    }
}
