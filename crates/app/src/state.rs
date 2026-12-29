//! Everything between the screens and the outside world: the config, the
//! loaded sources, the backend. The UI emits `Action`s; this carries them out
//! and hands the UI new state.

mod error;
mod figures;
mod jobs;
mod page;
mod releases;

use crate::backend::{Backend, Event};
use crate::http::{FetchError, Http};
use crate::repos::{self, FeedState, Fetched, Loaded};
use crate::self_update;
use figures::Figures;
use homecraft_core::catalog::{Catalog, Follows, HOMEBREW_CHANNEL, Picked};
use homecraft_core::category::CategoryMap;
use homecraft_core::config::{self, Config, ConfigStore, Origin, Settings, SourceKey};
use homecraft_core::date;
use homecraft_core::order::Order;
use homecraft_core::source::{self, Kind};
use homecraft_ui::app::{Action, App, SettingsView, SourceState, SourceView, host};
use homecraft_ui::i18n::Strings;
use jobs::{Job, Jobs};
use page::Page;
use releases::Releases;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub struct State {
    pub app: App,
    backend: Box<dyn Backend>,
    events_tx: Sender<Event>,
    events: Receiver<Event>,
    categories: CategoryMap,
    store: ConfigStore,
    config: Config,
    /// False for screenshots, which never write the config.
    persist: bool,
    badge: Option<&'static str>,
    system_lang: String,
    /// Files that add sources without the remote.
    repos_d: PathBuf,

    http: Http,
    repos: Vec<Fetched>,
    status: Vec<(String, FeedState)>,
    repos_tx: Sender<Loaded>,
    /// Bumped by every reload; answers for older ones are dropped.
    pub generation: u64,
    /// The same number, for the loads running: an overtaken one stops.
    newest_load: Arc<AtomicU64>,
    /// The network answer for this generation arrived, so a cache-only one
    /// arriving late is old news.
    have_live: bool,
    /// "Check for updates" was pressed: say what it found when it answers.
    check_requested: bool,
    /// Homecraft just updated itself: show its page once the catalog loads.
    whats_new: bool,
    /// (id, version) pairs auto-update has already started this run.
    auto_tried: HashSet<(String, String)>,
    jobs: Jobs,
    releases: Releases,
    figures: Figures,
    started: Instant,
    first_paint_logged: bool,
    /// The phone page of "Add a source", up only while its panel shows.
    page: Page,
}

pub struct Setup {
    pub backend: Box<dyn Backend>,
    /// Corner label, e.g. "Preview".
    pub badge: Option<&'static str>,
    pub lang: String,
    pub http: Http,
    pub store: ConfigStore,
    pub config: Config,
    pub persist: bool,
    /// Homecraft's own directory: `repos.d/` and room for temporary files.
    pub data: PathBuf,
    pub repos_tx: Sender<Loaded>,
}

impl State {
    pub fn new(s: Setup) -> Self {
        let (events_tx, events) = channel();
        let mut app = App::new(Strings::new(&s.lang));
        app.version = self_update::VERSION.to_owned();
        app.own_id = self_update::APP_ID.to_owned();
        let mut st = State {
            app,
            backend: s.backend,
            badge: s.badge,
            events_tx,
            events,
            categories: CategoryMap::bundled(),
            store: s.store,
            config: s.config,
            persist: s.persist,
            system_lang: s.lang,
            repos_d: s.data.join("repos.d"),
            http: s.http,
            repos: Vec::new(),
            status: Vec::new(),
            repos_tx: s.repos_tx,
            generation: 0,
            newest_load: Arc::new(AtomicU64::new(0)),
            have_live: false,
            check_requested: false,
            auto_tried: HashSet::new(),
            whats_new: false,
            jobs: Jobs::default(),
            releases: Releases::new(),
            figures: Figures::new(),
            started: Instant::now(),
            first_paint_logged: false,
            page: Page::Off,
        };
        st.apply_settings();
        if st.config.hbc_import.is_some() {
            st.backend.hbc_settings(&s.data, st.events_tx.clone());
        }
        st.note_version();
        st.reload();
        st
    }

    /// The Homebrew Channel's repositories arrived, or could not be read: then
    /// the next starts try again. The catalogue was already on screen, with the
    /// built-in sources.
    fn import_hbc(&mut self, found: Result<Option<String>, String>) {
        let Some(tries) = self.config.hbc_import else {
            return;
        };
        match found {
            Ok(json) => {
                self.config.hbc_import = None;
                let n = json.as_deref().map_or(0, |j| self.config.import_hbc(j));
                self.save();
                if n > 0 && self.persist {
                    self.toast("import.done", &[("n", &n.to_string())]);
                }
                if json.is_some() {
                    self.reload();
                }
            }
            Err(e) => {
                eprintln!("[config] Homebrew Channel repositories not imported: {e}");
                self.config.hbc_import = tries.checked_sub(1).filter(|n| *n > 0);
                self.save();
                self.toast("import.failed", &[]);
            }
        }
    }

    /// After a self-update the app comes back on its own: say what changed.
    fn note_version(&mut self) {
        let last = self.config.last_run_version.as_deref();
        if last == Some(self_update::VERSION) {
            return;
        }
        if last.is_some() {
            self.toast("self.updated", &[("v", self_update::VERSION)]);
            // Once the catalog is in, open Homecraft's own page: its notes say what is new.
            self.whats_new = true;
        }
        self.config.last_run_version = Some(self_update::VERSION.to_owned());
        self.save();
    }

    fn rebuild(&mut self) {
        let installed = self.backend.installed();
        // Uninstalled somewhere else: what comes back may be another build. An
        // empty list is one that could not be read.
        let before = self.config.variants.len();
        if !installed.is_empty() {
            self.config
                .variants
                .retain(|id, _| installed.contains_key(id));
        }
        if self.config.variants.len() != before {
            self.save();
        }
        let recorded = self.config.installed_from.clone().into_iter().collect();
        let own = self_update::feed();
        let repos = self.with_figures();
        let mut catalog = Catalog::build_with_own(
            repos.iter().map(|f| (f.url.as_str(), &f.index)),
            &self.categories,
            &installed,
            &recorded,
            &self.config.variants,
            own.as_ref().map(|f| (self_update::APP_ID, f.url.as_str())),
        );
        catalog.hold(&self.config.settings.held);
        self.app.set_catalog(catalog);
        self.app.space = self.backend.space();
    }

