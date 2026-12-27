//! A project's latest release, from the forge API or GitHub's web pages.

use super::Project;
use crate::repo::{Manifest, Package, Pool, RootRequired};
use crate::version;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: Option<u64>,
    /// GitHub computes `sha256:<hex>` for every asset uploaded since mid-2025.
    pub sha256: Option<String>,
}

/// What a release offers, best first: a whole repository index, app manifests,
/// or bare IPKs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Release {
    pub tag: String,
    pub repo_json: Option<String>,
    pub manifests: Vec<String>,
    pub ipks: Vec<Asset>,
    /// The other 32-bit IPKs: more builds, or older versions, of the same apps.
    pub spare: Vec<Asset>,
    /// `*.sha256` / `SHA256SUMS` files, for IPKs the forge gives no digest for.
    pub checksums: Vec<String>,
}

impl Release {
    pub fn is_empty(&self) -> bool {
        self.repo_json.is_none() && self.manifests.is_empty() && self.ipks.is_empty()
    }
}

/// Read a `releases/latest` answer (GitHub and Gitea have the same shape).
pub fn parse_release(json: &[u8]) -> Result<Release, String> {
    let v: Value = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    let o = v.as_object().ok_or("not an object")?;
    let tag = o.get("tag_name").and_then(Value::as_str).unwrap_or("");
    let assets = o
        .get("assets")
        .and_then(Value::as_array)
        .ok_or("no assets")?;
    let assets = assets.iter().filter_map(|a| {
        Some(Asset {
            name: a.get("name").and_then(Value::as_str)?.to_owned(),
            url: a
                .get("browser_download_url")
                .and_then(Value::as_str)?
                .to_owned(),
            size: a.get("size").and_then(Value::as_u64),
            sha256: a.get("digest").and_then(Value::as_str).and_then(digest),
        })
    });
    Ok(release_from(tag, assets))
}

/// The tag a `releases/latest` redirect points at, still URL-encoded. A project
/// with no release redirects to the release list instead, and gets `None`.
pub fn tag_from_location(location: &str) -> Option<String> {
    let tag = location.split_once("/releases/tag/")?.1;
    let tag = tag.split(['?', '#']).next().unwrap_or(tag);
    (!tag.is_empty() && !tag.contains('/')).then(|| tag.to_owned())
}

/// Read the file list of GitHub's release page (`expanded_assets`). Each file
/// is a link into `/releases/download/`, and its `sha256:` digest is printed
/// before the next link. Sizes are only shown rounded, so they are left out.
pub fn parse_release_html(html: &str, tag: &str) -> Release {
    const HREF: &str = "href=\"";
    let mut links = Vec::new();
    let mut at = 0;
    while let Some(i) = html[at..].find(HREF) {
        let start = at + i + HREF.len();
        let Some(len) = html[start..].find('"') else {
            break;
        };
        let href = &html[start..start + len];
        if href.starts_with('/') && href.contains("/releases/download/") {
            links.push((start, href));
        }
        at = start + len;
    }
    let assets = links.iter().enumerate().filter_map(|(k, &(start, href))| {
        let end = links.get(k + 1).map_or(html.len(), |l| l.0);
        let name = percent_decode(href.rsplit('/').next()?);
        let sha256 = html[start..end]
            .find("sha256:")
            .and_then(|i| html.get(start + i..start + i + 71))
            .and_then(digest);
        Some(Asset {
            name,
            url: format!("https://github.com{href}"),
            size: None,
            sha256,
        })
    });
    release_from(tag, assets)
}

fn digest(d: &str) -> Option<String> {
    d.strip_prefix("sha256:")
        .filter(|h| is_sha256(h))
        .map(str::to_ascii_lowercase)
}

