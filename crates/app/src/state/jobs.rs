//! Installs and uninstalls. The TV does one at a time, so everything goes
//! through one queue. It also keeps Homecraft's own update apart from the rest:
//! installing it closes the app, which must not happen halfway through another.

use super::State;
use super::error::error_kind;
use crate::backend::{Event, Step};
use crate::self_update;
use homecraft_core::catalog::{Picked, variants_of};
use homecraft_core::repo::Manifest;
use homecraft_ui::app::Op;
use std::collections::VecDeque;

pub(super) enum Job {
    /// The version `repo` (a source URL) offers when the job starts.
    Install {
        id: String,
        repo: String,
        /// The name of the build, empty if it has none.
        build: String,
        /// Somebody picked that build among others.
        picked: bool,
    },
    /// An older version chosen by hand. The app is held there once installed.
    InstallOlder {
        id: String,
        manifest: Box<Manifest>,
        /// The source it was chosen from.
        repo: String,
        /// Which build it is, when the app has several.
        variant: Option<String>,
    },
    Uninstall {
        id: String,
    },
}

impl Job {
    fn id(&self) -> &str {
        match self {
            Job::Install { id, .. } | Job::InstallOlder { id, .. } | Job::Uninstall { id } => id,
        }
    }
}

#[derive(Default)]
pub(super) struct Jobs {
    running: Option<Running>,
    waiting: VecDeque<Job>,
}

/// A build that a source has.
pub(super) struct Build {
    pub manifest: Manifest,
    pub name: String,
    /// That source has others of the same app.
    pub several: bool,
}

struct Running {
    id: String,
    /// The source it is installed from, so its updates come from there too.
    from: Option<String>,
    /// Which of that source's builds, when it has several.
    variant: Option<String>,
    /// The version to hold it at.
    hold: Option<String>,
}

impl State {
    /// Start `job`, or queue it behind the one running and say so on its app.
    pub(super) fn enqueue(&mut self, job: Job) {
        let is_own = |id: &str| id == self_update::APP_ID;
        self.app.set_error(job.id(), None);
        match &self.jobs.running {
            None => return self.start(job),
            // Homecraft is about to close, and the queue with it.
            Some(r) if is_own(&r.id) => {
                self.app.set_op(job.id(), None);
                return self.toast("self.restarting", &[]);
            }
            Some(_) => {}
        }
        self.show_op(job.id(), Some(0.0), "op.queued");
        // Homecraft's own update stays last, whatever comes after it.
        let waiting = &mut self.jobs.waiting;
        let at = waiting
            .iter()
            .position(|j| is_own(j.id()))
            .unwrap_or(waiting.len());
        waiting.insert(at, job);
    }

    fn start(&mut self, job: Job) {
        match job {
            Job::Install {
                id,
                repo,
                build,
                picked,
            } => {
                match self.manifest_from(&id, &repo, Some(&build)) {
                    Some(offer) => {
                        // One name among several, or the one it has already had
                        // to be told by. Other apps need no name.
                        let same_source = self.config.installed_from.get(&id) == Some(&repo);
                        let told = same_source && self.config.variants.contains_key(&id);
                        let variant = (picked || offer.several || told).then_some(build);
                        self.install(id, &offer.manifest, Some(repo), variant, None);
                    }
                    // The sources changed while it waited.
                    None => self.not_offered(&id),
                }
            }
            Job::InstallOlder {
                id,
                manifest,
                repo,
                variant,
            } => {
                let hold = Some(manifest.version.clone());
                self.install(id, &manifest, Some(repo), variant, hold);
            }
            Job::Uninstall { id } => {
                self.show_op(&id, None, "op.uninstalling");
                self.backend.uninstall(&id, self.events_tx.clone());
                self.jobs.running = Some(Running {
                    id,
                    from: None,
                    variant: None,
                    hold: None,
                });
            }
        }
    }

    fn install(
        &mut self,
        id: String,
        m: &Manifest,
        from: Option<String>,
        variant: Option<String>,
        hold: Option<String>,
    ) {
        // The catalogue sees to this already. Here nothing can get past it.
        if id == self_update::APP_ID
            && let Some(own) = self_update::feed()
            && from.as_ref() != Some(&own.url)
        {
            self.app.set_op(&id, None);
            return;
        }
        self.app.set_op(&id, Some(self.downloading(0.0)));
        if id == self_update::APP_ID {
            self.toast("self.restarting", &[]);
        }
        let events = self.events_tx.clone();
        self.backend
            .install(&id, &m.version, &m.ipk_url, &m.sha256, events);
        self.jobs.running = Some(Running {
            id,
            from,
            variant,
            hold,
        });
    }

