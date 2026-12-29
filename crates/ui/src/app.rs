//! The screens, as pure state: input arrives as `Key`s, text or pointer
//! positions, `draw` emits primitives, and whatever has to happen outside
//! (install, launch, change the config) leaves as an `Action`.
//!
//! The remote's keys move the focus and scroll to it. The pointer focuses what
//! it is over, but never scrolls: nothing moves away from under it. Back always
//! goes one level up.
//!
//! This file holds the state and the input. Drawing is split by area:
//! `sidebar`, `grid` (header and cards), `detail`, `settings`, and `widgets`
//! for what several of them share. Colours come from `self.pal`.

mod add;
mod detail;
mod grid;
mod language;
mod settings;
mod sidebar;
mod sort;
mod updates;
mod widgets;

use add::AddPanel;
pub use add::Link;
use detail::VersionList;
pub use homecraft_core::config::SourceKey;
use language::LanguagePanel;
use settings::SettingsPage;
pub use settings::{SettingsView, SourceState, SourceView};
use sort::SortPanel;
use updates::UpdatesPanel;
pub use widgets::{category_key, host, strip_markup};

use crate::gfx::{Color, Gfx, Rect};
use crate::i18n::Strings;
use crate::text::{Fonts, Weight};
use crate::theme::{self, Look, Palette};
use homecraft_core::catalog::{Catalog, Entry, Filter, HOMEBREW_CHANNEL};
use homecraft_core::order::Order;
use homecraft_core::repo::Screenshot;
use std::collections::{HashMap, HashSet};

pub const W: f32 = 1920.0;
pub const H: f32 = 1080.0;

/// With OLED mode on, the screen dims after this long without input.
pub const OLED_DIM_AFTER: f32 = 120.0;

const SIDEBAR_W: f32 = 380.0;
const CONTENT_X: f32 = 440.0;
const CONTENT_W: f32 = 1420.0;
const GRID_TOP: f32 = 170.0;
const COLS: usize = 5;
const GAP: f32 = 28.0;
const CARD_H: f32 = 284.0;
const ROW_H: f32 = CARD_H + GAP;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    Backspace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Install(String),
    Uninstall(String),
    Launch(String),
    /// Install this app from that source (repo URL) instead of the usual one.
    InstallFrom(String, String),
    /// Install one of the builds a source has (app id, repo URL, the variant's
    /// name).
    InstallVariant(String, String, String),
    AddSource(String),
    ToggleSource(SourceKey),
    RemoveSource(SourceKey),
    SetOled(bool),
    SetLanguage(Option<String>),
    /// A `theme::THEMES` id.
    SetTheme(String),
    /// The list order, and whether it goes the other way round.
    SetOrder(Order, bool),
    /// Pin an app to the top of every list, or unpin it.
    TogglePin(String),
    SetAutoUpdate(bool),
    /// List the releases of an app's project, to pick an older version.
    ShowVersions(String),
    /// Install the release tagged so (app id, tag) and keep the app there.
    InstallVersion(String, String),
    /// Let a held app take updates again.
    Unhold(String),
    /// Ask every source again now, skipping the cache's waiting times.
    CheckUpdates,
    /// Update these apps, one after another.
    UpdateAll(Vec<String>),
    /// Back at the top level.
    Exit,
}

/// What the platform side reports about an install or uninstall in flight.
#[derive(Debug, Clone, PartialEq)]
pub struct Op {
    /// 0..1 while downloading; None when the step has no measurable progress.
    pub progress: Option<f32>,
    pub status: String,
}

/// Bytes a text field takes: more than any address needs.
const MAX_INPUT: usize = 2048;

/// Seconds within which a second Back at the top level leaves the app.
const EXIT_WINDOW: f32 = 3.0;

