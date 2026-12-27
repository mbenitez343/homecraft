//! The page header and the grid of app cards.

use super::widgets::{draw_icon, pill, size_text, strip_markup};
use super::{
    App, CARD_H, COLS, CONTENT_W, CONTENT_X, Focus, GAP, GRID_TOP, H, Hit, Icons, ROW_H, SIDEBAR_W,
    W,
};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use homecraft_core::catalog::{Entry, Filter};
use homecraft_core::order::Order;
use homecraft_core::repo::RootRequired;

/// What goes before a figure on a card, to tell what it is.
enum Mark {
    None,
    Star,
    Download,
    Disk,
}

impl App {
    pub(super) fn max_scroll(&self) -> f32 {
        let rows = self.visible().len().div_ceil(COLS) as f32;
        (GRID_TOP + rows * ROW_H + 40.0 - H).max(0.0)
    }

    fn card_rect(i: usize, scroll: f32) -> Rect {
        let w = (CONTENT_W - GAP * (COLS as f32 - 1.0)) / COLS as f32;
        let (row, col) = (i / COLS, i % COLS);
        Rect::new(
            CONTENT_X + col as f32 * (w + GAP),
            GRID_TOP + row as f32 * ROW_H - scroll,
            w,
            CARD_H,
        )
    }

    pub(super) fn draw_header(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        // The header sits over scrolled cards: solid background down to just
        // above the grid, then a short fade. Colours follow the page gradient.
        let pal = self.pal;
        let bg_at = |y: f32| pal.bg_top.mix(pal.bg_bottom, y / H);
        let solid = GRID_TOP - 36.0;
        if self.has_blobs() {
            // Nothing sits under the header until the grid scrolls, and a cover
            // would show as a box against the sidebar's and the cards' shadows.
            // Scrolled, a fade would be a dark stripe over the blobs: cover the
            // whole header with background and blobs instead.
            let scrolled = if self.settings.open {
                self.settings.scroll.v
            } else {
                self.scroll.v
            };
            if scrolled > 0.5 {
                let band = Rect::new(SIDEBAR_W, 0.0, W - SIDEBAR_W, GRID_TOP - 20.0);
                gfx.gradient(band, 0.0, bg_at(0.0), bg_at(band.h));
                gfx.set_clip(Some(band));
                self.draw_blobs(gfx);
                // Then fade out over the cards in thin strips, blobs included, so
                // the cover has no edge.
                const STRIPS: usize = 8;
                const STRIP: f32 = 4.0;
                for k in 0..STRIPS {
                    let a = 1.0 - (k as f32 + 0.5) / STRIPS as f32;
                    let strip = Rect::new(band.x, band.h + k as f32 * STRIP, band.w, STRIP);
                    gfx.set_clip(Some(strip));
                    gfx.rect(strip, 0.0, bg_at(strip.y).alpha(a));
                    self.draw_blobs_alpha(gfx, a);
                }
                gfx.set_clip(None);
            }
        } else {
            gfx.gradient(
                Rect::new(SIDEBAR_W, 0.0, W - SIDEBAR_W, solid),
                0.0,
                bg_at(0.0),
                bg_at(solid),
            );
            gfx.gradient(
                Rect::new(SIDEBAR_W, solid, W - SIDEBAR_W, 36.0),
                0.0,
                bg_at(solid),
                bg_at(GRID_TOP).alpha(0.0),
            );
        }
        let title = if self.settings.open {
            self.strings.get("settings.title").to_owned()
        } else if !self.query.trim().is_empty() {
            self.strings
                .fmt("search.results", &[("q", self.query.trim())])
        } else {
            self.filter_title(self.filter).to_owned()
        };
        // Up to the buttons, which were there in the last frame, and the count.
        let buttons = self.sort.under;
        let title = if self.settings.open || buttons.w == 0.0 {
            title
        } else {
            let room = buttons.x - CONTENT_X - 90.0;
            fonts.ellipsize(&title, 46.0, Weight::Semibold, room)
        };
        let adv = fonts.draw(
            gfx,
            &title,
            CONTENT_X,
            54.0,
            46.0,
            Weight::Semibold,
            self.pal.text,
        );
        let n = if self.settings.open {
            String::new()
        } else {
            self.visible().len().to_string()
        };
        fonts.draw(
            gfx,
            &n,
            CONTENT_X + adv + 18.0,
            70.0,
            26.0,
            Weight::Regular,
            self.pal.faint,
        );
        let line = self.header_line();
        if !line.is_empty() {
            fonts.draw(
                gfx,
                &line,
                CONTENT_X,
                112.0,
                19.0,
                Weight::Regular,
                self.pal.dim,
            );
        }
        self.draw_header_buttons(gfx, fonts);
    }

