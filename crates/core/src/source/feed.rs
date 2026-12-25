//! A project's release history from the Atom feed GitHub and Forgejo/Gitea
//! publish at `…/releases.atom`. Like the release pages, it costs no API quota.
//!
//! The date is the entry's `<updated>`: on GitHub that moves when a release is
//! edited or a file is re-uploaded, so it can be a day or so after the
//! publication date. The feed holds only the latest releases (ten on GitHub).

use super::release::percent_decode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedEntry {
    pub tag: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The release notes as plain text: paragraphs and list items on their own
    /// lines, tags dropped. Empty when the release has none.
    pub notes: String,
}

/// Read the entries of a releases feed. Entries without a release link or a
/// readable date are skipped.
pub fn parse_release_feed(xml: &str) -> Vec<FeedEntry> {
    xml.split("<entry")
        .skip(1)
        .filter_map(|entry| {
            let entry = entry.split("</entry>").next().unwrap_or(entry);
            Some(FeedEntry {
                tag: feed_tag(entry)?,
                date: feed_date(entry)?,
                notes: feed_notes(entry),
            })
        })
        .collect()
}

/// The feed's entry for `version`: tagged exactly so, or with a leading `v`,
/// or with any other prefix if only one release fits. A project with several
/// components (`server-1.2.3`, `app-1.2.3`) must not lend one's notes to another.
pub fn release_entry<'a>(feed: &'a [FeedEntry], version: &str) -> Option<&'a FeedEntry> {
    let bare = |s: &'a str| s.trim_start_matches(|c: char| !c.is_ascii_digit());
    let number = version.trim_start_matches(['v', 'V']);
    feed.iter()
        .find(|e| e.tag == version || e.tag.trim_start_matches(['v', 'V']) == number)
        .or_else(|| {
            let mut fits = feed.iter().filter(|e| bare(&e.tag) == number);
            fits.next().filter(|_| fits.next().is_none())
        })
}

