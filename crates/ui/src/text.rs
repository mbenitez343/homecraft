//! Text: glyphs rasterised on demand at the drawable's real pixel size, packed
//! into the glyph atlas with a shelf packer, and laid out with kerning.
//! When the atlas fills up it is wiped and refilled by the next frames.

use crate::gfx::{Color, GLYPH_ATLAS, Gfx, Rect};
use fontdue::{Font, FontSettings};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Semibold,
}

/// A typeface with a regular and a semibold cut. Each style picks one
/// (`theme::Look::family`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Family {
    #[default]
    Inter,
    PlusJakartaSans,
    SpaceMono,
}

impl Family {
    fn load(self) -> [Font; 2] {
        let load =
            |bytes: &[u8]| Font::from_bytes(bytes, FontSettings::default()).expect("bundled font");
        match self {
            Family::Inter => [
                load(include_bytes!("../../../assets/fonts/Inter-Regular.ttf")),
                load(include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf")),
            ],
            Family::PlusJakartaSans => [
                load(include_bytes!(
                    "../../../assets/fonts/PlusJakartaSans-Regular.ttf"
                )),
                load(include_bytes!(
                    "../../../assets/fonts/PlusJakartaSans-SemiBold.ttf"
                )),
            ],
            Family::SpaceMono => [
                load(include_bytes!(
                    "../../../assets/fonts/SpaceMono-Regular.ttf"
                )),
                load(include_bytes!("../../../assets/fonts/SpaceMono-Bold.ttf")),
            ],
        }
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    uv: [f32; 4],
    w: f32,
    h: f32,
    xmin: f32,
    ymin: f32,
}

#[derive(Clone, Copy, Default)]
struct Span {
    /// None: nothing to draw.
    glyph: Option<(Family, u16)>,
    advance: f32,
    kern: f32,
}

pub struct Fonts {
    family: Family,
    /// Loaded on first use, so a style nobody picks costs no memory.
    loaded: HashMap<Family, [Font; 2]>,
    glyphs: HashMap<(Family, Weight, u16, u32), Option<Glyph>>,
    shelf_x: i32,
    shelf_y: i32,
    shelf_h: i32,
    /// Set when the atlas was wiped mid-frame, so the caller draws once more.
    pub wiped: bool,
}

impl Fonts {
    pub fn new() -> Self {
        let family = Family::default();
        Fonts {
            family,
            loaded: HashMap::from([(family, family.load())]),
            glyphs: HashMap::new(),
            shelf_x: 0,
            shelf_y: 0,
            shelf_h: 0,
            wiped: false,
        }
    }

    /// The typeface every call draws and measures with from now on.
    pub fn set_family(&mut self, family: Family) {
        self.loaded.entry(family).or_insert_with(|| family.load());
        self.family = family;
    }

    fn font(&self, w: Weight) -> &Font {
        &self.loaded[&self.family][w as usize]
    }

    /// Where `ch` is drawn from: the style's typeface, or Inter, which has more
    /// alphabets. None for what neither has (emoji, Chinese…) and for characters
    /// that do not show: better nothing than a row of boxes.
    fn find(&self, ch: char, weight: Weight) -> Option<(Family, u16)> {
        let ch = if ch == '\t' { ' ' } else { ch };
        let hidden = matches!(ch, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}');
        if ch.is_control() || hidden {
            return None;
        }
        [self.family, Family::Inter].into_iter().find_map(|family| {
            let i = self.loaded[&family][weight as usize].lookup_glyph_index(ch);
            (i != 0).then_some((family, i))
        })
    }

    /// Each character's glyph, its advance and its kerning against the one
    /// before it.
    fn spans<'a>(
        &'a self,
        text: &'a str,
        size: f32,
        weight: Weight,
    ) -> impl Iterator<Item = Span> + 'a {
        let mut prev: Option<(Family, u16)> = None;
        text.chars().map(move |ch| {
            let Some((family, i)) = self.find(ch, weight) else {
                return Span::default();
            };
            let font = &self.loaded[&family][weight as usize];
            let kern = prev
                .filter(|(f, _)| *f == family)
                .and_then(|(_, p)| font.horizontal_kern_indexed(p, i, size))
                .unwrap_or(0.0);
            prev = Some((family, i));
            Span {
                glyph: prev,
                advance: font.metrics_indexed(i, size).advance_width,
                kern,
            }
        })
    }

