//! Categories from webosbrew/apps-repo (`content/schemas/packages/Category.json`).
//!
//! The central repo's index carries the category. `CategoryMap` fills the gap
//! for sources that do not, from `data/categories*.json`: generated from the
//! central repo's package files, plus a hand-kept list for third-party repos.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    HomeMedia,
    Streaming,
    Multimedia,
    Internet,
    Game,
    Launcher,
    Screensaver,
    Amblight,
    Utility,
    System,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::HomeMedia,
        Category::Streaming,
        Category::Multimedia,
        Category::Internet,
        Category::Game,
        Category::Launcher,
        Category::Screensaver,
        Category::Amblight,
        Category::Utility,
        Category::System,
    ];

    pub fn from_slug(s: &str) -> Option<Self> {
        Some(match s {
            "homemedia" => Category::HomeMedia,
            "streaming" => Category::Streaming,
            "multimedia" => Category::Multimedia,
            "internet" => Category::Internet,
            "game" => Category::Game,
            "launcher" => Category::Launcher,
            "screensaver" => Category::Screensaver,
            "amblight" => Category::Amblight,
            "utility" => Category::Utility,
            "system" => Category::System,
            _ => return None,
        })
    }

    pub fn slug(self) -> &'static str {
        match self {
            Category::HomeMedia => "homemedia",
            Category::Streaming => "streaming",
            Category::Multimedia => "multimedia",
            Category::Internet => "internet",
            Category::Game => "game",
            Category::Launcher => "launcher",
            Category::Screensaver => "screensaver",
            Category::Amblight => "amblight",
            Category::Utility => "utility",
            Category::System => "system",
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct CategoryMap(HashMap<String, Category>);

impl CategoryMap {
    /// The maps shipped with the app. Later entries win.
    pub fn bundled() -> Self {
        let mut map = CategoryMap::default();
        map.merge_json(include_str!("../../../data/categories.json"));
        map.merge_json(include_str!("../../../data/categories-extra.json"));
        map
    }

    /// Merge an `{ "<app id>": "<slug>" }` object. Unknown slugs are ignored.
    pub fn merge_json(&mut self, json: &str) {
        let Ok(serde_json::Value::Object(o)) = serde_json::from_str(json) else {
            return;
        };
        for (id, slug) in o {
            if let Some(c) = slug.as_str().and_then(Category::from_slug) {
                self.0.insert(id, c);
            }
        }
    }

    pub fn get(&self, app_id: &str) -> Option<Category> {
        self.0.get(app_id).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_category_is_known() {
        for json in [
            include_str!("../../../data/categories.json"),
            include_str!("../../../data/categories-extra.json"),
        ] {
            let map: HashMap<String, String> = serde_json::from_str(json).unwrap();
            assert!(!map.is_empty());
            for (id, slug) in map {
                assert!(Category::from_slug(&slug).is_some(), "{id}: {slug}");
            }
        }
    }
}
