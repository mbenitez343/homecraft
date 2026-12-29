//! "Add a source", over the settings page. It shows a QR code for the phone
//! page the app side serves while the panel is open, and the same address in
//! text. An address that arrives (from the phone, or from another
//! app launching Homecraft with `launchMode: addRepository`) is never added
//! straight away: the panel turns into a question, answered with the remote.

use super::{Action, App, Ease, Focus, H, Hit, Key, W};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};

/// The phone page's address and its QR code, row by row, `size`×`size`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub url: String,
    pub size: usize,
    pub dark: Vec<bool>,
}

#[derive(Default)]
pub(super) struct AddPanel {
    /// 0 closed to 1 open.
    pub t: Ease,
    pub open: bool,
    pub button: usize,
    /// None while the page is starting; Err when it could not.
    pub link: Option<Result<Link, String>>,
    /// An address waiting for "Add" or "Cancel".
    pub incoming: Option<String>,
}

const PANEL: Rect = Rect::new(330.0, 190.0, 1260.0, 700.0);
const PLATE: f32 = 440.0;

impl App {
    /// The QR panel is showing: the app side keeps the phone page up only then.
    pub fn add_panel_open(&self) -> bool {
        self.add.open && self.add.incoming.is_none()
    }

    pub fn set_add_link(&mut self, link: Option<Result<Link, String>>) {
        self.add.link = link;
    }

    /// Ask whether to add `url`, from wherever the app was.
    pub fn offer_source(&mut self, url: String) {
        self.wake();
        self.close_detail();
        self.updates.t.to = 0.0;
        self.sort.t.to = 0.0;
        self.language.t.to = 0.0;
        self.open_settings();
        self.settings.index = 1; // the "Add" row, under the panel
        self.add.incoming = Some(url);
        self.show_add();
        // It can turn up at any moment, over an OK meant for something else.
        self.add.button = 1;
    }

    pub(super) fn show_add(&mut self) {
        self.add.open = true;
        self.add.button = 0;
        self.add.t.to = 1.0;
        self.focus = Focus::Add;
    }

    fn close_add(&mut self) {
        self.add.open = false;
        self.add.incoming = None;
        self.add.t.to = 0.0;
        self.focus = Focus::Settings;
    }

    pub(super) fn add_key(&mut self, key: Key) -> Option<Action> {
        match key {
            Key::Left => self.add.button = 0,
            Key::Right => self.add.button = 1,
            Key::Ok => return self.add_press(),
            Key::Back | Key::Backspace => self.close_add(),
            _ => {}
        }
        None
    }

    pub(super) fn add_click(&mut self, i: usize) -> Option<Action> {
        self.add.button = i;
        self.add_press()
    }

    pub(super) fn add_backdrop(&mut self) {
        self.close_add();
    }

    fn add_press(&mut self) -> Option<Action> {
        let incoming = self.add.incoming.clone();
        let first = self.add.button == 0;
        self.close_add();
        match incoming {
            Some(url) if first => Some(Action::AddSource(url)),
            Some(_) => None,
            // "Type it here": the field with the TV's keyboard.
            None if first => {
                self.settings.editing = true;
                None
            }
            None => None,
        }
    }

    fn add_buttons(&self) -> [&str; 2] {
        if self.add.incoming.is_some() {
            [
                self.strings.get("add.confirm"),
                self.strings.get("add.cancel"),
            ]
        } else {
            [self.strings.get("add.type"), self.strings.get("add.close")]
        }
    }

