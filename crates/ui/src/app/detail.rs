//! The detail panel over the grid: one app, its versions and its actions.

use super::Key;
use super::widgets::{draw_icon, host, pill, strip_markup};
use super::{Action, App, Focus, H, Hit, Icons, W};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use homecraft_core::catalog::{Entry, Follows};
use homecraft_core::repo::RootRequired;

/// The release list shown over an app's detail.
#[derive(Debug, Clone)]
pub(super) struct VersionList {
    pub id: String,
    /// None while loading.
    pub items: Option<Result<Vec<(String, String)>, String>>,
    pub index: usize,
}

struct Button {
    label: String,
    press: Press,
}

enum Press {
    Do(Action),
    /// Turns the row of buttons into a question.
    AskUninstall,
    Cancel,
}

impl App {
    pub(super) fn detail_key(&mut self, key: Key) -> Option<Action> {
        let mut buttons = self.buttons();
        match key {
            Key::Left => self.button = self.button.saturating_sub(1),
            Key::Right => self.button = (self.button + 1).min(buttons.len().saturating_sub(1)),
            Key::Ok if self.button < buttons.len() => {
                match buttons.swap_remove(self.button).press {
                    Press::Do(action) => {
                        self.confirming = false;
                        if let Action::ShowVersions(id) = &action {
                            self.versions = Some(VersionList {
                                id: id.clone(),
                                items: None,
                                index: 0,
                            });
                        }
                        return Some(action);
                    }
                    // The answer that changes nothing comes first.
                    Press::AskUninstall => {
                        self.confirming = true;
                        self.button = 0;
                    }
                    Press::Cancel => self.cancel_uninstall(),
                }
            }
            Key::Back | Key::Backspace if self.confirming => self.cancel_uninstall(),
            Key::Back | Key::Backspace => self.close_detail(),
            _ => {}
        }
        None
    }

    fn cancel_uninstall(&mut self) {
        self.confirming = false;
        self.button = 0;
    }

    /// Highlight a row of the release list.
    pub(super) fn pick_version(&mut self, i: usize) {
        if let Some(v) = &mut self.versions {
            v.index = i;
        }
    }

    pub(super) fn versions_key(&mut self, key: Key) -> Option<Action> {
        let v = self.versions.as_mut()?;
        let n = match &v.items {
            Some(Ok(list)) => list.len(),
            _ => 0,
        };
        match key {
            Key::Up => v.index = v.index.saturating_sub(1),
            Key::Down => v.index = (v.index + 1).min(n.saturating_sub(1)),
            Key::Back | Key::Backspace => self.versions = None,
            Key::Ok if n > 0 => {
                let tag = match &v.items {
                    Some(Ok(list)) => list[v.index].0.clone(),
                    _ => return None,
                };
                let id = v.id.clone();
                self.versions = None;
                // Back on the first button, never on one left over (Uninstall).
                self.button = 0;
                return Some(Action::InstallVersion(id, tag));
            }
            _ => {}
        }
        None
    }

