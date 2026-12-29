//! Everything the UI lists: packages from every repository, merged by app ID,
//! with categories filled in and installed versions compared.

use crate::category::{Category, CategoryMap};
use crate::order::Order;
use crate::repo::{Package, RepoIndex};
use crate::source::{self, Forge, Project};
use crate::version;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub fn project_of(source_url: &str, p: &Package) -> Option<Project> {
    source::project(source_url)
        .or_else(|| source::project(p.manifest.as_ref()?.source_url.as_deref()?))
}

/// The builds of one app that one source offers, under the names that tell them
/// apart. Without such names the newest one is all there is.
pub fn variants_of<'a>(
    offers: impl IntoIterator<Item = &'a Package>,
) -> Vec<(String, &'a Package)> {
    let mut out: Vec<(String, &Package)> = Vec::new();
    for p in offers {
        let name = p.variant.clone().or_else(|| in_brackets(&p.title));
        let name = name.unwrap_or_default();
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some((_, kept)) if newer(p, kept) => *kept = p,
            Some(_) => {}
            None => out.push((name, p)),
        }
    }
    out
}

/// `Nuvio (Full HD)` → `Full HD`.
fn in_brackets(title: &str) -> Option<String> {
    let (_, name) = title.strip_suffix(')')?.rsplit_once('(')?;
    (!name.trim().is_empty()).then(|| name.trim().to_owned())
}

fn version_of(p: &Package) -> Option<&str> {
    p.manifest.as_ref().map(|m| m.version.as_str())
}

fn newer(a: &Package, b: &Package) -> bool {
    match (version_of(a), version_of(b)) {
        (Some(a), Some(b)) => version::is_newer(a, b),
        (Some(_), None) => true,
        _ => false,
    }
}

/// Which of `variants` to offer: the one `picked`, else the newest, the first
/// of them on a tie.
pub fn pick_variant(variants: &[(String, &Package)], picked: Option<&str>) -> usize {
    if let Some(k) = variants
        .iter()
        .position(|(n, _)| Some(n.as_str()) == picked)
    {
        return k;
    }
    let mut best = 0;
    for k in 1..variants.len() {
        if newer(variants[k].1, variants[best].1) {
            best = k;
        }
    }
    best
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

/// Builds of one app: name and version.
pub type Variants = Vec<(String, Option<String>)>;

/// What another source has of an app.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub repo: String,
    pub version: Option<String>,
    /// Empty unless there are several builds to choose from.
    pub variants: Variants,
}

