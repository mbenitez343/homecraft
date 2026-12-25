//! Everything the UI lists: packages from every repository, merged by app ID,
//! with categories filled in and installed versions compared.

use crate::category::{Category, CategoryMap};
use crate::repo::{Package, RepoIndex};
use crate::source::{self, Forge, Project};
use crate::version;
use std::collections::{BTreeMap, HashMap};

fn project_of(source_url: &str, p: &Package) -> Option<Project> {
    source::project(source_url)
        .or_else(|| source::project(p.manifest.as_ref()?.source_url.as_deref()?))
}

/// How sure it is that an installed app came from the source of its `Entry`.
/// Forks keep the id of the original, so another source's newer version may be
/// someone else's app, and a TV installs it as root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Follows {
    /// It was installed from there, or has exactly the version offered there.
    /// Also every app that is not installed.
    Source,
    /// Nothing says where it came from, but there is one candidate: one source,
    /// or several that name the same project. The update is shown, never
    /// installed without asking.
    OnlyOffer,
    /// Its source is gone, or several offer it and nothing tells which one it
    /// came from. No update: the person picks a source on the app's page.
    Nobody,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub package: Package,
    /// Index URL the package came from.
    pub repo: String,
    pub category: Option<Category>,
    pub installed: Option<String>,
    /// Set when the app is installed under another id than the catalog's
    /// (`INSTALLED_AS`): the id to open it by. Its installed version is then
    /// taken to be the offered one, as such installs update themselves.
    pub installed_as: Option<String>,
    /// Kept at the installed version by choice: no update is offered.
    pub held: bool,
    /// Whether its updates come from `repo`.
    pub follows: Follows,
    /// Other sources offering the same app id (often a fork): repo URL and version.
    pub alternatives: Vec<(String, Option<String>)>,
}

impl Entry {
    pub fn available_version(&self) -> Option<&str> {
        self.package.manifest.as_ref().map(|m| m.version.as_str())
    }

    pub fn has_update(&self) -> bool {
        !self.held
            && self.follows != Follows::Nobody
            && matches!((self.available_version(), &self.installed), (Some(a), Some(i)) if version::is_newer(a, i))
    }

    /// The project the app is released from: its source, when that is a
    /// project, or the `sourceUrl` of its manifest.
    pub fn project(&self) -> Option<Project> {
        project_of(&self.repo, &self.package)
    }

    /// Its project, when older releases can be listed and installed: only
    /// GitHub's release pages are read for that.
    pub fn project_with_versions(&self) -> Option<Project> {
        self.project().filter(|p| p.forge == Forge::GitHub)
    }
}

/// Apps that a catalog offers under one id but that can also be installed
/// under another, outside any repository: (catalog id, installed id).
/// Glasshouse's own `deploy.sh` installs its tile as `com.tvweb.dashboard`,
/// and its release IPK adopts such an install (its `hbc/install.sh`).
pub const INSTALLED_AS: &[(&str, &str)] = &[(
    "io.github.rorygallagher2024.lg-webos-dashboard",
    "com.tvweb.dashboard",
)];

/// The Homebrew Channel. It keeps root on the TV and does every install, so it
/// is never updated without asking and cannot be uninstalled from here.
pub const HOMEBREW_CHANNEL: &str = "org.webosbrew.hbchannel";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Category(Category),
    /// Packages no map knows a category for.
    Other,
    Installed,
    Updates,
}

#[derive(Debug, Default)]
pub struct Catalog {
    entries: Vec<Entry>,
}

