//! What a project tells about an app. Its releases feed: the date and notes of
//! the version on offer, and the older versions that can be installed instead.
//! Its README: pictures, when the source has no screenshots. The network waits
//! happen on worker threads, which answer through one channel.

use super::State;
use super::jobs::Job;
use crate::http::{FetchError, Http};
use crate::repos::{self, Builds};
use homecraft_core::order::Order;
use homecraft_core::repo::Manifest;
use homecraft_core::source::{self, FeedEntry, Project};
use homecraft_core::url;
use homecraft_ui::app::Op;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

pub(super) struct Releases {
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
    /// (app id, version) pairs whose date and notes were already asked for.
    asked: HashSet<(String, String)>,
    /// Apps whose README was read, or is not there.
    readmes: HashSet<String>,
    /// The page open when it was last asked for: once each time it opens.
    readme_page: Option<String>,
    /// Which question for every date runs, counted from 1; an overtaken one
    /// goes on, but its end is not news.
    dates: u64,
    /// The load whose dates were already asked for on the network.
    dates_of_load: u64,
}

/// An app and the version it offers.
type Offer = (String, String);

/// Projects whose dates are read at once, and before the list is sorted again:
/// each time, cards move under the person's eyes.
const DATE_WORKERS: usize = 6;
const DATE_BATCH: usize = 48;
/// Release pages looked at at once.
const PAGE_WORKERS: usize = 5;

enum Answer {
    Info {
        id: String,
        version: String,
        date: String,
        notes: String,
    },
    /// The releases as (tag, date), newest first, or why not.
    Versions {
        id: String,
        /// Whose releases they are.
        of: Project,
        list: Result<Vec<(String, String)>, String>,
    },
    /// Release dates, for the order by date.
    Dates(Vec<(Offer, String)>),
    /// That question `.0` got all its dates.
    DatesDone(u64),
    /// The addresses of the pictures in the app's README. None: no answer.
    Pictures {
        id: String,
        urls: Option<Vec<String>>,
    },
    /// The manifest of an older version chosen from that list.
    Older {
        id: String,
        repo: String,
        manifest: Result<(Manifest, Option<String>), String>,
    },
}

impl Releases {
    pub(super) fn new() -> Self {
        let (tx, rx) = channel();
        Releases {
            tx,
            rx,
            asked: HashSet::new(),
            readmes: HashSet::new(),
            readme_page: None,
            dates: 0,
            dates_of_load: 0,
        }
    }
}

fn read_feed(http: &Http, project: &Project) -> Result<Vec<FeedEntry>, String> {
    let got = http
        .get(&project.releases_feed())
        .map_err(|e| e.to_string())?;
    Ok(source::parse_release_feed(&String::from_utf8_lossy(
        &got.body,
    )))
}

/// Says that a question for dates ended, however it ends.
struct Done(Sender<Answer>, u64);

impl Drop for Done {
    fn drop(&mut self) {
        let _ = self.0.send(Answer::DatesDone(self.1));
    }
}

/// A repository cannot have a TV ask around the home it is in. A project there
/// that somebody added as a source is another matter.
pub(super) fn may_ask(p: &Project, repo: &str) -> bool {
    url::is_public(&p.web_url()) || source::project(repo).as_ref() == Some(p)
}

/// The dates of `offers` in their project's feed. What it says leaves `offers`.
fn dates_from(http: &Http, project: &Project, offers: &mut Vec<Offer>) -> Vec<(Offer, String)> {
    let Ok(feed) = read_feed(http, project) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    offers.retain(|offer| {
        let date = source::release_entry(&feed, &offer.1).map(|e| e.date.clone());
        let known = date.is_some();
        found.extend(date.map(|d| (offer.clone(), d)));
        !known
    });
    found
}