    /// The release list, in place of the description while it is open.
    fn draw_versions(
        &mut self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        area: Rect,
        installed: Option<&str>,
        t: f32,
    ) {
        let fade = |c: Color| c.alpha(t);
        let Some(v) = self.versions.clone() else {
            return;
        };
        let title = self.strings.get("versions.title").to_uppercase();
        fonts.draw(
            gfx,
            &title,
            area.x,
            area.y,
            16.0,
            Weight::Semibold,
            fade(self.pal.faint),
        );
        let say = |gfx: &mut Gfx, fonts: &mut Fonts, msg: &str| {
            let msg = fonts.ellipsize(msg, 21.0, Weight::Regular, area.w);
            fonts.draw(
                gfx,
                &msg,
                area.x,
                area.y + 36.0,
                21.0,
                Weight::Regular,
                fade(self.pal.dim),
            );
        };
        let list = match &v.items {
            None => return say(gfx, fonts, self.strings.get("versions.loading")),
            Some(Err(e)) => {
                return say(
                    gfx,
                    fonts,
                    &self.strings.fmt("versions.failed", &[("e", e)]),
                );
            }
            Some(Ok(list)) if list.is_empty() => {
                return say(gfx, fonts, self.strings.get("versions.none"));
            }
            Some(Ok(list)) => list,
        };
        let row_h = 52.0;
        let top = area.y + 32.0;
        let fit = ((area.h - 32.0) / row_h).floor().max(1.0) as usize;
        let first = v.index.saturating_sub(fit - 1);
        let bare = |s: &str| {
            s.trim_start_matches(|c: char| !c.is_ascii_digit())
                .to_owned()
        };
        for (k, (tag, date)) in list.iter().enumerate().skip(first).take(fit) {
            let r = Rect::new(
                area.x,
                top + (k - first) as f32 * row_h,
                area.w,
                row_h - 8.0,
            );
            let focused = k == v.index;
            if focused {
                gfx.rect(r, 14.0, fade(self.pal.accent.alpha(0.18)));
                gfx.rect(
                    Rect::new(r.x + 6.0, r.y + 12.0, 4.0, r.h - 24.0),
                    2.0,
                    fade(self.pal.accent),
                );
            }
            let mut label = bare(tag);
            if let Some(d) = self.strings.date(date) {
                label = format!("{label}  ·  {d}");
            }
            if installed.map(bare) == Some(bare(tag)) {
                label = format!("{label}  ·  {}", self.strings.get("versions.installed"));
            } else if k == 0 {
                label = format!("{label}  ·  {}", self.strings.get("versions.newest"));
            }
            let (w, c) = if focused {
                (Weight::Semibold, self.pal.text)
            } else {
                (Weight::Regular, self.pal.body)
            };
            let label = fonts.ellipsize(&label, 21.0, w, r.w - 40.0);
            fonts.draw(gfx, &label, r.x + 20.0, r.y + 11.0, 21.0, w, fade(c));
            self.hits.push((r, Hit::Version(k)));
        }
    }

    /// The open app's buttons, the main one first.
    fn buttons(&self) -> Vec<Button> {
        let Some(e) = self.detail.as_ref().and_then(|id| self.catalog.get(id)) else {
            return Vec::new();
        };
        if self.ops.contains_key(&e.package.id) || e.package.manifest.is_none() {
            return Vec::new();
        }
        let id = e.package.id.clone();
        let button = |key: &str, press: Press| Button {
            label: self.strings.get(key).to_owned(),
            press,
        };
        let install = |key| button(key, Press::Do(Action::Install(id.clone())));
        let open = |id: &str| button("detail.open", Press::Do(Action::Launch(id.to_owned())));
        // The same id from another source, usually a fork: switching is a choice,
        // never an "update".
        let from = |repo: &str, version: &str| Button {
            label: self
                .strings
                .fmt("detail.from_alt", &[("src", host(repo)), ("v", version)]),
            press: Press::Do(Action::InstallFrom(id.clone(), repo.to_owned())),
        };
        let alternatives = e
            .alternatives
            .iter()
            .filter_map(|(repo, v)| Some(from(repo, v.as_deref()?)));

        if self.confirming {
            return vec![
                button("detail.cancel", Press::Cancel),
                button(
                    "detail.confirm_uninstall",
                    Press::Do(Action::Uninstall(id.clone())),
                ),
            ];
        }
        let uninstall =
            (!self.is_protected(&id)).then(|| button("detail.uninstall", Press::AskUninstall));
        let mut out = match &e.installed {
            None => {
                let mut v = vec![install("detail.install")];
                // One at most, so the row still fits.
                v.extend(alternatives.take(1));
                v
            }
            // Installed under its other id: open that one, and installing this
            // package takes the install over. Uninstalling is the app's own business.
            Some(_) if let Some(other) = &e.installed_as => {
                vec![open(other), install("detail.reinstall")]
            }
            // Where its updates come from is for the person to say.
            Some(_) if e.follows == Follows::Nobody => {
                let mut v = vec![open(&id)];
                v.extend(e.available_version().map(|version| from(&e.repo, version)));
                v.extend(alternatives.take(1));
                v.extend(uninstall);
                return v;
            }
            Some(_) => {
                let mut v = if e.has_update() {
                    vec![install("detail.update"), open(&id)]
                } else if e.held {
                    // Kept at an older version: offer to let it update again.
                    let unhold = Press::Do(Action::Unhold(id.clone()));
                    vec![open(&id), button("detail.unhold", unhold)]
                } else {
                    vec![open(&id), install("detail.reinstall")]
                };
                v.extend(uninstall);
                v
            }
        };
        let pin = if self.is_pinned(&id) {
            "detail.unpin"
        } else {
            "detail.pin"
        };
        let at = out
            .len()
            .min(if e.installed.is_none() { 1 } else { usize::MAX });
        out.insert(at, button(pin, Press::Do(Action::TogglePin(id.clone()))));
        if e.project_with_versions().is_some() {
            let versions = Press::Do(Action::ShowVersions(id.clone()));
            out.insert(at + 1, button("detail.versions", versions));
        }
        out
    }