/// Where the UI gets images from, by URL.
pub trait Icons {
    /// The image atlas slot holding the icon. Asks for it when missing.
    fn slot(&mut self, url: &str) -> Option<usize>;
    /// Ask for `url` as the one big picture. With `vet`, one that is too small
    /// for a screenshot, or not wide, counts as failed.
    fn picture(&mut self, _url: &str, _vet: bool) -> Picture {
        Picture::Loading
    }
    /// Have `url` ready for when it is asked for as the picture.
    fn preload(&mut self, _url: &str, _vet: bool) {}
    /// Ask for `url` whole and as large as the screen: its size once it is there.
    fn large(&mut self, _url: &str, _vet: bool) -> Option<(f32, f32)> {
        None
    }
    /// The large one is not needed any more.
    fn close_large(&mut self) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picture {
    Loading,
    /// The picture texture holds it.
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Focus {
    Search,
    Sidebar,
    Grid,
    /// The buttons top right of the app list: updates, check for updates.
    Header,
    /// The list orders, under their button.
    Sort,
    /// The list of languages, over the settings page.
    Language,
    /// The list of pending updates, over the grid.
    Updates,
    Detail,
    Settings,
    /// The "Add a source" panel, over the settings page.
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Search,
    Header(&'static str),
    Filter(Filter, usize),
    /// Pinned to the bottom of the sidebar.
    Settings,
}

/// A value that eases toward its target. Exponential, so it can be retargeted mid-flight.
#[derive(Debug, Clone, Copy, Default)]
struct Ease {
    v: f32,
    to: f32,
}

impl Ease {
    fn step(&mut self, dt: f32, rate: f32) -> bool {
        let d = self.to - self.v;
        if d.abs() < 0.25e-2 {
            // The snap is a change too: the frame at the target must be drawn,
            // or the last one shown is a nearly-finished one (and stays on screen).
            let moved = d != 0.0;
            self.v = self.to;
            return moved;
        }
        self.v += d * (1.0 - (-dt * rate).exp());
        true
    }
}

pub struct App {
    pub strings: Strings,
    /// Shown under the page title: loading state, sources that failed.
    pub status: Option<String>,
    /// Bytes free for apps, and how many there are in all, when known.
    pub space: Option<(u64, u64)>,
    /// Releases of this day (`YYYY-MM-DD`) or later are new.
    pub new_since: String,
    /// Release dates are being read, for the order by date.
    pub reading_dates: bool,
    /// Corner badge, e.g. "Preview" on the desktop build.
    pub badge: Option<String>,
    /// Shown in the About section.
    pub version: String,
    /// Homecraft's own app id: its update is listed first, and installing it
    /// restarts the app.
    pub own_id: String,

    catalog: Catalog,
    filter: Filter,
    /// Search text; while it is not empty it replaces the filter.
    query: String,
    /// The cursor is in the search field.
    editing: bool,
    focus: Focus,
    sidebar_index: usize,
    grid_index: usize,
    /// The focused button of the detail panel.
    button: usize,
    /// The app in the detail panel, kept while the panel animates closed.
    detail: Option<String>,
    scroll: Ease,
    /// Detail panel, 0 closed to 1 open.
    detail_t: Ease,
    /// The focus ring where it is drawn now, and where it is heading.
    ring: Option<Rect>,
    ring_to: Rect,
    ops: HashMap<String, Op>,
    /// Each op's bar as drawn: the fill, eased toward the reported progress,
    /// and 0..1 how far it has turned into the sliding segment of a step
    /// with no measurable progress.
    bars: HashMap<String, (f32, f32)>,
    /// Text and the time it appeared.
    toast: Option<(String, f32)>,
    /// What the pointer can hit in the last frame drawn, topmost last.
    hits: Vec<(Rect, Hit)>,
    /// Seconds since start, for animations.
    now: f32,
    pal: Palette,
    look: Look,
    /// Seconds since the last input, for OLED dimming.
    idle: f32,
    dim: Ease,
    settings: SettingsPage,
    view: SettingsView,
    /// Focused button of the header.
    header_index: usize,
    updates: UpdatesPanel,
    sort: SortPanel,
    language: LanguagePanel,
    add: AddPanel,
    /// A reload is running.
    checking: bool,
    /// When the last network answer arrived, in `now` seconds.
    checked_at: Option<f32>,
    /// `YYYY-MM-DD` of each (app id, version) whose release date is known.
    release_dates: HashMap<(String, String), String>,
    /// When Back was last pressed at the top level, to leave on a second press.
    exit_armed: Option<f32>,
    /// Which of the open app's screenshots is shown. They take turns until
    /// somebody changes them by hand.
    shot: usize,
    shot_by_hand: bool,
    /// The keys are for the screenshots and not for the buttons.
    on_shot: bool,
    /// Since when the picture on screen is this one, by URL. None from the
    /// moment a page opens until its first one is there.
    shot_ready: Option<(String, f32)>,
    /// The first one fades in.
    shot_fade: Ease,
    /// The screenshot fills the screen, and how far it has got, 0 to 1.
    full: bool,
    full_t: Ease,
    /// Pictures from the README of apps whose source has no screenshots.
    readme_shots: HashMap<String, Vec<Screenshot>>,
    /// Screenshots, by URL, that loaded, and those that cannot be shown.
    shots_seen: HashSet<String>,
    shots_failed: HashSet<String>,
    /// The release list over the open detail, while picking an older version.
    versions: Option<VersionList>,
    /// "Uninstall?" is being asked, in place of the open detail's buttons.
    confirming: bool,
    /// Why the last install or uninstall of an app failed, for its page.
    errors: HashMap<String, String>,
    /// Scroll to the focus: the keys moved it last, not the pointer.
    follow: bool,
    /// A key or the pointer was used since the app opened.
    touched: bool,
    /// Part of a wheel notch, in the lists that move by whole ones.
    wheel_rest: f32,
    /// Release notes by (id, version), plain text; absent until the feed answers.
    release_notes: HashMap<(String, String), String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Hit {
    Row(usize),
    Card(usize),
    Button(usize),
    /// A side of the screenshot: the one before it, or the one after.
    Shot(isize),
    /// The screenshot itself: to fill the screen, or to go back.
    ShotFull,
    /// A row of the release list.
    Version(usize),
    Backdrop,
    Setting(usize),
    Remove(usize),
    Header(usize),
    Update(usize),
    Sort(usize),
    Language(usize),
    AddButton(usize),
    /// Inside a panel but on nothing: must not count as the backdrop.
    Panel,
}

impl App {
    pub fn new(strings: Strings) -> Self {
        App {
            strings,
            catalog: Catalog::default(),
            filter: Filter::All,
            focus: Focus::Grid,
            sidebar_index: 1,
            grid_index: 0,
            button: 0,
            detail: None,
            query: String::new(),
            editing: false,
            scroll: Ease::default(),
            detail_t: Ease::default(),
            ring: None,
            ring_to: Rect::default(),
            ops: HashMap::new(),
            bars: HashMap::new(),
            toast: None,
            status: None,
            space: None,
            new_since: String::new(),
            reading_dates: false,
            badge: None,
            hits: Vec::new(),
            now: 0.0,
            pal: theme::THEMES[0].normal,
            look: theme::THEMES[0].look,
            idle: 0.0,
            dim: Ease::default(),
            settings: SettingsPage::default(),
            view: SettingsView::default(),
            header_index: 0,
            updates: UpdatesPanel::default(),
            sort: SortPanel::default(),
            language: LanguagePanel::default(),
            add: AddPanel::default(),
            checking: false,
            checked_at: None,
            release_dates: HashMap::new(),
            release_notes: HashMap::new(),
            shot: 0,
            shot_by_hand: false,
            on_shot: false,
            shot_ready: None,
            shot_fade: Ease::default(),
            full: false,
            full_t: Ease::default(),
            exit_armed: None,
            versions: None,
            readme_shots: HashMap::new(),
            shots_seen: HashSet::new(),
            shots_failed: HashSet::new(),
            confirming: false,
            errors: HashMap::new(),
            follow: true,
            touched: false,
            wheel_rest: 0.0,
            version: String::new(),
            own_id: String::new(),
        }
    }

    /// Replace the catalog, keeping the focused app focused if it is still listed.
    pub fn set_catalog(&mut self, catalog: Catalog) {
        // At the start of a list sorted by a figure, it stays there: figures
        // arrive late and move the cards.
        let at_start = self.grid_index == 0
            && self.focus != Focus::Detail
            && !matches!(self.view.order, Order::Name | Order::Installed);
        let focused = self
            .visible()
            .get(self.grid_index)
            .filter(|_| !at_start)
            .map(|e| e.package.id.clone());
        let row = self.version_row();
        self.catalog = catalog;
        self.sort_entries();
        self.keep_version_row(row);
        let rows = self.rows();
        self.sidebar_index = rows
            .iter()
            .position(|r| matches!(r, Row::Filter(f, _) if *f == self.filter))
            .unwrap_or_else(|| {
                self.filter = Filter::All;
                rows.iter()
                    .position(|r| matches!(r, Row::Filter(Filter::All, _)))
                    .unwrap_or(0)
            });
        // The open app is gone (its source, or it was uninstalled): close its page.
        if self.focus == Focus::Detail
            && self
                .detail
                .as_ref()
                .is_some_and(|id| self.catalog.get(id).is_none())
        {
            self.close_detail();
        }
        let list = self.visible();
        self.grid_index = focused
            .and_then(|id| list.iter().position(|e| e.package.id == id))
            .unwrap_or(0)
            .min(list.len().saturating_sub(1));
    }

    /// A reload started (true) or its network answer arrived (false).
    pub fn set_checking(&mut self, on: bool) {
        self.checking = on;
        if !on {
            self.checked_at = Some(self.now);
        }
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Apps that cannot be uninstalled from here: the one doing the installs,
    /// and this one.
    pub fn is_protected(&self, id: &str) -> bool {
        id == HOMEBREW_CHANNEL || id == self.own_id
    }

    /// Why the last job of an app failed; None forgets it.
    pub fn set_error(&mut self, id: &str, error: Option<String>) {
        match error {
            Some(e) => self.errors.insert(id.to_owned(), e),
            None => self.errors.remove(id),
        };
    }

    pub fn error_of(&self, id: &str) -> Option<&str> {
        self.errors.get(id).map(String::as_str)
    }

    pub fn update_count(&self) -> usize {
        self.catalog.update_count()
    }

    /// Apps with a new version and no install running, with the version each
    /// would get. Homecraft last: installing it closes the app.
    pub fn idle_updates(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = self
            .catalog
            .list(Filter::Updates, "")
            .into_iter()
            .filter(|e| !self.ops.contains_key(&e.package.id))
            .filter_map(|e| Some((e.package.id.clone(), e.available_version()?.to_owned())))
            .collect();
        v.sort_by_key(|(id, _)| *id == self.own_id);
        v
    }

    pub fn set_op(&mut self, id: &str, op: Option<Op>) {
        match op {
            Some(op) => self.ops.insert(id.to_owned(), op),
            None => self.ops.remove(id),
        };
    }

    /// Back with nothing left to close: the first press says how to leave, a
    /// second one within a few seconds leaves.
    fn back_at_root(&mut self) -> Option<Action> {
        if self.exit_armed.is_some_and(|t| self.now - t < EXIT_WINDOW) {
            return Some(Action::Exit);
        }
        self.exit_armed = Some(self.now);
        let text = self.strings.get("exit.again").to_owned();
        self.toast(text);
        None
    }

    pub fn toast(&mut self, text: String) {
        self.toast = Some((text, self.now));
    }

    pub fn title_of(&self, id: &str) -> String {
        self.catalog
            .get(id)
            .map_or_else(|| id.to_owned(), |e| e.package.title.clone())
    }

    /// Pretend nobody touched the remote for `secs` (screenshots of the dimmed screen).
    pub fn add_idle(&mut self, secs: f32) {
        self.idle += secs;
    }

    /// Any input: undim. Returns true if the screen was dimmed, so the caller
    /// can swallow that first key instead of acting on a screen nobody saw.
    fn wake(&mut self) -> bool {
        self.idle = 0.0;
        self.touched = true;
        let was = self.dim.to > 0.0;
        self.dim.to = 0.0;
        was
    }

    fn sort_entries(&mut self) {
        let dates = &self.release_dates;
        self.catalog.sort(self.view.order, self.view.reversed, |e| {
            release_date(dates, e)
        });
    }

    /// Sort again, after the order or a date changed. What had the focus keeps
    /// it, except the first app: the list is then at its start and stays there.
    fn sort_catalog(&mut self) {
        let focused = self
            .visible()
            .get(self.grid_index)
            .map(|e| e.package.id.clone());
        self.sort_entries();
        if self.grid_index > 0 {
            self.grid_index = focused
                .and_then(|id| self.visible().iter().position(|e| e.package.id == id))
                .unwrap_or(0);
        }
    }

    pub fn order(&self) -> Order {
        self.view.order
    }

    pub fn has_date(&self, id: &str, version: &str) -> bool {
        self.release_dates
            .contains_key(&(id.to_owned(), version.to_owned()))
    }

    /// Release dates (`YYYY-MM-DD`) by app id and version.
    pub fn add_release_dates(&mut self, dates: Vec<((String, String), String)>) {
        let focused = self.visible().get(self.grid_index).map(|e| &e.package.id);
        let focused = focused.filter(|_| self.grid_index > 0).cloned();
        self.learn_dates(dates);
        if self.view.order == Order::Date {
            self.sort_entries();
        }
        if let Some(id) = focused {
            let now = self.visible().iter().position(|e| e.package.id == id);
            self.grid_index = now.unwrap_or(0);
        }
    }

    /// The new apps have a row of their own in the sidebar, which may come with
    /// these dates: the row that was selected stays so.
    fn learn_dates(&mut self, dates: Vec<((String, String), String)>) {
        let row = self.rows().get(self.sidebar_index).copied();
        self.release_dates.extend(dates);
        let same = |r: &Row| match (r, row) {
            (Row::Filter(a, _), Some(Row::Filter(b, _))) => *a == b,
            (r, row) => Some(*r) == row,
        };
        if let Some(i) = self.rows().iter().position(same) {
            self.sidebar_index = i;
        }
    }

    /// The apps with a version released lately, the latest first.
    fn new_apps(&self) -> Vec<&Entry> {
        let day = |e: &Entry| release_date(&self.release_dates, e);
        let mut list = self.catalog.list(Filter::New, "");
        list.retain(|e| day(e).is_some_and(|d| d >= self.new_since.as_str()));
        list.sort_by_key(|e| std::cmp::Reverse(day(e)));
        list
    }

    /// Whether the list on screen is that one.
    fn listing_new(&self) -> bool {
        self.filter == Filter::New && self.query.trim().is_empty()
    }

    /// What the cards of the list on screen show: what it is sorted by.
    fn shown_order(&self) -> Order {
        if self.listing_new() {
            Order::Date
        } else {
            self.view.order
        }
    }

    fn visible(&self) -> Vec<&Entry> {
        if self.listing_new() {
            return self.new_apps();
        }
        let mut list = if self.query.trim().is_empty() {
            self.catalog.list(self.filter, "")
        } else {
            self.catalog.list(Filter::All, &self.query)
        };
        // Pinned apps first, in the order they were pinned.
        let pinned = &self.view.pinned;
        list.sort_by_key(|e| {
            pinned
                .iter()
                .position(|p| *p == e.package.id)
                .unwrap_or(usize::MAX)
        });
        list
    }

    fn is_pinned(&self, id: &str) -> bool {
        self.view.pinned.iter().any(|p| p == id)
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Search, Row::Filter(Filter::All, self.catalog.len())];
        let new = self.new_apps().len();
        if new > 0 {
            rows.push(Row::Filter(Filter::New, new));
        }
        rows.push(Row::Header("filter.categories"));
        for (c, n) in self.catalog.categories() {
            rows.push(Row::Filter(Filter::Category(c), n));
        }
        let other = self.catalog.list(Filter::Other, "").len();
        if other > 0 {
            rows.push(Row::Filter(Filter::Other, other));
        }
        rows.push(Row::Header("filter.library"));
        rows.push(Row::Filter(
            Filter::Installed,
            self.catalog.list(Filter::Installed, "").len(),
        ));
        rows.push(Row::Filter(Filter::Updates, self.catalog.update_count()));
        rows.push(Row::Settings);
        rows
    }

    fn filter_title(&self, f: Filter) -> &str {
        self.strings.get(match f {
            Filter::All => "filter.all",
            Filter::New => "filter.new",
            Filter::Category(c) => category_key(c),
            Filter::Other => "filter.other",
            Filter::Installed => "filter.installed",
            Filter::Updates => "filter.updates",
        })
    }

    /// The catalog entry the detail and actions refer to.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.catalog.get(id)
    }

    /// The app whose detail panel is open, if any.
    pub fn detail_id(&self) -> Option<&str> {
        self.detail
            .as_deref()
            .filter(|_| self.focus == Focus::Detail)
    }

    /// The app whose release notes are on screen or about to be: the open
    /// detail, or the focused row of the updates panel.
    pub fn notes_target(&self) -> Option<&str> {
        if let Some(id) = self.detail_id() {
            return Some(id);
        }
        if self.focus == Focus::Updates && self.updates.index > 0 {
            return self.pending_id(self.updates.index - 1);
        }
        None
    }

    /// After an update, open `id`'s page for its notes, unless the person has
    /// already started to do something else.
    pub fn show_whats_new(&mut self, id: &str) {
        if !self.touched {
            self.show_detail(id);
        }
    }

    /// Open `id`'s detail panel, wherever the focus was.
    fn show_detail(&mut self, id: &str) {
        if self.catalog.get(id).is_some() {
            self.leave_fields();
            self.versions = None;
            self.confirming = false;
            // What did not load may load now.
            self.shots_failed.clear();
            self.shot = 0;
            self.shot_by_hand = false;
            self.on_shot = false;
            self.shot_ready = None;
            self.shot_fade = Ease::default();
            self.close_full(true);
            self.detail = Some(id.to_owned());
            self.focus = Focus::Detail;
            self.button = 0;
            self.detail_t.to = 1.0;
        }
    }

    /// The releases of `id`'s project, newest first, as (tag, date), or why not.
    pub fn set_versions(&mut self, id: &str, list: Result<Vec<(String, String)>, String>) {
        if let Some(v) = &mut self.versions
            && v.id == id
            && v.asking.is_none()
        {
            v.items = Some(list);
        }
    }

    /// When `version` of `id` was released (`YYYY-MM-DD`) and its notes.
    pub fn set_release_info(&mut self, id: &str, version: &str, date: String, notes: String) {
        let key = (id.to_owned(), version.to_owned());
        self.learn_dates(vec![(key.clone(), date)]);
        if !notes.is_empty() {
            self.release_notes.insert(key, notes);
        }
    }

    /// The pictures of `id`'s README (their addresses), to show as screenshots.
    pub fn set_readme_pictures(&mut self, id: &str, urls: Vec<String>) {
        let shots = urls
            .into_iter()
            .map(|url| Screenshot { url, caption: None });
        self.readme_shots.insert(id.to_owned(), shots.collect());
    }

    /// The screenshots of `e` that can be shown, and whether they are the
    /// README's: those may turn out to be anything.
    pub fn shots(&self, e: &Entry) -> (Vec<Screenshot>, bool) {
        let own = &e.package.screenshots;
        let readme = self.readme_shots.get(&e.package.id);
        let shots = if own.is_empty() {
            readme.map_or(&[][..], Vec::as_slice)
        } else {
            own
        };
        let shots = shots
            .iter()
            .filter(|s| !self.shots_failed.contains(&s.url))
            .cloned()
            .collect();
        (shots, own.is_empty())
    }

    /// Put the cursor in the search field, wherever the focus was.
    pub fn start_search(&mut self) {
        self.sort.t.to = 0.0;
        self.language.t.to = 0.0;
        self.updates.t.to = 0.0;
        let rows = self.rows();
        self.select_row(0, &rows);
        self.editing = true;
    }

    /// Text from a keyboard. Outside a text field, letters and digits start a
    /// search, as a TV keyboard's shortcut would; on the settings page they do not.
    pub fn text_input(&mut self, text: &str) {
        if self.wake() {
            return;
        }
        let in_field = self.editing || self.settings.editing;
        let starts = !text.is_empty() && text.chars().all(char::is_alphanumeric);
        if !in_field && !self.settings.open && self.focus != Focus::Detail && starts {
            self.start_search();
        }
        if self.settings.editing {
            if self.settings.input.len() < MAX_INPUT {
                self.settings.input.push_str(text);
            }
        } else if self.editing && self.query.len() < MAX_INPUT {
            self.query.push_str(text);
            self.grid_index = 0;
            self.scroll.to = 0.0;
        }
    }

    /// A text field has the cursor. On the TV this is what opens the system
    /// keyboard, and closing the field is what hides it.
    pub fn typing(&self) -> bool {
        self.editing || self.settings.editing
    }

    /// The system keyboard went away by itself (its own Done or Back, or the
    /// app lost focus). The field lets go of the cursor and keeps its text,
    /// so a half-typed URL is still there when the field is opened again.
    pub fn keyboard_closed(&mut self) {
        self.leave_fields();
    }

    /// The focus goes elsewhere: a field must not keep the keys.
    fn leave_fields(&mut self) {
        self.editing = false;
        self.settings.editing = false;
    }

    /// The TV keyboard deletes by asking to remove `length` bytes starting
    /// `offset` bytes from the cursor, which is always at the end of the text.
    pub fn delete_text(&mut self, offset: i32, length: i32) {
        if length <= 0 || !self.typing() {
            return;
        }
        let text = if self.settings.editing {
            &mut self.settings.input
        } else {
            &mut self.query
        };
        let n = text.len() as i64;
        let mut start = (n + i64::from(offset)).clamp(0, n) as usize;
        let mut end = start.saturating_add(length as usize).min(text.len());
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        while !text.is_char_boundary(end) {
            end += 1;
        }
        text.replace_range(start..end, "");
        if self.editing {
            self.grid_index = 0;
            self.scroll.to = 0.0;
        }
    }

    pub fn key(&mut self, key: Key) -> Option<Action> {
        if self.wake() {
            return None;
        }
        self.follow = true;
        if self.settings.editing {
            return self.url_key(key);
        }
        if self.editing {
            self.query_key(key);
            return None;
        }
        match self.focus {
            Focus::Settings => self.settings_key(key),
            Focus::Detail if self.versions.is_some() => self.versions_key(key),
            Focus::Detail => self.detail_key(key),
            Focus::Header => self.header_key(key),
            Focus::Updates => self.updates_key(key),
            Focus::Sort => self.sort_key(key),
            Focus::Language => self.language_key(key),
            Focus::Add => self.add_key(key),
            Focus::Search => self.search_key(key),
            Focus::Sidebar => self.sidebar_key(key),
            Focus::Grid => {
                self.grid_key(key);
                None
            }
        }
    }

    /// With the cursor in the search field.
    fn query_key(&mut self, key: Key) {
        match key {
            Key::Backspace => {
                self.query.pop();
                self.grid_index = 0;
                self.scroll.to = 0.0;
            }
            Key::Ok | Key::Back => self.editing = false,
            Key::Down => {
                self.editing = false;
                self.leave_search();
            }
            _ => {}
        }
    }

    /// On the search row, without the cursor.
    fn search_key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Ok => self.editing = true,
            Key::Down => self.leave_search(),
            Key::Right if !self.visible().is_empty() => self.focus = Focus::Grid,
            Key::Back | Key::Backspace if !self.query.is_empty() => self.query.clear(),
            Key::Back => return self.back_at_root(),
            _ => {}
        }
        None
    }

    /// Down from the search row, to the first one below it.
    fn leave_search(&mut self) {
        self.sidebar_index = 1;
        self.focus = Focus::Sidebar;
    }

    fn sidebar_key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Up | Key::Down => {
                let rows = self.rows();
                let selectable = |i: &usize| !matches!(rows[*i], Row::Header(_));
                let next = if key == Key::Up {
                    (0..self.sidebar_index).rev().find(selectable)
                } else {
                    (self.sidebar_index + 1..rows.len()).find(selectable)
                };
                if let Some(i) = next {
                    self.select_row(i, &rows);
                }
            }
            Key::Right | Key::Ok if self.settings.open => self.enter_settings(),
            Key::Right | Key::Ok if !self.visible().is_empty() => self.focus = Focus::Grid,
            Key::Back => return self.back_at_root(),
            _ => {}
        }
        None
    }

    fn grid_key(&mut self, key: Key) {
        let n = self.visible().len();
        let (row, col) = (self.grid_index / COLS, self.grid_index % COLS);
        match key {
            Key::Left if col == 0 => self.focus = Focus::Sidebar,
            Key::Left => self.grid_index -= 1,
            Key::Right if self.grid_index + 1 < n => self.grid_index += 1,
            Key::Up if row > 0 => self.grid_index -= COLS,
            Key::Up => {
                self.focus = Focus::Header;
                self.header_index = self.header_buttons().len() - 1;
            }
            Key::Down if self.grid_index + COLS < n => self.grid_index += COLS,
            // Last, partial row: Down lands on its last card, like a TV grid should.
            Key::Down if (row + 1) * COLS < n => self.grid_index = n - 1,
            Key::Ok => self.open_detail(),
            Key::Back | Key::Backspace => self.focus = Focus::Sidebar,
            _ => {}
        }
    }

    fn select_row(&mut self, i: usize, rows: &[Row]) {
        self.leave_fields();
        self.sidebar_index = i;
        match rows[i] {
            Row::Search => {
                self.focus = Focus::Search;
                self.settings.open = false;
            }
            Row::Settings => {
                self.focus = Focus::Sidebar;
                self.settings.open = true;
            }
            Row::Filter(f, _) => {
                self.focus = Focus::Sidebar;
                let was_settings = std::mem::replace(&mut self.settings.open, false);
                if f != self.filter || was_settings {
                    self.filter = f;
                    self.query.clear();
                    self.grid_index = 0;
                    self.scroll.to = 0.0;
                }
            }
            Row::Header(_) => {}
        }
    }

    fn open_detail(&mut self) {
        let id = self
            .visible()
            .get(self.grid_index)
            .map(|e| e.package.id.clone());
        if let Some(id) = id {
            self.show_detail(&id);
        }
    }

    fn close_detail(&mut self) {
        self.focus = Focus::Grid;
        self.detail_t.to = 0.0;
        self.versions = None;
        self.confirming = false;
        self.close_full(true);
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) {
        self.wake();
        match self.hit(x, y) {
            Some(Hit::Card(i)) if self.focus != Focus::Detail && !self.typing() => {
                self.follow = false;
                self.grid_index = i;
                self.focus = Focus::Grid;
            }
            Some(Hit::Button(i)) => {
                self.on_shot = false;
                self.button = i;
            }
            Some(Hit::Shot(_) | Hit::ShotFull) if !self.full => self.on_shot = true,
            Some(Hit::Panel) if self.focus == Focus::Detail => self.on_shot = false,
            Some(Hit::Version(i)) => self.pick_version(i),
            Some(Hit::Sort(i)) => self.sort.index = i,
            Some(Hit::Language(i)) => self.language.index = i,
            _ => {}
        }
    }

    fn sidebar_rows_hit(&mut self, i: usize) {
        let rows = self.rows();
        self.select_row(i, &rows);
        match rows[i] {
            Row::Search => self.editing = true,
            Row::Settings => self.enter_settings(),
            _ => {}
        }
    }

    pub fn pointer_click(&mut self, x: f32, y: f32) -> Option<Action> {
        if self.wake() {
            return None;
        }
        self.follow = false;
        match self.hit(x, y)? {
            Hit::Row(i) => {
                self.sidebar_rows_hit(i);
                None
            }
            Hit::Setting(i) => self.settings_click(i, false),
            Hit::Remove(i) => self.settings_click(i, true),
            Hit::Card(i) => {
                self.grid_index = i;
                self.open_detail();
                None
            }
            Hit::Shot(step) => {
                self.change_shot(step);
                None
            }
            Hit::ShotFull => {
                if self.full {
                    self.close_full(false);
                } else {
                    self.open_full();
                }
                None
            }
            Hit::Button(i) => {
                self.on_shot = false;
                self.button = i;
                self.detail_key(Key::Ok)
            }
            Hit::Version(i) => {
                self.pick_version(i);
                self.versions_key(Key::Ok)
            }
            Hit::Backdrop if self.focus == Focus::Add => {
                self.add_backdrop();
                None
            }
            Hit::Backdrop if self.focus == Focus::Sort => {
                self.close_sort();
                None
            }
            Hit::Backdrop if self.focus == Focus::Language => {
                self.close_languages();
                None
            }
            Hit::Backdrop if self.focus == Focus::Updates => {
                self.close_updates();
                None
            }
            Hit::Backdrop => {
                self.close_detail();
                None
            }
            Hit::Panel => None,
            Hit::Header(i) => {
                self.header_index = i;
                self.press_header()
            }
            Hit::Update(i) => self.updates_click(i),
            Hit::Sort(i) => self.sort_click(i),
            Hit::Language(i) => self.language_click(i),
            Hit::AddButton(i) => self.add_click(i),
        }
    }

    /// The wheel turned by `dy` notches, up being positive. Some devices send
    /// many small fractions instead of whole ones.
    pub fn wheel(&mut self, dy: f32) {
        if dy == 0.0 {
            return;
        }
        self.wake();
        self.follow = false;
        if matches!(
            self.focus,
            Focus::Updates | Focus::Detail | Focus::Sort | Focus::Language
        ) {
            // Lists the focus scrolls: one step per whole notch.
            if dy.signum() != self.wheel_rest.signum() {
                self.wheel_rest = 0.0;
            }
            self.wheel_rest += dy;
            let steps = self.wheel_rest.trunc();
            self.wheel_rest -= steps;
            if self.focus == Focus::Detail && self.versions.is_none() {
                if steps != 0.0 {
                    self.change_shot(-steps.signum() as isize);
                }
                return;
            }
            let key = if steps > 0.0 { Key::Up } else { Key::Down };
            for _ in 0..(steps.abs() as usize).min(10) {
                self.key(key);
            }
        } else if self.focus == Focus::Add {
        } else if self.settings.open {
            self.settings_wheel(dy);
        } else {
            self.scroll.to = (self.scroll.to - dy * 90.0).clamp(0.0, self.max_scroll());
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, h)| h.clone())
    }

    /// Advance animations. Returns true while something is still moving.
    pub fn update(&mut self, dt: f32) -> bool {
        self.now += dt;
        self.idle += dt;
        // Timers count real time. An animation after a pause starts from its start.
        let dt = dt.min(0.05);
        // Keep the focused row on screen, with the row above peeking when possible.
        let row = (self.grid_index / COLS) as f32;
        let top = GRID_TOP + row * ROW_H;
        let mut to = self.scroll.to;
        if top - to < GRID_TOP {
            to = (top - GRID_TOP).max(0.0);
        }
        if top + CARD_H - to > H - 60.0 {
            to = top + CARD_H - (H - 60.0);
        }
        if self.focus == Focus::Grid && self.follow {
            self.scroll.to = to.clamp(0.0, self.max_scroll());
        }
        if self.view.oled && self.idle > OLED_DIM_AFTER {
            self.dim.to = 1.0;
        }
        let mut moving = self.scroll.step(dt, 14.0);
        moving |= self.settings.scroll.step(dt, 14.0);
        moving |= self.dim.step(dt, 1.5);
        moving |= self.updates.t.step(dt, 16.0);
        moving |= self.sort.t.step(dt, 16.0);
        moving |= self.language.t.step(dt, 16.0);
        moving |= self.updates.scroll.step(dt, 14.0);
        moving |= self.add.t.step(dt, 16.0);
        moving |= self.shot_fade.step(dt, 8.0);
        moving |= self.full_t.step(dt, 14.0);
        // The large picture is asked for a moment after the small one.
        moving |= self.full && !self.shot_settled();
        if self.detail_t.step(dt, 16.0) {
            moving = true;
        } else if self.detail_t.v == 0.0
            && self.focus != Focus::Detail
            && self.detail.take().is_some()
        {
            // One more frame, without the panel.
            moving = true;
        }
        if let Some(r) = self.ring {
            let next = r.lerp(&self.ring_to, 1.0 - (-dt * 22.0).exp());
            let d = (next.x - self.ring_to.x).abs()
                + (next.y - self.ring_to.y).abs()
                + (next.w - self.ring_to.w).abs();
            self.ring = Some(if d < 0.3 { self.ring_to } else { next });
            moving |= d >= 0.3;
        }
        // The open app's screenshots take turns, five seconds each once loaded.
        let due = matches!(&self.shot_ready, Some((_, t)) if self.now - t > 5.0);
        if due && !self.shot_by_hand && self.open_shots() > 1 {
            self.shot += 1;
            self.shot_ready = self.shot_ready.take().map(|(url, _)| (url, f32::MAX));
            moving = true;
        }
        if let Some((_, t0)) = &self.toast {
            if self.now - t0 > 3.2 {
                self.toast = None;
            }
            moving = true;
        }
        self.bars.retain(|id, _| self.ops.contains_key(id));
        for (id, op) in &self.ops {
            let (fill, slide) = self.bars.entry(id.clone()).or_insert((0.0, 1.0));
            let k = 1.0 - (-dt * 8.0).exp();
            match op.progress {
                Some(p) => {
                    *fill += (p - *fill) * k;
                    *slide -= *slide * k;
                }
                None => *slide += (1.0 - *slide) * k,
            }
        }
        moving || !self.ops.is_empty()
    }

    pub fn draw(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, icons: &mut dyn Icons) {
        self.hits.clear();
        fonts.set_family(self.look.family);
        gfx.gradient(
            Rect::new(0.0, 0.0, W, H),
            0.0,
            self.pal.bg_top,
            self.pal.bg_bottom,
        );
        self.draw_blobs(gfx);
        if self.settings.open {
            self.draw_settings(gfx, fonts);
        } else {
            self.draw_grid(gfx, fonts, icons);
        }
        // The header before the sidebar, so a floating sidebar's shadow falls on
        // the header's cover too and no edge shows between them.
        self.draw_header(gfx, fonts);
        self.draw_sidebar(gfx, fonts);
        if self.detail.is_some() {
            self.draw_detail(gfx, fonts, icons);
        }
        if self.sort.t.v > 0.0 {
            self.draw_sort(gfx, fonts);
        }
        if self.language.t.v > 0.0 {
            self.draw_languages(gfx, fonts);
        }
        if self.updates.t.v > 0.0 {
            self.draw_updates(gfx, fonts, icons);
        }
        if self.add.t.v > 0.0 {
            self.draw_add_panel(gfx, fonts);
        }
        self.draw_full(gfx, fonts, icons);
        self.draw_toast(gfx, fonts);
        if let Some(b) = self.badge.as_ref().filter(|_| self.full_t.v == 0.0) {
            let w = fonts.measure(b, 17.0, Weight::Semibold) + 28.0;
            // In the Settings row, which has room on its right.
            let r = Rect::new(SIDEBAR_W - 40.0 - w, H - 75.0, w, 34.0);
            gfx.rect(r, 17.0, self.pal.accent.alpha(0.18));
            fonts.draw(
                gfx,
                b,
                r.x + 14.0,
                r.y + 7.0,
                17.0,
                Weight::Semibold,
                self.pal.accent,
            );
        }
        if self.dim.v > 0.0 {
            // Leave the content faintly visible so the TV does not look switched off.
            gfx.rect(
                Rect::new(0.0, 0.0, W, H),
                0.0,
                Color(0.0, 0.0, 0.0, 0.85 * self.dim.v),
            );
        }
    }
}

