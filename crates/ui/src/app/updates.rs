//! Updates, top right of the app list: "N updates", which opens a panel to
//! update apps one by one or all at once, and "Check for updates", which asks
//! every source again.

use super::widgets::{draw_icon, host};
use super::{Action, App, CONTENT_W, CONTENT_X, Ease, Focus, H, Hit, Icons, Key, W};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use homecraft_core::catalog::{Entry, Filter};

#[derive(Default)]
pub(super) struct UpdatesPanel {
    /// 0 closed to 1 open.
    pub t: Ease,
    /// 0 is "Update all", then one per app.
    pub index: usize,
    pub scroll: Ease,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum HeaderButton {
    Sort,
    Updates(usize),
    Check,
}

const PANEL: Rect = Rect::new(330.0, 110.0, 1260.0, 860.0);
const ROWS_TOP: f32 = 200.0;
const ROW_H: f32 = 104.0;
/// The box under the list with the focused update's release notes.
const NOTES_H: f32 = 200.0;

impl App {
    pub(super) fn header_buttons(&self) -> Vec<HeaderButton> {
        let n = self.catalog.update_count();
        // The new apps have an order of their own.
        let mut v = Vec::new();
        if !self.listing_new() {
            v.push(HeaderButton::Sort);
        }
        if n > 0 {
            v.push(HeaderButton::Updates(n));
        }
        v.push(HeaderButton::Check);
        v
    }

    pub(super) fn header_key(&mut self, key: Key) -> Option<Action> {
        let last = self.header_buttons().len() - 1;
        match key {
            Key::Ok => return self.press_header(),
            Key::Right => self.header_index = (self.header_index + 1).min(last),
            Key::Left if self.header_index > 0 => self.header_index -= 1,
            Key::Left => self.focus = Focus::Search,
            Key::Down | Key::Back | Key::Backspace if !self.visible().is_empty() => {
                self.focus = Focus::Grid;
            }
            Key::Back | Key::Backspace => self.focus = Focus::Sidebar,
            _ => {}
        }
        None
    }

    pub(super) fn press_header(&mut self) -> Option<Action> {
        self.leave_fields();
        let buttons = self.header_buttons();
        match buttons.get(self.header_index.min(buttons.len() - 1))? {
            HeaderButton::Updates(_) => {
                self.focus = Focus::Updates;
                self.updates.index = 0;
                self.updates.t.to = 1.0;
                None
            }
            HeaderButton::Check => (!self.checking).then_some(Action::CheckUpdates),
            HeaderButton::Sort => {
                self.open_sort();
                None
            }
        }
    }

    /// The id of the `k`-th pending update, as the panel lists them.
    pub(super) fn pending_id(&self, k: usize) -> Option<&str> {
        self.pending().get(k).map(|e| e.package.id.as_str())
    }

    /// By name whatever the order of the app list, but Homecraft first: it is
    /// the update that matters most.
    fn pending(&self) -> Vec<&Entry> {
        let mut v = self.catalog.list(Filter::Updates, "");
        v.sort_by_cached_key(|e| (e.package.id != self.own_id, e.package.title.to_lowercase()));
        v
    }

    pub(super) fn close_updates(&mut self) {
        self.focus = Focus::Header;
        self.updates.t.to = 0.0;
    }

    pub(super) fn updates_key(&mut self, key: Key) -> Option<Action> {
        let last = self.pending().len();
        match key {
            Key::Up => self.updates.index = self.updates.index.saturating_sub(1),
            Key::Down => self.updates.index = (self.updates.index + 1).min(last),
            Key::Ok => return self.update_selected(),
            Key::Back | Key::Backspace => self.close_updates(),
            _ => {}
        }
        None
    }

    pub(super) fn updates_click(&mut self, i: usize) -> Option<Action> {
        self.updates.index = i;
        self.update_selected()
    }

    fn update_selected(&mut self) -> Option<Action> {
        let idle = |e: &&Entry| !self.ops.contains_key(&e.package.id);
        let id = |e: &Entry| e.package.id.clone();
        let pending = self.pending();
        let ask = match self.updates.index {
            0 => {
                let (ask, known): (Vec<&Entry>, Vec<&Entry>) = pending
                    .into_iter()
                    .filter(idle)
                    .partition(|e| e.variant_unknown);
                if !known.is_empty() {
                    return Some(Action::UpdateAll(known.into_iter().map(id).collect()));
                }
                id(ask.first()?)
            }
            i => {
                let e = pending.get(i - 1).copied().filter(idle)?;
                if !e.variant_unknown {
                    return Some(Action::Install(id(e)));
                }
                id(e)
            }
        };
        // Which build it is has to be said first, on its page.
        self.close_updates();
        self.show_detail(&ask);
        if let Some(repo) = self.entry(&ask).map(|e| e.repo.clone()) {
            self.ask_variant(&ask, repo);
        }
        None
    }

