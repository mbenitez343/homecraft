//! Pieces several screens draw: the focus ring, toasts, icons, pills.

use super::{App, H, Icons, SIDEBAR_W, W};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use crate::theme::Palette;
use homecraft_core::catalog::Entry;
use homecraft_core::category::Category;

impl App {
    /// The focus ring: drawn behind the focused element, one frame behind its
    /// position, and eased so it slides from one control to the next.
    pub(super) fn draw_ring(&self, gfx: &mut Gfx, radius: f32) {
        if let Some(r) = self.ring {
            gfx.shadow(r.inflate(4.0), radius, 26.0, self.pal.ring.alpha(0.22));
            gfx.outline(r.inflate(4.0), radius, 4.0, self.pal.ring);
        }
    }

    /// Soft colour behind everything, for the styles that have it (not in
    /// OLED mode). Drawn again over the header, which covers scrolled cards.
    pub(super) fn has_blobs(&self) -> bool {
        self.look.blobs && !self.view.oled
    }

    pub(super) fn draw_blobs(&self, gfx: &mut Gfx) {
        self.draw_blobs_alpha(gfx, 1.0);
    }

    /// The blobs at `a` of their strength.
    pub(super) fn draw_blobs_alpha(&self, gfx: &mut Gfx, a: f32) {
        if !self.has_blobs() {
            return;
        }
        let blob = |gfx: &mut Gfx, x: f32, y: f32, d: f32, c: Color| {
            gfx.shadow(Rect::new(x, y, d, d), d / 2.0, 160.0, c);
        };
        blob(gfx, 300.0, -100.0, 460.0, self.pal.accent.alpha(0.42 * a));
        blob(
            gfx,
            1360.0,
            220.0,
            520.0,
            Color::hex(0x3a5cf0).alpha(0.45 * a),
        );
        blob(
            gfx,
            860.0,
            760.0,
            460.0,
            Color::hex(0xc2417a).alpha(0.36 * a),
        );
    }

    pub(super) fn ring_target(&mut self, r: Rect) {
        self.ring_to = r;
        if self.ring.is_none() {
            self.ring = Some(r);
        }
    }

    /// The bar of `id`'s op. A step with no measurable progress shows a short
    /// segment sliding across; the bar shrinks into it from wherever the
    /// download left it, and grows back out when a percentage arrives.
    pub(super) fn progress_bar(&self, gfx: &mut Gfx, r: Rect, id: &str, alpha: f32) {
        let (fill, slide) = self.bars.get(id).copied().unwrap_or((0.0, 1.0));
        const SEG: f32 = 0.3;
        let s = (self.now * 0.7).fract() * (1.0 + SEG) - SEG;
        let a = s.max(0.0) * slide;
        let b = fill + ((s + SEG).min(1.0) - fill) * slide;
        gfx.rect(r, r.h / 2.0, self.pal.raised.alpha(alpha));
        let w = (b - a) * r.w;
        if w >= r.h {
            gfx.rect(
                Rect::new(r.x + a * r.w, r.y, w, r.h),
                r.h / 2.0,
                self.pal.accent.alpha(alpha),
            );
        }
    }

    pub(super) fn draw_toast(&self, gfx: &mut Gfx, fonts: &mut Fonts) {
        let Some((text, t0)) = &self.toast else {
            return;
        };
        let age = self.now - t0;
        let a = (age * 6.0).min(1.0).min((3.2 - age) * 4.0).clamp(0.0, 1.0);
        let w = fonts.measure(text, 22.0, Weight::Semibold) + 64.0;
        let r = Rect::new(
            (W - w) / 2.0 + SIDEBAR_W / 2.0,
            H - 120.0 + (1.0 - a) * 20.0,
            w,
            64.0,
        );
        gfx.shadow(r, 32.0, 24.0, Color(0.0, 0.0, 0.0, 0.5 * a));
        self.pal.surface(gfx, r, 32.0, self.pal.toast.alpha(a));
        fonts.draw(
            gfx,
            text,
            r.x + 32.0,
            r.y + 19.0,
            22.0,
            Weight::Semibold,
            self.pal.text.alpha(a),
        );
    }
}

/// What goes before a figure, to tell what it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Mark {
    Star,
    /// An arrow down onto a line.
    Download,
    /// A drive: a flat box with its light.
    Disk,
}

impl Mark {
    /// Room it takes before text of `size`, with the gap.
    pub fn width(self, size: f32) -> f32 {
        size * if self == Mark::Disk { 1.375 } else { 1.2 }
    }