/// Which build of an app is installed, as the config remembers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    /// None: its source has had several builds, and nobody said which one it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The version it was installed at. With another one in place, something
    /// other than Homecraft installed it since, perhaps another build.
    #[serde(default)]
    pub version: String,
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
    /// Other sources offering the same app id (often a fork).
    pub alternatives: Vec<Offer>,
    /// The builds its source offers, when there is something to choose: there
    /// are several, or it is not known whether the one left is the installed
    /// one. `package` is one of them.
    pub variants: Variants,
    /// The name of that one.
    pub variant: Option<String>,
    /// The name `package` has among the builds of the app, though it may be the
    /// only one: empty when it has none.
    pub build: String,
    /// It is installed, and it is not certain which of the variants it is, or
    /// that its source still has it. Updating could swap it for another one, so
    /// that is for the person to say.
    pub variant_unknown: bool,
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
    /// Released lately. When, only the app knows: `list` gives them all.
    New,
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
        Self::build_with_own(
            repos,
            categories,
            installed,
            recorded,
            &BTreeMap::new(),
            None,
        )
    }

    /// `build`, with the variant recorded for each app, and
    /// where the app `own.0` may only come from the source `own.1`.
    /// Homecraft's own updates: no other source gets to replace it.
    pub fn build_with_own<'a>(
        repos: impl IntoIterator<Item = (&'a str, &'a RepoIndex)>,
        categories: &CategoryMap,
        installed: &HashMap<String, String>,
        recorded: &HashMap<String, String>,
        picked: &BTreeMap<String, Picked>,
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
                have = list
                    .iter()
                    .find_map(|(_, p)| version_of(p))
                    .map(str::to_owned);
            }
            let have = have.as_ref();
            let newest = || {
                let mut best = 0;
                for (k, (_, p)) in list.iter().enumerate().skip(1) {
                    if newer(p, list[best].1) {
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
                    .position(|(_, p)| version_of(p) == Some(v.as_str()))
                    .map_or_else(
                        || {
                            let project = |(url, p): &(&str, &Package)| project_of(url, p);
                            let first = project(&list[0]);
                            let same = first.is_some() && list.iter().all(|o| project(o) == first);
                            let one_source = list.iter().all(|(url, _)| *url == list[0].0);
                            if one_source || same {
                                (newest(), Follows::OnlyOffer)
                            } else {
                                (newest(), Follows::Nobody)
                            }
                        },
                        |k| (k, Follows::Source),
                    ),
            };
            let url = list[chosen].0;
            // That source may have several builds of the app.
            let variants = variants_of(list.iter().filter(|(u, _)| *u == url).map(|(_, p)| *p));
            let picked = picked.get(id);
            let name = picked.and_then(|p| p.name.as_deref());
            // Known only when Homecraft installed it and it is still that one.
            // A version proves nothing: builds are not always released together.
            let sure = picked.is_some_and(|p| {
                have == Some(&p.version) && variants.iter().any(|(n, _)| Some(n.as_str()) == name)
            });
            let variant_unknown =
                have.is_some() && !sure && (picked.is_some() || variants.len() > 1);
            let to_choose = variants.len() > 1 || variant_unknown;
            let (variant, p) = &variants[pick_variant(&variants, name)];
            let p: &Package = p;
            // A category from any copy beats none.
            let category = p
                .category
                .or_else(|| list.iter().find_map(|(_, p)| p.category))
                .or_else(|| categories.get(id));
            let mut package = p.clone();
            // The name is for all of them.
            if to_choose
                && let Some(title) = p.title.strip_suffix(&format!("({variant})"))
                && !title.trim().is_empty()
            {
                package.title = title.trim().to_owned();
            }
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
                alternatives: other_sources(list, url),
                variant: to_choose.then(|| variant.clone()),
                build: variant.clone(),
                variant_unknown,
                variants: if to_choose {
                    names_and_versions(&variants)
                } else {
                    Vec::new()
                },
            });
        }
        let mut catalog = Catalog { entries };
        catalog.sort(Order::Name, false, |_| None);
        catalog
    }

    /// Put the entries in `order` (`Order::sort`), for every list to follow.
    pub fn sort<'a>(
        &mut self,
        order: Order,
        reversed: bool,
        date: impl Fn(&Entry) -> Option<&'a str>,
    ) {
        order.sort(&mut self.entries, reversed, date);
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
                Filter::All | Filter::New => true,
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

fn names_and_versions(variants: &[(String, &Package)]) -> Variants {
    variants
        .iter()
        .map(|(name, p)| (name.clone(), version_of(p).map(str::to_owned)))
        .collect()
}

/// What every source of `list` but `chosen` has.
fn other_sources(list: &[(&str, &Package)], chosen: &str) -> Vec<Offer> {
    let mut out: Vec<Offer> = Vec::new();
    for &(url, _) in list.iter().filter(|(url, _)| *url != chosen) {
        if out.iter().any(|o| o.repo == url) {
            continue;
        }
        let variants = variants_of(list.iter().filter(|(u, _)| *u == url).map(|(_, p)| *p));
        let newest = pick_variant(&variants, None);
        out.push(Offer {
            repo: url.to_owned(),
            version: version_of(variants[newest].1).map(str::to_owned),
            variants: if variants.len() > 1 {
                names_and_versions(&variants)
            } else {
                Vec::new()
            },
        });
    }
    out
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