    /// Right-aligned, on the title's line; hidden on the settings page.
    pub(super) fn draw_header_buttons(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        if self.settings.open {
            return;
        }
        let buttons = self.header_buttons();
        self.header_index = self.header_index.min(buttons.len() - 1);
        if self.focus == Focus::Header {
            self.draw_ring(gfx, 35.0);
        }
        let mut right = CONTENT_X + CONTENT_W;
        for (i, b) in buttons.iter().enumerate().rev() {
            let s = &self.strings;
            let label = match *b {
                HeaderButton::Updates(1) => s.get("header.updates_one").to_owned(),
                HeaderButton::Updates(n) => s.fmt("header.updates", &[("n", &n.to_string())]),
                HeaderButton::Check if self.checking => s.get("header.checking").to_owned(),
                HeaderButton::Check => s.get("header.check").to_owned(),
                HeaderButton::Sort => self.sort_label(),
            };
            // Large enough to read from the sofa.
            let w = fonts.measure(&label, 22.0, Weight::Semibold) + 60.0;
            let r = Rect::new(right - w, 46.0, w, 62.0);
            right -= w + 16.0;
            if *b == HeaderButton::Sort {
                self.sort.under = r;
            }
            let focused = self.focus == Focus::Header && i == self.header_index;
            let primary = matches!(b, HeaderButton::Updates(_));
            let (bg, fg) = self.pal.button(focused, primary);
            if focused {
                self.ring_target(r);
            }
            self.pal.surface(gfx, r, 31.0, bg);
            fonts.draw(
                gfx,
                &label,
                r.x + 30.0,
                r.y + 18.0,
                22.0,
                Weight::Semibold,
                fg,
            );
            self.hits.push((r, Hit::Header(i)));
        }
        let when = self.checked_text();
        let w = fonts.measure(&when, 17.0, Weight::Regular);
        fonts.draw(
            gfx,
            &when,
            CONTENT_X + CONTENT_W - w,
            118.0,
            17.0,
            Weight::Regular,
            self.pal.faint,
        );
    }

    /// "Checked 3 min ago", for under the button.
    fn checked_text(&self) -> String {
        let s = &self.strings;
        let Some(at) = self.checked_at.filter(|_| !self.checking) else {
            return String::new();
        };
        let mins = ((self.now - at) / 60.0) as u32;
        let ago = match mins {
            0 => s.get("time.now").to_owned(),
            1..60 => s.fmt("time.minutes", &[("n", &mins.to_string())]),
            _ => s.fmt("time.hours", &[("n", &(mins / 60).to_string())]),
        };
        s.fmt("header.checked", &[("t", &ago)])
    }

    pub(super) fn draw_updates(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, icons: &mut dyn Icons) {
        let t = self.updates.t.v;
        let fade = |c: Color| c.alpha(t);
        let list: Vec<Entry> = self.pending().into_iter().cloned().collect();
        self.updates.index = self.updates.index.min(list.len());

        gfx.flush();
        gfx.rect(
            Rect::new(0.0, 0.0, W, H),
            0.0,
            Color(0.02, 0.03, 0.04, 0.78 * t),
        );
        self.hits.push((Rect::new(0.0, 0.0, W, H), Hit::Backdrop));
        let panel = Rect::new(PANEL.x, PANEL.y + (1.0 - t) * 40.0, PANEL.w, PANEL.h);
        gfx.shadow(panel, 36.0, 60.0, Color(0.0, 0.0, 0.0, 0.55 * t));
        self.pal
            .surface(gfx, panel, 32.0, self.pal.panel_top.alpha(t));
        self.hits.push((panel, Hit::Panel));

        let s = &self.strings;
        let title = s.get("filter.updates").to_owned();
        let sub = match list.len() {
            0 => s.get("check.none").to_owned(),
            1 => s.get("updates.one").to_owned(),
            n => s.fmt("updates.some", &[("n", &n.to_string())]),
        };
        let x = panel.x + 56.0;
        fonts.draw(
            gfx,
            &title,
            x,
            panel.y + 48.0,
            40.0,
            Weight::Semibold,
            fade(self.pal.text),
        );
        fonts.draw(
            gfx,
            &sub,
            x,
            panel.y + 104.0,
            20.0,
            Weight::Regular,
            fade(self.pal.dim),
        );
        let focused_here = self.focus == Focus::Updates;
        if focused_here {
            self.draw_ring(gfx, 28.0);
        }

        if !list.is_empty() {
            let label = self.strings.get("updates.all").to_owned();
            let w = fonts.measure(&label, 20.0, Weight::Semibold) + 56.0;
            let r = Rect::new(panel.x + panel.w - 56.0 - w, panel.y + 52.0, w, 56.0);
            let focused = focused_here && self.updates.index == 0;
            if focused {
                self.ring_target(r);
            }
            let (bg, fg) = self.pal.button(focused, true);
            self.pal.surface(gfx, r, 28.0, fade(bg));
            fonts.draw(
                gfx,
                &label,
                r.x + 28.0,
                r.y + 16.0,
                20.0,
                Weight::Semibold,
                fade(fg),
            );
            self.hits.push((r, Hit::Update(0)));
        }

        // Keep the focused row in view, above the notes box.
        let view = Rect::new(
            panel.x,
            panel.y + ROWS_TOP - 8.0,
            panel.w,
            panel.h - ROWS_TOP - 24.0 - NOTES_H,
        );
        let row_top = (self.updates.index.max(1) - 1) as f32 * ROW_H;
        let mut to = self.updates.scroll.to;
        to = to.min(row_top).max(row_top + ROW_H - view.h + 16.0);
        self.updates.scroll.to = to.max(0.0);

        gfx.set_clip(Some(view));
        let mut rings = None;
        for (k, e) in list.iter().enumerate() {
            let r = Rect::new(
                x,
                panel.y + ROWS_TOP + k as f32 * ROW_H - self.updates.scroll.v,
                panel.w - 112.0,
                ROW_H - 12.0,
            );
            if r.y + r.h < view.y || r.y > view.y + view.h {
                continue;
            }
            let focused = focused_here && self.updates.index == k + 1;
            if focused {
                rings = Some(r);
            }
            self.draw_update_row(gfx, fonts, icons, e, r, focused, t);
            self.hits.push((r, Hit::Update(k + 1)));
        }
        gfx.set_clip(None);
        if let Some(r) = rings {
            self.ring_target(r);
        }
        if !list.is_empty() {
            self.draw_update_notes(gfx, fonts, panel, t);
        }
    }

