//! The pictures in a project's README, for apps whose source has no screenshots.

use super::Project;
use crate::url::is_public;

const MAX_PICTURES: usize = 8;
/// How much of a README is read: screenshots are near its top.
const MAX_TEXT: usize = 256 * 1024;
/// An address, a description or a whole tag longer than this is not read.
const MAX_PART: usize = 1000;
/// Pictures looked at before giving up, badges included.
const MAX_FOUND: usize = 100;

/// Words in a picture's address or description that say it is not a screenshot.
const NOT_SCREENSHOTS: &[&str] = &[
    "badge",
    "shield",
    "logo",
    "icon",
    "banner",
    "donat",
    "sponsor",
    "avatar",
    "coffee",
    "ko-fi",
    "kofi",
    "paypal",
    "patreon",
    "qrcode",
    "qr-code",
    "star-history",
    "contrib",
    "button",
    "discord",
    "telegram",
    "favicon",
    "diagram",
    "samsung",
    "tizen",
];

/// The addresses of the pictures in `text`, a README at the root of `project`,
/// that could be screenshots. What they look like is for the reader to check.
pub fn readme_pictures(text: &str, project: &Project) -> Vec<String> {
    let text = without_comments(start(text, MAX_TEXT));
    let mut found: Vec<(usize, String, String)> = Vec::new();
    // Markdown: ![description](address "title")
    for (at, _) in text.match_indices("![") {
        if found.len() == MAX_FOUND {
            break;
        }
        let rest = start(&text[at + 2..], MAX_PART * 2);
        let Some((alt, rest)) = rest.split_once("](") else {
            continue;
        };
        if alt.contains('\n') {
            continue;
        }
        let rest = rest.trim_start();
        let url = match rest.strip_prefix('<') {
            Some(r) => r.split('>').next(),
            None => rest.split([')', ' ', '\n']).next(),
        };
        found.extend(url.map(|u| (at, u.to_owned(), alt.to_owned())));
    }
    // HTML: <img src="address" alt="description">
    let markdown = found.len();
    for (at, _) in text.match_indices('<') {
        let tag = &text[at + 1..];
        let is_img = tag.get(..3).is_some_and(|t| t.eq_ignore_ascii_case("img"));
        if !is_img {
            continue;
        }
        if found.len() == markdown + MAX_FOUND {
            break;
        }
        let tag = start(tag, MAX_PART).split('>').next().unwrap_or("");
        if let Some(url) = attribute(tag, "src") {
            let alt = attribute(tag, "alt").unwrap_or_default();
            found.push((at, url, alt));
        }
    }
    found.sort_by_key(|(at, ..)| *at);
    let mut out: Vec<String> = Vec::new();
    for (_, url, alt) in found {
        if let Some(url) = picture_url(&url, &alt, project)
            && !out.contains(&url)
        {
            out.push(url);
        }
    }
    out.truncate(MAX_PICTURES);
    out
}

/// The first `max` bytes of `text`, or one character less.
fn start(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("<!--") {
        out.push_str(before);
        rest = after.split_once("-->").map_or("", |(_, r)| r);
    }
    out + rest
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    for (at, _) in tag.match_indices(name) {
        let starts = tag[..at].ends_with(char::is_whitespace);
        let value = tag[at + name.len()..].trim_start().strip_prefix('=');
        if let (true, Some(value)) = (starts, value) {
            let value = value.trim_start();
            let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
            return Some(value[1..].split(quote).next()?.trim().to_owned());
        }
    }
    None
}

/// The address to fetch the picture from, unless it is of a kind that cannot be
/// shown or is no screenshot by its name.
fn picture_url(url: &str, alt: &str, project: &Project) -> Option<String> {
    if url.len() > MAX_PART {
        return None;
    }
    let bare = url.split(['?', '#']).next().unwrap_or(url);
    let path = match bare.split_once("://") {
        Some(("https", rest)) => {
            let mut parts = rest.splitn(5, '/');
            match (parts.next()?, parts.next(), parts.next(), parts.next()) {
                // What people paste into GitHub has no extension.
                ("github.com", Some("user-attachments"), Some("assets"), Some(_)) => {
                    return worth_showing(alt).then(|| bare.to_owned());
                }
                ("github.com", Some(owner), Some(repo), Some("blob" | "raw")) => format!(
                    "https://raw.githubusercontent.com/{owner}/{repo}/{}",
                    parts.next()?
                ),
                ("github.com", ..) => return None,
                // Whoever writes a README does not get to have a TV ask around
                // the home it is in.
                _ if !is_public(url) => return None,
                // A key in the query may be what opens it.
                _ => url.to_owned(),
            }
        }
        Some(_) => return None,
        None if bare.starts_with("//") || bare.contains("..") || bare.contains(':') => return None,
        None => project.file(bare.trim_start_matches("./").trim_start_matches('/'))?,
    };
    let name = bare.to_ascii_lowercase();
    let known = [".png", ".jpg", ".jpeg", ".webp"];
    // The folders of the address belong to the project, and its name may well
    // have "icon" in it: only the file's own name counts.
    let file = name.rsplit('/').next().unwrap_or(&name);
    let good = known.iter().any(|ext| file.ends_with(ext))
        && worth_showing(file)
        && worth_showing(alt)
        && !name.contains("shields.io");
    good.then(|| path.replace(' ', "%20"))
}

fn worth_showing(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    !NOT_SCREENSHOTS.iter().any(|w| name.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::project;

    #[test]
    fn screenshots_are_told_from_badges_and_logos() {
        let p = project("https://github.com/me/icon-app").unwrap();
        let text = r#"
<p align="center"><IMG alt="Logo" src="docs/x.png"><img width="400" src='./docs/home screen.png'></p>
[![Build](https://img.shields.io/a/b.png)](https://ci) ![logo](assets/logo.png)
<!-- ![old](docs/old.png) -->
![Home](/docs/home.PNG?raw=true "The home") ![Home](docs/home.PNG)
![](https://github.com/me/icon-app/blob/main/docs/b.webp)
![](https://github.com/user-attachments/assets/0a1b-2c)
![](https://example.com/shot.jpg?key=1) ![](http://example.com/plain.jpg)
![](https://192.0.2.1/a.png) ![demo](docs/demo.gif) ![up](../other/x.png) ![](data:image/png;base64,AAAA.png)
"#;
        let raw = "https://raw.githubusercontent.com/me/icon-app";
        assert_eq!(
            readme_pictures(text, &p),
            [
                format!("{raw}/HEAD/docs/home%20screen.png"),
                format!("{raw}/HEAD/docs/home.PNG"),
                format!("{raw}/main/docs/b.webp"),
                "https://github.com/user-attachments/assets/0a1b-2c".into(),
                "https://example.com/shot.jpg?key=1".into(),
            ]
        );
        // Written to be slow to read: these took minutes and gigabytes.
        let started = std::time::Instant::now();
        for (text, times) in [
            ("![", 1 << 20),
            ("<", 1 << 20),
            ("<img ", 1 << 18),
            ("<!--", 1 << 18),
        ] {
            let text = text.repeat(times) + "](x.png)";
            assert!(readme_pictures(&text, &p).len() <= 1);
        }
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
        assert_eq!(start("aé", 2), "a");
        assert!(readme_pictures("![unfinished](", &p).is_empty());
        assert!(readme_pictures("<img src=", &p).is_empty());
    }
}