    pub fn color(self, pal: &Palette, text: Color) -> Color {
        if self == Mark::Star { pal.warn } else { text }
    }

    /// Beside text of `size` drawn at the same `y`.
    pub fn draw(self, gfx: &mut Gfx, fonts: &mut Fonts, x: f32, y: f32, size: f32, color: Color) {
        let k = size / 16.0;
        let mut rect = |dx: f32, dy: f32, w: f32, h: f32| {
            let r = Rect::new(x + dx * k, y + dy * k, w * k, h * k);
            gfx.rect(r, w.min(h) * k / 2.0, color);
        };
        match self {
            Mark::Star => {
                fonts.draw(gfx, "★", x, y, size, Weight::Semibold, color);
            }
            Mark::Download => {
                rect(5.1, 2.0, 1.8, 9.0);
                for n in 0..4 {
                    let n = n as f32;
                    rect(2.0 + n, 7.0 + n, 8.0 - 2.0 * n, 1.4);
                }
                rect(0.0, 14.0, 12.0, 1.8);
            }
            Mark::Disk => {
                rect(10.5, 8.75, 2.5, 2.5);
                let b = Rect::new(x, y + 5.0 * k, 16.0 * k, 10.0 * k);
                gfx.outline(b, 3.0 * k, 1.5 * k, color);
            }
        }
    }
}

/// `950`, `12.3k`, `1.1M`.
pub(super) fn count_text(n: u64) -> String {
    match n {
        0..10_000 => n.to_string(),
        10_000..1_000_000 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

/// `45 KB`, `12.3 MB`, `1.2 GB`.
pub(super) fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    if mb < 1.0 {
        format!("{} KB", bytes.div_ceil(1024).min(1023))
    } else if mb < 1024.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{:.1} GB", mb / 1024.0)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_icon(
    gfx: &mut Gfx,
    fonts: &mut Fonts,
    icons: &mut dyn Icons,
    e: &Entry,
    r: Rect,
    radius: f32,
    pal: &Palette,
    alpha: f32,
) {
    let bg = pal.icon_bg.alpha(alpha);
    let slot = e.package.icon_uri.as_deref().and_then(|u| icons.slot(u));
    match slot {
        Some(s) => {
            gfx.rect(r, radius, bg);
            gfx.image(r, radius, s, alpha);
        }
        None => {
            // Placeholder: a colour picked by the app id, and its initial.
            let palette = [
                0x3d5a80, 0x6a4c93, 0x2a7f62, 0x9c4f2e, 0x37638a, 0x7a3e5d, 0x4f6d3a, 0x805b10,
            ];
            let h = e
                .package
                .id
                .bytes()
                .fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
            let c = Color::hex(palette[h as usize % palette.len()]);
            gfx.gradient(
                r,
                radius,
                c.mix(Color::hex(0xffffff), 0.12).alpha(alpha),
                c.alpha(alpha),
            );
            let initial: String = e
                .package
                .title
                .chars()
                .find(|c| c.is_alphanumeric())
                .into_iter()
                .collect();
            let size = r.h * 0.46;
            let w = fonts.measure(&initial.to_uppercase(), size, Weight::Semibold);
            fonts.draw(
                gfx,
                &initial.to_uppercase(),
                r.x + (r.w - w) / 2.0,
                r.y + r.h * 0.24,
                size,
                Weight::Semibold,
                pal.text.alpha(alpha),
            );
        }
    }
}

pub(super) fn pill(
    gfx: &mut Gfx,
    fonts: &mut Fonts,
    text: &str,
    x: f32,
    y: f32,
    bg: Color,
    fg: Color,
) -> f32 {
    let w = fonts.measure(text, 16.0, Weight::Semibold) + 26.0;
    gfx.rect(Rect::new(x, y, w, 30.0), 15.0, bg);
    fonts.draw(gfx, text, x + 13.0, y + 6.0, 16.0, Weight::Semibold, fg);
    w
}

pub fn category_key(c: Category) -> &'static str {
    match c {
        Category::HomeMedia => "cat.homemedia",
        Category::Streaming => "cat.streaming",
        Category::Multimedia => "cat.multimedia",
        Category::Internet => "cat.internet",
        Category::Game => "cat.game",
        Category::Launcher => "cat.launcher",
        Category::Screensaver => "cat.screensaver",
        Category::Amblight => "cat.amblight",
        Category::Utility => "cat.utility",
        Category::System => "cat.system",
    }
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split('/').next().unwrap_or(rest);
    match host {
        "raw.githubusercontent.com" | "github.com" => rest.split('/').nth(1).unwrap_or(host),
        h => h,
    }
}