    /// An app installed before Homecraft whose version one source offers right
    /// now came from there. Written down while it can be told: once that source
    /// publishes a newer version, nothing would say which one it was.
    fn record_sources(&mut self) {
        let known = &mut self.config.installed_from;
        let variants = &mut self.config.variants;
        let before = (known.len(), variants.len());
        for e in self.app.catalog().entries() {
            if e.installed.is_some()
                && e.installed.as_deref() == e.available_version()
                && e.installed_as.is_none()
                && e.follows == Follows::Source
                && !known.contains_key(&e.package.id)
            {
                known.insert(e.package.id.clone(), e.repo.clone());
            }
            // Which of its variants it is cannot be told. That there were
            // several is worth knowing if one day only one is left.
            if e.installed.is_some() && e.variant_unknown {
                variants.entry(e.package.id.clone()).or_insert(Picked {
                    name: None,
                    version: String::new(),
                });
            }
        }
        if (known.len(), variants.len()) != before {
            self.save();
        }
    }

    /// Load every enabled source again: first what the cache holds, so the
    /// screen fills at once, then from the network.
    pub fn reload(&mut self) {
        self.load(false);
    }

    /// `force`: skip the cache's waiting times too.
    fn load(&mut self, force: bool) {
        // A file dropped in over SSH shows up on the next reload.
        let (files, warnings) = config::read_repos_d(&self.repos_d);
        for w in warnings {
            eprintln!("[repos.d] {w}");
        }
        self.config.files = files;
        self.generation += 1;
        self.newest_load.store(self.generation, Ordering::Relaxed);
        self.have_live = !self.http.is_live();
        let feeds = self_update::with_own(self.config.feeds());
        if self.http.is_live() {
            let cache = self.http.cache_only();
            repos::fetch(
                cache,
                feeds.clone(),
                self.generation,
                true,
                self.repos_tx.clone(),
            );
        }
        let http = if force {
            self.http.forced()
        } else {
            self.http.clone()
        };
        let http = http.for_load(&self.newest_load, self.generation);
        repos::fetch(http, feeds, self.generation, false, self.repos_tx.clone());
        self.app.set_checking(true);
        self.status.clear();
        self.app.status = Some(self.app.strings.get("repos.loading").to_owned());
        self.refresh_sources();
    }

    pub fn loaded(&mut self, l: Loaded) {
        let late = l.preliminary && self.have_live;
        // A first start has nothing cached: say nothing until the network answers.
        if l.generation != self.generation || late || (l.preliminary && l.repos.is_empty()) {
            return;
        }
        self.have_live |= !l.preliminary;
        if !self.first_paint_logged && !l.repos.is_empty() {
            self.first_paint_logged = true;
            eprintln!(
                "[startup] catalog shown {:.0} ms after start (from {})",
                self.started.elapsed().as_secs_f64() * 1000.0,
                if l.preliminary { "cache" } else { "network" }
            );
        }
        if !l.preliminary {
            for (url, s) in &l.status {
                if let FeedState::Failed(e) = s {
                    eprintln!("[repo] {url} failed: {e}");
                }
            }
        }
        self.app.status = self.status_line(&l);
        // A cache-only pass says nothing about the network: sources stay "loading".
        let preliminary = l.preliminary;
        let complete = !preliminary && l.failed() == 0 && self.config.hbc_import.is_none();
        self.status = if preliminary { Vec::new() } else { l.status };
        self.repos = l.repos;
        self.app.new_since = new_since();
        self.rebuild();
        // With a source missing, another one could pass for it.
        if complete {
            self.record_sources();
        }
        self.refresh_sources();
        // Otherwise after the figures, which bring many of them.
        if self.app.order() == Order::Date {
            self.ask_dates(!preliminary);
        }
        self.ask_figures(!preliminary);
        if !preliminary {
            self.checked();
        }
    }

    /// The network answered, not just the cache.
    fn checked(&mut self) {
        if std::mem::take(&mut self.whats_new) {
            self.app.show_whats_new(self_update::APP_ID);
        }
        self.app.set_checking(false);
        self.auto_update();
        if std::mem::take(&mut self.check_requested) {
            match self.app.update_count() {
                0 => self.toast("check.none", &[]),
                1 => self.toast("check.one", &[]),
                n => self.toast("check.some", &[("n", &n.to_string())]),
            }
        }
    }

    /// With the option on, install every new version the last check found
    /// (but never the Homebrew Channel itself).
    /// Each version is tried once per run, so a failing one does not loop.
    fn auto_update(&mut self) {
        if !self.config.settings.auto_update || self.config.hbc_import.is_some() {
            return;
        }
        let ids: Vec<String> = self
            .app
            .idle_updates()
            .into_iter()
            .filter(|(id, _)| id != HOMEBREW_CHANNEL)
            // Only from the source it is known to come from.
            .filter(|(id, _)| {
                self.app
                    .entry(id)
                    .is_some_and(|e| e.follows == Follows::Source && !e.variant_unknown)
            })
            .filter(|key| self.auto_tried.insert(key.clone()))
            .map(|(id, _)| id)
            .collect();
        if ids.is_empty() {
            return;
        }
        let n = ids.len().to_string();
        self.toast("auto.started", &[("n", &n)]);
        self.act(Action::UpdateAll(ids));
    }

    /// The line under the page title while sources are loading or failing.
    fn status_line(&self, l: &Loaded) -> Option<String> {
        let s = &self.app.strings;
        if l.preliminary {
            return Some(s.get("repos.refreshing").to_owned());
        }
        let mut parts = Vec::new();
        // Releases come from GitHub's web pages: a spent API quota matters
        // only when it left a source on its saved copy.
        if l.rate_limited && l.stale() > 0 {
            parts.push(s.get("repos.rate_limited").to_owned());
        } else if l.stale() > 0 {
            parts.push(s.fmt("repos.stale", &[("n", &l.stale().to_string())]));
        }
        if l.failed() > 0 {
            parts.push(s.fmt("repos.failed", &[("n", &l.failed().to_string())]));
        }
        (!parts.is_empty()).then(|| parts.join("  ·  "))
    }

    /// Drop what a source contributed right away, before the reload answers.
    fn forget(&mut self, url: &str) {
        self.repos.retain(|f| f.url != url);
        self.rebuild();
    }

    fn save(&mut self) {
        if self.persist
            && let Err(e) = self.store.save(&self.config)
        {
            let msg = self.app.strings.fmt("op.failed", &[("e", &e.to_string())]);
            self.app.toast(msg);
        }
    }

