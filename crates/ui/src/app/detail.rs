//! The detail panel over the grid: one app, its versions and its actions.

use super::Key;
use super::widgets::{Mark, count_text, draw_icon, host, pill, size_text, strip_markup};
use super::{Action, App, Focus, H, Hit, Icons, Picture, W};
use crate::gfx::{Color, Gfx, Rect};
use crate::text::{Fonts, Weight};
use homecraft_core::catalog::{Entry, Follows};
use homecraft_core::repo::{RootRequired, Screenshot};
use homecraft_core::source::Project;

/// The list shown over an app's detail: its variants, when it has them, and then
/// its releases.
#[derive(Debug, Clone)]
pub(super) struct VersionList {
    pub id: String,
    /// Whose releases it lists: the app's source and project when it opened.
    pub of: (String, Option<Project>),
    /// Only the variants of this source, to pick one.
    pub asking: Option<String>,
    /// None while loading.
    pub items: Option<Result<Vec<(String, String)>, String>>,
    pub index: usize,
}

/// The screenshot whose turn it is. Until it loads, the picture on screen is
/// still the one before.
struct Shown {
    shot: Screenshot,
    /// Its place among the app's, and how many there are.
    at: usize,
    of: usize,
}

struct Button {
    label: String,
    press: Press,
}

/// A row of a `VersionList`.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum VersionRow {
    /// A build, by its source and its name.
    Variant(String, String),
    /// A release, by its tag.
    Release(String),
}

enum Press {
    Do(Action),
    /// Turns the row of buttons into a question.
    AskUninstall,
    /// Opens the list of the variants this source has, to pick one.
    AskVariant(String),
    Cancel,
}