/// Descriptions are Markdown or HTML. The card and detail views show plain
/// text: tags, image lines and emphasis markers go, line breaks stay.
pub fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let tag = &rest[lt + 1..];
        // Only a tag that closes: "webOS < 5" and "I <3 it" are just text.
        let end = tag
            .find(['<', '>', '\n'])
            .filter(|i| tag[*i..].starts_with('>'));
        let opens = tag.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!');
        rest = match end {
            Some(end) if opens => &tag[end + 1..],
            _ => {
                out.push('<');
                tag
            }
        };
    }
    out.push_str(rest);
    out.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with("!["))
        .map(|l| {
            l.trim_start_matches(['#', '>', '-', '*', ' '])
                .replace("**", "")
                .replace('`', "")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The accent tick at the left of the selected sidebar row.
pub(super) fn selected_mark(gfx: &mut Gfx, pal: &Palette, row: Rect) {
    gfx.rect(
        Rect::new(row.x + 6.0, row.y + (row.h - 20.0) / 2.0, 4.0, 20.0),
        2.0,
        pal.accent,
    );
}

/// An on/off switch at the right edge of a row.
pub(super) fn toggle(gfx: &mut Gfx, pal: &Palette, row: Rect, on: bool) {
    let r = Rect::new(
        row.x + row.w - 32.0 - 64.0,
        row.y + (row.h - 36.0) / 2.0,
        64.0,
        36.0,
    );
    if on {
        gfx.rect(r, 18.0, pal.accent);
    } else {
        pal.surface(gfx, r, 18.0, pal.raised);
    }
    let knob = if on { r.x + r.w - 32.0 } else { r.x + 4.0 };
    gfx.rect(
        Rect::new(knob, r.y + 4.0, 28.0, 28.0),
        14.0,
        if on { pal.on_accent } else { pal.dim },
    );
}

/// The settings mark in the sidebar: a ring with six teeth.
pub(super) fn gear(gfx: &mut Gfx, x: f32, y: f32, fg: Color, bg: Color) {
    let c = (x + 11.0, y + 11.0);
    for k in 0..6 {
        let a = k as f32 * std::f32::consts::PI / 3.0;
        let (dx, dy) = (a.cos() * 9.5, a.sin() * 9.5);
        gfx.rect(Rect::new(c.0 + dx - 3.0, c.1 + dy - 3.0, 6.0, 6.0), 2.0, fg);
    }
    gfx.ring(Rect::new(x + 2.0, y + 2.0, 18.0, 18.0), 9.0, 3.0, fg, bg);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_stripped() {
        assert_eq!(
            strip_markup("<p>GameStream <b>client</b></p>"),
            "GameStream client"
        );
        assert_eq!(
            strip_markup("# AmazOff\n![x](y.png)\n- **Remove** ads"),
            "AmazOff\nRemove ads"
        );
        for text in [
            "Needs webOS < 5. Works on C9.",
            "I <3 this app",
            "a < b > c",
        ] {
            assert_eq!(strip_markup(text), text);
        }
    }

    #[test]
    fn hosts_are_readable() {
        assert_eq!(
            host("https://repo.webosbrew.org/api/apps.json"),
            "repo.webosbrew.org"
        );
        assert_eq!(
            host("https://raw.githubusercontent.com/NicholasBly/youtube-webos/main/repo.json"),
            "NicholasBly"
        );
        assert_eq!(
            host("https://github.com/ecklf/lg-luma/releases/latest/download/repo.json"),
            "ecklf"
        );
    }
}

#[cfg(test)]
mod size_tests {
    use super::{count_text, size_text};

    #[test]
    fn small_apps_have_a_size_too() {
        let mb = 1024 * 1024;
        let sizes = [900, 46_000, mb - 1, mb, 12 * mb + mb / 2, 5734 * mb];
        let text = ["1 KB", "45 KB", "1023 KB", "1.0 MB", "12.5 MB", "5.6 GB"];
        assert_eq!(sizes.map(size_text), text);
        let counts = [0, 9_999, 12_345, 1_097_100].map(count_text);
        assert_eq!(counts, ["0", "9999", "12.3k", "1.1M"]);
    }
}