    pub(super) fn draw_detail(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, icons: &mut dyn Icons) {
        let Some(e) = self
            .detail
            .as_ref()
            .and_then(|id| self.catalog.get(id))
            .cloned()
        else {
            return;
        };
        let t = self.detail_t.v;
        gfx.flush();
        gfx.rect(
            Rect::new(0.0, 0.0, W, H),
            0.0,
            Color(0.02, 0.03, 0.04, 0.78 * t),
        );
        self.hits.push((Rect::new(0.0, 0.0, W, H), Hit::Backdrop));
        let lift = (1.0 - t) * 40.0;
        let panel = Rect::new(230.0, 110.0 + lift, 1460.0, 860.0);
        self.hits.push((panel, Hit::Panel));
        gfx.shadow(panel, 36.0, 60.0, Color(0.0, 0.0, 0.0, 0.55 * t));
        if self.pal.outline.3 > 0.0 {
            self.pal
                .surface(gfx, panel, 32.0, self.pal.panel_top.alpha(t));
        } else {
            gfx.gradient(
                panel,
                32.0,
                self.pal.panel_top.alpha(t),
                self.pal.panel_bottom.alpha(t),
            );
        }
        self.draw_detail_top(gfx, fonts, icons, &e, panel, t);

        if self.versions.is_some() {
            let area = Rect::new(
                panel.x + 72.0,
                panel.y + 300.0,
                panel.w - 144.0,
                panel.h - 300.0 - 230.0,
            );
            self.draw_versions(gfx, fonts, area, e.installed.as_deref(), t);
        } else {
            self.draw_description(gfx, fonts, icons, &e, panel, t);
        }
        self.draw_detail_footer(gfx, fonts, &e, panel, t);
    }

