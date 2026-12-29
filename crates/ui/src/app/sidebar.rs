//! The sidebar: logo, search field, filters with their counts, and the
//! Settings row pinned at the bottom.

use super::widgets::{gear, selected_mark, size_text};
use super::{App, Focus, H, Hit, Row, SIDEBAR_W};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use homecraft_core::catalog::Filter;

impl App {
    pub(super) fn draw_sidebar(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        let inset = self.look.sidebar_inset;
        if inset > 0.0 {
            // Floating: a rounded panel clear of the screen's edges, on a soft shadow.
            let r = Rect::new(inset, inset, SIDEBAR_W - 2.0 * inset, H - 2.0 * inset);
            let radius = self.look.sidebar_radius;
            gfx.shadow(r, radius, 40.0, Color(0.0, 0.0, 0.0, 0.30));
            self.pal.surface(gfx, r, radius, self.pal.sidebar);
        } else {
            gfx.rect(Rect::new(0.0, 0.0, SIDEBAR_W, H), 0.0, self.pal.sidebar);
            gfx.rect(
                Rect::new(SIDEBAR_W - 1.0, 0.0, 1.0, H),
                0.0,
                self.pal.divider,
            );
        }
        if matches!(self.focus, Focus::Sidebar | Focus::Search) {
            gfx.set_clip(Some(Rect::new(0.0, 0.0, SIDEBAR_W, H)));
            self.draw_ring(gfx, self.look.row_radius + 4.0);
            gfx.set_clip(None);
        }
        // Logo: a small brewing mark and the name
        gfx.rect(Rect::new(48.0, 56.0, 44.0, 44.0), 13.0, self.pal.accent);
        gfx.rect(Rect::new(59.0, 67.0, 22.0, 22.0), 6.0, self.pal.bg_bottom);
        gfx.rect(Rect::new(65.0, 73.0, 10.0, 10.0), 3.0, self.pal.accent);
        fonts.draw(
            gfx,
            "Homecraft",
            108.0,
            52.0,
            30.0,
            Weight::Semibold,
            self.pal.text,
        );
        fonts.draw(
            gfx,
            self.strings.get("app.tagline"),
            109.0,
            88.0,
            17.0,
            Weight::Regular,
            self.pal.dim,
        );

        // Rows keep clear of a floating panel's edge, focus ring included.
        let m = (self.look.sidebar_inset + 18.0).max(28.0);
        let rows = self.rows();
        // All of them must fit above the settings, whatever categories there are.
        let filters = rows.iter().filter(|r| matches!(r, Row::Filter(..))).count();
        let headers = rows.iter().filter(|r| matches!(r, Row::Header(_))).count();
        let room = H - 112.0 - (140.0 + 84.0) - headers as f32 * 48.0;
        let step = (room / filters.max(1) as f32).min(52.0);
        let mut y = 140.0;
        for (i, row) in rows.iter().enumerate() {
            let focused = match row {
                Row::Search => self.focus == Focus::Search,
                _ => self.focus == Focus::Sidebar && i == self.sidebar_index,
            };
            match row {
                Row::Search => {
                    let r = Rect::new(m + 8.0, y, SIDEBAR_W - 2.0 * (m + 8.0), 58.0);
                    let active = self.editing || focused;
                    self.pal.surface(
                        gfx,
                        r,
                        self.look.row_radius.clamp(10.0, 29.0),
                        if active {
                            self.pal.raised
                        } else {
                            self.pal.field
                        },
                    );
                    if active {
                        self.ring_target(r);
                    }
                    // magnifier
                    gfx.ring(
                        Rect::new(r.x + 22.0, r.y + 18.0, 18.0, 18.0),
                        9.0,
                        2.5,
                        self.pal.dim,
                        if active {
                            self.pal.raised
                        } else {
                            self.pal.field
                        },
                    );
                    gfx.rect(
                        Rect::new(r.x + 37.0, r.y + 34.0, 8.0, 3.0),
                        1.5,
                        self.pal.dim,
                    );
                    let (txt, col) = if self.query.is_empty() {
                        (
                            self.strings.get("search.placeholder").to_owned(),
                            self.pal.faint,
                        )
                    } else {
                        (
                            fonts.ellipsize(&self.query, 21.0, Weight::Regular, r.w - 90.0),
                            self.pal.text,
                        )
                    };
                    let adv = fonts.draw(
                        gfx,
                        &txt,
                        r.x + 58.0,
                        r.y + 16.0,
                        21.0,
                        Weight::Regular,
                        col,
                    );
                    if self.editing {
                        let cx = if self.query.is_empty() {
                            r.x + 58.0
                        } else {
                            r.x + 60.0 + adv
                        };
                        gfx.rect(Rect::new(cx, r.y + 15.0, 2.0, 28.0), 1.0, self.pal.accent);
                    }
                    self.hits.push((r, Hit::Row(i)));
                    y += 84.0;
                }
                Row::Header(key) => {
                    y += 14.0;
                    fonts.draw(
                        gfx,
                        &self.strings.upper(self.strings.get(key)),
                        m + 24.0,
                        y,
                        15.0,
                        Weight::Semibold,
                        self.pal.faint,
                    );
                    // The room left on it, beside "Your TV".
                    if let Some((free, _)) = self.space.filter(|_| *key == "filter.library") {
                        let free = size_text(free);
                        let text = self.strings.fmt("sidebar.free", &[("s", &free)]);
                        let x = SIDEBAR_W - m - 20.0 - fonts.measure(&text, 15.0, Weight::Regular);
                        fonts.draw(gfx, &text, x, y, 15.0, Weight::Regular, self.pal.faint);
                    }
                    y += 34.0;
                }
                Row::Filter(f, n) => {
                    let r = Rect::new(m, y, SIDEBAR_W - 2.0 * m, step - 4.0);
                    // The text sits in the middle of a 20 px line.
                    let text_y = r.y + (r.h - 20.0) / 2.0;
                    let selected =
                        *f == self.filter && self.query.is_empty() && !self.settings.open;
                    let rr = self.look.row_radius;
                    if focused {
                        self.ring_target(r);
                    }
                    if selected {
                        self.pal.surface(gfx, r, rr, self.pal.selected);
                    } else if focused {
                        self.pal.surface(gfx, r, rr, self.pal.raised);
                    }
                    let label = self.filter_title(*f).to_owned();
                    let col = if selected {
                        self.pal.on_selected
                    } else if focused {
                        self.pal.text
                    } else {
                        self.pal.dim
                    };
                    if selected && self.look.mark {
                        selected_mark(gfx, &self.pal, r);
                    }
                    fonts.draw(
                        gfx,
                        &label,
                        r.x + 24.0,
                        text_y,
                        21.0,
                        if selected {
                            Weight::Semibold
                        } else {
                            Weight::Regular
                        },
                        col,
                    );
                    let count = n.to_string();
                    if *f == Filter::Updates && *n > 0 {
                        let w = fonts.measure(&count, 16.0, Weight::Semibold) + 20.0;
                        let b = Rect::new(r.x + r.w - w - 16.0, text_y - 1.0, w, 26.0);
                        gfx.rect(b, 13.0, self.pal.accent);
                        fonts.draw(
                            gfx,
                            &count,
                            b.x + 10.0,
                            b.y + 4.0,
                            16.0,
                            Weight::Semibold,
                            self.pal.on_accent,
                        );
                    } else {
                        let w = fonts.measure(&count, 17.0, Weight::Regular);
                        fonts.draw(
                            gfx,
                            &count,
                            r.x + r.w - w - 20.0,
                            text_y + 2.0,
                            17.0,
                            Weight::Regular,
                            if selected {
                                self.pal.on_selected.alpha(0.6)
                            } else {
                                self.pal.faint
                            },
                        );
                    }
                    self.hits.push((r, Hit::Row(i)));
                    y += step;
                }
                Row::Settings => {
                    let r = Rect::new(m, H - 84.0, SIDEBAR_W - 2.0 * m, 52.0);
                    gfx.rect(
                        Rect::new(m, H - 104.0, SIDEBAR_W - 2.0 * m, 1.0),
                        0.0,
                        self.pal.divider,
                    );
                    let selected = self.settings.open;
                    let bg = if selected {
                        self.pal.selected
                    } else if focused {
                        self.pal.raised
                    } else {
                        Color(0.0, 0.0, 0.0, 0.0)
                    };
                    if focused {
                        self.ring_target(r);
                    }
                    if focused || selected {
                        self.pal.surface(gfx, r, self.look.row_radius, bg);
                    }
                    if selected && self.look.mark {
                        selected_mark(gfx, &self.pal, r);
                    }
                    let col = if selected {
                        self.pal.on_selected
                    } else if focused {
                        self.pal.text
                    } else {
                        self.pal.dim
                    };
                    gear(gfx, r.x + 24.0, r.y + 15.0, col, bg);
                    fonts.draw(
                        gfx,
                        self.strings.get("settings.title"),
                        r.x + 60.0,
                        r.y + 14.0,
                        21.0,
                        if selected {
                            Weight::Semibold
                        } else {
                            Weight::Regular
                        },
                        col,
                    );
                    self.hits.push((r, Hit::Row(i)));
                }
            }
        }
    }
}