/// The entry's `<content>`, which is the release's HTML escaped once, as
/// plain text. Block ends become line breaks and list items get a bullet.
fn feed_notes(entry: &str) -> String {
    let Some(start) = entry.find("<content") else {
        return String::new();
    };
    let Some(open_end) = entry[start..].find('>') else {
        return String::new();
    };
    let body = &entry[start + open_end + 1..];
    let body = &body[..body.find("</content>").unwrap_or(body.len())];
    let html = unescape(body);
    let mut text = String::new();
    let mut rest = html.as_str();
    while let Some(lt) = rest.find('<') {
        text.push_str(&rest[..lt]);
        let Some(gt) = rest[lt..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[lt + 1..lt + gt].trim().to_ascii_lowercase();
        let name = tag.trim_start_matches('/');
        let name = name
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        if tag.starts_with("li") && !tag.starts_with("link") {
            text.push_str("\n• ");
        } else if matches!(
            name,
            "p" | "br"
                | "div"
                | "ul"
                | "ol"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "pre"
                | "blockquote"
                | "tr"
        ) {
            text.push('\n');
        }
        rest = &rest[lt + gt + 1..];
    }
    text.push_str(rest);
    // Entities again: what the release itself escaped (&amp; in text, &lt; in code).
    let text = unescape(&text);
    let mut lines: Vec<&str> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line == "•" {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // An entity is short: a far away `;` belongs to something else.
        let end = rest.bytes().take(12).position(|b| b == b';');
        match end.and_then(|e| Some((e, entity(&rest[1..e])?))) {
            Some((e, c)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "amp" => '&',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

/// From `<link … href="…/releases/tag/<tag>"/>`. The entry's content is
/// escaped HTML, so a literal `href="` can only be one of the feed's own links.
fn feed_tag(entry: &str) -> Option<String> {
    const HREF: &str = "href=\"";
    let mut at = 0;
    while let Some(i) = entry[at..].find(HREF) {
        let start = at + i + HREF.len();
        let href = &entry[start..start + entry[start..].find('"')?];
        if let Some((_, tag)) = href.split_once("/releases/tag/")
            && !tag.is_empty()
        {
            return Some(percent_decode(tag));
        }
        at = start;
    }
    None
}

fn feed_date(entry: &str) -> Option<String> {
    let i = entry.find("<updated>")? + "<updated>".len();
    let d = entry.get(i..i + 10)?;
    let b = d.as_bytes();
    let ok = b.iter().enumerate().all(|(k, &c)| match k {
        4 | 7 => c == b'-',
        _ => c.is_ascii_digit(),
    });
    ok.then(|| d.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release_date<'a>(feed: &'a [FeedEntry], version: &str) -> Option<&'a str> {
        release_entry(feed, version).map(|e| e.date.as_str())
    }

    // Cut down from github.com/TBSniller/piccap/releases.atom and
    // codeberg.org/forgejo/forgejo/releases.atom (2026-10-28).
    const GITHUB: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <link type="text/html" rel="alternate" href="https://github.com/TBSniller/piccap/releases"/>
  <updated>2026-07-06T21:47:49Z</updated>
  <entry>
    <id>tag:github.com,2008:Repository/367739894/0.5.3</id>
    <updated>2026-07-07T19:49:31Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/TBSniller/piccap/releases/tag/0.5.3"/>
    <title>PicCap 0.5.3</title>
    <content type="html">&lt;a href=&quot;https://github.com/TBSniller/piccap/releases/tag/0.5.1&quot;&gt;</content>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/367739894/v0.5.2</id>
    <updated>2025-10-19T16:26:04Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/TBSniller/piccap/releases/tag/v0.5.2"/>
  </entry>
  <entry>
    <updated>not a date</updated>
    <link rel="alternate" href="https://github.com/TBSniller/piccap/releases/tag/0.5.0"/>
  </entry>
</feed>"#;

    const FORGEJO: &str = r#"<?xml version="1.0" encoding="UTF-8"?><feed xmlns="http://www.w3.org/2005/Atom">
  <updated>2026-10-28T16:22:02+01:00</updated>
  <link href="https://codeberg.org/forgejo/forgejo/releases"></link>
  <entry>
    <title>v17.0.1</title>
    <updated>2026-10-26T19:39:32+01:00</updated>
    <id>13216583: https://codeberg.org/forgejo/forgejo/releases/tag/v17.0.1</id>
    <content type="html">&lt;p&gt;notes&lt;/p&gt;</content>
    <link href="https://codeberg.org/forgejo/forgejo/releases/tag/v17.0.1" rel="alternate"></link>
  </entry>
</feed>"#;

    #[test]
    fn reads_github_and_forgejo_feeds() {
        let gh = parse_release_feed(GITHUB);
        assert_eq!(
            gh,
            vec![
                FeedEntry {
                    tag: "0.5.3".into(),
                    date: "2026-07-07".into(),
                    notes: String::new(),
                },
                FeedEntry {
                    tag: "v0.5.2".into(),
                    date: "2025-10-19".into(),
                    notes: String::new(),
                },
            ]
        );
        let fj = parse_release_feed(FORGEJO);
        assert_eq!(fj.len(), 1);
        assert_eq!(
            (fj[0].tag.as_str(), fj[0].date.as_str()),
            ("v17.0.1", "2026-10-26")
        );
    }

    #[test]
    fn matches_version_with_or_without_v() {
        let gh = parse_release_feed(GITHUB);
        assert_eq!(release_date(&gh, "0.5.3"), Some("2026-07-07"));
        assert_eq!(release_date(&gh, "0.5.2"), Some("2025-10-19"));
        assert_eq!(release_date(&gh, "v0.5.3"), Some("2026-07-07"));
        // Not in the feed (too old, or a tag that does not say the version).
        assert_eq!(release_date(&gh, "0.5.0"), None);
        assert_eq!(release_date(&gh, "0.5"), None);
        assert_eq!(release_date(&[], "1.0"), None);
    }

    #[test]
    fn notes_are_plain_text_with_one_line_per_block() {
        let entry = r#"<entry><updated>2026-12-12T10:00:00Z</updated>
<link rel="alternate" href="https://github.com/o/r/releases/tag/v1.2"/>
<content type="html">&lt;h2&gt;What&amp;#39;s new&lt;/h2&gt;
&lt;p&gt;Styles &amp;amp; themes.&lt;/p&gt;
&lt;ul&gt;
&lt;li&gt;Liquid &lt;strong&gt;Glass&lt;/strong&gt;&lt;/li&gt;
&lt;li&gt;Mono, with &lt;code&gt;&amp;lt;mono&amp;gt;&lt;/code&gt;&lt;/li&gt;
&lt;/ul&gt;</content></entry>"#;
        let feed = parse_release_feed(&format!("<feed>{entry}</feed>"));
        let e = release_entry(&feed, "1.2").unwrap();
        assert_eq!(
            e.notes,
            "What's new\nStyles & themes.\n• Liquid Glass\n• Mono, with <mono>"
        );
        // An entry without content has no notes.
        assert_eq!(parse_release_feed(GITHUB)[1].notes, "");
    }

    #[test]
    fn notes_come_from_the_right_component() {
        let entry = |tag: &str| FeedEntry {
            tag: tag.into(),
            date: "2026-01-01".into(),
            notes: String::new(),
        };
        let feed = [entry("server-1.2.3"), entry("v1.2.3"), entry("app-1.0")];
        let tag = |v| release_entry(&feed, v).map(|e| e.tag.as_str());
        assert_eq!(tag("1.2.3"), Some("v1.2.3"));
        assert_eq!(tag("1.0"), Some("app-1.0"));
        let two = [entry("server-2.0"), entry("app-2.0")];
        assert!(release_entry(&two, "2.0").is_none(), "either could be it");
    }

    #[test]
    fn entities_are_decoded_once() {
        assert_eq!(
            unescape("it&#8217;s &#x27;a&#39; &amp;lt; b & c;"),
            "it’s 'a' &lt; b & c;"
        );
    }
}
