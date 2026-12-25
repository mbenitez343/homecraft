//! Homecraft updating itself. It is published like
//! any other app, as a repository or a project whose release carries a
//! manifest, and its address is compiled in as `HOMECRAFT_FEED`. That feed is
//! always loaded, is not listed in the settings, and its update shows first in
//! the updates panel. On the TV the installer kills the running app, so
//! `webos.rs` has it reopened once the new version is in place.

use homecraft_core::config::Feed;
use homecraft_core::source::Kind;

pub const APP_ID: &str = "io.github.mbenitez343.homecraft";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const FEED: Option<&str> = option_env!("HOMECRAFT_FEED");

/// Where this build looks for its own updates; None in a build without one.
pub fn feed() -> Option<Feed> {
    let url = FEED.map(str::trim).filter(|u| !u.is_empty())?;
    Some(Feed {
        url: url.to_owned(),
        kind: Kind::of(url),
    })
}

/// The configured feeds plus this build's own, unless one already has it.
pub fn with_own(feeds: Vec<Feed>) -> Vec<Feed> {
    add(feeds, feed())
}

fn add(mut feeds: Vec<Feed>, own: Option<Feed>) -> Vec<Feed> {
    if let Some(own) = own
        && !feeds.iter().any(|f| f.url == own.url)
    {
        feeds.push(own);
    }
    feeds
}

/// A shell command that waits, detached, until `<apps_dir>/<id>/appinfo.json`
/// says `version`, then launches Homecraft. It is handed to the Homebrew
/// Channel's service, which outlives the app during the install; if the
/// install fails the version never changes and it gives up after three
/// minutes. None if `version` (it comes from a feed) could break the quoting.
#[cfg_attr(not(feature = "webos"), allow(dead_code))]
pub fn reopen_script(apps_dir: &str, version: &str) -> Option<String> {
    if !is_plain(version) || !is_plain(apps_dir) {
        return None;
    }
    let info = format!("{apps_dir}/{APP_ID}/appinfo.json");
    let launch = format!(
        r#"luna-send -n 1 -w 5000 luna://com.webos.applicationManager/launch '{{"id":"{APP_ID}"}}'"#
    );
    let watch = format!(
        r#"i=0; while [ $i -lt 180 ]; do sleep 1; i=$((i+1)); grep -q '"version": *"{version}"' {info} 2>/dev/null || continue; for t in 1 2 3 4 5; do sleep 2; {launch} | grep -q '"returnValue": *true' && exit 0; done; exit 1; done"#
    );
    Some(format!(
        "nohup sh -c {} >/dev/null 2>&1 &",
        shell_quote(&watch)
    ))
}

/// Text that is safe in a shell command without quoting.
#[cfg_attr(not(feature = "webos"), allow(dead_code))]
pub fn is_plain(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "./-_+~".contains(c))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reopen_watcher_is_one_quoted_detached_command() {
        let s = reopen_script("/apps", "0.2.0").unwrap();
        assert!(s.starts_with("nohup sh -c '") && s.ends_with("' >/dev/null 2>&1 &"));
        assert!(s.contains(
            r#"'\''"version": *"0.2.0"'\'' /apps/io.github.mbenitez343.homecraft/appinfo.json"#
        ));
        // A version from a feed never reaches the shell unless it is plain text.
        assert_eq!(reopen_script("/apps", "1'; reboot; '"), None);
        assert_eq!(reopen_script("/apps", "1 2"), None);
        assert_eq!(reopen_script("/apps", ""), None);
    }

    #[test]
    fn the_own_feed_is_added_once() {
        let own = Feed {
            url: "https://example.org/homecraft/repo.json".into(),
            kind: Kind::Index,
        };
        assert_eq!(add(vec![own.clone()], Some(own.clone())), vec![own.clone()]);
        assert_eq!(add(Vec::new(), Some(own.clone())), vec![own]);
        assert_eq!(add(Vec::new(), None), Vec::new());
    }
}