    pub(super) fn draw_add_panel(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        let t = self.add.t.v;
        let fade = |c: Color| c.alpha(t);
        gfx.flush();
        gfx.rect(
            Rect::new(0.0, 0.0, W, H),
            0.0,
            Color(0.02, 0.03, 0.04, 0.78 * t),
        );
        self.hits.push((Rect::new(0.0, 0.0, W, H), Hit::Backdrop));
        // Asking needs less room than the code.
        let h = if self.add.incoming.is_some() {
            460.0
        } else {
            PANEL.h
        };
        let top = PANEL.y + (PANEL.h - h) / 2.0;
        let panel = Rect::new(PANEL.x, top + (1.0 - t) * 40.0, PANEL.w, h);
        gfx.shadow(panel, 36.0, 60.0, Color(0.0, 0.0, 0.0, 0.55 * t));
        self.pal
            .surface(gfx, panel, 32.0, self.pal.panel_top.alpha(t));
        self.hits.push((panel, Hit::Panel));

        let s = &self.strings;
        let pad = 64.0;
        if let Some(url) = &self.add.incoming {
            // The question: the address, big, and nothing else to read.
            let x = panel.x + pad;
            let w = panel.w - 2.0 * pad;
            fonts.draw(
                gfx,
                s.get("add.confirm_title"),
                x,
                panel.y + 56.0,
                40.0,
                Weight::Semibold,
                fade(self.pal.text),
            );
            fonts.draw(
                gfx,
                s.get("add.confirm_hint"),
                x,
                panel.y + 118.0,
                21.0,
                Weight::Regular,
                fade(self.pal.dim),
            );
            // Whose it is, whole and on its own; then the rest of the address.
            let (site, path) = split_address(url);
            let mut y = panel.y + 176.0;
            for line in fonts.wrap(&spaced(site), 34.0, Weight::Semibold, w, 2) {
                let line = line.replace(' ', "");
                fonts.draw(
                    gfx,
                    &line,
                    x,
                    y,
                    34.0,
                    Weight::Semibold,
                    fade(self.pal.accent),
                );
                y += 44.0;
            }
            let path = fonts.ellipsize(path, 22.0, Weight::Regular, w);
            fonts.draw(
                gfx,
                &path,
                x,
                y + 4.0,
                22.0,
                Weight::Regular,
                fade(self.pal.body),
            );
        } else {
            let plate = Rect::new(panel.x + pad, panel.y + pad, PLATE, PLATE);
            match &self.add.link {
                Some(Ok(link)) => draw_qr(gfx, plate, link, t),
                _ => {
                    gfx.rect(plate, 24.0, fade(self.pal.raised));
                    let msg = match &self.add.link {
                        Some(Err(_)) => s.get("add.no_page"),
                        _ => s.get("add.starting"),
                    };
                    for (k, line) in fonts
                        .wrap(msg, 21.0, Weight::Regular, PLATE - 64.0, 4)
                        .iter()
                        .enumerate()
                    {
                        fonts.draw(
                            gfx,
                            line,
                            plate.x + 32.0,
                            plate.y + 150.0 + k as f32 * 32.0,
                            21.0,
                            Weight::Regular,
                            fade(self.pal.dim),
                        );
                    }
                }
            }
            let x = plate.x + PLATE + 56.0;
            let w = panel.x + panel.w - pad - x;
            fonts.draw(
                gfx,
                s.get("add.title"),
                x,
                panel.y + 60.0,
                40.0,
                Weight::Semibold,
                fade(self.pal.text),
            );
            let mut y = panel.y + 132.0;
            for line in fonts.wrap(s.get("add.scan"), 23.0, Weight::Regular, w, 5) {
                fonts.draw(gfx, &line, x, y, 23.0, Weight::Regular, fade(self.pal.text));
                y += 36.0;
            }
            if let Some(Ok(link)) = &self.add.link {
                y += 20.0;
                fonts.draw(
                    gfx,
                    s.get("add.or_open"),
                    x,
                    y,
                    19.0,
                    Weight::Regular,
                    fade(self.pal.dim),
                );
                let url = fonts.ellipsize(&link.url, 21.0, Weight::Semibold, w);
                fonts.draw(
                    gfx,
                    &url,
                    x,
                    y + 32.0,
                    21.0,
                    Weight::Semibold,
                    fade(self.pal.accent),
                );
            }
        }

        // Buttons, bottom left of the text column (or of the panel, asking).
        // Focus shows as the button's fill, as in the detail panel: no ring.
        let focused_here = self.focus == Focus::Add;
        let mut x = if self.add.incoming.is_some() {
            panel.x + pad
        } else {
            panel.x + pad + PLATE + 56.0
        };
        let by = panel.y + panel.h - pad - 72.0;
        let labels = self.add_buttons().map(str::to_owned);
        for (i, label) in labels.iter().enumerate() {
            let w = fonts.measure(label, 24.0, Weight::Semibold) + 88.0;
            let r = Rect::new(x, by, w.max(200.0), 72.0);
            let focused = focused_here && i == self.add.button;
            let (bg, fg) = self.pal.button(focused, i == 0);
            if focused {
                gfx.shadow(r, 36.0, 22.0, self.pal.accent.alpha(0.3 * t));
            }
            self.pal.surface(gfx, r, 36.0, fade(bg));
            let lw = fonts.measure(label, 24.0, Weight::Semibold);
            fonts.draw(
                gfx,
                label,
                r.x + (r.w - lw) / 2.0,
                r.y + 21.0,
                24.0,
                Weight::Semibold,
                fade(fg),
            );
            self.hits.push((r, Hit::AddButton(i)));
            x += r.w + 20.0;
        }
    }
}

