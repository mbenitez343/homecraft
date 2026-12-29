//! What a source URL points at. Besides a webosbrew index, a source can be a
//! **project** on GitHub or a Forgejo/Gitea forge (Codeberg), whose latest
//! release becomes catalog entries without the author publishing any JSON.
//!
//! Only parsing lives here; fetching is the app's job.

mod feed;
mod figures;
mod readme;
mod release;

pub use feed::{FeedEntry, parse_release_feed, release_entry};
pub use figures::{Counts, parse_counts, parse_released, parse_stars, stars_search};
pub use readme::readme_pictures;
pub use release::{
    Asset, ProjectInfo, Release, file_of_build, find_checksum, ipk_id_version, package_from_ipk,
    parse_info, parse_release, parse_release_html, tag_from_location,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Forge {
    GitHub,
    /// Forgejo, Gitea and Codeberg share one API. `base` is `https://host`.
    Gitea {
        base: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub forge: Forge,
    pub owner: String,
    pub repo: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A webosbrew repository index, or a bare app manifest.
    Index,
    Project(Project),
}

impl Kind {
    /// What `url` points at, from its shape alone.
    pub fn of(url: &str) -> Self {
        project(url).map_or(Kind::Index, Kind::Project)
    }
}

impl Project {
    pub fn web_url(&self) -> String {
        match &self.forge {
            Forge::GitHub => format!("https://github.com/{}/{}", self.owner, self.repo),
            Forge::Gitea { base } => format!("{base}/{}/{}", self.owner, self.repo),
        }
    }

    pub fn latest_release_api(&self) -> String {
        format!("{}/releases/latest", self.api())
    }

    pub fn info_api(&self) -> String {
        self.api()
    }

    /// GitHub's web page for the latest release. It redirects to
    /// `…/releases/tag/<tag>` and, unlike the API, costs no quota.
    pub fn latest_release_web(&self) -> Option<String> {
        matches!(self.forge, Forge::GitHub).then(|| format!("{}/releases/latest", self.web_url()))
    }

    /// The owner's avatar without the API: GitHub redirects this to the image.
    pub fn avatar_web(&self) -> Option<String> {
        matches!(self.forge, Forge::GitHub)
            .then(|| format!("https://github.com/{}.png", self.owner))
    }

    /// Every recent release with its date (`feed.rs`).
    pub fn releases_feed(&self) -> String {
        format!("{}/releases.atom", self.web_url())
    }

    /// The HTML fragment the release page loads its file list from.
    pub fn release_assets_web(&self, tag: &str) -> String {
        format!("{}/releases/expanded_assets/{tag}", self.web_url())
    }

    /// Where a file of the project's main branch is read. GitHub only.
    pub fn file(&self, path: &str) -> Option<String> {
        matches!(self.forge, Forge::GitHub).then(|| {
            let (owner, repo) = (&self.owner, &self.repo);
            format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/{path}")
        })
    }

    fn api(&self) -> String {
        match &self.forge {
            Forge::GitHub => format!("https://api.github.com/repos/{}/{}", self.owner, self.repo),
            Forge::Gitea { base } => format!("{base}/api/v1/repos/{}/{}", self.owner, self.repo),
        }
    }
}

/// Recognise a project URL: `https://github.com/<owner>/<repo>` (optionally with
/// `/releases…`, `.git` or a trailing slash), or the same shape on another host,
/// which is then taken to be a Forgejo/Gitea forge. Anything ending in `.json`,
/// or with a longer path, is an index. So is a query on an unknown host.
pub fn project(url: &str) -> Option<Project> {
    let url = url.trim();
    let (scheme, rest) = url
        .split_once("://")
        .filter(|(s, _)| matches!(*s, "https" | "http"))?;
    let queried = rest.contains('?');
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    if rest.ends_with(".json") {
        return None;
    }
    let mut parts = rest.split('/').filter(|s| !s.is_empty());
    let host = parts.next()?.to_ascii_lowercase();
    let owner = parts.next()?;
    let repo = parts.next()?.trim_end_matches(".git");
    match parts.next() {
        None | Some("releases") => {}
        Some(_) => return None,
    }
    let ok = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    if !ok(owner) || !ok(repo) {
        return None;
    }
    let forge = match host.as_str() {
        "github.com" | "www.github.com" => Forge::GitHub,
        "raw.githubusercontent.com" | "api.github.com" | "gist.github.com" => return None,
        // Another API, which Homecraft does not speak.
        "gitlab.com" => return None,
        // A query means something to a script serving an index, not to a forge.
        _ if queried => return None,
        // A forge at home may well have no TLS.
        _ => Forge::Gitea {
            base: format!("{scheme}://{host}"),
        },
    };
    Some(Project {
        forge,
        owner: owner.to_owned(),
        repo: repo.to_owned(),
    })
}

/// The canonical form of a project URL, so the same project added twice in
/// different spellings is recognised as one.
pub fn canonical(url: &str) -> String {
    project(url).map_or_else(|| url.trim().to_owned(), |p| p.web_url())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_urls() {
        let p = project("https://github.com/rorygallagher2024/glasshouse").unwrap();
        assert_eq!(p.forge, Forge::GitHub);
        assert_eq!(
            p.latest_release_api(),
            "https://api.github.com/repos/rorygallagher2024/glasshouse/releases/latest"
        );
        for same in [
            "https://github.com/rorygallagher2024/glasshouse/",
            "https://github.com/rorygallagher2024/glasshouse.git",
            "https://github.com/rorygallagher2024/glasshouse/releases",
            " http://github.com/rorygallagher2024/glasshouse ",
        ] {
            assert_eq!(project(same).as_ref(), Some(&p), "{same}");
        }
        let c = project("https://codeberg.org/someone/app").unwrap();
        assert_eq!(
            c.latest_release_api(),
            "https://codeberg.org/api/v1/repos/someone/app/releases/latest"
        );
        assert_eq!(
            canonical("http://192.0.2.5:3000/me/app/"),
            "http://192.0.2.5:3000/me/app"
        );
        for not in [
            "https://repo.webosbrew.org/api/apps.json",
            "https://github.com/ecklf/lg-luma/releases/latest/download/repo.json",
            "https://raw.githubusercontent.com/a/b/main/repo.json",
            "https://github.com/a/b/blob/main/README.md",
            "https://github.com/onlyowner",
            "https://gitlab.com/someone/app",
            "https://example.com/webos/repo?key=abc",
        ] {
            assert_eq!(project(not), None, "{not}");
        }
    }
}