impl State {
    /// Take in what the workers found, and ask for what the screen now needs.
    /// Returns true if anything changed.
    pub(super) fn pump_releases(&mut self) -> bool {
        self.ask_release_info();
        self.ask_readme();
        let mut changed = false;
        while let Ok(answer) = self.releases.rx.try_recv() {
            changed = true;
            match answer {
                Answer::Info {
                    id,
                    version,
                    date,
                    notes,
                } => self.app.set_release_info(&id, &version, date, notes),
                Answer::Dates(dates) => self.app.add_release_dates(dates),
                Answer::DatesDone(n) if n == self.releases.dates => self.app.reading_dates = false,
                Answer::DatesDone(_) => {}
                Answer::Pictures {
                    id,
                    urls: Some(urls),
                } => {
                    self.app.set_readme_pictures(&id, urls);
                    self.releases.readmes.insert(id);
                }
                Answer::Pictures { .. } => {}
                Answer::Versions { id, of, list } => {
                    // The app may have moved to another project since.
                    if self.project_with_versions(&id) == Some(of) {
                        self.app.set_versions(&id, list);
                    }
                }
                Answer::Older {
                    id,
                    repo,
                    manifest: Ok((manifest, variant)),
                } => self.enqueue(Job::InstallOlder {
                    id,
                    manifest: Box::new(manifest),
                    repo,
                    variant,
                }),
                Answer::Older {
                    id,
                    manifest: Err(e),
                    ..
                } => {
                    self.app.set_op(&id, None);
                    let e = self.install_error(&e);
                    self.toast("op.failed", &[("e", &e)]);
                    self.app.set_error(&id, Some(e));
                }
            }
        }
        changed
    }

    /// List the releases of `id`'s project that can be installed here.
    pub(super) fn show_versions(&mut self, id: String) {
        // An app with variants may have no project.
        let Some(project) = self.project_with_versions(&id) else {
            return self.app.set_versions(&id, Ok(Vec::new()));
        };
        let builds = self.builds_of(&id);
        let (http, tx) = (self.http.clone(), self.releases.tx.clone());
        thread::spawn(move || {
            let list = read_feed(&http, &project).map(|feed| {
                let kept = repos::par_map(feed, PAGE_WORKERS, |e| {
                    repos::is_installable(&http, &project, &e.tag, &id, builds.as_ref())
                        .then_some((e.tag, e.date))
                });
                kept.into_iter().flatten().collect()
            });
            let _ = tx.send(Answer::Versions {
                id,
                of: project,
                list,
            });
        });
    }

    /// The builds of `id`, when it takes telling them apart.
    pub(super) fn builds_of(&self, id: &str) -> Option<Builds> {
        self.app
            .entry(id)
            // One left of several counts: the release may have the others.
            .filter(|e| !e.variants.is_empty() || self.config.variants.contains_key(id))
            .map(|e| Builds {
                wanted: (!e.variant_unknown).then(|| e.build.clone()),
                names: if e.variants.is_empty() {
                    vec![e.build.clone()]
                } else {
                    e.variants.iter().map(|(n, _)| n.clone()).collect()
                },
            })
    }

    /// Look up the release tagged `tag`; it is installed once its manifest arrives.
    pub(super) fn install_version(&mut self, id: String, tag: String) {
        let Some((project, repo)) = self
            .app
            .entry(&id)
            .and_then(|e| Some((e.project_with_versions()?, e.repo.clone())))
        else {
            return;
        };
        let op = Op {
            progress: None,
            status: self.app.strings.get("op.preparing").to_owned(),
        };
        self.app.set_op(&id, Some(op));
        let builds = self.builds_of(&id);
        let (http, tx) = (self.http.clone(), self.releases.tx.clone());
        thread::spawn(move || {
            let manifest = repos::manifest_at(&http, &project, &tag, &id, builds.as_ref());
            let _ = tx.send(Answer::Older { id, repo, manifest });
        });
    }