    /// What the focused update brings, from its project's releases feed.
    fn draw_update_notes(&self, gfx: &mut Gfx, fonts: &mut Fonts, panel: Rect, t: f32) {
        let fade = |c: Color| c.alpha(t);
        let x = panel.x + 56.0;
        let w = panel.w - 112.0;
        let top = panel.y + panel.h - NOTES_H;
        gfx.rect(
            Rect::new(x, top - 12.0, w, 1.0),
            0.0,
            fade(self.pal.divider),
        );
        let Some(e) = (self.focus == Focus::Updates && self.updates.index > 0)
            .then(|| self.pending().get(self.updates.index - 1).copied())
            .flatten()
        else {
            fonts.draw(
                gfx,
                self.strings.get("updates.notes_hint"),
                x,
                top + 8.0,
                18.0,
                Weight::Regular,
                fade(self.pal.faint),
            );
            return;
        };
        let v = e.available_version().unwrap_or("");
        let title = self
            .strings
            .upper(&self.strings.fmt("detail.notes", &[("v", v)]));
        fonts.draw(
            gfx,
            &title,
            x,
            top + 8.0,
            16.0,
            Weight::Semibold,
            fade(self.pal.faint),
        );
        let notes = self
            .release_notes
            .get(&(e.package.id.clone(), v.to_owned()));
        let text = notes.map_or_else(
            || self.strings.get("updates.notes_none").to_owned(),
            |n| n.clone(),
        );
        let lines = ((NOTES_H - 60.0) / 28.0).floor() as usize;
        for (k, line) in fonts
            .wrap(&text, 19.0, Weight::Regular, w, lines)
            .iter()
            .enumerate()
        {
            fonts.draw(
                gfx,
                line,
                x,
                top + 40.0 + k as f32 * 28.0,
                19.0,
                Weight::Regular,
                fade(self.pal.dim),
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_update_row(
        &self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        icons: &mut dyn Icons,
        e: &Entry,
        r: Rect,
        focused: bool,
        t: f32,
    ) {
        let fade = |c: Color| c.alpha(t);
        let bg = if focused {
            self.pal.row_focus
        } else {
            self.pal.card
        };
        self.pal.surface(gfx, r, 18.0, fade(bg));
        draw_icon(
            gfx,
            fonts,
            icons,
            e,
            Rect::new(r.x + 16.0, r.y + 14.0, 64.0, 64.0),
            16.0,
            &self.pal,
            t,
        );
        let tx = r.x + 104.0;
        let title = fonts.ellipsize(&e.package.title, 23.0, Weight::Semibold, r.w - 520.0);
        fonts.draw(
            gfx,
            &title,
            tx,
            r.y + 18.0,
            23.0,
            Weight::Semibold,
            fade(self.pal.text),
        );
        let versions = format!(
            "{} → {}  ·  {}",
            e.installed.as_deref().unwrap_or("?"),
            e.available_version().unwrap_or("?"),
            if e.package.id == self.own_id {
                self.strings.get("updates.restarts").to_owned()
            } else {
                self.strings.fmt("detail.from", &[("host", host(&e.repo))])
            },
        );
        fonts.draw(
            gfx,
            &versions,
            tx,
            r.y + 54.0,
            18.0,
            Weight::Regular,
            fade(self.pal.dim),
        );

        let right = r.x + r.w - 24.0;
        if let Some(op) = self.ops.get(&e.package.id) {
            let w = 300.0;
            fonts.draw(
                gfx,
                &op.status,
                right - w,
                r.y + 20.0,
                17.0,
                Weight::Semibold,
                fade(self.pal.text),
            );
            let bar = Rect::new(right - w, r.y + 56.0, w, 8.0);
            self.progress_bar(gfx, bar, &e.package.id, t);
        } else {
            let label = self.strings.get("detail.update");
            let w = fonts.measure(label, 19.0, Weight::Semibold) + 48.0;
            let b = Rect::new(right - w, r.y + (r.h - 48.0) / 2.0, w, 48.0);
            let (bg, fg) = self.pal.button(focused, false);
            self.pal.surface(gfx, b, 24.0, fade(bg));
            fonts.draw(
                gfx,
                label,
                b.x + 24.0,
                b.y + 13.0,
                19.0,
                Weight::Semibold,
                fade(fg),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::Key;
    use super::*;
    use crate::i18n::Strings;
    use homecraft_core::catalog::Catalog;
    use homecraft_core::category::CategoryMap;
    use homecraft_core::repo::parse_index;
    use std::collections::HashMap;

    fn app_with_updates() -> App {
        let manifest = |id: &str, v: &str| {
            format!(
                r#"{{"id":"{id}","title":"{id}","manifest":{{"id":"{id}","version":"{v}","ipkUrl":"x.ipk",
                "ipkHash":{{"sha256":"{}"}}}}}}"#,
                "a".repeat(64)
            )
        };
        let json = format!(
            r#"{{"packages":[{},{},{},{}]}}"#,
            manifest("a.one", "2.0"),
            manifest("b.two", "3.0"),
            manifest("c.same", "1.0"),
            manifest("z.self", "0.2.0")
        );
        let index = parse_index(json.as_bytes(), "https://r/apps.json").unwrap();
        let installed = HashMap::from([
            ("a.one".to_owned(), "1.0".to_owned()),
            ("b.two".to_owned(), "1.0".to_owned()),
            ("c.same".to_owned(), "1.0".to_owned()),
            ("z.self".to_owned(), "0.1.0".to_owned()),
        ]);
        let catalog = Catalog::build(
            [("https://r/apps.json", &index)],
            &CategoryMap::default(),
            &installed,
            &HashMap::new(),
        );
        let mut app = App::new(Strings::new("en"));
        app.own_id = "z.self".into();
        app.set_catalog(catalog);
        app
    }

    #[test]
    fn update_all_from_the_header_with_the_remote() {
        let mut app = app_with_updates();
        // Grid → header (lands on "Check for updates") → "3 updates" → panel.
        assert_eq!(app.key(Key::Up), None);
        assert_eq!(app.key(Key::Ok), Some(Action::CheckUpdates));
        app.key(Key::Left);
        assert_eq!(app.key(Key::Ok), None);
        assert_eq!(app.focus, Focus::Updates);
        // Homecraft is listed first; the state installs it last.
        assert_eq!(
            app.key(Key::Ok),
            Some(Action::UpdateAll(vec![
                "z.self".into(),
                "a.one".into(),
                "b.two".into()
            ]))
        );
        // One row at a time, and Back closes the panel.
        app.key(Key::Down);
        assert_eq!(app.key(Key::Ok), Some(Action::Install("z.self".into())));
        app.key(Key::Down);
        app.key(Key::Down);
        assert_eq!(app.key(Key::Ok), Some(Action::Install("b.two".into())));
        app.key(Key::Back);
        assert_eq!(app.focus, Focus::Header);
    }

    #[test]
    fn the_wheel_moves_one_row_per_notch() {
        let mut app = app_with_updates();
        app.focus = Focus::Updates;
        for _ in 0..3 {
            app.wheel(-0.25);
        }
        assert_eq!(app.updates.index, 0, "not a whole notch yet");
        app.wheel(-0.25);
        assert_eq!(app.updates.index, 1);
        app.wheel(0.0);
        assert_eq!(app.updates.index, 1);
        app.wheel(-2.0);
        assert_eq!(app.updates.index, 3);
        app.wheel(1.0);
        assert_eq!(app.updates.index, 2);
    }
}
