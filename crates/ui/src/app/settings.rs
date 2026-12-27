//! The settings page: where apps come from (sources), how the screen looks
//! (OLED mode, language) and what this is. It replaces the grid while the
//! "Settings" row of the sidebar is selected.
//!
//! The page only shows state and emits `Action`s; the caller changes the
//! config, saves it, refetches and hands back new `SourceView`s.

use super::widgets::toggle;
use super::{
    Action, App, CONTENT_W, CONTENT_X, Ease, Focus, GRID_TOP, H, Hit, Key, SIDEBAR_W, SourceKey, W,
};
use crate::gfx::{Gfx, Rect};
use crate::i18n::LANGUAGES;
use crate::text::{Fonts, Weight};
use crate::theme;
use homecraft_core::order::Order;

/// The page's own state: which row has focus, the URL being typed.
#[derive(Default)]
pub(super) struct SettingsPage {
    pub open: bool,
    pub index: usize,
    /// Focus is on the row's Remove button rather than the row.
    pub remove: bool,
    pub scroll: Ease,
    /// Typing a URL into the "Add" row.
    pub editing: bool,
    pub input: String,
    pub sources: Vec<SourceView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceState {
    Off,
    Loading,
    Ok {
        apps: usize,
    },
    /// Not answering; its saved copy is shown.
    Stale {
        apps: usize,
    },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceView {
    pub key: SourceKey,
    pub title: String,
    pub url: String,
    /// i18n keys: where it came from, and what kind of source it is.
    pub origin: &'static str,
    pub kind: &'static str,
    pub enabled: bool,
    pub state: SourceState,
}

impl SourceView {
    fn removable(&self) -> bool {
        matches!(self.key, SourceKey::User(_))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsView {
    pub oled: bool,
    /// None follows the TV.
    pub language: Option<String>,
    /// A `theme::THEMES` id; None is the default.
    pub theme: Option<String>,
    pub order: Order,
    /// That order the other way round.
    pub reversed: bool,
    /// App ids that go before all others.
    pub pinned: Vec<String>,
    pub auto_update: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Item {
    Header(&'static str),
    Add,
    Source(usize),
    Style,
    Oled,
    Language,
    AutoUpdate,
    About,
}

impl Item {
    fn selectable(self) -> bool {
        !matches!(self, Item::Header(_) | Item::About)
    }

    fn height(self) -> f32 {
        match self {
            Item::Header(_) => 62.0,
            Item::Add => 92.0,
            Item::About => 184.0,
            _ => 104.0,
        }
    }
}

impl App {
    pub fn set_sources(&mut self, sources: Vec<SourceView>) {
        self.settings.sources = sources;
        // A source went away: the row under the focus may be a heading now.
        let items = self.items();
        let index = self.settings.index.min(items.len().saturating_sub(1));
        self.settings.index = (0..=index)
            .rev()
            .find(|i| items[*i].selectable())
            .unwrap_or(index);
        let removable = matches!(items.get(self.settings.index), Some(Item::Source(s))
            if self.settings.sources[*s].removable());
        self.settings.remove &= removable;
    }

    pub fn set_settings(&mut self, view: SettingsView) {
        let theme = theme::by_id(view.theme.as_deref());
        self.pal = theme.palette(view.oled);
        self.look = theme.look;
        if !view.oled {
            self.dim.to = 0.0;
        }
        let sorted = (self.view.order, self.view.reversed) == (view.order, view.reversed);
        self.view = view;
        if !sorted {
            // Another order is asked for to see what comes first.
            self.sort_catalog();
            self.grid_index = 0;
            self.scroll.to = 0.0;
        }
    }

    fn items(&self) -> Vec<Item> {
        let mut v = vec![Item::Header("settings.sources"), Item::Add];
        v.extend((0..self.settings.sources.len()).map(Item::Source));
        v.extend([
            Item::Header("settings.display"),
            Item::Style,
            Item::Oled,
            Item::Language,
            Item::AutoUpdate,
            Item::Header("settings.about"),
            Item::About,
        ]);
        v
    }

    pub(super) fn enter_settings(&mut self) {
        self.settings.open = true;
        self.focus = Focus::Settings;
        self.settings.remove = false;
        let items = self.items();
        if !items
            .get(self.settings.index)
            .is_some_and(|i| i.selectable())
        {
            self.settings.index = items.iter().position(|i| i.selectable()).unwrap_or(0);
        }
    }

    /// Jump straight to the page, as if its sidebar row had been chosen.
    pub fn open_settings(&mut self) {
        self.sidebar_index = self.rows().len() - 1;
        self.enter_settings();
    }

    pub(super) fn settings_key(&mut self, key: Key) -> Option<Action> {
        let items = self.items();
        let item = items.get(self.settings.index).copied();
        match key {
            Key::Up | Key::Down => {
                let mut i = self.settings.index as isize;
                loop {
                    i += if key == Key::Up { -1 } else { 1 };
                    if i < 0 || i as usize >= items.len() {
                        break;
                    }
                    if items[i as usize].selectable() {
                        self.settings.index = i as usize;
                        self.settings.remove = false;
                        break;
                    }
                }
            }
            Key::Right => {
                if let Some(Item::Source(s)) = item
                    && self.settings.sources[s].removable()
                {
                    self.settings.remove = true;
                } else if item == Some(Item::Language) {
                    return Some(self.next_language(1));
                } else if item == Some(Item::Style) {
                    return Some(self.next_theme(1));
                }
            }
            Key::Left if self.settings.remove => self.settings.remove = false,
            Key::Left if item == Some(Item::Language) => return Some(self.next_language(-1)),
            Key::Left if item == Some(Item::Style) => return Some(self.next_theme(-1)),
            Key::Left | Key::Back | Key::Backspace => {
                if self.settings.remove {
                    self.settings.remove = false;
                } else {
                    self.focus = Focus::Sidebar;
                }
            }
            Key::Ok => return self.activate(item?),
        }
        None
    }

    fn activate(&mut self, item: Item) -> Option<Action> {
        match item {
            Item::Add => {
                self.show_add();
                None
            }
            Item::Source(s) => {
                let key = self.settings.sources[s].key.clone();
                if std::mem::take(&mut self.settings.remove) {
                    Some(Action::RemoveSource(key))
                } else {
                    Some(Action::ToggleSource(key))
                }
            }
            Item::Oled => Some(Action::SetOled(!self.view.oled)),
            Item::AutoUpdate => Some(Action::SetAutoUpdate(!self.view.auto_update)),
            Item::Language => Some(self.next_language(1)),
            Item::Style => Some(self.next_theme(1)),
            Item::Header(_) | Item::About => None,
        }
    }

    fn next_theme(&self, step: isize) -> Action {
        let themes = theme::THEMES;
        let cur = themes
            .iter()
            .position(|t| t.id == theme::by_id(self.view.theme.as_deref()).id)
            .unwrap_or(0) as isize;
        let next = (cur + step).rem_euclid(themes.len() as isize) as usize;
        Action::SetTheme(themes[next].id.to_owned())
    }

    fn next_language(&self, step: isize) -> Action {
        // The first choice is to follow the TV.
        let choices: Vec<Option<&str>> = std::iter::once(None)
            .chain(LANGUAGES.iter().map(|l| Some(l.code)))
            .collect();
        let cur = choices
            .iter()
            .position(|l| *l == self.view.language.as_deref())
            .unwrap_or(0) as isize;
        let next = choices[(cur + step).rem_euclid(choices.len() as isize) as usize];
        Action::SetLanguage(next.map(str::to_owned))
    }

    pub(super) fn url_key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Backspace => {
                self.settings.input.pop();
            }
            Key::Ok => {
                self.settings.editing = false;
                let url = std::mem::take(&mut self.settings.input);
                if !url.trim().is_empty() {
                    return Some(Action::AddSource(url.trim().to_owned()));
                }
            }
            Key::Back => {
                self.settings.editing = false;
                self.settings.input.clear();
            }
            _ => {}
        }
        None
    }

    pub(super) fn settings_click(&mut self, i: usize, remove: bool) -> Option<Action> {
        self.leave_fields();
        self.settings.open = true;
        self.focus = Focus::Settings;
        self.settings.index = i;
        self.settings.remove = remove;
        let item = *self.items().get(i)?;
        self.activate(item)
    }

    pub(super) fn settings_wheel(&mut self, dy: f32) {
        let max = self.settings_height() - (H - GRID_TOP - 40.0);
        self.settings.scroll.to = (self.settings.scroll.to - dy * 90.0).clamp(0.0, max.max(0.0));
    }

    fn settings_height(&self) -> f32 {
        self.items().iter().map(|i| i.height()).sum()
    }

    /// The height to keep on screen for the focused row. The last one takes along
    /// what follows it ("About"), which the focus never reaches.
    fn focused_height(&self, items: &[Item]) -> f32 {
        let from = items.get(self.settings.index..).unwrap_or_default();
        let last = !from.iter().skip(1).any(|i| i.selectable());
        let shown = if last { from.len() } else { 1 };
        from.iter().take(shown).map(|i| i.height()).sum()
    }

    pub(super) fn draw_settings(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        let items = self.items();
        let focused_here = self.focus == Focus::Settings;
        // Keep the focused row on screen.
        let top: f32 = items[..self.settings.index.min(items.len())]
            .iter()
            .map(|i| i.height())
            .sum();
        let h = self.focused_height(&items);
        let view_h = H - GRID_TOP - 40.0;
        if focused_here && self.follow {
            let mut to = self.settings.scroll.to;
            if top - to < 0.0 {
                to = (top - 62.0).max(0.0);
            }
            if top + h - to > view_h {
                to = top + h - view_h;
            }
            self.settings.scroll.to = to;
        }

        gfx.set_clip(Some(Rect::new(
            SIDEBAR_W,
            GRID_TOP - 30.0,
            W - SIDEBAR_W,
            H,
        )));
        if focused_here {
            self.draw_ring(gfx, 18.0);
        }
        let mut y = GRID_TOP - self.settings.scroll.v;
        for (i, item) in items.iter().enumerate() {
            let ih = item.height();
            if y + ih < 0.0 || y > H {
                y += ih;
                continue;
            }
            let focused = focused_here && i == self.settings.index;
            let row = Rect::new(CONTENT_X, y, CONTENT_W, ih - 12.0);
            match *item {
                Item::Header(k) => {
                    fonts.draw(
                        gfx,
                        &self.strings.get(k).to_uppercase(),
                        CONTENT_X + 4.0,
                        y + 22.0,
                        16.0,
                        Weight::Semibold,
                        self.pal.faint,
                    );
                }
                Item::Add => self.draw_add(gfx, fonts, row, focused, i),
                Item::Source(s) => self.draw_source(gfx, fonts, row, focused, i, s),
                Item::AutoUpdate => {
                    let on = self.view.auto_update;
                    self.draw_option(
                        gfx,
                        fonts,
                        row,
                        focused,
                        i,
                        "settings.auto_update",
                        "settings.auto_update_hint",
                    );
                    toggle(gfx, &self.pal, row, on);
                }
                Item::Oled => {
                    let on = self.view.oled;
                    self.draw_option(
                        gfx,
                        fonts,
                        row,
                        focused,
                        i,
                        "settings.oled",
                        "settings.oled_hint",
                    );
                    toggle(gfx, &self.pal, row, on);
                }
                Item::Style => {
                    self.draw_option(
                        gfx,
                        fonts,
                        row,
                        focused,
                        i,
                        "settings.style",
                        "settings.style_hint",
                    );
                    let name = theme::by_id(self.view.theme.as_deref()).name;
                    let label = format!("‹  {name}  ›");
                    let w = fonts.measure(&label, 21.0, Weight::Semibold);
                    fonts.draw(
                        gfx,
                        &label,
                        row.x + row.w - w - 32.0,
                        row.y + 32.0,
                        21.0,
                        Weight::Semibold,
                        if focused { self.pal.text } else { self.pal.dim },
                    );
                }
                Item::Language => {
                    self.draw_option(
                        gfx,
                        fonts,
                        row,
                        focused,
                        i,
                        "settings.language",
                        "settings.language_hint",
                    );
                    let chosen = self.view.language.as_deref();
                    let value = LANGUAGES
                        .iter()
                        .find(|l| Some(l.code) == chosen)
                        .map_or(self.strings.get("settings.language_auto"), |l| l.name);
                    let label = format!("‹  {value}  ›");
                    let w = fonts.measure(&label, 21.0, Weight::Semibold);
                    fonts.draw(
                        gfx,
                        &label,
                        row.x + row.w - w - 32.0,
                        row.y + 32.0,
                        21.0,
                        Weight::Semibold,
                        if focused { self.pal.text } else { self.pal.dim },
                    );
                }
                Item::About => {
                    let lines = [
                        format!("Homecraft {}", self.version),
                        self.strings.get("settings.about_text").to_owned(),
                        self.strings.get("settings.about_free").to_owned(),
                        self.strings.get("settings.about_thanks").to_owned(),
                    ];
                    for (k, l) in lines.iter().enumerate() {
                        fonts.draw(
                            gfx,
                            l,
                            CONTENT_X + 4.0,
                            y + 6.0 + k as f32 * 34.0,
                            if k == 0 { 22.0 } else { 19.0 },
                            if k == 0 {
                                Weight::Semibold
                            } else {
                                Weight::Regular
                            },
                            if k == 0 { self.pal.text } else { self.pal.dim },
                        );
                    }
                }
            }
            y += ih;
        }
        gfx.set_clip(None);
    }

    /// Rows scrolled under the header cannot be clicked there.
    fn settings_hit(&mut self, r: Rect, hit: Hit) {
        let shown = Rect::new(SIDEBAR_W, GRID_TOP - 30.0, W - SIDEBAR_W, H);
        self.hits.extend(r.intersect(&shown).map(|r| (r, hit)));
    }

    fn row_bg(&mut self, gfx: &mut Gfx, r: Rect, focused: bool, i: usize) {
        if focused && !self.settings.remove {
            self.ring_target(r);
        }
        self.pal.surface(
            gfx,
            r,
            18.0,
            if focused {
                self.pal.row_focus
            } else {
                self.pal.card
            },
        );
        self.settings_hit(r, Hit::Setting(i));
    }

    fn draw_add(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, r: Rect, focused: bool, i: usize) {
        self.row_bg(gfx, r, focused, i);
        // "+" mark
        let c = Rect::new(r.x + 28.0, r.y + 22.0, 36.0, 36.0);
        gfx.rect(c, 18.0, self.pal.accent.alpha(0.18));
        gfx.rect(
            Rect::new(c.x + 10.0, c.y + 16.5, 16.0, 3.0),
            1.5,
            self.pal.accent,
        );
        gfx.rect(
            Rect::new(c.x + 16.5, c.y + 10.0, 3.0, 16.0),
            1.5,
            self.pal.accent,
        );
        let tx = r.x + 86.0;
        let tw = r.w - 86.0 - 32.0;
        if self.settings.editing {
            let shown =
                fonts.ellipsize_start(&self.settings.input, 21.0, Weight::Regular, tw - 20.0);
            let adv = fonts.draw(
                gfx,
                &shown,
                tx,
                r.y + 28.0,
                21.0,
                Weight::Regular,
                self.pal.text,
            );
            gfx.rect(
                Rect::new(tx + adv + 2.0, r.y + 26.0, 2.0, 28.0),
                1.0,
                self.pal.accent,
            );
        } else {
            fonts.draw(
                gfx,
                self.strings.get("settings.add"),
                tx,
                r.y + 16.0,
                22.0,
                Weight::Semibold,
                self.pal.text,
            );
            fonts.draw(
                gfx,
                &fonts.ellipsize(
                    self.strings.get("settings.add_hint"),
                    17.0,
                    Weight::Regular,
                    tw,
                ),
                tx,
                r.y + 46.0,
                17.0,
                Weight::Regular,
                self.pal.dim,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_option(
        &mut self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        r: Rect,
        focused: bool,
        i: usize,
        title: &str,
        hint: &str,
    ) {
        self.row_bg(gfx, r, focused, i);
        fonts.draw(
            gfx,
            self.strings.get(title),
            r.x + 32.0,
            r.y + 18.0,
            22.0,
            Weight::Semibold,
            self.pal.text,
        );
        let hint = fonts.ellipsize(self.strings.get(hint), 17.0, Weight::Regular, r.w - 360.0);
        fonts.draw(
            gfx,
            &hint,
            r.x + 32.0,
            r.y + 52.0,
            17.0,
            Weight::Regular,
            self.pal.dim,
        );
    }

    fn draw_source(
        &mut self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        r: Rect,
        focused: bool,
        i: usize,
        s: usize,
    ) {
        self.row_bg(gfx, r, focused, i);
        let src = self.settings.sources[s].clone();
        let (dot, state) = match &src.state {
            SourceState::Off => (self.pal.faint, self.strings.get("source.off").to_owned()),
            SourceState::Loading => (self.pal.dim, self.strings.get("source.loading").to_owned()),
            SourceState::Ok { apps: 1 } => {
                (self.pal.good, self.strings.get("source.ok_one").to_owned())
            }
            SourceState::Ok { apps } => (
                self.pal.good,
                self.strings.fmt("source.ok", &[("n", &apps.to_string())]),
            ),
            SourceState::Stale { apps: 1 } => (
                self.pal.warn,
                self.strings.get("source.stale_one").to_owned(),
            ),
            SourceState::Stale { apps } => (
                self.pal.warn,
                self.strings
                    .fmt("source.stale", &[("n", &apps.to_string())]),
            ),
            SourceState::Failed(e) => {
                (self.pal.bad, self.strings.fmt("source.failed", &[("e", e)]))
            }
        };
        gfx.rect(Rect::new(r.x + 30.0, r.y + 28.0, 12.0, 12.0), 6.0, dot);

        // Right side, from the edge inwards: switch, remove button, state.
        let mut right = r.x + r.w - 32.0;
        toggle(gfx, &self.pal, r, src.enabled);
        right -= 64.0 + 24.0;
        if src.removable() {
            // Owned: drawing it needs `self` mutably in between.
            let label = self.strings.get("source.remove").to_owned();
            let w = fonts.measure(&label, 18.0, Weight::Semibold) + 40.0;
            let b = Rect::new(right - w, r.y + (r.h - 44.0) / 2.0, w, 44.0);
            let on = focused && self.settings.remove;
            if on {
                self.ring_target(b);
            }
            gfx.rect(b, 22.0, if on { self.pal.bad } else { self.pal.raised });
            fonts.draw(
                gfx,
                &label,
                b.x + 20.0,
                b.y + 11.0,
                18.0,
                Weight::Semibold,
                if on { self.pal.on_bad } else { self.pal.text },
            );
            self.settings_hit(b, Hit::Remove(i));
        }
        // Same column for every row, removable or not, so the states line up.
        right -=
            fonts.measure(self.strings.get("source.remove"), 18.0, Weight::Semibold) + 40.0 + 24.0;
        let state_w = 380.0;
        let state = fonts.ellipsize(&state, 18.0, Weight::Regular, state_w);
        let sw = fonts.measure(&state, 18.0, Weight::Regular);
        fonts.draw(
            gfx,
            &state,
            right - sw,
            r.y + 34.0,
            18.0,
            Weight::Regular,
            if matches!(src.state, SourceState::Failed(_)) {
                self.pal.bad
            } else {
                self.pal.dim
            },
        );

        let tx = r.x + 62.0;
        let tw = (right - sw - 32.0) - tx;
        let title = fonts.ellipsize(&src.title, 22.0, Weight::Semibold, tw);
        fonts.draw(
            gfx,
            &title,
            tx,
            r.y + 18.0,
            22.0,
            Weight::Semibold,
            if src.enabled {
                self.pal.text
            } else {
                self.pal.dim
            },
        );
        let sub = format!(
            "{} · {} · {}",
            self.strings.get(src.origin),
            self.strings.get(src.kind),
            src.url.trim_start_matches("https://")
        );
        let sub = fonts.ellipsize(&sub, 16.0, Weight::Regular, r.w - 62.0 - 32.0 - 64.0 - 24.0);
        fonts.draw(
            gfx,
            &sub,
            tx,
            r.y + 54.0,
            16.0,
            Weight::Regular,
            self.pal.faint,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Strings;

    #[test]
    fn the_last_option_brings_the_about_section_along() {
        let mut app = App::new(Strings::new("en"));
        app.open_settings();
        let items = app.items();
        assert_eq!(app.focused_height(&items), Item::Add.height());
        for _ in 0..items.len() {
            app.key(Key::Down);
        }
        assert_eq!(items[app.settings.index], Item::AutoUpdate);
        let rest = [Item::AutoUpdate, Item::Header(""), Item::About];
        let shown: f32 = rest.iter().map(|i| i.height()).sum();
        assert_eq!(app.focused_height(&items), shown);
        assert!(shown < H - GRID_TOP - 40.0, "it all fits at once");
    }
}