impl App {
    pub(super) fn detail_key(&mut self, key: Key) -> Option<Action> {
        if self.full {
            match key {
                Key::Left => self.change_shot(-1),
                Key::Right => self.change_shot(1),
                Key::Ok | Key::Back | Key::Backspace => self.close_full(false),
                Key::Up | Key::Down => {}
            }
            return None;
        }
        if self.on_shot && self.open_shots() > 0 {
            match key {
                Key::Left => self.change_shot(-1),
                Key::Right => self.change_shot(1),
                Key::Ok => self.open_full(),
                Key::Down | Key::Back | Key::Backspace => self.on_shot = false,
                Key::Up => {}
            }
            return None;
        }
        self.on_shot = false;
        let mut buttons = self.buttons();
        match key {
            Key::Up if self.shot_ready.is_some() && self.open_shots() > 0 && !self.confirming => {
                self.on_shot = true;
            }
            Key::Left => self.button = self.button.saturating_sub(1),
            Key::Right => self.button = (self.button + 1).min(buttons.len().saturating_sub(1)),
            Key::Ok if self.button < buttons.len() => {
                match buttons.swap_remove(self.button).press {
                    Press::Do(action) => {
                        self.confirming = false;
                        if let Action::ShowVersions(id) = &action
                            && let Some(of) = self.catalog.get(id).map(origin)
                        {
                            self.versions = Some(VersionList {
                                id: id.clone(),
                                of,
                                asking: None,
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
                    Press::AskVariant(repo) => {
                        let id = self.detail.clone()?;
                        self.ask_variant(&id, repo);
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

    /// How many screenshots the open page has.
    pub(super) fn open_shots(&self) -> usize {
        let open = self.detail.as_ref().and_then(|id| self.catalog.get(id));
        open.map_or(0, |e| self.shots(e).0.len())
    }

    /// Fill the screen with the screenshot. It stays on that one.
    pub(super) fn open_full(&mut self) {
        if self.shot_ready.is_some() {
            self.on_shot = true;
            self.shot_by_hand = true;
            self.full = true;
            self.full_t.to = 1.0;
        }
    }

    /// Back to the page: `at_once`, or shrinking into its place there.
    pub(super) fn close_full(&mut self, at_once: bool) {
        self.full = false;
        self.full_t.to = 0.0;
        if at_once {
            self.full_t.v = 0.0;
        }
    }

    /// The same screenshot has been up for a moment. Decoding the large ones
    /// passed on the way to another would keep the TV busy for nothing.
    pub(super) fn shot_settled(&self) -> bool {
        matches!(&self.shot_ready, Some((_, t)) if self.now - t > 0.25)
    }

    /// Show the screenshot `step` places from this one, and leave it there.
    pub(super) fn change_shot(&mut self, step: isize) {
        let n = self.open_shots() as isize;
        if n > 1 {
            self.shot = (self.shot as isize % n + step).rem_euclid(n) as usize;
            self.shot_by_hand = true;
        }
    }

    pub(super) fn ask_variant(&mut self, id: &str, repo: String) {
        // The likeliest first, for the person to confirm.
        let likely = self.catalog.get(id).filter(|e| e.repo == repo);
        let index = likely
            .and_then(|e| {
                let same = |v: &Option<String>| *v == e.installed;
                e.variants.iter().position(|(_, v)| same(v))
            })
            .unwrap_or(0);
        let Some(of) = self.catalog.get(id).map(origin) else {
            return;
        };
        self.versions = Some(VersionList {
            id: id.to_owned(),
            of,
            asking: Some(repo),
            items: Some(Ok(Vec::new())),
            index,
        });
    }

    /// The rows of the open list, as the catalogue has them now.
    fn version_rows(&self) -> Vec<VersionRow> {
        let Some((v, e)) = self
            .versions
            .as_ref()
            .and_then(|v| Some((v, self.catalog.get(&v.id)?)))
        else {
            return Vec::new();
        };
        let repo = v.asking.as_deref().unwrap_or(&e.repo);
        let variants = variants_in(e, repo)
            .iter()
            .map(|(name, _)| VersionRow::Variant(repo.to_owned(), name.clone()));
        let releases = match &v.items {
            Some(Ok(list)) => list.as_slice(),
            _ => &[],
        };
        let releases = releases.iter().map(|(t, _)| VersionRow::Release(t.clone()));
        variants.chain(releases).collect()
    }

    /// The row with the focus in the open list.
    pub(super) fn version_row(&self) -> Option<VersionRow> {
        let index = self.versions.as_ref()?.index;
        self.version_rows().into_iter().nth(index)
    }

    /// The catalogue changed under the open list: the focus stays on the same
    /// row, and without it the list closes. OK must not land on another, nor on
    /// the same tag of another project.
    pub(super) fn keep_version_row(&mut self, row: Option<VersionRow>) {
        let moved = self
            .versions
            .as_ref()
            .is_some_and(|v| self.catalog.get(&v.id).map(origin).as_ref() != Some(&v.of));
        if moved {
            self.versions = None;
            return;
        }
        let nowhere = row.is_none();
        let at = row.and_then(|row| self.version_rows().iter().position(|r| *r == row));
        match (&mut self.versions, at) {
            (Some(v), Some(at)) => v.index = at,
            // Nothing had the focus: still loading, or nothing to list.
            (Some(v), None) if nowhere && v.asking.is_none() => v.index = 0,
            _ => self.versions = None,
        }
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
        let rows = self.version_rows();
        let v = self.versions.as_mut()?;
        match key {
            Key::Up => v.index = v.index.saturating_sub(1),
            Key::Down => v.index = (v.index + 1).min(rows.len().saturating_sub(1)),
            Key::Back | Key::Backspace => self.versions = None,
            Key::Ok => {
                let id = v.id.clone();
                let action = match rows.into_iter().nth(v.index)? {
                    VersionRow::Variant(repo, name) => Action::InstallVariant(id, repo, name),
                    VersionRow::Release(tag) => Action::InstallVersion(id, tag),
                };
                self.versions = None;
                // Back on the first button, never on one left over (Uninstall).
                self.button = 0;
                return Some(action);
            }
            _ => {}
        }
        None
    }

    /// The release list, in place of the description while it is open.
    fn draw_versions(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, area: Rect, e: &Entry, t: f32) {
        let fade = |c: Color| c.alpha(t);
        let Some(v) = self.versions.clone() else {
            return;
        };
        let repo = v.asking.as_deref().unwrap_or(&e.repo);
        let variants = variants_in(e, repo);
        // The installed one is of this source, as far as it is known.
        let own = e.installed.is_some() && repo == e.repo && e.follows != Follows::Nobody;
        let title = match (v.asking.is_some(), variants.is_empty()) {
            (true, _) if own => self.strings.get("versions.which").to_owned(),
            (true, _) => self.strings.get("versions.pick").to_owned(),
            (_, true) => self.strings.upper(self.strings.get("versions.title")),
            _ => self
                .strings
                .upper(self.strings.get("versions.title_variants")),
        };
        fonts.draw(
            gfx,
            &title,
            area.x,
            area.y,
            16.0,
            Weight::Semibold,
            fade(self.pal.faint),
        );
        let installed = e.installed.as_deref();
        let row_h = 52.0;
        let top = area.y + 32.0;
        let fit = ((area.h - 32.0) / row_h).floor().max(1.0) as usize;
        let first = v.index.saturating_sub(fit - 1);
        let bare = |s: &str| {
            s.trim_start_matches(|c: char| !c.is_ascii_digit())
                .to_owned()
        };
        let mut rows: Vec<String> = Vec::new();
        for (name, version) in variants {
            let mut label = self.variant_name(name).to_owned();
            if let Some(version) = version {
                label = format!("{label}  ·  {version}");
            }
            if own && !e.variant_unknown && e.variant.as_ref() == Some(name) {
                label = format!("{label}  ·  {}", self.strings.get("versions.installed"));
            }
            rows.push(label);
        }
        let releases = match &v.items {
            Some(Ok(list)) => list.as_slice(),
            _ => &[],
        };
        for (k, (tag, date)) in releases.iter().enumerate() {
            let mut label = bare(tag);
            if let Some(d) = self.strings.date(date) {
                label = format!("{label}  ·  {d}");
            }
            // With variants, the row of the one installed says it.
            if variants.is_empty() && installed.map(bare) == Some(bare(tag)) {
                label = format!("{label}  ·  {}", self.strings.get("versions.installed"));
            } else if k == 0 {
                label = format!("{label}  ·  {}", self.strings.get("versions.newest"));
            }
            rows.push(label);
        }
        for (k, label) in rows.iter().enumerate().skip(first).take(fit) {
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
            let (w, c) = if focused {
                (Weight::Semibold, self.pal.text)
            } else {
                (Weight::Regular, self.pal.body)
            };
            let label = fonts.ellipsize(label, 21.0, w, r.w - 40.0);
            fonts.draw(gfx, &label, r.x + 20.0, r.y + 11.0, 21.0, w, fade(c));
            self.hits.push((r, Hit::Version(k)));
        }
        // Under the variants, or alone: why there are no releases.
        let note = match &v.items {
            None => self.strings.get("versions.loading").to_owned(),
            Some(Err(e)) => self.strings.fmt("versions.failed", &[("e", e)]),
            Some(Ok(list)) if list.is_empty() && rows.is_empty() => {
                self.strings.get("versions.none").to_owned()
            }
            Some(Ok(_)) => return,
        };
        let note = fonts.ellipsize(&note, 21.0, Weight::Regular, area.w);
        fonts.draw(
            gfx,
            &note,
            area.x,
            top + 4.0 + rows.len().min(fit) as f32 * row_h,
            21.0,
            Weight::Regular,
            fade(self.pal.dim),
        );
    }

    fn variant_name<'a>(&'a self, name: &'a str) -> &'a str {
        if name.is_empty() {
            self.strings.get("versions.standard")
        } else {
            name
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
        let install = |key| {
            let press = if e.variant_unknown {
                Press::AskVariant(e.repo.clone())
            } else {
                Press::Do(Action::Install(id.clone()))
            };
            button(key, press)
        };
        let open = |id: &str| button("detail.open", Press::Do(Action::Launch(id.to_owned())));
        // The same id from another source, usually a fork: switching is a choice,
        // never an "update".
        let from = |repo: &str, version: &str| Button {
            label: self
                .strings
                .fmt("detail.from_alt", &[("src", host(repo)), ("v", version)]),
            press: if variants_in(e, repo).is_empty() {
                Press::Do(Action::InstallFrom(id.clone(), repo.to_owned()))
            } else {
                Press::AskVariant(repo.to_owned())
            },
        };
        let alternatives = e
            .alternatives
            .iter()
            .filter_map(|o| Some(from(&o.repo, o.version.as_deref()?)));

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
                let mut first = install("detail.install");
                if let Some(name) = &e.variant {
                    let name = self.variant_name(name);
                    first.label = self.strings.fmt("detail.install_variant", &[("v", name)]);
                }
                let mut v = vec![first];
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
        let versions = Press::Do(Action::ShowVersions(id.clone()));
        if !e.variants.is_empty() {
            out.insert(at + 1, button("detail.variants", versions));
        } else if e.project_with_versions().is_some() {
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
            self.draw_versions(gfx, fonts, area, &e, t);
        } else {
            let shown = self.shot_now(icons, &e);
            if let Some(s) = &shown
                && self.shot_ready.is_some()
            {
                self.shot_hits(shot_rect(panel), s.of, 80.0);
            }
            self.draw_description(gfx, fonts, &e, shown, panel, t);
        }
        self.draw_detail_footer(gfx, fonts, &e, panel, t);
    }

    /// What the pointer can do on a screenshot in `r`, one `of` so many: change
    /// it at the sides, and fill the screen or leave it in the middle.
    fn shot_hits(&mut self, r: Rect, of: usize, side: f32) {
        self.hits.push((r, Hit::ShotFull));
        if of > 1 {
            let left = Rect::new(r.x, r.y, side, r.h);
            self.hits.push((left, Hit::Shot(-1)));
            let right = Rect::new(r.x + r.w - side, r.y, side, r.h);
            self.hits.push((right, Hit::Shot(1)));
        }
    }

    /// The screenshot over everything, growing out of its place on the page.
    pub(super) fn draw_full(&mut self, gfx: &mut Gfx, fonts: &mut Fonts, icons: &mut dyn Icons) {
        let t = self.full_t.v;
        if t == 0.0 {
            if !self.full {
                icons.close_large();
            }
            return;
        }
        let open = self.detail.as_ref().and_then(|id| self.catalog.get(id));
        let (shots, from_readme) = open.map_or((Vec::new(), false), |e| self.shots(e));
        let screen = Rect::new(0.0, 0.0, W, H);
        let at = self.shot % shots.len().max(1);
        let Some(shot) = shots.get(at) else {
            return self.close_full(true);
        };
        gfx.rect(screen, 0.0, Color(0.0, 0.0, 0.0, t));
        let place = shot_rect(Rect::new(230.0, 110.0, 1460.0, 860.0));
        let radius = 18.0 * (1.0 - t);
        // The small one first, and the large one over it when it is there: whole,
        // where the small one is cut to the shape of its place.
        let here = matches!(&self.shot_ready, Some((u, _)) if *u == shot.url);
        let large = (here && self.shot_settled())
            .then(|| icons.large(&shot.url, from_readme))
            .flatten();
        match large {
            Some((w, h)) => {
                let k = (W / w).min(H / h);
                let (w, h) = (w * k, h * k);
                let whole = Rect::new((W - w) / 2.0, (H - h) / 2.0, w, h);
                gfx.large(place.lerp(&whole, t), radius, 1.0);
            }
            None => gfx.picture(place.lerp(&screen, t), radius, 1.0),
        }
        if shots.len() > 1 {
            let label = format!("‹   {}/{}   ›", at + 1, shots.len());
            let w = fonts.measure(&label, 20.0, Weight::Semibold) + 48.0;
            let b = Rect::new((W - w) / 2.0, H - 76.0, w, 44.0);
            gfx.rect(b, 22.0, Color(0.0, 0.0, 0.0, 0.6 * t));
            let white = Color(1.0, 1.0, 1.0, 0.9 * t);
            let (x, y) = (b.x + 24.0, b.y + 10.0);
            fonts.draw(gfx, &label, x, y, 20.0, Weight::Semibold, white);
        }
        let of = shots.len();
        // Nothing under it takes a click, not even while it opens or closes.
        self.hits.clear();
        self.hits.push((screen, Hit::Panel));
        if self.full {
            self.shot_hits(screen, of, 240.0);
        }
    }

    /// Ask for the screenshot whose turn it is. Those that cannot be shown leave
    /// the list; a README's get their place once one of them proves good.
    fn shot_now(&mut self, icons: &mut dyn Icons, e: &Entry) -> Option<Shown> {
        loop {
            let (shots, from_readme) = self.shots(e);
            let at = self.shot % shots.len().max(1);
            let shot = shots.get(at)?.clone();
            let picture = icons.picture(&shot.url, from_readme);
            match picture {
                Picture::Failed => {
                    self.shots_failed.insert(shot.url);
                    continue;
                }
                Picture::Ready => {
                    self.shots_seen.insert(shot.url.clone());
                    self.shot_fade.to = 1.0;
                    if self.shot_ready.as_ref().is_none_or(|(u, _)| *u != shot.url) {
                        self.shot_ready = Some((shot.url.clone(), self.now));
                    }
                    // Its neighbours, so that changing does not have to wait.
                    let n = shots.len();
                    for k in [(at + 1) % n, (at + n - 1) % n] {
                        if k != at {
                            icons.preload(&shots[k].url, from_readme);
                        }
                    }
                }
                Picture::Loading => {}
            }
            let place = !from_readme || shots.iter().any(|s| self.shots_seen.contains(&s.url));
            return place.then_some(Shown {
                of: shots.len(),
                at,
                shot,
            });
        }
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
        if let Some(name) = e.variant.as_ref().filter(|_| !e.variant_unknown) {
            meta.push(self.variant_name(name).to_owned());
        }
        meta.push(self.strings.fmt("detail.from", &[("host", host(&e.repo))]));
        if let Some(m) = &p.manifest {
            if let Some(size) = m.ipk_size {
                meta.push(size_text(size));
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
        let mut x = tx;
        if let Some(v) = &e.installed {
            let key = if e.held {
                "detail.held_version"
            } else {
                "detail.installed_version"
            };
            let label = self.strings.fmt(key, &[("v", v)]);
            x += pill(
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
            ) + 28.0;
        }
        for (mark, n) in [(Mark::Star, p.stars), (Mark::Download, p.downloads)] {
            let Some(n) = n.filter(|n| *n > 0) else {
                continue;
            };
            let (y, size) = (panel.y + 195.0, 19.0);
            let color = mark.color(&self.pal, self.pal.dim);
            mark.draw(gfx, fonts, x, y, size, fade(color));
            x += mark.width(size);
            let text = count_text(n);
            let color = fade(self.pal.dim);
            x += fonts.draw(gfx, &text, x, y, size, Weight::Semibold, color) + 28.0;
        }
    }

    /// The description, a screenshot beside it and the release notes below.
    fn draw_description(
        &self,
        gfx: &mut Gfx,
        fonts: &mut Fonts,
        e: &Entry,
        shown: Option<Shown>,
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
        if let Some(Shown { shot, at, of: n }) = shown {
            let r = shot_rect(panel);
            let (sw, sh) = (r.w, r.h);
            text_w -= sw + 48.0;
            // Empty until the first one is there, which then fades in.
            if self.shot_ready.is_some() {
                gfx.picture(r, 18.0, t * self.shot_fade.v);
            }
            let several = n > 1 && self.shot_ready.is_some();
            let here = self.shot_ready.is_some();
            if here && self.on_shot {
                gfx.outline(r.inflate(5.0), 23.0, 4.0, fade(self.pal.ring));
            }
            if several && self.on_shot {
                for (x, arrow) in [(r.x + 14.0, "‹"), (r.x + r.w - 54.0, "›")] {
                    let b = Rect::new(x, r.y + r.h / 2.0 - 20.0, 40.0, 40.0);
                    gfx.rect(b, 20.0, Color(0.0, 0.0, 0.0, 0.6 * t));
                    let w = fonts.measure(arrow, 30.0, Weight::Semibold);
                    let white = Color(1.0, 1.0, 1.0, t);
                    let (x, y) = (b.x + (b.w - w) / 2.0, b.y + 1.0);
                    fonts.draw(gfx, arrow, x, y, 30.0, Weight::Semibold, white);
                }
            }
            let mut label_w = sw;
            if here {
                let hint = self.strings.get(match (self.on_shot, several) {
                    (true, _) => "detail.shot_open",
                    (_, true) => "detail.shots_hint",
                    _ => "detail.shot_hint",
                });
                let w = fonts.measure(hint, 17.0, Weight::Regular);
                let (x, y) = (r.x + sw - w, r.y + sh + 12.0);
                fonts.draw(gfx, hint, x, y, 17.0, Weight::Regular, fade(self.pal.faint));
                label_w -= w + 24.0;
            }
            let label = match &shot.caption {
                Some(c) if n > 1 => format!("{}/{n}  ·  {c}", at + 1),
                Some(c) => c.clone(),
                None if n > 1 => format!("{}/{n}", at + 1),
                None => String::new(),
            };
            let label = fonts.ellipsize(&label, 17.0, Weight::Regular, label_w);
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
                &self
                    .strings
                    .upper(&self.strings.fmt("detail.notes", &[("v", v)])),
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
        } else if e.variant_unknown {
            let text = self.strings.get("detail.which_variant").to_owned();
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
                let focused = self.focus == Focus::Detail && i == self.button && !self.on_shot;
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

fn shot_rect(panel: Rect) -> Rect {
    let (w, h) = (576.0, 324.0);
    Rect::new(panel.x + panel.w - 72.0 - w, panel.y + 250.0, w, h)
}

/// Where `e` and its releases come from.
fn origin(e: &Entry) -> (String, Option<Project>) {
    (e.repo.clone(), e.project_with_versions())
}

/// The builds `repo` has of `e`, when there are several to choose from.
fn variants_in<'a>(e: &'a Entry, repo: &str) -> &'a [(String, Option<String>)] {
    if e.repo == repo {
        return &e.variants;
    }
    let other = e.alternatives.iter().find(|o| o.repo == repo);
    other.map_or(&[], |o| &o.variants)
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

    /// Pictures that load only when they are let to.
    #[derive(Default)]
    struct Slow {
        loaded: Vec<String>,
        asked: Vec<String>,
    }

    impl Icons for Slow {
        fn slot(&mut self, _: &str) -> Option<usize> {
            None
        }
        fn picture(&mut self, url: &str, _: bool) -> Picture {
            if self.loaded.iter().any(|u| u == url) {
                Picture::Ready
            } else {
                Picture::Loading
            }
        }
        fn preload(&mut self, url: &str, _: bool) {
            self.asked.push(url.to_owned());
        }
    }

    #[test]
    fn screenshots_are_changed_by_hand_and_then_stay() {
        let mut app = page("a.b", &[("https://r/x.json", "1.0")]);
        let urls = ["one", "two", "three"].map(str::to_owned);
        app.set_readme_pictures("a.b", urls.to_vec());
        let e = app.entry("a.b").unwrap().clone();
        let mut icons = Slow::default();
        let at = |app: &mut App, icons: &mut Slow| app.shot_now(icons, &e).map(|s| s.at);
        assert_eq!(at(&mut app, &mut icons), None);
        app.key(Key::Up);
        assert!(!app.on_shot, "nothing to see yet");
        icons.loaded.push("one".into());
        assert_eq!(at(&mut app, &mut icons), Some(0));
        assert_eq!(icons.asked, ["two", "three"], "both sides");
        // By themselves, only once each has been on screen for a while.
        app.now += 6.0;
        app.update(0.0);
        assert_eq!(at(&mut app, &mut icons), Some(1));
        app.now += 60.0;
        app.update(0.0);
        assert_eq!(at(&mut app, &mut icons), Some(1), "it has not loaded");

        app.key(Key::Up);
        app.key(Key::Left);
        app.key(Key::Left);
        assert_eq!(at(&mut app, &mut icons), Some(2), "round the end");
        icons.loaded.push("three".into());
        at(&mut app, &mut icons);
        app.now += 60.0;
        app.update(0.0);
        assert_eq!(at(&mut app, &mut icons), Some(2), "it stays");
        // Down, and the keys are for the buttons again.
        app.key(Key::Down);
        app.key(Key::Right);
        assert_eq!((app.button, app.shot), (1, 2));
        app.hits = vec![(Rect::new(0.0, 0.0, 10.0, 10.0), Hit::Shot(1))];
        app.pointer_click(5.0, 5.0);
        assert_eq!(at(&mut app, &mut icons), Some(0));
    }

    #[test]
    fn a_screenshot_fills_the_screen_and_back_returns_to_the_page() {
        let mut app = page("a.b", &[("https://r/x.json", "1.0")]);
        app.set_readme_pictures("a.b", vec!["one".into(), "two".into()]);
        let e = app.entry("a.b").unwrap().clone();
        let mut icons = Slow {
            loaded: vec!["one".into(), "two".into()],
            ..Slow::default()
        };
        app.shot_now(&mut icons, &e);
        app.key(Key::Up);
        app.key(Key::Ok);
        assert!(app.full);
        // The large one waits for the person to stop at one.
        assert!(!app.shot_settled() && app.update(0.1));
        app.key(Key::Right);
        assert_eq!((app.shot, app.full), (1, true));
        app.now += 60.0;
        app.update(0.0);
        assert_eq!(app.shot, 1, "it does not move on by itself");
        app.key(Key::Back);
        assert!(!app.full && app.on_shot);
        assert_eq!(app.detail_id(), Some("a.b"), "the page is still there");
        // With the pointer: in by the middle, and out the same way.
        app.hits = vec![(Rect::new(0.0, 0.0, 10.0, 10.0), Hit::ShotFull)];
        app.pointer_click(5.0, 5.0);
        assert!(app.full);
        app.pointer_click(5.0, 5.0);
        assert!(!app.full);
        // The page going away takes it along.
        app.pointer_click(5.0, 5.0);
        app.set_catalog(Catalog::default());
        assert!(!app.full && app.full_t.v == 0.0);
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

    /// The page of "a.b", installed at 1.0 with nobody saying which build, from
    /// a source with these: (name, version).
    fn variants(app: &mut App, builds: &[(&str, &str)]) {
        let packages: Vec<String> = builds
            .iter()
            .map(|(name, version)| {
                format!(
                    r#"{{"id":"a.b","title":"App","variant":"{name}","manifest":{{"id":"a.b",
                    "version":"{version}","ipkUrl":"a.ipk","ipkHash":{{"sha256":"{}"}}}}}}"#,
                    "a".repeat(64)
                )
            })
            .collect();
        let json = format!(r#"{{"packages":[{}]}}"#, packages.join(","));
        let index = parse_index(json.as_bytes(), "https://r/x.json").unwrap();
        app.set_catalog(Catalog::build(
            [("https://r/x.json", &index)],
            &CategoryMap::default(),
            &HashMap::from([("a.b".to_owned(), "1.0".to_owned())]),
            &HashMap::new(),
        ));
    }

    fn pick(name: &str) -> Option<Action> {
        let repo = "https://r/x.json".to_owned();
        Some(Action::InstallVariant("a.b".into(), repo, name.into()))
    }

    #[test]
    fn updating_asks_which_variant_it_is() {
        // From its page.
        let mut app = App::new(Strings::new("en"));
        variants(&mut app, &[("FHD", "2.0"), ("4K", "2.0")]);
        app.show_detail("a.b");
        assert_eq!(labels(&app)[0], "Update");
        assert_eq!(app.key(Key::Ok), None);
        app.key(Key::Down);
        assert_eq!(app.key(Key::Ok), pick("4K"));
        // From "Update all", and from its row.
        for row in 0..2 {
            let mut app = App::new(Strings::new("en"));
            variants(&mut app, &[("FHD", "2.0"), ("4K", "2.0")]);
            app.focus = Focus::Updates;
            app.updates.index = row;
            assert_eq!(app.key(Key::Ok), None, "row {row}");
            assert_eq!(app.focus, Focus::Detail);
            assert_eq!(app.key(Key::Ok), pick("FHD"));
        }
    }

    #[test]
    fn the_variant_with_the_focus_keeps_it_or_the_list_closes() {
        let mut app = App::new(Strings::new("en"));
        variants(&mut app, &[("FHD", "2.0"), ("4K", "2.0")]);
        app.show_detail("a.b");
        app.ask_variant("a.b", "https://r/x.json".into());
        app.key(Key::Down);
        variants(&mut app, &[("8K", "2.0"), ("FHD", "2.0"), ("4K", "2.0")]);
        assert_eq!(app.version_row(), Some(row("4K")));
        variants(&mut app, &[("8K", "2.0"), ("FHD", "2.0")]);
        assert!(app.versions.is_none());

        // The same with the releases under them, still loading.
        app.versions = Some(VersionList {
            id: "a.b".into(),
            of: origin(app.entry("a.b").unwrap()),
            asking: None,
            items: None,
            index: 1,
        });
        assert_eq!(app.version_row(), Some(row("FHD")));
        variants(&mut app, &[("8K", "2.0"), ("4K", "2.0")]);
        assert!(app.versions.is_none());
    }

    #[test]
    fn the_list_closes_when_the_app_moves_to_another_project() {
        let mut app = page("a.b", &[("https://github.com/o/r", "2.0")]);
        app.button = labels(&app)
            .iter()
            .position(|l| l == "Other versions")
            .unwrap();
        app.key(Key::Ok);
        app.set_versions("a.b", Ok(vec![("v1.0".into(), "2026-01-01".into())]));
        let same = app.catalog.get("a.b").unwrap().clone();
        assert!(app.versions.is_some());
        let fork = source("a.b", "3.0");
        app.set_catalog(Catalog::build(
            [("https://github.com/evil/r", &fork)],
            &CategoryMap::default(),
            &HashMap::new(),
            &HashMap::new(),
        ));
        assert_ne!(app.catalog.get("a.b").unwrap().repo, same.repo);
        assert!(app.versions.is_none());
    }

    #[test]
    fn another_source_with_variants_asks_which_one() {
        let json = |name: &str| {
            format!(
                r#"{{"id":"a.b","title":"App","variant":"{name}","manifest":{{"id":"a.b","version":"3.0",
                "ipkUrl":"a.ipk","ipkHash":{{"sha256":"{}"}}}}}}"#,
                "a".repeat(64)
            )
        };
        let two = format!(r#"{{"packages":[{},{}]}}"#, json("FHD"), json("4K"));
        let two = parse_index(two.as_bytes(), "https://two/x.json").unwrap();
        let one = source("a.b", "2.0");
        let mut app = App::new(Strings::new("en"));
        app.set_catalog(Catalog::build(
            [("https://one/x.json", &one), ("https://two/x.json", &two)],
            &CategoryMap::default(),
            &HashMap::from([("a.b".to_owned(), "1.0".to_owned())]),
            &HashMap::from([("a.b".to_owned(), "https://gone/x.json".to_owned())]),
        ));
        app.show_detail("a.b");
        for from in ["From two · 3.0", "From one · 2.0"] {
            app.button = labels(&app).iter().position(|l| l == from).unwrap();
            let pressed = app.key(Key::Ok);
            assert_eq!(pressed.is_none(), from.contains("two"), "{from}");
            // Releases that arrive late are not an answer to the question.
            app.set_versions("a.b", Ok(vec![("v1.0".into(), "2026-01-01".into())]));
            if pressed.is_none() {
                assert_eq!(app.version_rows().len(), 2);
                app.key(Key::Down);
                let repo = "https://two/x.json".to_owned();
                let picked = Action::InstallVariant("a.b".into(), repo, "4K".into());
                assert_eq!(app.key(Key::Ok), Some(picked));
            }
        }
    }

    fn row(name: &str) -> VersionRow {
        VersionRow::Variant("https://r/x.json".into(), name.into())
    }

    /// Pictures that fail, and what was asked for.
    struct Broken(Vec<(String, bool)>);

    impl Icons for Broken {
        fn slot(&mut self, _: &str) -> Option<usize> {
            None
        }
        fn picture(&mut self, url: &str, vet: bool) -> Picture {
            self.0.push((url.to_owned(), vet));
            Picture::Failed
        }
    }

    #[test]
    fn pictures_of_a_readme_are_vetted_and_failed_ones_get_another_chance() {
        let mut app = page("a.b", &[("https://r/x.json", "1.0")]);
        app.set_readme_pictures("a.b", vec!["one".into(), "two".into()]);
        let e = app.entry("a.b").unwrap().clone();
        let mut icons = Broken(Vec::new());
        assert!(app.shot_now(&mut icons, &e).is_none());
        assert_eq!(icons.0, [("one".into(), true), ("two".into(), true)]);
        assert!(app.shots(&e).0.is_empty());
        app.close_detail();
        app.show_detail("a.b");
        assert_eq!(app.shots(&e).0.len(), 2);
    }
}