    /// Width in logical pixels.
    pub fn measure(&self, text: &str, size: f32, weight: Weight) -> f32 {
        self.spans(text, size, weight)
            .map(|s| s.advance + s.kern)
            .sum()
    }

    /// Distance from the top of a line box to the baseline, in logical pixels.
    pub fn ascent(&self, size: f32, weight: Weight) -> f32 {
        self.font(weight)
            .horizontal_line_metrics(size)
            .map_or(size * 0.8, |m| m.ascent)
    }

    /// Cut `text` to fit `max_w`, ending in "…" when it had to be cut.
    pub fn ellipsize(&self, text: &str, size: f32, weight: Weight, max_w: f32) -> String {
        let room = max_w - self.measure("…", size, weight);
        let mut w = 0.0;
        let mut end = 0;
        // Stops at the first character that does not fit, however long the text.
        for ((i, ch), span) in text.char_indices().zip(self.spans(text, size, weight)) {
            w += span.advance + span.kern;
            if w > max_w {
                return format!("{}…", text[..end].trim_end());
            }
            if w <= room {
                end = i + ch.len_utf8();
            }
        }
        text.to_owned()
    }

    /// Keep the end of `text` and cut the start, for a field being typed into.
    pub fn ellipsize_start(&self, text: &str, size: f32, weight: Weight, max_w: f32) -> String {
        let spans: Vec<Span> = self.spans(text, size, weight).collect();
        if spans.iter().map(|s| s.advance + s.kern).sum::<f32>() <= max_w {
            return text.to_owned();
        }
        let room = max_w - self.measure("…", size, weight);
        let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
        // Grow the tail leftwards; the first kept character has no kerning before it.
        let (mut w, mut start) = (0.0, text.len());
        for k in (0..spans.len()).rev() {
            let next_kern = spans.get(k + 1).map_or(0.0, |s| s.kern);
            if w + spans[k].advance + next_kern > room {
                break;
            }
            w += spans[k].advance + next_kern;
            start = starts[k];
        }
        format!("…{}", &text[start..])
    }