pub(super) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (
                b.get(i + 1).and_then(|&c| hex(c)),
                b.get(i + 2).and_then(|&c| hex(c)),
            )
        {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Sort a release's files into what Homecraft can use.
fn release_from(tag: &str, assets: impl Iterator<Item = Asset>) -> Release {
    let mut r = Release {
        tag: tag.to_owned(),
        ..Release::default()
    };
    let mut ipks = Vec::new();
    for a in assets {
        let lower = a.name.to_ascii_lowercase();
        if lower == "repo.json" || lower == "apps.json" {
            r.repo_json = Some(a.url);
        } else if lower.ends_with("manifest.json") {
            r.manifests.push(a.url);
        } else if lower.ends_with(".ipk") {
            ipks.push(a);
        } else if lower.ends_with(".sha256") || lower.starts_with("sha256sum") {
            r.checksums.push(a.url);
        }
    }
    (r.ipks, r.spare) = pick_ipks(ipks);
    r
}

/// IPK file names are `<id>_<version>_<arch>[_variant].ipk`. Keep one per app id:
/// 64-bit builds are dropped (webOS userland is 32-bit ARM), and of the rest the
/// newest version and then the plainest name wins, so `…_all.ipk` beats `…_all_webOS22+.ipk`.
fn pick_ipks(mut ipks: Vec<Asset>) -> (Vec<Asset>, Vec<Asset>) {
    ipks.retain(|a| {
        let n = a.name.to_ascii_lowercase();
        !(n.contains("aarch64") || n.contains("arm64") || n.contains("x86") || n.contains("amd64"))
    });
    ipks.sort_by(|a, b| {
        let version = |a: &Asset| ipk_id_version(&a.name).map_or(String::new(), |(_, v)| v);
        version::compare(&version(b), &version(a)).then(a.name.len().cmp(&b.name.len()))
    });
    let mut seen = Vec::new();
    ipks.into_iter().partition(|a| {
        let id = ipk_id_version(&a.name).map(|(id, _)| id);
        let first = !seen.contains(&id);
        seen.push(id);
        first
    })
}

/// Which of `files` is the build of the app `id` called `wanted`, knowing the
/// names of all its builds. Only a file named `<id>_<version>_<arch>` and
/// exactly one of the names counts, or no name for the standard build or the
/// only one no file is named after. None when in doubt: another build, or
/// another app, would be installed as if it were this one.
pub fn file_of_build(files: &[&str], id: &str, wanted: &str, names: &[String]) -> Option<usize> {
    let bare = |s: &str| -> String {
        let s = s.chars().filter(char::is_ascii_alphanumeric);
        s.collect::<String>().to_ascii_lowercase()
    };
    let newest = files
        .iter()
        .filter_map(|f| ipk_id_version(f))
        .filter(|(i, _)| i == id)
        .map(|(_, v)| v)
        .max_by(|a, b| version::compare(a, b))?;
    // What each file of that version calls its build: nothing, or something.
    let mut said: Vec<(usize, String)> = Vec::new();
    for (k, f) in files.iter().enumerate() {
        // A file that does not say whose it is could be this app's too.
        let (i, v) = ipk_id_version(f)?;
        if i != id || v != newest {
            continue;
        }
        let rest = f.strip_suffix(".ipk")?.splitn(3, '_').nth(2).unwrap_or("");
        let words = rest.split(['_', '-', '.', '+', ' ']);
        let name =
            words.filter(|w| !matches!(bare(w).as_str(), "arm" | "armv7" | "armv7a" | "all"));
        said.push((k, name.map(bare).collect()));
    }
    let is_named = |name: &str| said.iter().any(|(_, s)| s == name);
    let one = |name: &str| {
        let mut found = said.iter().filter(|(_, s)| s == name);
        let first = found.next();
        first.filter(|_| found.next().is_none()).map(|(k, _)| *k)
    };
    // `HDR+` and `HDR`, or names in another script, cannot be told apart here.
    let clear = |n: &String| bare(n).is_empty() == n.is_empty();
    let same = |n: &String| names.iter().filter(|m| bare(m) == bare(n)).count() > 1;
    if !names.iter().all(clear) || names.iter().any(same) {
        return None;
    }
    let names: Vec<String> = names.iter().map(|n| bare(n)).collect();
    let wanted = bare(wanted);
    if !wanted.is_empty() && is_named(&wanted) {
        return one(&wanted);
    }
    let known = said.iter().all(|(_, s)| s.is_empty() || names.contains(s));
    let standard = matches!(wanted.as_str(), "" | "standard" | "default");
    let last = names.len() > 1
        && names
            .iter()
            .all(|n| *n == wanted || (!n.is_empty() && is_named(n)));
    if known && (standard || last) {
        one("")
    } else {
        None
    }
}

/// `com.example.app_1.2.3_all.ipk` → (`com.example.app`, `1.2.3`).
pub fn ipk_id_version(name: &str) -> Option<(String, String)> {
    let stem = name.strip_suffix(".ipk")?;
    let mut parts = stem.split('_');
    let id = parts.next().filter(|s| s.contains('.'))?;
    let version = parts
        .next()
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))?;
    Some((id.to_owned(), version.to_owned()))
}

