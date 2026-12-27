//! Just enough URL resolution for repository indexes. The central repo writes
//! `fullDescriptionUrl` relative to the index (`apps/<id>/full_description.html`).

/// Resolve `href` against `base` the way a browser would for http(s) URLs.
pub fn resolve(base: &str, href: &str) -> String {
    let href = href.trim();
    if has_scheme(href) {
        return href.to_owned();
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return href.to_owned();
    };
    if let Some(host) = href.strip_prefix("//") {
        return format!("{scheme}://{host}");
    }
    let rest = rest.split('#').next().unwrap_or(rest);
    let (path_part, _query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, base_path) = path_part
        .find('/')
        .map_or((path_part, "/"), |i| path_part.split_at(i));
    if href.is_empty() || href.starts_with(['?', '#']) {
        return format!("{scheme}://{host}{base_path}{href}");
    }
    let cut = href.find(['?', '#']).unwrap_or(href.len());
    let (path, tail) = href.split_at(cut);
    let dir = &base_path[..=base_path.rfind('/').unwrap_or(0)];
    let full = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{dir}{path}")
    };
    let mut segments: Vec<&str> = Vec::new();
    for part in full.split('/').skip(1) {
        match part {
            "." => {}
            ".." => {
                segments.pop();
            }
            p => segments.push(p),
        }
    }
    format!("{scheme}://{host}/{}{tail}", segments.join("/"))
}

/// Whether `url` names a host on the internet: not an address in numbers, nor a
/// name only a home network knows. For links nobody chose to follow.
pub fn is_public(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if host.contains(['@', '[']) {
        return false;
    }
    let host = host.split(':').next().unwrap_or("").to_ascii_lowercase();
    let last = host.trim_end_matches('.').rsplit_once('.').map(|(_, l)| l);
    last.is_some_and(|l| {
        l.starts_with(|c: char| c.is_ascii_alphabetic())
            && !["local", "localhost", "lan", "home", "internal", "arpa"].contains(&l)
    })
}

/// Whether `s` starts with a scheme (`https:`, `data:`), as opposed to having
/// one somewhere in its path or query.
fn has_scheme(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

/// `resolve`, for links that are downloaded: http(s) only.
pub fn resolve_http(base: &str, href: &str) -> Option<String> {
    let url = resolve(base, href);
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

/// `resolve_http`, for links whose answer brings the hashes that vouch for a
/// download: a source read over https may not send them over plain http.
pub fn resolve_trusted(base: &str, href: &str) -> Option<String> {
    resolve_http(base, href)
        .filter(|url| !base.starts_with("https://") || url.starts_with("https://"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_at_home_are_not_public() {
        for url in [
            "https://192.0.2.1/a.png",
            "https://localhost:8443/b.png",
            "https://[::1]/c.png",
            "https://nas/d.png",
            "https://tv.local/e.png",
            "https://a.com@10.0.0.1/f.png",
            "https://0x7f.1/g.png",
            "https://10.0.0.1./h.png",
        ] {
            assert!(!is_public(url), "{url}");
        }
        assert!(is_public("https://i.imgur.com/a.png") && is_public("https://a.b:8080/x"));
    }

    const BASE: &str = "https://repo.webosbrew.org/api/apps.json";

    #[test]
    fn relative_to_index_directory() {
        assert_eq!(
            resolve(BASE, "apps/x/full_description.html"),
            "https://repo.webosbrew.org/api/apps/x/full_description.html"
        );
        assert_eq!(
            resolve(BASE, "../icons/a.png"),
            "https://repo.webosbrew.org/icons/a.png"
        );
    }

    #[test]
    fn absolute_and_rooted() {
        assert_eq!(resolve(BASE, "https://a.b/c"), "https://a.b/c");
        assert_eq!(
            resolve(BASE, "/apps/x.png"),
            "https://repo.webosbrew.org/apps/x.png"
        );
        assert_eq!(
            resolve(BASE, "//cdn.example/x.png"),
            "https://cdn.example/x.png"
        );
        assert_eq!(resolve("https://host", "x.png"), "https://host/x.png");
    }

    #[test]
    fn query_on_base_is_ignored() {
        assert_eq!(
            resolve("https://h/a/b.json?page=2", "c.json"),
            "https://h/a/c.json"
        );
    }

    #[test]
    fn queries_and_embedded_urls() {
        assert_eq!(
            resolve("https://h/a/r.json", "?page=2"),
            "https://h/a/r.json?page=2"
        );
        assert_eq!(
            resolve(BASE, "go?u=https://x/y"),
            "https://repo.webosbrew.org/api/go?u=https://x/y"
        );
        assert_eq!(resolve("https://h/a/b.json", "/../x"), "https://h/x");
        assert_eq!(
            resolve("https://h/a/b.json", "c?p=../d"),
            "https://h/a/c?p=../d"
        );
        assert_eq!(resolve("a?b://c", "x"), "a?b://c/x");
    }

    #[test]
    fn only_safe_links_are_downloaded() {
        assert_eq!(resolve_http(BASE, "file:///etc/passwd"), None);
        assert_eq!(resolve_trusted(BASE, "http://h/m.json"), None);
        assert!(resolve_http(BASE, "http://h/a.ipk").is_some());
        assert!(resolve_trusted("http://h/r.json", "m.json").is_some());
    }
}