    /// Sorted by date, find out the dates not known yet. A date does not change,
    /// so a feed saved in another run is good enough if it has the version; the
    /// network is for the rest, once per load of the sources (`network`).
    pub(super) fn ask_dates(&mut self, network: bool) {
        if self.app.order() != Order::Date {
            return;
        }
        let network = network && self.releases.dates_of_load != self.generation;
        let mut projects: Vec<(Project, Vec<Offer>)> = Vec::new();
        for e in self.app.catalog().entries() {
            let (Some(p), Some(v)) = (e.project(), e.available_version()) else {
                continue;
            };
            if self.app.has_date(&e.package.id, v) {
                continue;
            }
            if !may_ask(&p, &e.repo) {
                continue;
            }
            let offer = (e.package.id.clone(), v.to_owned());
            match projects.iter_mut().find(|(known, _)| *known == p) {
                Some((_, offers)) => offers.push(offer),
                None => projects.push((p, vec![offer])),
            }
        }
        if projects.is_empty() {
            return;
        }
        if network {
            self.releases.dates_of_load = self.generation;
        }
        self.releases.dates += 1;
        self.app.reading_dates = true;
        let question = self.releases.dates;
        let cache = self.http.cache_only();
        let http = self.http.for_load(&self.newest_load, self.generation);
        let tx = self.releases.tx.clone();
        thread::spawn(move || {
            let done = Done(tx.clone(), question);
            let mut found = Vec::new();
            for (project, offers) in &mut projects {
                found.append(&mut dates_from(&cache, project, offers));
            }
            let _ = tx.send(Answer::Dates(found));
            projects.retain(|(_, offers)| !offers.is_empty());
            while network && !projects.is_empty() {
                let batch = projects.split_off(projects.len().saturating_sub(DATE_BATCH));
                let found = repos::par_map(batch, DATE_WORKERS, |(project, mut offers)| {
                    dates_from(&http, &project, &mut offers)
                });
                let _ = tx.send(Answer::Dates(found.into_iter().flatten().collect()));
            }
            drop(done);
        });
    }

    /// The app on screen has no screenshots of its own: its project's README may.
    fn ask_readme(&mut self) {
        let page = self.app.detail_id().map(str::to_owned);
        if page == self.releases.readme_page {
            return;
        }
        self.releases.readme_page.clone_from(&page);
        let Some(e) = page.and_then(|id| self.app.entry(&id)) else {
            return;
        };
        let id = e.package.id.clone();
        if !e.package.screenshots.is_empty() || self.releases.readmes.contains(&id) {
            return;
        }
        let Some(project) = e.project().filter(|p| p.file("").is_some()) else {
            return;
        };
        let (http, tx) = (self.http.clone(), self.releases.tx.clone());
        thread::spawn(move || {
            let mut urls = Some(Vec::new());
            for name in ["README.md", "readme.md", "Readme.md"] {
                match project.file(name).map(|url| http.get(&url)) {
                    Some(Ok(got)) => {
                        let text = String::from_utf8_lossy(&got.body);
                        urls = Some(source::readme_pictures(&text, &project));
                        break;
                    }
                    Some(Err(FetchError::NotFound)) | None => {}
                    Some(Err(_)) => urls = None,
                }
            }
            let _ = tx.send(Answer::Pictures { id, urls });
        });
    }

    fn project_with_versions(&self, id: &str) -> Option<Project> {
        self.app.entry(id)?.project_with_versions()
    }

    /// The app on screen shows when its version was released and what is new.
    /// Both come from its project's feed, asked once per version and run.
    fn ask_release_info(&mut self) {
        let Some(e) = self.app.notes_target().and_then(|id| self.app.entry(id)) else {
            return;
        };
        let Some(version) = e.available_version() else {
            return;
        };
        let key = (e.package.id.clone(), version.to_owned());
        if !self.releases.asked.insert(key.clone()) {
            return;
        }
        let Some(project) = e.project().filter(|p| may_ask(p, &e.repo)) else {
            return;
        };
        let (http, tx) = (self.http.clone(), self.releases.tx.clone());
        thread::spawn(move || {
            let Ok(feed) = read_feed(&http, &project) else {
                return;
            };
            let (id, version) = key;
            if let Some(e) = source::release_entry(&feed, &version) {
                let _ = tx.send(Answer::Info {
                    date: e.date.clone(),
                    notes: e.notes.clone(),
                    id,
                    version,
                });
            }
        });
    }
}
