//! The languages to choose from: a list over the settings page.

use super::{Action, App, CONTENT_W, CONTENT_X, Ease, Focus, H, Hit, Key, W};
use crate::gfx::{Color, Gfx, Rect};
use crate::i18n::{LANGUAGES, Language};
use crate::text::{Fonts, Weight};

#[derive(Default)]
pub(super) struct LanguagePanel {
    /// 0 closed to 1 open.
    pub t: Ease,
    /// An index into `choices`.
    pub index: usize,
}

const PANEL_W: f32 = 520.0;
const ROW_H: f32 = 60.0;
const PAD: f32 = 16.0;

/// The TV's own language (None), then the rest by name.
fn choices() -> Vec<Option<&'static Language>> {
    let mut by_name: Vec<_> = LANGUAGES.iter().map(Some).collect();
    by_name.sort_by_key(|l| l.map(|l| l.name));
    by_name.insert(0, None);
    by_name
}

impl App {
    pub(super) fn open_languages(&mut self) {
        self.focus = Focus::Language;
        self.language.t.to = 1.0;
        let chosen = self.view.language.as_deref();
        let current = choices().iter().position(|l| l.map(|l| l.code) == chosen);
        self.language.index = current.unwrap_or(0);
    }

    pub(super) fn close_languages(&mut self) {
        self.focus = Focus::Settings;
        self.language.t.to = 0.0;
    }

    pub(super) fn language_key(&mut self, key: Key) -> Option<Action> {
        let i = self.language.index;
        match key {
            Key::Up => self.language.index = i.saturating_sub(1),
            Key::Down => self.language.index = (i + 1).min(LANGUAGES.len()),
            Key::Ok => return self.language_click(i),
            Key::Back | Key::Backspace | Key::Left => self.close_languages(),
            _ => {}
        }
        None
    }

    pub(super) fn language_click(&mut self, i: usize) -> Option<Action> {
        let picked = *choices().get(i)?;
        self.language.index = i;
        self.close_languages();
        Some(Action::SetLanguage(picked.map(|l| l.code.to_owned())))
    }

    /// The name of the language chosen in Settings.
    pub(super) fn language_name(&self) -> &str {
        let chosen = self.view.language.as_deref();
        LANGUAGES
            .iter()
            .find(|l| Some(l.code) == chosen)
            .map_or(self.strings.get("settings.language_auto"), |l| l.name)
    }

    pub(super) fn draw_languages(&mut self, gfx: &mut Gfx, fonts: &mut Fonts) {
        let t = self.language.t.v;
        let fade = |c: Color| c.alpha(t);
        gfx.flush();
        let all = Rect::new(0.0, 0.0, W, H);
        gfx.rect(all, 0.0, Color(0.02, 0.03, 0.04, 0.5 * t));
        self.hits.push((all, Hit::Backdrop));
        let choices = choices();
        let h = PAD * 2.0 + ROW_H * choices.len() as f32;
        let panel = Rect::new(
            CONTENT_X + CONTENT_W - PANEL_W,
            (H - h) / 2.0 - (1.0 - t) * 16.0,
            PANEL_W,
            h,
        );
        gfx.shadow(panel, 28.0, 50.0, Color(0.0, 0.0, 0.0, 0.55 * t));
        self.pal
            .surface(gfx, panel, 28.0, self.pal.panel_top.alpha(t));
        self.hits.push((panel, Hit::Panel));
        let chosen = self.view.language.as_deref();
        for (i, language) in choices.into_iter().enumerate() {
            let r = Rect::new(
                panel.x + PAD,
                panel.y + PAD + i as f32 * ROW_H,
                panel.w - PAD * 2.0,
                ROW_H - 6.0,
            );
            let current = language.map(|l| l.code) == chosen;
            if i == self.language.index {
                gfx.rect(r, 16.0, fade(self.pal.accent.alpha(0.18)));
            }
            if current {
                let mark = Rect::new(r.x + 8.0, r.y + 14.0, 4.0, r.h - 28.0);
                gfx.rect(mark, 2.0, fade(self.pal.accent));
            }
            let (weight, color) = if current {
                (Weight::Semibold, self.pal.text)
            } else {
                (Weight::Regular, self.pal.body)
            };
            let auto = self.strings.get("settings.language_auto");
            let name = language.map_or(auto, |l| l.name);
            fonts.draw(gfx, name, r.x + 28.0, r.y + 14.0, 22.0, weight, fade(color));
            self.hits.push((r, Hit::Language(i)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SettingsView;
    use crate::i18n::Strings;

    #[test]
    fn a_language_is_picked_from_the_list() {
        let mut app = App::new(Strings::new("en"));
        app.set_settings(SettingsView {
            language: Some("es".into()),
            ..SettingsView::default()
        });
        app.open_settings();
        while app.focus == Focus::Settings {
            assert_eq!(app.key(Key::Down), None);
            if app.on_language_row() {
                assert_eq!(app.key(Key::Ok), None, "it opens the list");
            }
        }
        assert_eq!(app.focus, Focus::Language);
        let names: Vec<&str> = choices().iter().flatten().map(|l| l.name).collect();
        assert_eq!(names[..3], ["Deutsch", "English", "Español"]);
        assert_eq!(app.language.index, 3, "on the one in use");
        app.key(Key::Up);
        let picked = app.key(Key::Ok);
        assert_eq!(picked, Some(Action::SetLanguage(Some("en".into()))));
        assert_eq!(app.focus, Focus::Settings);
        // The first one follows the TV; Back changes nothing.
        app.key(Key::Ok);
        for _ in 0..30 {
            app.key(Key::Up);
        }
        assert_eq!(app.key(Key::Ok), Some(Action::SetLanguage(None)));
        app.key(Key::Ok);
        assert_eq!(app.key(Key::Back), None);
        assert_eq!(app.focus, Focus::Settings);
    }

    #[test]
    fn the_list_fits_the_screen() {
        assert!(PAD * 2.0 + ROW_H * choices().len() as f32 <= H - 80.0);
    }
}