    /// Icon, title, version line and what is installed.
    fn draw_detail_top(
        &self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        icons: &mut dyn Icons,
        e: &Entry,
        panel: Rect,
        t: f32,
    ) {
        let p = &e.package;
        let fade = |c: Color| c.alpha(t);
        let ir = Rect::new(panel.x + 72.0, panel.y + 72.0, 200.0, 200.0);
        draw_icon(gfx, fonts, icons, e, ir, 44.0, &self.pal, t);
        let tx = panel.x + 324.0;
        let tw = panel.w - 324.0 - 72.0;
        let title = fonts.ellipsize(&p.title, 52.0, Weight::Semibold, tw);
        fonts.draw(
            gfx,
            &title,
            tx,
            panel.y + 76.0,
            52.0,
            Weight::Semibold,
            fade(self.pal.text),
        );

        let mut meta = Vec::new();
        if let Some(v) = e.available_version() {
            meta.push(self.strings.fmt("detail.version", &[("v", v)]));
            if let Some(d) = self
                .release_dates
                .get(&(p.id.clone(), v.to_owned()))
                .and_then(|d| self.strings.date(d))
            {
                meta.push(d);
            }
        }
        meta.push(self.strings.fmt("detail.from", &[("host", host(&e.repo))]));
        if let Some(m) = &p.manifest {
            if let Some(size) = m.ipk_size {
                meta.push(format!("{:.1} MB", size as f64 / 1_048_576.0));
            }
            match m.root_required {
                RootRequired::Yes => meta.push(self.strings.get("detail.root_yes").to_owned()),
                RootRequired::Optional => {
                    meta.push(self.strings.get("detail.root_optional").to_owned())
                }
                _ => {}
            }
        }
        if let Some(v) = &p.webos_release {
            meta.push(self.strings.fmt("detail.webos", &[("v", v)]));
        }
        let meta = fonts.ellipsize(&meta.join("  ·  "), 21.0, Weight::Regular, tw);
        fonts.draw(
            gfx,
            &meta,
            tx,
            panel.y + 150.0,
            21.0,
            Weight::Regular,
            fade(self.pal.dim),
        );
        if let Some(v) = &e.installed {
            let key = if e.held {
                "detail.held_version"
            } else {
                "detail.installed_version"
            };
            let label = self.strings.fmt(key, &[("v", v)]);
            pill(
                gfx,
                fonts,
                &label,
                tx,
                panel.y + 192.0,
                if e.has_update() {
                    self.pal.accent.alpha(0.18 * t)
                } else {
                    self.pal.good.alpha(0.16 * t)
                },
                fade(if e.has_update() {
                    self.pal.accent
                } else {
                    self.pal.good
                }),
            );
        }
    }

    /// The description, a screenshot beside it and the release notes below.
    fn draw_description(
        &self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        icons: &mut dyn Icons,
        e: &Entry,
        panel: Rect,
        t: f32,
    ) {
        let p = &e.package;
        let fade = |c: Color| c.alpha(t);
        let body = p
            .manifest
            .as_ref()
            .and_then(|m| m.app_description.clone())
            .filter(|d| Some(d) != p.short_description.as_ref())
            .map(|d| format!("{}\n\n{d}", p.short_description.clone().unwrap_or_default()))
            .or_else(|| p.short_description.clone())
            .unwrap_or_default();
        // A screenshot on the right when the app has any; the text keeps to the left.
        let mut text_w = panel.w - 144.0;
        if !p.screenshots.is_empty() {
            let shot = &p.screenshots[self.shot % p.screenshots.len()];
            let (sw, sh) = (576.0, 324.0);
            let r = Rect::new(panel.x + panel.w - 72.0 - sw, panel.y + 250.0, sw, sh);
            text_w -= sw + 48.0;
            if icons.picture(&shot.url) {
                gfx.picture(r, 18.0, t);
            } else {
                self.pal.surface(gfx, r, 18.0, fade(self.pal.raised));
            }
            let n = p.screenshots.len();
            let label = match &shot.caption {
                Some(c) if n > 1 => format!("{}/{n}  ·  {c}", self.shot % n + 1),
                Some(c) => c.clone(),
                None if n > 1 => format!("{}/{n}", self.shot % n + 1),
                None => String::new(),
            };
            let label = fonts.ellipsize(&label, 17.0, Weight::Regular, sw);
            fonts.draw(
                gfx,
                &label,
                r.x,
                r.y + sh + 12.0,
                17.0,
                Weight::Regular,
                fade(self.pal.faint),
            );
        }
        let mut y = panel.y + 290.0;
        for line in fonts.wrap(&strip_markup(&body), 24.0, Weight::Regular, text_w, 9) {
            fonts.draw(
                gfx,
                &line,
                panel.x + 72.0,
                y,
                24.0,
                Weight::Regular,
                fade(self.pal.body),
            );
            y += 36.0;
        }
        // What changed in this version, from the project's releases feed, in
        // whatever room the description left above the source line.
        let notes = e.available_version().and_then(|v| {
            self.release_notes
                .get(&(p.id.clone(), v.to_owned()))
                .map(|n| (v, n))
        });
        let bottom = panel.y + panel.h - 220.0;
        if let Some((v, notes)) = notes
            && bottom - (y + 30.0) > 60.0
        {
            y += 24.0;
            fonts.draw(
                gfx,
                &self.strings.fmt("detail.notes", &[("v", v)]).to_uppercase(),
                panel.x + 72.0,
                y,
                16.0,
                Weight::Semibold,
                fade(self.pal.faint),
            );
            y += 34.0;
            let max = ((bottom - y) / 30.0).floor().max(1.0) as usize;
            for line in fonts.wrap(notes, 20.0, Weight::Regular, text_w, max) {
                fonts.draw(
                    gfx,
                    &line,
                    panel.x + 72.0,
                    y,
                    20.0,
                    Weight::Regular,
                    fade(self.pal.dim),
                );
                y += 30.0;
            }
        }
    }