    fn refresh_sources(&mut self) {
        let views = self
            .config
            .listed()
            .into_iter()
            .map(|l| SourceView {
                title: l.name.map_or_else(|| source_title(&l.url), str::to_owned),
                origin: match l.origin {
                    Origin::User => "origin.user",
                    Origin::Hbc => "origin.hbc",
                    Origin::File => "origin.file",
                    Origin::Builtin => "origin.builtin",
                },
                kind: match l.kind {
                    Kind::Index => "kind.index",
                    Kind::Project(_) => "kind.project",
                },
                state: self.source_state(&l.url, l.enabled),
                enabled: l.enabled,
                url: l.url,
                key: l.key,
            })
            .collect();
        self.app.set_sources(views);
    }

    fn source_state(&self, url: &str, enabled: bool) -> SourceState {
        if !enabled {
            return SourceState::Off;
        }
        match self.status.iter().find(|(u, _)| u == url).map(|(_, s)| s) {
            None => SourceState::Loading,
            Some(&FeedState::Ok { apps }) => SourceState::Ok { apps },
            Some(&FeedState::Stale { apps }) => SourceState::Stale { apps },
            Some(FeedState::Failed(e)) => SourceState::Failed(self.error_text(e)),
        }
    }

    /// One short line: it goes in a settings row.
    fn error_text(&self, e: &FetchError) -> String {
        let key = match e {
            FetchError::NotFound => "error.not_found",
            FetchError::RateLimited => "error.rate_limited",
            FetchError::NothingToInstall => "error.nothing_to_install",
            FetchError::NotCached => "error.not_cached",
            FetchError::Other(e) => return e.chars().take(60).collect(),
        };
        self.app.strings.get(key).to_owned()
    }

    fn apply_settings(&mut self) {
        let s = &self.config.settings;
        let lang = s.language.as_ref().unwrap_or(&self.system_lang);
        self.app.strings = Strings::new(lang);
        self.app.badge = self.badge.map(|b| self.app.strings.get(b).to_owned());
        self.app.set_settings(SettingsView {
            oled: s.oled,
            language: s.language.clone(),
            theme: s.theme.clone(),
            order: s
                .sort
                .as_deref()
                .and_then(Order::from_slug)
                .unwrap_or_default(),
            reversed: s.sort_reversed,
            pinned: s.pinned.clone(),
            auto_update: s.auto_update,
        });
    }

    fn change_settings(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.config.settings);
        self.save();
        self.apply_settings();
    }

    fn toast(&mut self, key: &str, args: &[(&str, &str)]) {
        let msg = self.app.strings.fmt(key, args);
        self.app.toast(msg);
    }

    pub fn act(&mut self, action: Action) {
        match action {
            // From the source the catalog chose: the one it was installed from.
            Action::Install(id) => {
                // The screens ask which variant it is before they get here.
                if let Some(e) = self.app.entry(&id).filter(|e| !e.variant_unknown) {
                    let (repo, build) = (e.repo.clone(), e.build.clone());
                    self.enqueue(Job::Install {
                        id,
                        repo,
                        build,
                        picked: false,
                    });
                }
            }
            Action::InstallFrom(id, repo) => {
                // With several, the screen asks which one instead.
                match self.manifest_from(&id, &repo, None) {
                    Some(b) => self.enqueue(Job::Install {
                        id,
                        repo,
                        build: b.name,
                        picked: false,
                    }),
                    None => self.not_offered(&id),
                }
            }
            Action::InstallVariant(id, repo, build) => {
                self.enqueue(Job::Install {
                    id,
                    repo,
                    build,
                    picked: true,
                });
            }
            // No button offers it either, but this one must not slip through.
            Action::Uninstall(id) if self.app.is_protected(&id) => {}
            Action::Uninstall(id) => self.enqueue(Job::Uninstall { id }),
            Action::UpdateAll(mut ids) => {
                // Installing Homecraft closes it: everything else goes first.
                ids.sort_by_key(|id| id == self_update::APP_ID);
                for id in ids {
                    self.act(Action::Install(id));
                }
            }
            Action::Launch(id) => self.backend.launch(&id, self.events_tx.clone()),
            Action::AddSource(url) => {
                if self.config.add(&url, Origin::User) {
                    self.save();
                    self.toast("source.added", &[]);
                    self.reload();
                } else {
                    self.toast("source.invalid", &[]);
                }
            }
            Action::ToggleSource(key) => {
                let on = !self.config.is_enabled(&key);
                self.config.set_enabled(&key, on);
                self.save();
                if !on {
                    self.forget(Config::url_of(&key));
                }
                self.reload();
            }
            Action::RemoveSource(SourceKey::User(url)) => {
                if self.config.remove(&url) {
                    self.save();
                    self.forget(&url);
                    self.toast("source.removed", &[("t", &source_title(&url))]);
                    self.reload();
                }
            }
            Action::RemoveSource(_) => {}
            Action::SetOled(on) => {
                self.change_settings(|s| s.oled = on);
            }
            Action::SetAutoUpdate(on) => {
                self.change_settings(|s| s.auto_update = on);
                if on {
                    self.auto_update();
                }
            }
            Action::ShowVersions(id) => self.show_versions(id),
            Action::InstallVersion(id, tag) => self.install_version(id, tag),
            Action::Unhold(id) => {
                self.config.settings.held.remove(&id);
                self.save();
                self.rebuild();
            }
            Action::TogglePin(id) => {
                self.change_settings(|s| match s.pinned.iter().position(|p| *p == id) {
                    Some(i) => {
                        s.pinned.remove(i);
                    }
                    None => s.pinned.push(id),
                });
            }
            Action::SetOrder(order, reversed) => {
                self.change_settings(|s| {
                    s.sort = (order != Order::Name).then(|| order.slug().to_owned());
                    s.sort_reversed = reversed;
                });
                self.ask_dates(self.have_live);
            }
            Action::SetTheme(id) => {
                self.change_settings(|s| s.theme = Some(id));
            }
            Action::SetLanguage(lang) => {
                self.change_settings(|s| s.language = lang);
                self.refresh_sources();
            }
            Action::CheckUpdates => {
                self.check_requested = true;
                self.load(true);
            }
            // The event loop leaves before it gets here.
            Action::Exit => {}
        }
    }

    /// Take in what the workers and the phone page have to say. Returns true if
    /// anything changed.
    pub fn pump(&mut self) -> bool {
        let page = self.sync_page();
        let releases = self.pump_releases();
        let figures = self.pump_figures();
        let jobs = self.pump_jobs();
        page || releases || figures || jobs
    }
}

/// The first day whose releases count as new: three days ago.
fn new_since() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let today = now.map_or(0, |d| d.as_secs() / 86_400);
    date::ymd(today.saturating_sub(3))
}