    /// Under the title: the room left, on the installed apps, and what is loading
    /// or failing.
    fn header_line(&self) -> String {
        let installed = self.filter == Filter::Installed && self.query.trim().is_empty();
        let free = self
            .space
            .filter(|_| installed && !self.settings.open)
            .map(|(free, all)| {
                let (free, all) = (size_text(free), size_text(all));
                self.strings
                    .fmt("header.free", &[("s", &free), ("t", &all)])
            });
        let dates = (self.reading_dates && self.view.order == Order::Date)
            .then(|| self.strings.get("header.reading_dates").to_owned());
        [free, self.status.clone(), dates]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ")
    }

    pub(super) fn draw_grid(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, icons: &mut dyn Icons) {
        let list = self.visible();
        if list.is_empty() {
            let msg = if self.query.trim().is_empty() {
                self.strings.get("empty.filter").to_owned()
            } else {
                self.strings
                    .fmt("empty.search", &[("q", self.query.trim())])
            };
            fonts.draw(
                gfx,
                &msg,
                CONTENT_X,
                GRID_TOP + 20.0,
                24.0,
                Weight::Regular,
                self.pal.dim,
            );
            return;
        }
        gfx.set_clip(Some(Rect::new(SIDEBAR_W, 0.0, W - SIDEBAR_W, H)));
        if matches!(self.focus, Focus::Grid | Focus::Detail) && self.look.card_ring {
            self.draw_ring(gfx, self.look.card_radius + 4.0);
        }
        let mut shown = Vec::new();
        for (i, e) in list.iter().enumerate() {
            let r = Self::card_rect(i, self.scroll.v);
            if r.y > H || r.y + r.h < 0.0 {
                continue;
            }
            let focused = self.focus == Focus::Grid && i == self.grid_index;
            // The focused card grows a little, in the styles that lift it.
            let r = if focused {
                r.inflate(self.look.lift)
            } else {
                r
            };
            self.draw_card(gfx, fonts, icons, e, r, focused);
            shown.push((r, i, focused));
        }
        gfx.set_clip(None);
        for (r, i, focused) in shown {
            if focused {
                self.ring_target(r);
            }
            // Not where the header covers it.
            let shown = Rect::new(SIDEBAR_W, GRID_TOP - 36.0, W - SIDEBAR_W, H);
            self.hits
                .extend(r.intersect(&shown).map(|r| (r, Hit::Card(i))));
        }
    }