/// `YYYY-MM-DD` of the version `e` offers, when it is known.
fn release_date<'a>(dates: &'a HashMap<(String, String), String>, e: &Entry) -> Option<&'a str> {
    let key = (e.package.id.clone(), e.available_version()?.to_owned());
    dates.get(&key).map(String::as_str)
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;

    fn app() -> App {
        App::new(Strings::new("en"))
    }

    #[test]
    fn search_field_asks_for_the_keyboard_until_closed() {
        let mut a = app();
        assert!(!a.typing());
        a.start_search();
        assert!(a.typing());
        a.text_input("netflix");
        a.keyboard_closed();
        assert!(!a.typing());
        assert_eq!(
            a.query, "netflix",
            "dismissing the keyboard keeps the search"
        );
    }

    #[test]
    fn back_twice_at_the_top_leaves_but_not_once_or_slowly() {
        let mut a = app();
        a.focus = Focus::Sidebar;
        assert_eq!(a.key(Key::Back), None, "the first Back only warns");
        assert!(a.toast.is_some());
        assert_eq!(a.key(Key::Back), Some(Action::Exit));
        // Too late: the warning starts over.
        let mut b = app();
        b.focus = Focus::Sidebar;
        b.key(Key::Back);
        b.now += EXIT_WINDOW + 0.1;
        assert_eq!(b.key(Key::Back), None);
    }

    #[test]
    fn closing_the_detail_draws_a_frame_without_it() {
        // The main loop only draws when update() says something moved. The frame
        // after the panel is gone must be drawn, or its icon stays on screen.
        let mut a = app();
        a.detail = Some("some.app".into());
        a.detail_t = Ease { v: 1.0, to: 1.0 };
        a.focus = Focus::Detail;
        a.close_detail();
        let mut cleared = false;
        for _ in 0..600 {
            let had = a.detail.is_some();
            let moved = a.update(1.0 / 60.0);
            if had && a.detail.is_none() {
                assert!(moved, "removing the panel must ask for a frame");
                cleared = true;
            }
            if !moved {
                break;
            }
        }
        assert!(cleared);
        assert_eq!(a.detail_t.v, 0.0);
    }

    #[test]
    fn an_ease_reports_its_last_snap() {
        let mut e = Ease { v: 0.001, to: 0.0 };
        assert!(e.step(0.016, 16.0), "the snap to the target is a change");
        assert_eq!(e.v, 0.0);
        assert!(!e.step(0.016, 16.0));
    }

    #[test]
    fn ok_in_the_search_field_hides_the_keyboard() {
        let mut a = app();
        a.start_search();
        a.key(Key::Ok);
        assert!(!a.typing());
    }

    #[test]
    fn tv_delete_removes_bytes_before_the_cursor() {
        let mut a = app();
        a.start_search();
        a.text_input("cañón");
        a.delete_text(-1, 1);
        assert_eq!(a.query, "cañó");
        // One byte back is inside "ó": the whole character goes.
        a.delete_text(-1, 1);
        assert_eq!(a.query, "cañ");
        a.delete_text(-10, 10);
        assert_eq!(a.query, "");
        a.keyboard_closed();
        a.query.push('x');
        a.delete_text(-1, 1);
        assert_eq!(a.query, "x", "no field, no delete");
    }

    #[test]
    fn oled_dims_after_two_real_minutes() {
        let mut a = app();
        a.set_settings(SettingsView {
            oled: true,
            ..SettingsView::default()
        });
        // An idle screen wakes up four times a second.
        for _ in 0..4 * 119 {
            a.update(0.25);
        }
        assert_eq!(a.dim.to, 0.0);
        for _ in 0..4 * 2 {
            a.update(0.25);
        }
        assert_eq!(a.dim.to, 1.0);
    }

    #[test]
    fn leaving_a_field_with_the_pointer_gives_up_the_keys() {
        let mut a = app();
        a.open_settings();
        a.settings.editing = true;
        a.text_input("https://half.typed");
        let all = Rect::new(0.0, 0.0, 10.0, 10.0);
        a.hits = vec![(all, Hit::Row(1))];
        a.pointer_click(5.0, 5.0);
        assert!(!a.typing());
        assert_eq!(a.key(Key::Ok), None, "no source is added");
    }

    #[test]
    fn focus_moves_off_a_heading_when_a_source_goes_away() {
        let source = |n: u8| SourceView {
            key: SourceKey::User(format!("u{n}")),
            title: String::new(),
            url: String::new(),
            origin: "origin.user",
            kind: "kind.index",
            enabled: true,
            state: SourceState::Loading,
        };
        let mut a = app();
        a.open_settings();
        a.set_sources(vec![source(1), source(2)]);
        for _ in 0..2 {
            a.key(Key::Down);
        }
        a.key(Key::Right);
        let removed = a.key(Key::Ok);
        assert_eq!(
            removed,
            Some(Action::RemoveSource(SourceKey::User("u2".into())))
        );
        a.set_sources(vec![source(1)]);
        let toggled = a.key(Key::Ok);
        assert_eq!(
            toggled,
            Some(Action::ToggleSource(SourceKey::User("u1".into())))
        );
    }
}