    /// Greedy word wrap. At most `max_lines`; the last one is ellipsised.
    pub fn wrap(
        &self,
        text: &str,
        size: f32,
        weight: Weight,
        max_w: f32,
        max_lines: usize,
    ) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        // One line more than fits says that the text goes on: no need to read it all.
        'text: for para in text.split('\n') {
            let mut line = String::new();
            for word in para.split_whitespace() {
                let candidate = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if self.measure(&candidate, size, weight) <= max_w || line.is_empty() {
                    line = candidate;
                } else {
                    lines.push(std::mem::replace(&mut line, word.to_owned()));
                    if lines.len() > max_lines {
                        break 'text;
                    }
                }
            }
            lines.push(line);
            if lines.len() > max_lines && lines.last().is_some_and(|l| !l.is_empty()) {
                break;
            }
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        if lines.len() > max_lines {
            lines.truncate(max_lines);
            let last = lines.pop().unwrap_or_default();
            lines.push(self.ellipsize(&format!("{last} …"), size, weight, max_w));
        }
        lines
            .into_iter()
            .map(|l| {
                if self.measure(&l, size, weight) > max_w {
                    self.ellipsize(&l, size, weight, max_w)
                } else {
                    l
                }
            })
            .collect()
    }

    /// Draw `text` with its top-left at (x, y). Returns the advance in logical pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        gfx: &mut Gfx,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        weight: Weight,
        color: Color,
    ) -> f32 {
        let scale = gfx.scale;
        let px = size * scale;
        let key_px = (px * 4.0).round() as u32; // quarter-pixel buckets
        let baseline = ((y + self.ascent(size, weight)) * scale).round() / scale;
        let mut pen = x;
        let spans: Vec<Span> = self.spans(text, size, weight).collect();
        for span in spans {
            pen += span.kern;
            if let Some((family, i)) = span.glyph
                && let Some(g) = self.glyph(gfx, family, weight, i, key_px)
            {
                // Snap each glyph origin to the pixel grid so text stays sharp.
                let gx = ((pen * scale).round() + g.xmin) / scale;
                let gy = ((baseline * scale) - g.ymin - g.h) / scale;
                gfx.glyph(Rect::new(gx, gy, g.w / scale, g.h / scale), g.uv, color);
            }
            pen += span.advance;
        }
        pen - x
    }

    fn glyph(
        &mut self,
        gfx: &mut Gfx,
        family: Family,
        weight: Weight,
        index: u16,
        key_px: u32,
    ) -> Option<Glyph> {
        if let Some(g) = self.glyphs.get(&(family, weight, index, key_px)) {
            return *g;
        }
        let (m, coverage) =
            self.loaded[&family][weight as usize].rasterize_indexed(index, key_px as f32 / 4.0);
        let glyph = if m.width == 0 || m.height == 0 {
            None
        } else {
            let (w, h) = (m.width as i32, m.height as i32);
            let (x, y) = self.place(gfx, w + 1, h + 1)?;
            gfx.upload_glyph(x, y, w, h, &coverage);
            let a = GLYPH_ATLAS as f32;
            Some(Glyph {
                uv: [
                    x as f32 / a,
                    y as f32 / a,
                    (x + w) as f32 / a,
                    (y + h) as f32 / a,
                ],
                w: w as f32,
                h: h as f32,
                xmin: m.xmin as f32,
                ymin: m.ymin as f32,
            })
        };
        self.glyphs.insert((family, weight, index, key_px), glyph);
        glyph
    }

    fn place(&mut self, gfx: &mut Gfx, w: i32, h: i32) -> Option<(i32, i32)> {
        if w > GLYPH_ATLAS || h > GLYPH_ATLAS {
            return None;
        }
        if self.shelf_x + w > GLYPH_ATLAS {
            self.shelf_x = 0;
            self.shelf_y += self.shelf_h;
            self.shelf_h = 0;
        }
        if self.shelf_y + h > GLYPH_ATLAS {
            // Full: start over. Glyphs already queued this frame point at stale
            // cells, so the caller must draw the frame again.
            gfx.clear_glyphs();
            self.glyphs.clear();
            self.shelf_x = 0;
            self.shelf_y = 0;
            self.shelf_h = 0;
            self.wiped = true;
        }
        let at = (self.shelf_x, self.shelf_y);
        self.shelf_x += w;
        self.shelf_h = self.shelf_h.max(h);
        Some(at)
    }
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipsis_fits_and_keeps_the_right_end() {
        let f = Fonts::new();
        let text = "https://github.com/someone/a-very-long-repository-name";
        let w = f.measure(text, 21.0, Weight::Regular);
        assert_eq!(f.ellipsize(text, 21.0, Weight::Regular, w + 1.0), text);

        let cut = f.ellipsize(text, 21.0, Weight::Regular, w / 2.0);
        assert!(cut.ends_with('…') && text.starts_with(cut.trim_end_matches('…')));
        assert!(f.measure(&cut, 21.0, Weight::Regular) <= w / 2.0);

        let tail = f.ellipsize_start(text, 21.0, Weight::Regular, w / 2.0);
        assert!(tail.starts_with('…') && text.ends_with(tail.trim_start_matches('…')));
        assert!(f.measure(&tail, 21.0, Weight::Regular) <= w / 2.0);
    }

    #[test]
    fn wrap_fills_lines_and_cuts_the_last() {
        let f = Fonts::new();
        let wrap = |text: &str, n| f.wrap(text, 20.0, Weight::Regular, 200.0, n);
        assert_eq!(wrap("one\ntwo\n\n", 5), ["one", "two"]);
        assert_eq!(wrap("one", 1), ["one"]);
        assert!(wrap("", 3).is_empty());
        let long = "word ".repeat(200_000);
        let started = std::time::Instant::now();
        let lines = wrap(&long, 3);
        assert!(started.elapsed().as_millis() < 200, "reads only what fits");
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with('…'));
        for l in wrap(&"x".repeat(300), 2) {
            assert!(f.measure(&l, 20.0, Weight::Regular) <= 200.0);
        }
    }

    #[test]
    fn a_style_borrows_the_letters_it_lacks() {
        let mut f = Fonts::new();
        f.set_family(Family::SpaceMono);
        let family = |ch| f.find(ch, Weight::Regular).map(|(family, _)| family);
        assert_eq!(family('a'), Some(Family::SpaceMono));
        assert_eq!(family('ж'), Some(Family::Inter));
        for nothing in ['直', '\u{202e}', '\u{7}'] {
            assert_eq!(family(nothing), None);
        }
        let w = |t: &str| f.measure(t, 20.0, Weight::Regular);
        assert_eq!(w("IPTV直播"), w("IPTV"));
    }
}