/// "owner/repo" when the URL says it (projects, raw GitHub files, release
/// downloads), else the host.
fn source_title(url: &str) -> String {
    if let Some(p) = source::project(url) {
        return format!("{}/{}", p.owner, p.repo);
    }
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let mut parts = rest.split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("raw.githubusercontent.com" | "github.com"), Some(o), Some(r)) => format!("{o}/{r}"),
        _ => host(url).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Step;
    use homecraft_core::repo::parse_index;
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Mutex;

    /// Records what it was asked and never answers: the test answers for it.
    struct Recorder(Arc<Mutex<Vec<String>>>, HashMap<String, String>);

    impl Backend for Recorder {
        /// What it started with, and what the test has said since: `have a 1.1`,
        /// `gone a`.
        fn installed(&self) -> HashMap<String, String> {
            let mut map = self.1.clone();
            for call in self.0.lock().unwrap().iter() {
                match *call.split(' ').collect::<Vec<_>>() {
                    ["have", id, v] => map.insert(id.into(), v.into()),
                    ["gone", id] => map.remove(id),
                    _ => None,
                };
            }
            map
        }
        fn space(&self) -> Option<(u64, u64)> {
            Some((5, 9))
        }
        fn install(&self, id: &str, _: &str, url: &str, _: &str, _: Sender<Event>) {
            // The builds of one app differ in their file.
            let file = url.rsplit('/').next().filter(|f| *f != "a.ipk");
            let file = file.map_or(String::new(), |f| format!(" {f}"));
            self.0.lock().unwrap().push(format!("install {id}{file}"));
        }
        fn uninstall(&self, id: &str, _: Sender<Event>) {
            self.0.lock().unwrap().push(format!("uninstall {id}"));
        }
        fn launch(&self, _: &str, _: Sender<Event>) {}
        fn hbc_settings(&self, _: &Path, _: Sender<Event>) {
            self.0.lock().unwrap().push("import".into());
        }
    }

    type Calls = Arc<Mutex<Vec<String>>>;

    /// An offline state that saves nothing, and the calls its backend gets.
    fn state(config: Config) -> (State, Calls) {
        state_with(config, &[])
    }

    /// The same, with these apps (id, version) installed.
    fn state_with(config: Config, installed: &[(&str, &str)]) -> (State, Calls) {
        let dir = std::env::temp_dir().join("homecraft-state-tests");
        let calls = Calls::default();
        let (repos_tx, _) = channel();
        let st = State::new(Setup {
            backend: Box::new(Recorder(
                calls.clone(),
                installed
                    .iter()
                    .map(|(id, v)| ((*id).to_owned(), (*v).to_owned()))
                    .collect(),
            )),
            badge: None,
            lang: "en".into(),
            http: Http::offline(dir.join("http")),
            store: ConfigStore::new(dir.join("config")),
            config,
            persist: false,
            data: dir,
            repos_tx,
        });
        (st, calls)
    }

    const REPO: &str = "https://r/repo.json";

    /// The network answers with one source offering `id` at `version`.
    fn offer(st: &mut State, id: &str, version: &str) {
        answer(st, &[(REPO, id, version)]);
    }

    /// The network answers with these sources: (URL, app id, version).
    fn answer(st: &mut State, sources: &[(&str, &str, &str)]) {
        let repos = sources.iter().map(|(url, id, version)| {
            let json = format!(
                r#"{{"packages":[{{"id":"{id}","title":"{id}","manifest":{{"id":"{id}","version":"{version}",
                "ipkUrl":"a.ipk","ipkHash":{{"sha256":"{}"}}}}}}]}}"#,
                "a".repeat(64)
            );
            Fetched {
                url: (*url).to_owned(),
                index: parse_index(json.as_bytes(), url).unwrap(),
            }
        });
        st.loaded(Loaded {
            repos: repos.collect(),
            status: Vec::new(),
            generation: st.generation,
            preliminary: false,
            rate_limited: false,
        });
    }

    fn finish(st: &mut State, id: &str, step: Step) {
        let (id, result) = (id.into(), Ok(()));
        st.events_tx
            .send(Event::Finished { id, step, result })
            .unwrap();
        st.pump();
    }

    #[test]
    fn uninstalls_wait_for_the_one_running() {
        let (mut st, calls) = state(Config::default());
        st.act(Action::Uninstall("a".into()));
        st.act(Action::Uninstall("b".into()));
        assert_eq!(*calls.lock().unwrap(), ["uninstall a"]);
        finish(&mut st, "a", Step::Uninstall);
        assert_eq!(*calls.lock().unwrap(), ["uninstall a", "uninstall b"]);

        // A stray second answer for "a" must not start what waits for "b".
        st.act(Action::Uninstall("c".into()));
        finish(&mut st, "a", Step::Uninstall);
        assert_eq!(calls.lock().unwrap().len(), 2);
        finish(&mut st, "b", Step::Uninstall);
        assert_eq!(calls.lock().unwrap().last().unwrap(), "uninstall c");
    }

    #[test]
    fn an_older_version_waits_its_turn_and_is_held() {
        let (mut st, calls) = state(Config::default());
        offer(&mut st, "a", "2.0");
        let mut manifest = st.manifest_from("a", REPO, None).unwrap().manifest;
        manifest.version = "1.0".into();
        st.act(Action::Uninstall("b".into()));
        st.enqueue(Job::InstallOlder {
            id: "a".into(),
            manifest: Box::new(manifest),
            repo: REPO.into(),
            variant: None,
        });
        assert_eq!(*calls.lock().unwrap(), ["uninstall b"]);
        finish(&mut st, "b", Step::Uninstall);
        assert_eq!(*calls.lock().unwrap(), ["uninstall b", "install a"]);
        finish(&mut st, "a", Step::Install);
        assert_eq!(st.config.settings.held["a"], "1.0");
        assert_eq!(st.config.installed_from["a"], REPO);

        // Installing the offered version again ends the hold.
        st.act(Action::Install("a".into()));
        finish(&mut st, "a", Step::Install);
        assert!(st.config.settings.held.is_empty());
    }

    fn auto() -> Config {
        let mut c = Config::default();
        c.settings.auto_update = true;
        c
    }

    /// Sources with builds of "a": (URL, [(name, version)]). The file of each
    /// is its name in small letters.
    fn builds(st: &mut State, sources: &[(&str, &[(&str, &str)])]) {
        let repos = sources.iter().map(|(url, builds)| {
            let package = |(name, version): &(&str, &str)| {
                let file = name.to_lowercase().replace(' ', "");
                format!(
                    r#"{{"id":"a","title":"App ({name})","manifest":{{"id":"a","version":"{version}",
                    "ipkUrl":"{file}.ipk","ipkHash":{{"sha256":"{}"}}}}}}"#,
                    "a".repeat(64)
                )
            };
            let packages: Vec<String> = builds.iter().map(package).collect();
            let json = format!(r#"{{"packages":[{}]}}"#, packages.join(","));
            Fetched {
                url: (*url).to_owned(),
                index: parse_index(json.as_bytes(), url).unwrap(),
            }
        });
        st.loaded(Loaded {
            repos: repos.collect(),
            status: Vec::new(),
            generation: st.generation,
            preliminary: false,
            rate_limited: false,
        });
    }

    fn both(st: &mut State, version: &str) {
        builds(st, &[(REPO, &[("FHD", version), ("4K", version)])]);
    }

    fn installs(calls: &Calls) -> Vec<String> {
        let calls = calls.lock().unwrap();
        let installs = calls.iter().filter(|c| c.starts_with("install"));
        installs.cloned().collect()
    }

    /// "a" 1.0, installed from Homecraft as its 4K build, updating by itself.
    fn with_4k() -> (State, Calls) {
        let (mut st, calls) = state_with(auto(), &[("a", "1.0")]);
        both(&mut st, "1.0");
        st.act(Action::InstallVariant("a".into(), REPO.into(), "4K".into()));
        finish(&mut st, "a", Step::Install);
        calls.lock().unwrap().clear();
        (st, calls)
    }

    #[test]
    fn updates_bring_the_variant_that_was_installed() {
        let (mut st, calls) = with_4k();
        assert!(!st.app.entry("a").unwrap().variant_unknown);
        both(&mut st, "1.1");
        assert_eq!(installs(&calls), ["install a 4k.ipk"]);
        finish(&mut st, "a", Step::Install);
        // Uninstalled, it is forgotten.
        st.act(Action::Uninstall("a".into()));
        finish(&mut st, "a", Step::Uninstall);
        assert!(st.config.variants.is_empty());
    }

    #[test]
    fn a_variant_nobody_named_is_never_guessed() {
        let (mut st, calls) = state_with(auto(), &[("a", "1.0")]);
        both(&mut st, "1.0");
        let e = st.app.entry("a").unwrap();
        assert_eq!(e.package.title, "App");
        assert!(e.variant_unknown);
        // Only one still has its version: that does not make it that one.
        builds(&mut st, &[(REPO, &[("FHD", "1.1"), ("4K", "1.0")])]);
        assert!(st.app.entry("a").unwrap().variant_unknown);
        both(&mut st, "1.1");
        assert_eq!(st.app.update_count(), 1, "offered");
        st.act(Action::UpdateAll(vec!["a".into()]));
        // Nor does being the only one left.
        builds(&mut st, &[(REPO, &[("FHD", "1.2")])]);
        assert!(st.app.entry("a").unwrap().variant_unknown);
        assert_eq!(installs(&calls), [""; 0]);
        // Taking the one there is settles it.
        st.act(Action::InstallVariant(
            "a".into(),
            REPO.into(),
            "FHD".into(),
        ));
        finish(&mut st, "a", Step::Install);
        assert!(!st.app.entry("a").unwrap().variant_unknown);
    }

    #[test]
    fn a_source_that_adds_a_build_has_to_ask() {
        let (mut st, calls) = state_with(auto(), &[("a", "1.0")]);
        builds(&mut st, &[(REPO, &[("FHD", "1.0")])]);
        assert!(!st.app.entry("a").unwrap().variant_unknown);
        builds(&mut st, &[(REPO, &[("FHD", "1.1"), ("4K", "1.0")])]);
        both(&mut st, "1.1");
        assert_eq!(installs(&calls), [""; 0]);
    }

    #[test]
    fn a_variant_that_goes_away_is_not_replaced_by_another() {
        let (mut st, calls) = with_4k();
        builds(&mut st, &[(REPO, &[("FHD", "1.1")])]);
        let e = st.app.entry("a").unwrap();
        assert!(e.variant_unknown && e.variants.len() == 1);
        assert_eq!(installs(&calls), [""; 0]);
        // It was a hiccup: the one it had is back.
        both(&mut st, "1.1");
        assert_eq!(installs(&calls), ["install a 4k.ipk"]);
    }

    #[test]
    fn a_variant_changed_outside_homecraft_is_not_known_any_more() {
        let (mut st, calls) = with_4k();
        calls.lock().unwrap().push("have a 1.1".into());
        both(&mut st, "1.2");
        assert!(st.app.entry("a").unwrap().variant_unknown);

        let (mut st, calls2) = with_4k();
        calls2.lock().unwrap().push("have b 1".into());
        calls2.lock().unwrap().push("gone a".into());
        both(&mut st, "1.1");
        assert!(st.config.variants.is_empty());
        calls2.lock().unwrap().push("have a 1.0".into());
        both(&mut st, "1.1");
        assert!(st.app.entry("a").unwrap().variant_unknown);
        assert!(installs(&calls).is_empty() && installs(&calls2).is_empty());
    }

    #[test]
    fn a_queued_install_does_not_settle_for_another_variant() {
        for picked in [
            Action::InstallVariant("a".into(), REPO.into(), "4K".into()),
            Action::InstallFrom("a".into(), REPO.into()),
        ] {
            let (mut st, calls) = state(Config::default());
            both(&mut st, "1.0");
            st.act(Action::Uninstall("x".into()));
            st.act(picked);
            builds(&mut st, &[(REPO, &[("FHD", "1.0"), ("4K HDR", "1.0")])]);
            finish(&mut st, "x", Step::Uninstall);
            assert_eq!(*calls.lock().unwrap(), ["uninstall x"]);
            assert!(st.config.variants.is_empty());
        }
    }

    #[test]
    fn a_variant_keeps_its_name_while_it_is_the_only_one() {
        let (mut st, calls) = with_4k();
        // Only 4K for a while, and it updates.
        builds(&mut st, &[(REPO, &[("4K", "1.1")])]);
        assert_eq!(installs(&calls), ["install a 4k.ipk"]);
        calls.lock().unwrap().push("have a 1.1".into());
        finish(&mut st, "a", Step::Install);
        // Then only the other one: not the same thing.
        builds(&mut st, &[(REPO, &[("FHD", "1.2")])]);
        assert!(st.app.entry("a").unwrap().variant_unknown);
        assert_eq!(installs(&calls).len(), 1);
        // And with both back there is nothing to ask.
        both(&mut st, "1.2");
        assert_eq!(installs(&calls), ["install a 4k.ipk"; 2]);
    }

    #[test]
    fn a_picked_variant_is_remembered_even_if_the_others_go_away() {
        let (mut st, calls) = state_with(auto(), &[("a", "1.0")]);
        both(&mut st, "1.1");
        st.act(Action::Uninstall("x".into()));
        st.act(Action::InstallVariant("a".into(), REPO.into(), "4K".into()));
        builds(&mut st, &[(REPO, &[("4K", "1.1")])]);
        finish(&mut st, "x", Step::Uninstall);
        calls.lock().unwrap().push("have a 1.1".into());
        finish(&mut st, "a", Step::Install);
        builds(&mut st, &[(REPO, &[("FHD", "1.2")])]);
        assert_eq!(installs(&calls), ["install a 4k.ipk"]);
    }

    #[test]
    fn an_older_version_is_looked_for_as_the_build_there_is() {
        // Installed, and nobody has said which one.
        let (mut st, _) = state_with(Config::default(), &[("a", "1.0")]);
        both(&mut st, "1.1");
        let b = st.builds_of("a").unwrap();
        assert_eq!((b.wanted, b.names.len()), (None, 2));
        // Known, and the only one its source has now: its releases may have more.
        let (mut st, _) = with_4k();
        builds(&mut st, &[(REPO, &[("4K", "1.0")])]);
        let b = st.builds_of("a").unwrap();
        assert_eq!(b.wanted.as_deref(), Some("4K"));
        assert_eq!(b.names, ["4K"]);
        // An app like most.
        let (mut st, _) = state(Config::default());
        offer(&mut st, "a", "1.0");
        assert!(st.builds_of("a").is_none());
    }

    #[test]
    fn a_queued_update_is_of_the_only_build_there_was() {
        let (mut st, calls) = state_with(Config::default(), &[("a", "1.0")]);
        builds(&mut st, &[(REPO, &[("4K", "1.1")])]);
        st.act(Action::Uninstall("x".into()));
        st.act(Action::Install("a".into()));
        builds(&mut st, &[(REPO, &[("FHD", "1.1")])]);
        finish(&mut st, "x", Step::Uninstall);
        assert!(installs(&calls).is_empty());
    }

    #[test]
    fn a_list_of_installed_apps_that_cannot_be_read_forgets_nothing() {
        let (mut st, calls) = with_4k();
        calls.lock().unwrap().push("gone a".into());
        both(&mut st, "1.0");
        assert_eq!(st.config.variants["a"].name.as_deref(), Some("4K"));
    }

    #[test]
    fn an_older_version_is_recorded_with_the_source_it_was_picked_from() {
        let (mut st, _) = state(Config::default());
        offer(&mut st, "a", "2.0");
        let manifest = st.manifest_from("a", REPO, None).unwrap().manifest;
        st.act(Action::Uninstall("x".into()));
        st.enqueue(Job::InstallOlder {
            id: "a".into(),
            manifest: Box::new(manifest),
            repo: REPO.into(),
            variant: Some("4K".into()),
        });
        answer(&mut st, &[(FORK, "a", "9.0")]);
        finish(&mut st, "x", Step::Uninstall);
        finish(&mut st, "a", Step::Install);
        assert_eq!(st.config.installed_from["a"], REPO);
        assert_eq!(st.config.variants["a"].name.as_deref(), Some("4K"));
    }

    /// A state that finds `answers` (address, body) saved, and nothing else.
    fn state_with_answers(name: &str, config: Config, answers: &[(String, String)]) -> State {
        let dir = std::env::temp_dir().join(format!("homecraft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (mut st, _) = state_with(config, &[]);
        st.http = Http::offline(dir);
        for (url, body) in answers {
            st.http.save_for_test(url, body);
        }
        st
    }

    /// Let the workers answer until `done`.
    fn wait(st: &mut State, done: impl Fn(&State) -> bool) {
        for _ in 0..400 {
            st.pump();
            if done(st) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("it did not happen in two seconds");
    }

    const PROJECT: &str = "https://github.com/o/r";

    fn feed(tags: &[(&str, &str)]) -> (String, String) {
        let entries = tags.iter().map(|(tag, date)| {
            format!(
                r#"<entry><id>x</id><updated>{date}T10:00:00Z</updated>
                <link rel="alternate" type="text/html" href="{PROJECT}/releases/tag/{tag}"/>
                <title>{tag}</title><content type="html">n</content></entry>"#
            )
        });
        let body = format!("<feed>{}</feed>", entries.collect::<String>());
        (format!("{PROJECT}/releases.atom"), body)
    }

    #[test]
    fn the_saved_order_by_date_finds_out_the_dates() {
        let mut config = Config::default();
        config.settings.sort = Some("date".into());
        let answers = [feed(&[("v1.0", "2026-12-01")])];
        let mut st = state_with_answers("dates", config, &answers);
        assert_eq!(st.app.order(), Order::Date);
        answer(&mut st, &[(REPO, "a", "1.0"), (PROJECT, "b", "1.0")]);
        assert!(st.app.reading_dates);
        assert_eq!(st.app.catalog().entries()[0].package.id, "a", "by name");
        wait(&mut st, |st| !st.app.reading_dates);
        assert!(st.app.has_date("b", "1.0"));
        assert_eq!(st.app.catalog().entries()[0].package.id, "b", "by date");
        assert_eq!(st.app.space, Some((5, 9)));

        // Chosen later, it asks then.
        let mut st = state_with_answers("dates2", Config::default(), &answers);
        offer_from(&mut st, PROJECT);
        assert!(!st.app.reading_dates);
        st.act(Action::SetOrder(Order::Date, false));
        wait(&mut st, |st| st.app.has_date("a", "1.0"));
    }

    /// Loaded twice, as at every start: what is known must not keep newer
    /// answers from being asked for.
    #[test]
    fn what_a_source_leaves_out_is_looked_up() {
        const AWESOME: &str = "https://tolgakurtuluss.github.io/awesome-webos/";
        let sha = |c: &str| c.repeat(64);
        let search = |names: &[&str]| {
            let projects: Vec<_> = names
                .iter()
                .filter_map(|n| source::project(&format!("https://github.com/{n}")))
                .collect();
            source::stars_search(&projects)
        };
        let answers = [
            (
                format!("{AWESOME}store.json"),
                r#"{"apps":{"a-4k":{"stars":7,"released":"2026-12-28"}}}"#.to_owned(),
            ),
            (
                format!("{AWESOME}stats.json"),
                r#"{"apps":{"a-4k":66}}"#.into(),
            ),
            (
                search(&["o/B", "o/old"]),
                r#"{"items":[{"full_name":"O/b","stargazers_count":3}]}"#.into(),
            ),
            (
                "https://github.com/o/old".into(),
                "https://github.com/n/new".into(),
            ),
            (
                search(&["n/new"]),
                r#"{"items":[{"full_name":"n/new","stargazers_count":4}]}"#.into(),
            ),
            (format!("length:{}", sha("b")), "2048".into()),
        ];
        let mut st = state_with_answers("figures", Config::default(), &answers);
        let package = |id: &str, repo: &str, more: &str, size: &str| {
            format!(
                r#"{{"id":"{id}","title":"{id}"{more},"manifest":{{"id":"{id}","version":"1",
                "ipkUrl":"https://x.example/{id}.ipk","sourceUrl":"https://github.com/{repo}"{size},
                "ipkHash":{{"sha256":"{}"}}}}}}"#,
                sha(id)
            )
        };
        let load = |st: &mut State, preliminary| {
            let page = r#","fullDescriptionUrl":"apps/a-4k/full_description.html""#;
            let sources = [
                (
                    format!("{AWESOME}apps.json"),
                    package("a", "o/a", page, r#","ipkSize":9"#),
                ),
                (
                    REPO.to_owned(),
                    [
                        package("b", "o/B", "", ""),
                        package("c", "o/old", "", ""),
                        package("d", "o/d", r#","stats":{"stars":1,"downloads":2}"#, ""),
                    ]
                    .join(","),
                ),
            ];
            let repos = sources.map(|(url, packages)| Fetched {
                index: parse_index(format!("[{packages}]").as_bytes(), &url).unwrap(),
                url,
            });
            st.loaded(Loaded {
                repos: repos.into(),
                status: Vec::new(),
                generation: st.generation,
                preliminary,
                rate_limited: false,
            });
        };
        let of = |st: &State, id: &str| {
            let p = &st.app.entry(id).unwrap().package;
            let size = p.manifest.as_ref().unwrap().ipk_size;
            (p.stars, p.downloads, size)
        };
        load(&mut st, false);
        assert_eq!(
            of(&st, "a"),
            (None, None, Some(9)),
            "the list does not wait"
        );
        wait(&mut st, |st| of(st, "b").2.is_some());
        assert_eq!(of(&st, "a"), (Some(7), Some(66), Some(9)));
        assert_eq!(of(&st, "b"), (Some(3), None, Some(2048)));
        assert!(st.app.has_date("a", "1") && !st.app.has_date("b", "1"));
        assert_eq!(of(&st, "c"), (Some(4), None, None), "renamed");
        assert_eq!(of(&st, "d"), (Some(1), Some(2), None), "as its source says");

        let newer = r#"{"apps":{"a-4k":{"stars":8}}}"#;
        st.http
            .save_for_test(&format!("{AWESOME}store.json"), newer);
        load(&mut st, false);
        assert_eq!(of(&st, "a").0, Some(7), "known at once");
        wait(&mut st, |st| of(st, "a").0 == Some(8));
    }

    fn offer_from(st: &mut State, source: &str) {
        answer(st, &[(source, "a", "1.0")]);
    }

    #[test]
    fn the_page_of_an_app_shows_the_pictures_of_its_readme() {
        use homecraft_ui::app::Key;
        let readme = "https://raw.githubusercontent.com/o/r/HEAD/README.md";
        let answers = [(readme.to_owned(), "![](docs/one.png)".to_owned())];
        let mut st = state_with_answers("readme", Config::default(), &answers);
        offer_from(&mut st, PROJECT);
        let shots = |st: &State| st.app.shots(st.app.entry("a").unwrap()).0.len();
        st.pump();
        assert_eq!(shots(&st), 0, "not before its page opens");
        st.app.key(Key::Ok);
        assert_eq!(st.app.detail_id(), Some("a"));
        wait(&mut st, |st| shots(st) == 1);
    }

    /// Nothing says which of the files is which: with the builds left out of the
    /// question, the first one would be installed.
    #[test]
    fn an_older_version_of_an_app_with_variants_is_told_by_its_file() {
        let base = "/o/r/releases/download/v1.0";
        let hash = "a".repeat(64);
        let page = |files: &[&str]| {
            let links = files
                .iter()
                .map(|f| format!(r#"<a href="{base}/{f}">sha256:{hash} "#));
            let url = format!("{PROJECT}/releases/expanded_assets/v1.0");
            vec![(url, links.collect::<String>())]
        };
        let manifest = serde_json::json!({"id": "a", "version": "1.0", "ipkUrl": "a.x_1.0_arm.ipk",
            "ipkHash": {"sha256": hash}});
        let mut answers = page(&["a.x_1.0_arm.ipk", "a.x_1.0_arm-4k.ipk", "a.manifest.json"]);
        let url = format!("https://github.com{base}/a.manifest.json");
        answers.push((url, manifest.to_string()));
        let mut st = state_with_answers("older", Config::default(), &answers);
        builds(&mut st, &[(PROJECT, &[("FHD", "2.0"), ("4K", "2.0")])]);
        st.act(Action::InstallVersion("a".into(), "v1.0".into()));
        wait(&mut st, |st| st.app.error_of("a").is_some());
        assert!(st.app.error_of("a").unwrap().contains("several builds"));
    }

    #[test]
    fn a_repo_cannot_make_the_tv_ask_around_the_house() {
        let p = |url: &str| source::project(url).unwrap();
        let home = p("http://192.0.2.5:3000/me/app");
        assert!(!releases::may_ask(&home, REPO));
        assert!(releases::may_ask(&home, "http://192.0.2.5:3000/me/app"));
        assert!(releases::may_ask(&p(PROJECT), REPO));
    }

    #[test]
    fn other_versions_are_the_ones_this_tv_can_install() {
        use homecraft_ui::app::Key;
        let page = |tag: &str, file: &str| {
            let url = format!("{PROJECT}/releases/expanded_assets/{tag}");
            let body = format!(
                r#"<a href="/o/r/releases/download/{tag}/{file}"><a href="/o/r/archive/{tag}.zip">"#
            );
            (url, body)
        };
        let answers = [
            feed(&[("v2.1", "2026-12-02"), ("v2.0", "2026-12-01")]),
            page("v2.1", "app.tpk"),
            page("v2.0", "a.b_2.0_arm.ipk"),
        ];
        let mut st = state_with_answers("versions", Config::default(), &answers);
        offer_from(&mut st, PROJECT);
        st.app.key(Key::Ok);
        for _ in 0..2 {
            st.app.key(Key::Right);
        }
        let show = st.app.key(Key::Ok).unwrap();
        assert_eq!(show, Action::ShowVersions("a".into()));
        st.act(show);
        for _ in 0..400 {
            st.pump();
            if let Some(a) = st.app.key(Key::Ok) {
                assert_eq!(a, Action::InstallVersion("a".into(), "v2.0".into()));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("no versions");
    }

    const FORK: &str = "https://fork/repo.json";

    #[test]
    fn automatic_updates_never_change_an_apps_source() {
        let (mut st, calls) = state_with(auto(), &[("a", "1.0")]);
        // Two sources, and nothing says which one it came from.
        answer(&mut st, &[(REPO, "a", "1.1"), (FORK, "a", "9.0")]);
        assert!(calls.lock().unwrap().is_empty());
        // Only the fork left: still somebody's guess.
        answer(&mut st, &[(FORK, "a", "9.0")]);
        assert!(calls.lock().unwrap().is_empty());

        // Its version is on offer, so its source is known, and stays known.
        let (mut st, calls) = state_with(auto(), &[("a", "1.0")]);
        answer(&mut st, &[(REPO, "a", "1.0"), (FORK, "a", "9.0")]);
        assert_eq!(st.config.installed_from["a"], REPO);
        answer(&mut st, &[(FORK, "a", "9.0")]);
        assert!(calls.lock().unwrap().is_empty());
        answer(&mut st, &[(REPO, "a", "1.1"), (FORK, "a", "9.0")]);
        assert_eq!(*calls.lock().unwrap(), ["install a"]);
    }

    #[test]
    fn automatic_updates_leave_the_homebrew_channel_alone() {
        let mut config = auto();
        let hbc = HOMEBREW_CHANNEL;
        config.installed_from.insert(hbc.into(), REPO.into());
        let (mut st, calls) = state_with(config, &[(hbc, "0.7.3")]);
        offer(&mut st, hbc, "0.8.0");
        assert_eq!(st.app.update_count(), 1);
        assert!(calls.lock().unwrap().is_empty());
        // Nor can it be uninstalled, nor Homecraft from inside itself.
        st.act(Action::Uninstall(hbc.into()));
        st.act(Action::Uninstall(self_update::APP_ID.into()));
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn homecrafts_own_update_goes_after_everything_queued_later() {
        let (mut st, calls) = state(Config::default());
        let own = self_update::APP_ID;
        answer(&mut st, &[(REPO, own, "99.0"), (FORK, "b", "1.0")]);
        st.act(Action::Uninstall("x".into()));
        st.act(Action::Install(own.into()));
        st.act(Action::Install("b".into()));
        finish(&mut st, "x", Step::Uninstall);
        finish(&mut st, "b", Step::Install);
        let own_call = format!("install {own}");
        assert_eq!(
            *calls.lock().unwrap(),
            ["uninstall x", "install b", own_call.as_str()]
        );
        // The app is about to close: nothing more is taken on.
        st.act(Action::Install("b".into()));
        finish(&mut st, own, Step::Install);
        assert_eq!(calls.lock().unwrap().len(), 3);
    }

    #[test]
    fn the_first_start_shows_the_catalogue_before_the_import() {
        let (mut st, calls) = state(Config::fresh());
        assert_eq!(*calls.lock().unwrap(), ["import"]);
        // Loading already, without waiting for the Homebrew Channel.
        assert_eq!(st.generation, 1);
        offer(&mut st, "a", "1.0");
        assert!(st.app.entry("a").is_some());

        let json = r#"{"repositories":[{"url":"https://mine/repo.json"}]}"#;
        let found = Event::HbcSettings(Ok(Some(json.into())));
        st.events_tx.send(found).unwrap();
        st.pump();
        assert_eq!(st.config.repositories[0].url, "https://mine/repo.json");
        assert_eq!((st.config.hbc_import, st.generation), (None, 2));
    }

    #[test]
    fn a_failed_import_is_tried_again_and_then_given_up() {
        let (mut st, _) = state(Config::fresh());
        for left in [Some(2), Some(1), None] {
            let failed = Event::HbcSettings(Err("no answer".into()));
            st.events_tx.send(failed).unwrap();
            st.pump();
            assert_eq!(st.config.hbc_import, left);
        }
        let (_, calls) = state(st.config.clone());
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn a_source_is_not_recorded_before_the_import() {
        let (mut st, _) = state_with(Config::fresh(), &[("a", "1.0")]);
        offer(&mut st, "a", "1.0");
        assert!(
            st.config.installed_from.is_empty(),
            "its real one may be missing"
        );
    }

    #[test]
    fn old_and_late_answers_are_dropped() {
        let (mut st, _) = state(Config::default());
        let loaded = |generation, preliminary| Loaded {
            repos: Vec::new(),
            status: Vec::new(),
            generation,
            preliminary,
            rate_limited: false,
        };
        offer(&mut st, "a", "1.0");
        st.loaded(loaded(st.generation - 1, false));
        assert!(st.app.entry("a").is_some(), "an older load");
        st.loaded(loaded(st.generation, true));
        assert!(st.app.entry("a").is_some(), "an empty cache");
        st.loaded(loaded(st.generation, false));
        assert!(st.app.entry("a").is_none());
    }

    #[test]
    fn after_a_self_update_homecraft_opens_its_own_page() {
        let (mut st, _) = state(Config {
            last_run_version: Some("0.0.1".into()),
            ..Config::default()
        });
        offer(&mut st, self_update::APP_ID, "9.9.9");
        assert_eq!(st.app.detail_id(), Some(self_update::APP_ID));

        // Not over somebody who is already doing something.
        let (mut st, _) = state(Config {
            last_run_version: Some("0.0.1".into()),
            ..Config::default()
        });
        st.app.key(homecraft_ui::app::Key::Down);
        offer(&mut st, self_update::APP_ID, "9.9.9");
        assert_eq!(st.app.detail_id(), None);
    }

    #[test]
    fn the_phone_page_lives_with_the_panel_and_its_address_needs_a_yes() {
        use homecraft_ui::app::Key;
        use std::io::{Read, Write};
        let (mut st, _) = state(Config::default());
        st.app.open_settings();
        st.app.key(Key::Ok); // the "Add" row
        st.pump();
        let Page::On(c) = &st.page else {
            panic!("the page starts with the panel")
        };
        let url = c.url.clone();
        let host = url[7..].split('/').next().unwrap().to_owned();
        let path = &url[7 + host.len()..];
        let body = "url=https%3A%2F%2Fgithub.com%2Fecklf%2Flg-luma";
        let mut s = std::net::TcpStream::connect(&host).unwrap();
        write!(
            s,
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        s.read_to_string(&mut String::new()).unwrap();

        st.pump(); // the address becomes a question...
        st.pump(); // ...and the page goes away while it is asked
        assert!(matches!(st.page, Page::Off));
        st.app.key(Key::Left); // "Cancel" has the focus
        assert_eq!(
            st.app.key(Key::Ok),
            Some(Action::AddSource("https://github.com/ecklf/lg-luma".into()))
        );
    }
}