    fn draw_card(
        &self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        icons: &mut dyn Icons,
        e: &Entry,
        r: Rect,
        focused: bool,
    ) {
        let p = &e.package;
        let radius = self.look.card_radius;
        if !focused {
            gfx.shadow(r.inflate(-4.0), radius, 18.0, Color(0.0, 0.0, 0.0, 0.35));
        } else if self.look.lift > 0.0 {
            gfx.shadow(r, radius, 30.0, Color(0.0, 0.0, 0.0, 0.45));
        }
        let (text, body) = if focused {
            (self.pal.focus_text, self.pal.focus_body)
        } else {
            (self.pal.text, self.pal.dim)
        };
        self.pal.surface(
            gfx,
            r,
            radius,
            if focused {
                self.pal.card_focus
            } else {
                self.pal.card
            },
        );

        let ir = Rect::new(r.x + 24.0, r.y + 24.0, 104.0, 104.0);
        draw_icon(
            gfx,
            fonts,
            icons,
            e,
            ir,
            self.look.icon_radius,
            &self.pal,
            1.0,
        );
        if self.is_pinned(&p.id) {
            // A pinned app: an accent dot on the icon's corner, ringed in the
            // card's colour so it reads on any icon.
            let d = Rect::new(ir.x + ir.w - 18.0, ir.y - 8.0, 26.0, 26.0);
            let card = if focused {
                self.pal.card_focus
            } else {
                self.pal.card
            };
            gfx.ring(d, 13.0, 4.0, card.alpha(1.0), self.pal.accent);
        }
        if p.manifest
            .as_ref()
            .is_some_and(|m| m.root_required == RootRequired::Yes)
        {
            let label = self.strings.get("card.root");
            let w = fonts.measure(label, 14.0, Weight::Semibold) + 18.0;
            let b = Rect::new(r.x + r.w - w - 20.0, r.y + 26.0, w, 26.0);
            gfx.rect(b, 8.0, self.pal.warn.alpha(0.16));
            fonts.draw(
                gfx,
                label,
                b.x + 9.0,
                b.y + 5.0,
                14.0,
                Weight::Semibold,
                self.pal.warn,
            );
        }
        // Beside the icon, from its bottom line up: the size, and what the list is
        // sorted by when that is something else.
        let size = Order::Size.figure(e, None).map(size_text);
        let sorted = Some(self.view.order).filter(|o| *o != Order::Size);
        let sorted = sorted.and_then(|_| self.figure_text(e));
        let mut y = ir.y + ir.h - 20.0;
        let mark = match self.view.order {
            Order::Stars => Mark::Star,
            Order::Downloads => Mark::Download,
            _ => Mark::None,
        };
        for (text, weight, mark) in [
            (size, Weight::Regular, Mark::Disk),
            (sorted, Weight::Semibold, mark),
        ] {
            let Some(text) = text else { continue };
            let text = fonts.ellipsize(&text, 16.0, weight, r.w - 48.0 - ir.w - 10.0);
            let x = r.x + r.w - 24.0 - fonts.measure(&text, 16.0, weight);
            fonts.draw(gfx, &text, x, y, 16.0, weight, body);
            match mark {
                Mark::Star => {
                    let w = fonts.measure("★", 16.0, weight);
                    fonts.draw(gfx, "★", x - w - 5.0, y, 16.0, weight, self.pal.warn);
                }
                // A drive: a flat box with its light.
                Mark::Disk => {
                    let b = Rect::new(x - 22.0, y + 5.0, 16.0, 10.0);
                    gfx.outline(b, 3.0, 1.5, body);
                    gfx.rect(Rect::new(b.x + 10.5, b.y + 3.75, 2.5, 2.5), 1.25, body);
                }
                // An arrow down onto a line.
                Mark::Download => {
                    let c = x - 13.0;
                    gfx.rect(Rect::new(c - 0.9, y + 2.0, 1.8, 9.0), 0.9, body);
                    for k in 0..4 {
                        let k = k as f32;
                        let step = Rect::new(c - 4.0 + k, y + 7.0 + k, 8.0 - 2.0 * k, 1.4);
                        gfx.rect(step, 0.7, body);
                    }
                    gfx.rect(Rect::new(c - 6.0, y + 14.0, 12.0, 1.8), 0.9, body);
                }
                Mark::None => {}
            }
            y -= 24.0;
        }
        let tw = r.w - 48.0;
        // A long title takes a second line, and the description gives it up.
        let title = fonts.wrap(&p.title, 23.0, Weight::Semibold, tw, 2);
        for (k, line) in title.iter().enumerate() {
            fonts.draw(
                gfx,
                line,
                r.x + 24.0,
                r.y + 146.0 + k as f32 * 29.0,
                23.0,
                Weight::Semibold,
                text,
            );
        }
        let desc_y = r.y + 180.0 + (title.len().max(1) - 1) as f32 * 29.0;
        let desc_lines = 3 - title.len().clamp(1, 2);
        let desc = p.short_description.as_deref().unwrap_or("");
        for (k, line) in fonts
            .wrap(&strip_markup(desc), 17.0, Weight::Regular, tw, desc_lines)
            .iter()
            .enumerate()
        {
            fonts.draw(
                gfx,
                line,
                r.x + 24.0,
                desc_y + k as f32 * 23.0,
                17.0,
                Weight::Regular,
                body,
            );
        }

        let fy = r.y + r.h - 46.0;
        if self.ops.contains_key(&p.id) {
            let bar = Rect::new(r.x + 24.0, fy + 12.0, tw, 6.0);
            self.progress_bar(gfx, bar, &p.id, 1.0);
        } else if e.has_update() {
            let v = e.available_version().unwrap_or("");
            pill(
                gfx,
                fonts,
                &self.strings.fmt("card.update", &[("v", v)]),
                r.x + 24.0,
                fy,
                self.pal.accent,
                self.pal.on_accent,
            );
        } else if e.installed.is_some() {
            pill(
                gfx,
                fonts,
                self.strings.get("card.installed"),
                r.x + 24.0,
                fy,
                self.pal.good.alpha(0.16),
                self.pal.good,
            );
        } else if let Some(v) = e.available_version() {
            fonts.draw(
                gfx,
                &format!("v{v}"),
                r.x + 24.0,
                fy + 4.0,
                16.0,
                Weight::Regular,
                self.pal.faint,
            );
        }
    }
}