impl Catalog {
    /// Merge repositories given in priority order, one entry per app id.
    ///
    /// An app that is not installed comes from the source with the newest
    /// version (the earlier source on a tie). An installed one stays with its
    /// source: the one recorded at install (`recorded`, app id → repo URL), else
    /// the first one offering exactly the installed version. See `Follows` for
    /// when there is neither.
    pub fn build<'a>(
        repos: impl IntoIterator<Item = (&'a str, &'a RepoIndex)>,
        categories: &CategoryMap,
        installed: &HashMap<String, String>,
        recorded: &HashMap<String, String>,
    ) -> Self {
        Self::build_with_own(repos, categories, installed, recorded, None)
    }

    /// `build`, where the app `own.0` may only come from the source `own.1`.
    /// Homecraft's own updates: no other source gets to replace it.
    pub fn build_with_own<'a>(
        repos: impl IntoIterator<Item = (&'a str, &'a RepoIndex)>,
        categories: &CategoryMap,
        installed: &HashMap<String, String>,
        recorded: &HashMap<String, String>,
        own: Option<(&str, &str)>,
    ) -> Self {
        // Every offer of each id, in priority order.
        let mut order: Vec<&str> = Vec::new();
        let mut offers: HashMap<&str, Vec<(&str, &Package)>> = HashMap::new();
        for (url, index) in repos {
            for p in &index.packages {
                if own.is_some_and(|(id, source)| p.id == id && url != source) {
                    continue;
                }
                let list = offers.entry(p.id.as_str()).or_insert_with(|| {
                    order.push(p.id.as_str());
                    Vec::new()
                });
                list.push((url, p));
            }
        }
        let version_of = |p: &Package| p.manifest.as_ref().map(|m| m.version.clone());
        let mut entries: Vec<Entry> = Vec::with_capacity(order.len());
        for id in order {
            let list = &offers[id];
            let mut have = installed.get(id).cloned();
            let mut installed_as = None;
            if have.is_none()
                && let Some((_, other)) = INSTALLED_AS.iter().find(|(c, _)| *c == id)
                && installed.contains_key(*other)
            {
                installed_as = Some((*other).to_owned());
                have = list.iter().find_map(|(_, p)| version_of(p));
            }
            let have = have.as_ref();
            let newest = || {
                let mut best = 0;
                for (k, (_, p)) in list.iter().enumerate().skip(1) {
                    let newer = match (version_of(p), version_of(list[best].1)) {
                        (Some(a), Some(b)) => version::is_newer(&a, &b),
                        (Some(_), None) => true,
                        _ => false,
                    };
                    if newer {
                        best = k;
                    }
                }
                best
            };
            let is_own = own.is_some_and(|(own_id, _)| own_id == id);
            let (chosen, follows) = match (have, recorded.get(id)) {
                _ if is_own => (newest(), Follows::Source),
                (None, _) => (newest(), Follows::Source),
                (Some(_), Some(source)) => list
                    .iter()
                    .position(|(url, _)| url == source)
                    .map_or_else(|| (newest(), Follows::Nobody), |k| (k, Follows::Source)),
                (Some(v), None) => list
                    .iter()
                    .position(|(_, p)| version_of(p).as_deref() == Some(v.as_str()))
                    .map_or_else(
                        || {
                            let project = |(url, p): &(&str, &Package)| project_of(url, p);
                            let first = project(&list[0]);
                            let same = first.is_some() && list.iter().all(|o| project(o) == first);
                            if list.len() == 1 || same {
                                (newest(), Follows::OnlyOffer)
                            } else {
                                (newest(), Follows::Nobody)
                            }
                        },
                        |k| (k, Follows::Source),
                    ),
            };
            let (url, p) = list[chosen];
            // A category from any copy beats none.
            let category = p
                .category
                .or_else(|| list.iter().find_map(|(_, p)| p.category))
                .or_else(|| categories.get(id));
            let mut package = p.clone();
            // SVG is not drawn: borrow the same app's icon from a source with one.
            let drawable = |p: &Package| p.icon_uri.clone().filter(|u| !u.ends_with(".svg"));
            if drawable(p).is_none()
                && let Some(icon) = list.iter().find_map(|(_, p)| drawable(p))
            {
                package.icon_uri = Some(icon);
            }
            entries.push(Entry {
                package,
                repo: url.to_owned(),
                category,
                installed: have.cloned(),
                installed_as,
                held: false,
                follows,
                alternatives: list
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| *k != chosen)
                    .map(|(_, (u, p))| ((*u).to_owned(), version_of(p)))
                    .collect(),
            });
        }
        entries.sort_by_cached_key(|e| e.package.title.to_lowercase());
        Catalog { entries }
    }

    /// Keep these apps at the version they have: `held` is app id → the
    /// version chosen. A hold lapses once that version is no longer installed.
    pub fn hold(&mut self, held: &BTreeMap<String, String>) {
        for e in &mut self.entries {
            e.held = held
                .get(&e.package.id)
                .is_some_and(|v| e.installed.as_deref() == Some(v.as_str()));
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, app_id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.package.id == app_id)
    }

    /// Entries matching `filter` and, when non-empty, every word of `query`.
    pub fn list(&self, filter: Filter, query: &str) -> Vec<&Entry> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries
            .iter()
            .filter(|e| match filter {
                Filter::All => true,
                Filter::Category(c) => e.category == Some(c),
                Filter::Other => e.category.is_none(),
                Filter::Installed => e.installed.is_some(),
                Filter::Updates => e.has_update(),
            })
            .filter(|e| words.is_empty() || matches(e, &words))
            .collect()
    }

    /// Categories that have at least one entry, in display order, with counts.
    pub fn categories(&self) -> Vec<(Category, usize)> {
        Category::ALL
            .iter()
            .map(|&c| {
                (
                    c,
                    self.entries
                        .iter()
                        .filter(|e| e.category == Some(c))
                        .count(),
                )
            })
            .filter(|&(_, n)| n > 0)
            .collect()
    }

    pub fn update_count(&self) -> usize {
        self.entries.iter().filter(|e| e.has_update()).count()
    }
}

fn matches(e: &Entry, words: &[String]) -> bool {
    let p = &e.package;
    let hay = format!(
        "{} {} {}",
        p.title.to_lowercase(),
        p.id.to_lowercase(),
        p.short_description.as_deref().unwrap_or("").to_lowercase()
    );
    words.iter().all(|w| hay.contains(w.as_str()))
}
