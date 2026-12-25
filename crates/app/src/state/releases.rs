//! What a project's releases feed tells about an app: the date and notes of the
//! version on offer, and the older versions that can be installed instead. The
//! network waits happen on worker threads, which answer through one channel.

use super::State;
use super::jobs::Job;
use crate::http::Http;
use crate::repos;
use homecraft_core::repo::Manifest;
use homecraft_core::source::{self, FeedEntry, Project};
use homecraft_ui::app::Op;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

pub(super) struct Releases {
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
    /// (app id, version) pairs whose date and notes were already asked for.
    asked: HashSet<(String, String)>,
}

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
        list: Result<Vec<(String, String)>, String>,
    },
    /// The manifest of an older version chosen from that list.
    Older {
        id: String,
        manifest: Result<Manifest, String>,
    },
}

impl Releases {
    pub(super) fn new() -> Self {
        let (tx, rx) = channel();
        Releases {
            tx,
            rx,
            asked: HashSet::new(),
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

impl State {
    /// Take in what the workers found, and ask for what the screen now needs.
    /// Returns true if anything changed.
    pub(super) fn pump_releases(&mut self) -> bool {
        self.ask_release_info();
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
                Answer::Versions { id, list } => self.app.set_versions(&id, list),
                Answer::Older {
                    id,
                    manifest: Ok(manifest),
                } => self.enqueue(Job::InstallOlder { id, manifest }),
                Answer::Older {
                    id,
                    manifest: Err(e),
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

    /// List the releases of `id`'s project.
    pub(super) fn show_versions(&self, id: String) {
        let Some(project) = self.project_with_versions(&id) else {
            return;
        };
        let (http, tx) = (self.http.clone(), self.releases.tx.clone());
        thread::spawn(move || {
            let list = read_feed(&http, &project)
                .map(|feed| feed.into_iter().map(|e| (e.tag, e.date)).collect());
            let _ = tx.send(Answer::Versions { id, list });
        });
    }

    /// Look up the release tagged `tag`; it is installed once its manifest arrives.
    pub(super) fn install_version(&mut self, id: String, tag: String) {
        let Some(project) = self.project_with_versions(&id) else {
            return;
        };
        let op = Op {
            progress: None,
            status: self.app.strings.get("op.preparing").to_owned(),
        };
        self.app.set_op(&id, Some(op));
        let (http, tx) = (self.http.clone(), self.releases.tx.clone());
        thread::spawn(move || {
            let manifest = repos::manifest_at(&http, &project, &tag, &id);
            let _ = tx.send(Answer::Older { id, manifest });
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
        let Some(project) = e.project() else {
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
