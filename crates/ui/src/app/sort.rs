//! The orders the list can be in: a small panel under the "Sort" button. OK on
//! an order takes it, and OK again turns it round.

use super::widgets::{count_text, size_text};
use super::{Action, App, Ease, Focus, H, Hit, Key, W, release_date};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use homecraft_core::catalog::Entry;
use homecraft_core::order::Order;

#[derive(Default)]
pub(super) struct SortPanel {
    /// 0 closed to 1 open.
    pub t: Ease,
    /// An index into `Order::ALL`.
    pub index: usize,
    /// The button it hangs from.
    pub under: Rect,
}

const PANEL_W: f32 = 520.0;
const ROW_H: f32 = 64.0;
const PAD: f32 = 16.0;
const HINT_H: f32 = 44.0;

impl App {
    pub(super) fn open_sort(&mut self) {
        self.focus = Focus::Sort;
        self.sort.t.to = 1.0;
        let current = Order::ALL.iter().position(|o| *o == self.view.order);
        self.sort.index = current.unwrap_or(0);
    }

    pub(super) fn close_sort(&mut self) {
        self.focus = Focus::Header;
        self.sort.t.to = 0.0;
    }

    pub(super) fn sort_key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Up => self.sort.index = self.sort.index.saturating_sub(1),
            Key::Down => self.sort.index = (self.sort.index + 1).min(Order::ALL.len() - 1),
            Key::Ok => return self.sort_click(self.sort.index),
            Key::Back | Key::Backspace => self.close_sort(),
            _ => {}
        }
        None
    }

    pub(super) fn sort_click(&mut self, i: usize) -> Option<Action> {
        self.sort.index = i;
        let order = *Order::ALL.get(i)?;
        let again = order == self.view.order;
        Some(Action::SetOrder(order, again && !self.view.reversed))
    }

    /// Which end of `order` comes first: "largest first".
    fn direction(&self, order: Order, reversed: bool) -> &str {
        // `get` wants the key to live as long as the text.
        let keys = match order {
            Order::Name => ["sort.name.first", "sort.name.reversed"],
            Order::Installed => ["sort.installed.first", "sort.installed.reversed"],
            Order::Size => ["sort.size.first", "sort.size.reversed"],
            Order::Date => ["sort.date.first", "sort.date.reversed"],
            Order::Downloads | Order::Stars => ["sort.count.first", "sort.count.reversed"],
        };
        self.strings.get(keys[usize::from(reversed)])
    }

    fn order_name(&self, order: Order) -> &str {
        self.strings.get(match order {
            Order::Name => "sort.name",
            Order::Installed => "sort.installed",
            Order::Size => "sort.size",
            Order::Date => "sort.date",
            Order::Downloads => "sort.downloads",
            Order::Stars => "sort.stars",
        })
    }

    /// The header button: "Sort: A–Z", "Sort: size ↓".
    pub(super) fn sort_label(&self) -> String {
        let (order, reversed) = (self.view.order, self.view.reversed);
        let what = match order {
            Order::Name | Order::Installed => self.direction(order, reversed).to_owned(),
            _ => {
                let arrow = if reversed { '↑' } else { '↓' };
                format!("{} {arrow}", self.order_name(order).to_lowercase())
            }
        };
        self.strings.fmt("header.sort", &[("o", &what)])
    }

    /// What `e` is sorted by, for its card. Not by name or installed: the card
    /// says those already.
    pub(super) fn figure_text(&self, e: &Entry) -> Option<String> {
        let date = release_date(&self.release_dates, e);
        let order = self.shown_order();
        let figure = order.figure(e, date)?;
        match order {
            Order::Size => Some(size_text(figure)),
            Order::Date => self.strings.date(date?),
            _ => Some(count_text(figure)),
        }
    }

    pub(super) fn draw_sort(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        let t = self.sort.t.v;
        let fade = |c: Color| c.alpha(t);
        gfx.flush();
        // Light: the list behind shows what each order does.
        let all = Rect::new(0.0, 0.0, W, H);
        gfx.rect(all, 0.0, Color(0.02, 0.03, 0.04, 0.35 * t));
        self.hits.push((all, Hit::Backdrop));
        let under = self.sort.under;
        let panel = Rect::new(
            (under.x + under.w - PANEL_W).max(0.0),
            under.y + under.h + 14.0 - (1.0 - t) * 16.0,
            PANEL_W,
            PAD * 2.0 + ROW_H * Order::ALL.len() as f32 + HINT_H,
        );
        gfx.shadow(panel, 28.0, 50.0, Color(0.0, 0.0, 0.0, 0.55 * t));
        self.pal
            .surface(gfx, panel, 28.0, self.pal.panel_top.alpha(t));
        self.hits.push((panel, Hit::Panel));
        for (i, order) in Order::ALL.into_iter().enumerate() {
            let r = Rect::new(
                panel.x + PAD,
                panel.y + PAD + i as f32 * ROW_H,
                panel.w - PAD * 2.0,
                ROW_H - 6.0,
            );
            let current = order == self.view.order;
            if i == self.sort.index {
                gfx.rect(r, 16.0, fade(self.pal.accent.alpha(0.18)));
            }
            if current {
                let mark = Rect::new(r.x + 8.0, r.y + 15.0, 4.0, r.h - 30.0);
                gfx.rect(mark, 2.0, fade(self.pal.accent));
            }
            let (weight, color) = if current {
                (Weight::Semibold, self.pal.text)
            } else {
                (Weight::Regular, self.pal.body)
            };
            let name = self.order_name(order);
            fonts.draw(gfx, name, r.x + 28.0, r.y + 16.0, 22.0, weight, fade(color));
            let way = self.direction(order, current && self.view.reversed);
            let w = fonts.measure(way, 18.0, Weight::Regular);
            let color = if current {
                self.pal.accent
            } else {
                self.pal.faint
            };
            let x = r.x + r.w - 20.0 - w;
            fonts.draw(gfx, way, x, r.y + 19.0, 18.0, Weight::Regular, fade(color));
            self.hits.push((r, Hit::Sort(i)));
        }
        fonts.draw(
            gfx,
            self.strings.get("sort.hint"),
            panel.x + PAD + 28.0,
            panel.y + panel.h - HINT_H,
            17.0,
            Weight::Regular,
            fade(self.pal.faint),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::updates::HeaderButton;
    use crate::app::{Row, SettingsView};
    use crate::i18n::Strings;
    use homecraft_core::catalog::{Catalog, Filter};
    use homecraft_core::category::CategoryMap;
    use homecraft_core::repo::parse_index;
    use std::collections::HashMap;

    /// "a" is 1 MB, "b" 3 MB, "c" 2 MB and "d" does not say.
    fn app() -> App {
        let package = |id: &str, size: &str| {
            format!(
                r#"{{"id":"{id}","title":"{id}","manifest":{{"id":"{id}","version":"1.0","ipkUrl":"x.ipk",
                "ipkSize":{size},"ipkHash":{{"sha256":"{}"}}}}}}"#,
                "a".repeat(64)
            )
        };
        let json = format!(
            r#"{{"packages":[{},{},{},{}]}}"#,
            package("a", "1048576"),
            package("b", "3145728"),
            package("c", "2097152"),
            package("d", "null")
        );
        let index = parse_index(json.as_bytes(), "https://r/apps.json").unwrap();
        let mut app = App::new(Strings::new("en"));
        app.set_catalog(Catalog::build(
            [("https://r/apps.json", &index)],
            &CategoryMap::default(),
            &HashMap::new(),
            &HashMap::new(),
        ));
        app
    }

    fn ids(app: &App) -> Vec<&str> {
        app.visible()
            .iter()
            .map(|e| e.package.id.as_str())
            .collect()
    }

    fn apply(app: &mut App, action: Option<Action>) {
        let Some(Action::SetOrder(order, reversed)) = action else {
            panic!("{action:?}")
        };
        app.set_settings(SettingsView {
            order,
            reversed,
            ..app.view.clone()
        });
    }

    #[test]
    fn an_order_is_picked_and_turned_round_with_ok() {
        let mut app = app();
        app.grid_index = 2;
        app.key(Key::Up);
        app.header_index = 0;
        assert_eq!(app.key(Key::Ok), None);
        app.key(Key::Down);
        app.key(Key::Down);
        let picked = app.key(Key::Ok);
        apply(&mut app, picked);
        assert_eq!(ids(&app), ["b", "c", "a", "d"], "the largest first");
        assert_eq!(app.grid_index, 0);
        let again = app.key(Key::Ok);
        apply(&mut app, again);
        assert_eq!(ids(&app), ["a", "c", "b", "d"], "no size stays last");
        app.key(Key::Back);
        assert_eq!(app.focus, Focus::Header);
    }

    #[test]
    fn dates_that_arrive_later_do_not_move_the_focus() {
        let mut app = app();
        app.set_settings(SettingsView {
            order: Order::Date,
            ..SettingsView::default()
        });
        assert_eq!(ids(&app), ["a", "b", "c", "d"]);
        app.grid_index = 1;
        let date = |id: &str, d: &str| ((id.to_owned(), "1.0".to_owned()), d.to_owned());
        app.add_release_dates(vec![date("c", "2026-12-01"), date("d", "2025-01-31")]);
        assert_eq!(ids(&app), ["c", "d", "a", "b"]);
        assert_eq!(app.grid_index, 3, "still on b");
        assert!(app.figure_text(app.entry("c").unwrap()).is_some());
    }

    #[test]
    fn new_apps_have_a_row_of_their_own() {
        let mut app = app();
        app.new_since = "2026-12-22".into();
        let date = |id: &str, d: &str| ((id.to_owned(), "1.0".to_owned()), d.to_owned());
        let installed = |r: &Row| matches!(r, Row::Filter(Filter::Installed, _));
        app.sidebar_index = app.rows().iter().position(installed).unwrap();
        app.add_release_dates(vec![date("a", "2026-12-21"), date("b", "2026-12-22")]);
        app.add_release_dates(vec![date("c", "2026-12-28")]);
        let rows = app.rows();
        assert_eq!(rows[2], Row::Filter(Filter::New, 2));
        assert!(installed(&rows[app.sidebar_index]), "the same row");
        app.select_row(2, &rows);
        assert_eq!(ids(&app), ["c", "b"], "the latest first");
        assert!(app.figure_text(app.entry("c").unwrap()).is_some());
        assert!(!app.header_buttons().contains(&HeaderButton::Sort));
        app.query = "a".into();
        assert_eq!(ids(&app), ["a"], "a search looks everywhere");
        // Nothing new any more: back to all of them.
        app.query.clear();
        app.new_since = "2027-01-10".into();
        app.set_catalog(super::tests::app().catalog);
        assert_eq!((app.filter, ids(&app).len()), (Filter::All, 4));
    }
}