/// An address as the site it is on, with a warning `http://` if it has one, and
/// the rest. A name before an `@` is not the site: it stays with it to be seen.
fn split_address(url: &str) -> (&str, &str) {
    let start = url.find("://").map_or(0, |i| i + 3);
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |i| start + i);
    let from = if url.starts_with("https://") {
        start
    } else {
        0
    };
    (&url[from..end], &url[end..])
}

/// A long host name has no spaces to wrap at: break it after its dots.
fn spaced(host: &str) -> String {
    host.replace('.', ". ")
}

/// Dark modules on a white plate, the polarity every phone camera reads, with
/// the quiet zone the standard asks for. Each run of dark modules in a row is
/// one rectangle, so a code costs a few hundred quads at most.
fn draw_qr(gfx: &mut Gfx, plate: Rect, link: &Link, t: f32) {
    gfx.rect(plate, 24.0, Color(1.0, 1.0, 1.0, t));
    let quiet = 4.0;
    let n = link.size as f32;
    // Whole pixels per module keep the edges sharp at 1080p.
    let m = (plate.w / (n + 2.0 * quiet)).floor().max(1.0);
    let ox = plate.x + ((plate.w - m * n) / 2.0).round();
    let oy = plate.y + ((plate.h - m * n) / 2.0).round();
    let ink = Color(0.0, 0.0, 0.0, t);
    for y in 0..link.size {
        let row = &link.dark[y * link.size..(y + 1) * link.size];
        let mut x = 0;
        while x < link.size {
            if !row[x] {
                x += 1;
                continue;
            }
            let start = x;
            while x < link.size && row[x] {
                x += 1;
            }
            gfx.rect(
                Rect::new(
                    ox + start as f32 * m,
                    oy + y as f32 * m,
                    (x - start) as f32 * m,
                    m,
                ),
                0.0,
                ink,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Strings;

    fn app() -> App {
        let mut a = App::new(Strings::new("en"));
        a.open_settings();
        a
    }

    #[test]
    fn add_row_opens_the_panel_and_type_here_opens_the_field() {
        let mut a = app();
        a.settings.index = 1; // "Add"
        assert_eq!(a.key(Key::Ok), None);
        assert!(a.add_panel_open());
        assert!(!a.typing(), "the keyboard waits for 'Type it here'");
        assert_eq!(a.key(Key::Ok), None);
        assert!(!a.add_panel_open());
        assert!(a.typing());
    }

    #[test]
    fn an_offered_address_is_added_only_when_confirmed() {
        let mut a = app();
        a.offer_source("https://github.com/ecklf/lg-luma".into());
        assert!(!a.add_panel_open(), "no QR page while asking");
        assert_eq!(a.focus, Focus::Add);
        assert_eq!(a.key(Key::Ok), None, "a stray OK adds nothing");
        assert_eq!(a.focus, Focus::Settings);

        a.offer_source("https://github.com/ecklf/lg-luma".into());
        a.key(Key::Left);
        assert_eq!(
            a.key(Key::Ok),
            Some(Action::AddSource("https://github.com/ecklf/lg-luma".into()))
        );
    }

    #[test]
    fn back_closes_the_panel() {
        let mut a = app();
        a.settings.index = 1;
        a.key(Key::Ok);
        a.key(Key::Back);
        assert!(!a.add_panel_open());
        assert_eq!(a.focus, Focus::Settings);
    }

    #[test]
    fn the_question_shows_whose_address_it_is() {
        let long = "https://evil.example.net/x/raw.githubusercontent.com/webosbrew/repo.json";
        assert_eq!(split_address(long).0, "evil.example.net");
        assert_eq!(
            split_address("https://h.example?https://repo.webosbrew.org/api"),
            ("h.example", "?https://repo.webosbrew.org/api")
        );
        assert_eq!(split_address("http://h:80/a"), ("http://h:80", "/a"));
        assert_eq!(
            split_address("https://github.com@evil/a").0,
            "github.com@evil"
        );
    }
}