    /// The source link, and the buttons or the progress of what is running.
    fn draw_detail_footer(
        &mut self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        e: &Entry,
        panel: Rect,
        t: f32,
    ) {
        let p = &e.package;
        let fade = |c: Color| c.alpha(t);
        // One line above the buttons: what needs an answer or went wrong comes
        // before the link to the project.
        let source = p.manifest.as_ref().and_then(|m| m.source_url.as_deref());
        let line = if self.confirming {
            let question = self
                .strings
                .fmt("detail.uninstall_question", &[("t", &p.title)]);
            Some((question, 22.0, self.pal.text))
        } else if let Some(e) = self.errors.get(&p.id) {
            let text = self.strings.fmt("detail.failed", &[("e", e)]);
            Some((text, 18.0, self.pal.bad))
        } else if e.installed.is_some() && e.follows == Follows::Nobody {
            let text = self.strings.get("detail.pick_source").to_owned();
            Some((text, 18.0, self.pal.warn))
        } else {
            source.map(|src| {
                let text = self.strings.fmt("detail.source", &[("url", src)]);
                (text, 18.0, self.pal.faint)
            })
        };
        if let Some((text, size, color)) = line {
            let text = fonts.ellipsize(&text, size, Weight::Regular, panel.w - 144.0);
            fonts.draw(
                gfx,
                &text,
                panel.x + 72.0,
                panel.y + panel.h - 196.0,
                size,
                Weight::Regular,
                fade(color),
            );
        }

        let by = panel.y + panel.h - 132.0;
        if let Some(op) = self.ops.get(&p.id) {
            fonts.draw(
                gfx,
                &op.status,
                panel.x + 72.0,
                by + 4.0,
                22.0,
                Weight::Semibold,
                fade(self.pal.text),
            );
            let bar = Rect::new(panel.x + 72.0, by + 48.0, panel.w - 144.0, 10.0);
            self.progress_bar(gfx, bar, &p.id, t);
        } else if p.manifest.is_none() {
            fonts.draw(
                gfx,
                self.strings.get("detail.no_manifest"),
                panel.x + 72.0,
                by + 20.0,
                21.0,
                Weight::Regular,
                fade(self.pal.dim),
            );
        } else if self.versions.is_none() {
            // While the release list is open the keys and clicks are for it.
            let mut x = panel.x + 72.0;
            let buttons = self.buttons();
            self.button = self.button.min(buttons.len().saturating_sub(1));
            for (i, Button { label, press }) in buttons.iter().enumerate() {
                let w = fonts.measure(label, 24.0, Weight::Semibold) + 88.0;
                let r = Rect::new(x, by, w.max(200.0), 72.0);
                let focused = self.focus == Focus::Detail && i == self.button;
                let primary =
                    i == 0 && !matches!(press, Press::Do(Action::Launch(_)) | Press::Cancel);
                let (bg, fg) = self.pal.button(focused, primary);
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
                self.hits.push((r, Hit::Button(i)));
                x += r.w + 20.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Strings;
    use homecraft_core::catalog::{Catalog, HOMEBREW_CHANNEL};
    use homecraft_core::category::CategoryMap;
    use homecraft_core::repo::{RepoIndex, parse_index};
    use std::collections::HashMap;

    fn source(id: &str, version: &str) -> RepoIndex {
        let json = format!(
            r#"{{"packages":[{{"id":"{id}","title":"{id}","manifest":{{"id":"{id}","version":"{version}",
            "ipkUrl":"a.ipk","sourceUrl":"https://github.com/o/for-{version}","ipkHash":{{"sha256":"{}"}}}}}}]}}"#,
            "a".repeat(64)
        );
        parse_index(json.as_bytes(), "https://r/apps.json").unwrap()
    }

    /// The page of `id`, installed at 1.0, with these sources: (URL, version).
    fn page(id: &str, sources: &[(&str, &str)]) -> App {
        let indexes: Vec<(&str, RepoIndex)> =
            sources.iter().map(|(u, v)| (*u, source(id, v))).collect();
        let mut app = App::new(Strings::new("en"));
        app.set_catalog(Catalog::build(
            indexes.iter().map(|(u, i)| (*u, i)),
            &CategoryMap::default(),
            &HashMap::from([(id.to_owned(), "1.0".to_owned())]),
            &HashMap::new(),
        ));
        app.show_detail(id);
        app
    }

    fn labels(app: &App) -> Vec<String> {
        app.buttons().into_iter().map(|b| b.label).collect()
    }

    #[test]
    fn uninstalling_takes_a_yes() {
        let mut app = page("a.b", &[("https://r/x.json", "1.0")]);
        app.button = labels(&app).iter().position(|l| l == "Uninstall").unwrap();
        assert_eq!(app.key(Key::Ok), None);
        assert_eq!(labels(&app), ["Cancel", "Yes, uninstall"]);
        assert_eq!(app.key(Key::Ok), None, "Cancel has the focus");
        assert!(labels(&app).contains(&"Open".to_owned()));

        app.button = labels(&app).iter().position(|l| l == "Uninstall").unwrap();
        app.key(Key::Ok);
        app.key(Key::Right);
        assert_eq!(app.key(Key::Ok), Some(Action::Uninstall("a.b".into())));
    }

    #[test]
    fn the_homebrew_channel_and_homecraft_have_no_uninstall() {
        let app = page(HOMEBREW_CHANNEL, &[("https://r/x.json", "1.0")]);
        assert!(!labels(&app).contains(&"Uninstall".to_owned()));
        let mut app = page("me.app", &[("https://r/x.json", "1.0")]);
        app.own_id = "me.app".into();
        assert!(!labels(&app).contains(&"Uninstall".to_owned()));
    }

    #[test]
    fn an_app_of_unknown_origin_asks_for_its_source() {
        let mut app = page(
            "a.b",
            &[("https://one/x.json", "1.1"), ("https://two/x.json", "9.0")],
        );
        assert_eq!(
            labels(&app),
            ["Open", "From two · 9.0", "From one · 1.1", "Uninstall"]
        );
        app.button = 2;
        assert_eq!(
            app.key(Key::Ok),
            Some(Action::InstallFrom(
                "a.b".into(),
                "https://one/x.json".into()
            ))
        );
    }

    #[test]
    fn a_click_picks_what_is_under_it_with_the_versions_open() {
        let mut app = page("a.b", &[("https://r/x.json", "2.0")]);
        app.button = labels(&app)
            .iter()
            .position(|l| l == "Other versions")
            .unwrap();
        assert_eq!(app.key(Key::Ok), Some(Action::ShowVersions("a.b".into())));
        let tag = |t: &str| (t.to_owned(), "2026-01-01".to_owned());
        app.set_versions("a.b", Ok(vec![tag("v2.0"), tag("v1.0")]));
        app.hits = vec![(Rect::new(0.0, 0.0, 10.0, 10.0), Hit::Version(1))];
        assert_eq!(
            app.pointer_click(5.0, 5.0),
            Some(Action::InstallVersion("a.b".into(), "v1.0".into()))
        );
    }

    #[test]
    fn the_page_of_an_app_that_goes_away_closes() {
        let mut app = page("a.b", &[("https://r/x.json", "1.0")]);
        assert_eq!(app.detail_id(), Some("a.b"));
        app.set_catalog(Catalog::default());
        assert_eq!(app.detail_id(), None);
        app.key(Key::Back);
        assert_ne!(app.focus, Focus::Detail);
    }
}