    /// What `repo` has to install for `id`: the build called `name`, or without
    /// a name, the only one there is.
    pub(super) fn manifest_from(&self, id: &str, repo: &str, name: Option<&str>) -> Option<Build> {
        let offers = self
            .repos
            .iter()
            .filter(|f| f.url == repo)
            .flat_map(|f| &f.index.packages)
            .filter(|p| p.id == id);
        let builds = variants_of(offers);
        let several = builds.len() > 1;
        let (name, p) = match name {
            Some(wanted) => builds.into_iter().find(|(n, _)| n == wanted)?,
            None if several => return None,
            None => builds.into_iter().next()?,
        };
        Some(Build {
            manifest: p.manifest.clone()?,
            name,
            several,
        })
    }

    /// What was picked is not on offer any more. Another build, or the same app
    /// from somewhere else, is not the same thing: say so and leave it.
    pub(super) fn not_offered(&mut self, id: &str) {
        self.app.set_op(id, None);
        let e = self.app.strings.get("error.pick_again").to_owned();
        self.toast("op.failed", &[("e", &e)]);
        self.app.set_error(id, Some(e));
    }

    fn show_op(&mut self, id: &str, progress: Option<f32>, status: &str) {
        let status = self.app.strings.get(status).to_owned();
        self.app.set_op(id, Some(Op { progress, status }));
    }

    fn downloading(&self, fraction: f32) -> Op {
        let percent = format!("{:.0}", fraction * 100.0);
        Op {
            progress: Some(fraction),
            status: self.app.strings.fmt("op.downloading", &[("p", &percent)]),
        }
    }

    /// Apply what the backend reported. Returns true if anything changed.
    pub(super) fn pump_jobs(&mut self) -> bool {
        let mut changed = false;
        while let Ok(event) = self.events.try_recv() {
            changed = true;
            match event {
                Event::Progress { id, fraction, step } => match step {
                    Step::Download => {
                        let op = self.downloading(fraction.unwrap_or(0.0));
                        self.app.set_op(&id, Some(op));
                    }
                    Step::Install => self.show_op(&id, fraction, "op.installing"),
                    Step::Uninstall => self.show_op(&id, fraction, "op.uninstalling"),
                },
                Event::Finished { id, step, result } => self.finished(&id, step, result),
                Event::HbcSettings(found) => self.import_hbc(found),
                Event::NotLaunched(e) => self.toast("op.failed", &[("e", &e)]),
            }
        }
        changed
    }

    fn finished(&mut self, id: &str, step: Step, result: Result<(), String>) {
        // Only the job running can finish: a stray answer must not start the next.
        let Some(job) = self.jobs.running.take_if(|r| r.id == id) else {
            return;
        };
        self.app.set_op(id, None);
        let title = self.app.title_of(id);
        match result {
            Ok(()) => {
                self.remember(job);
                let done = match step {
                    Step::Uninstall => "op.done_uninstall",
                    Step::Download | Step::Install => "op.done_install",
                };
                self.toast(done, &[("t", &title)]);
            }
            Err(e) => {
                // The toast goes in seconds; the app's page keeps the reason.
                let e = self.install_error(&e);
                self.toast("op.failed", &[("e", &e)]);
                self.app.set_error(id, Some(e));
            }
        }
        self.rebuild();
        // A job whose source went away does not start, so go on to the next.
        while self.jobs.running.is_none()
            && let Some(job) = self.jobs.waiting.pop_front()
        {
            self.start(job);
        }
    }

    /// Record where an app came from and whether it is held at its version.
    /// An uninstall has neither, which forgets both.
    fn remember(&mut self, job: Running) {
        // As the TV has it: a manifest may write the version in another way.
        let version = self.backend.installed().remove(&job.id).unwrap_or_default();
        let held = &mut self.config.settings.held;
        match job.hold {
            Some(version) => held.insert(job.id.clone(), version),
            None => held.remove(&job.id),
        };
        let variants = &mut self.config.variants;
        match job.variant {
            Some(name) => {
                let name = Some(name);
                variants.insert(job.id.clone(), Picked { name, version })
            }
            None => variants.remove(&job.id),
        };
        let from = &mut self.config.installed_from;
        match job.from {
            Some(repo) => from.insert(job.id, repo),
            None => from.remove(&job.id),
        };
        self.save();
    }

    /// An install or uninstall error as a person can read it: what went wrong
    /// in plain words, then the raw text, cut short.
    pub(super) fn install_error(&self, raw: &str) -> String {
        const MAX: usize = 70;
        let mut short: String = raw.chars().take(MAX).collect();
        if raw.chars().count() > MAX {
            short.push('…');
        }
        match error_kind(raw) {
            Some(key) => format!("{} ({short})", self.app.strings.get(key)),
            None => short,
        }
    }
}