/// Find the hash for `file` in a checksum file: `sha256sum` output, with or
/// without a path, or the BSD form `SHA256 (file) = hash`. A bare hash names no
/// file, so it counts only when `bare` says the checksum file is for `file`.
pub fn find_checksum(text: &str, file: &str, bare: bool) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let is_file = |f: &str| f.trim_start_matches('*').rsplit('/').next() == Some(file);
    let named = lines.iter().find_map(|l| {
        let (hash, name) = match l.strip_prefix("SHA256 (") {
            Some(bsd) => bsd.split_once(") = ").map(|(name, hash)| (hash, name))?,
            None => l.split_once(char::is_whitespace)?,
        };
        (is_file(name.trim()) && is_sha256(hash)).then_some(hash)
    });
    named
        .or_else(|| match lines.as_slice() {
            [only] if bare && is_sha256(only) => Some(*only),
            _ => None,
        })
        .map(str::to_ascii_lowercase)
}

fn is_sha256(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What the project page says about itself, for apps that ship only an IPK.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectInfo {
    pub description: Option<String>,
    pub avatar: Option<String>,
}

pub fn parse_info(json: &[u8]) -> ProjectInfo {
    let v: Value = serde_json::from_slice(json).unwrap_or(Value::Null);
    let s = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    ProjectInfo {
        description: s(v.get("description")),
        avatar: s(v.get("owner").and_then(|o| o.get("avatar_url"))),
    }
}

/// A catalog entry for an IPK with no manifest. Without a hash it is listed
/// but cannot be installed: nothing would vouch for the download.
pub fn package_from_ipk(
    project: &Project,
    ipk: &Asset,
    sha256: Option<String>,
    info: &ProjectInfo,
) -> Option<Package> {
    let (id, version) = ipk_id_version(&ipk.name)?;
    let manifest = sha256.map(|sha256| Manifest {
        id: id.clone(),
        version,
        app_type: "web".into(),
        title: project.repo.clone(),
        app_description: info.description.clone(),
        ipk_url: ipk.url.clone(),
        sha256,
        ipk_size: ipk.size,
        root_required: RootRequired::Unknown,
        source_url: Some(project.web_url()),
    });
    Some(Package {
        id,
        title: project.repo.clone(),
        icon_uri: info.avatar.clone(),
        short_description: info.description.clone(),
        full_description_url: None,
        manifest_url: None,
        manifest,
        pool: Pool::Main,
        webos_release: None,
        screenshots: Vec::new(),
        category: None,
        variant: None,
        downloads: None,
        stars: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::project;

    #[test]
    fn release_prefers_hashed_32bit_plain_ipks() {
        let json = br#"{"tag_name":"v0.4.2","assets":[
            {"name":"tld.my.customhome_0.4.2_earc_all.ipk","browser_download_url":"https://x/earc.ipk","digest":"sha256:b9a65c2c1c7c60a6013eca50bf809b883cb374dbe5a85e4170e99dd3008795e4"},
            {"name":"tld.my.customhome_0.4.2_all.ipk","browser_download_url":"https://x/plain.ipk","size":10,"digest":"sha256:98A2F9678F1C6E02799326D15C0936B9D36AD03F555C787666B30F0130DEBFA4"},
            {"name":"other.app_1.0_aarch64.ipk","browser_download_url":"https://x/64.ipk"},
            {"name":"tv-install.sh","browser_download_url":"https://x/s.sh"},
            {"name":"SHA256SUMS","browser_download_url":"https://x/sums"}]}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.tag, "v0.4.2");
        assert_eq!(r.ipks.len(), 1);
        assert_eq!(r.ipks[0].url, "https://x/plain.ipk");
        assert_eq!(
            r.ipks[0].sha256.as_deref(),
            Some("98a2f9678f1c6e02799326d15c0936b9d36ad03f555c787666b30f0130debfa4")
        );
        assert_eq!(r.checksums, ["https://x/sums"]);

        let p = project("https://github.com/zzeppieri/webos-custom-home").unwrap();
        let pkg = package_from_ipk(
            &p,
            &r.ipks[0],
            r.ipks[0].sha256.clone(),
            &ProjectInfo::default(),
        )
        .unwrap();
        assert_eq!(pkg.id, "tld.my.customhome");
        assert_eq!(pkg.title, "webos-custom-home");
        assert_eq!(pkg.manifest.unwrap().version, "0.4.2");
        assert!(
            package_from_ipk(&p, &r.ipks[0], None, &ProjectInfo::default())
                .unwrap()
                .manifest
                .is_none()
        );
    }

    #[test]
    fn a_build_is_told_by_its_file_or_not_at_all() {
        let pick = |files: &[&str], wanted: &str, names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
            file_of_build(files, "a.b", wanted, &names)
        };
        // As their projects name them.
        let files = ["a.b_2.0.8_arm.ipk", "a.b_2.0.8_arm-highcache.ipk"];
        let two = ["standard", "high cache"];
        assert_eq!(pick(&files, "standard", &two), Some(0));
        assert_eq!(pick(&files, "high cache", &two), Some(1));
        let files = [
            "a.b_0.4.2_earc_all.ipk",
            "a.b_0.4.2_all.ipk",
            "a.b_0.4.1_all.ipk",
        ];
        assert_eq!(pick(&files, "eARC", &["standard", "eARC"]), Some(0));
        assert_eq!(pick(&files, "standard", &["standard", "eARC"]), Some(1));
        // The only one left without a file of its name.
        let files = ["a.b_1.0_arm.ipk", "a.b_1.0_arm-fullhd.ipk"];
        assert_eq!(pick(&files, "4K/8K", &["4K/8K", "Full HD"]), Some(0));

        let hd = ["HD", "FHD"];
        let none: [(&[&str], &str, &[&str]); 14] = [
            // Another build's name has this one's in it.
            (&["a.b_1.0_arm-fhd.ipk"], "HD", &hd),
            (
                &["a.b_1.0_arm.ipk", "a.b_1.0_arm-webos-native.ipk"],
                "web",
                &["web", "native"],
            ),
            // Something nobody has said what it is.
            (
                &["a.b_1.0_720.ipk", "a.b_1.0_fullhd.ipk"],
                "4K",
                &["4K", "Full HD"],
            ),
            (&["a.b_1.0_arm.ipk", "a.b_1.0_big.ipk"], "standard", &two),
            // The only file there is, of another build or of who knows which.
            (&["a.b_1.0_FullHD.ipk"], "4K", &["4K", "Full HD"]),
            (&["a.b_1.0_arm.ipk"], "4K", &["4K", "Full HD"]),
            (&["a.b_1.0_arm.ipk"], "4K", &["4K"]),
            // One that does not say whose it is, and one of another app.
            (&["a.b_1.0_arm.ipk", "app-FullHD.ipk"], "standard", &two),
            (&["c.d_1.0_arm.ipk"], "standard", &two),
            (
                &["a.b_1.0_arm.ipk", "c.d_1.0_arm-highcache.ipk"],
                "high cache",
                &two,
            ),
            // The plain file is of the build with no name.
            (&["a.b_1.0_all.ipk"], "eARC", &["", "eARC"]),
            (&["a.b_1.0_arm.ipk", "a.b_1.0_all.ipk"], "standard", &two),
            // Names that files cannot tell apart.
            (
                &["a.b_1.0_hdr.ipk", "a.b_1.0_hdrplus.ipk"],
                "HDR+",
                &["HDR", "HDR+"],
            ),
            (&["a.b_1.0_arm.ipk"], "高清", &["高清", "FHD"]),
        ];
        for (files, wanted, names) in none {
            assert_eq!(pick(files, wanted, names), None, "{wanted} in {files:?}");
        }
        assert_eq!(
            pick(&["a.b_1.0_hd.ipk", "a.b_1.0_fhd.ipk"], "HD", &hd),
            Some(0)
        );
    }

    #[test]
    fn release_with_manifest_or_repo() {
        let json = br#"{"tag_name":"v1","assets":[
            {"name":"io.github.x.app.manifest.json","browser_download_url":"https://x/m.json"},
            {"name":"io.github.x.app_1_all.ipk","browser_download_url":"https://x/a.ipk"},
            {"name":"repo.json","browser_download_url":"https://x/repo.json"}]}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.repo_json.as_deref(), Some("https://x/repo.json"));
        assert_eq!(r.manifests, ["https://x/m.json"]);
        assert!(parse_release(br#"{"message":"Not Found"}"#).is_err());
    }

    #[test]
    fn release_from_the_web_page() {
        assert_eq!(
            tag_from_location("https://github.com/ecklf/lg-luma/releases/tag/v2.9.0").as_deref(),
            Some("v2.9.0")
        );
        assert_eq!(tag_from_location("https://github.com/a/b/releases"), None);
        let sha = "fa555efaa497389864967202bfb6a40951e289c743ad43a16ff401d9ef4fe9ef";
        // Trimmed from github.com/ecklf/lg-luma/releases/expanded_assets/v2.9.0.
        let html = format!(
            r#"<a href="/ecklf/lg-luma/releases/download/v2.9.0/com.ecklf.luma_2.9.0_arm.ipk" rel="nofollow">
            <span class="Truncate-text">sha256:{sha}</span>
            <a href="/ecklf/lg-luma/releases/download/v2.9.0/x_1.0_all_webOS22%2B.ipk" rel="nofollow">
            <a href="/ecklf/lg-luma/releases/download/v2.9.0/sha256sums" rel="nofollow">
            <a href="/ecklf/lg-luma/archive/refs/tags/v2.9.0.zip" rel="nofollow">"#
        );
        let r = parse_release_html(&html, "v2.9.0");
        assert_eq!(r.tag, "v2.9.0");
        let ipk = |n: &str| r.ipks.iter().find(|a| a.name == n).unwrap();
        let luma = ipk("com.ecklf.luma_2.9.0_arm.ipk");
        assert_eq!(luma.sha256.as_deref(), Some(sha));
        assert_eq!(
            luma.url,
            "https://github.com/ecklf/lg-luma/releases/download/v2.9.0/com.ecklf.luma_2.9.0_arm.ipk"
        );
        // A digest belongs to the link before it, never to the next one.
        assert_eq!(ipk("x_1.0_all_webOS22+.ipk").sha256, None);
        assert_eq!(r.checksums.len(), 1);
    }

    #[test]
    fn checksums() {
        let h = "e2924d695683113e98e3a01060da293d27c46f1e7af710e5243b9b7614a154d3";
        assert_eq!(
            find_checksum(&format!("{h}  a.ipk\n{h} *b.ipk\n"), "b.ipk", false).as_deref(),
            Some(h)
        );
        assert_eq!(
            find_checksum(&format!("{h}\n"), "a.ipk", true).as_deref(),
            Some(h)
        );
        assert_eq!(find_checksum("nonsense", "a.ipk", true), None);
        // A bare hash in a file that is not for this IPK could be anyone's.
        assert_eq!(find_checksum(h, "a.ipk", false), None);
        for line in [
            format!("{h}  ./dist/a.ipk"),
            format!("SHA256 (a.ipk) = {h}"),
        ] {
            assert!(find_checksum(&line, "a.ipk", false).is_some(), "{line}");
        }
    }
}
