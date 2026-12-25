//! Command-line flags of the desktop preview.

use std::path::PathBuf;

const USAGE: &str = "\
Homecraft desktop preview: the TV's screens on this computer, never touching a TV.

  homecraft                      repositories recorded in fixtures/http (icons are downloaded)
  homecraft --live               the real repositories and projects
  homecraft --record             live, and refresh fixtures/http
  homecraft --screenshot out.png --script down,right,ok

  --lang xx          UI language (default: $LANG)
  --data DIR         config, caches and repos.d (default: target/preview-data)
  --fixtures DIR     recorded answers (default: fixtures/http)
  --size WxH         window size (default: 1280x720)

Script steps: up down left right ok back, type:<search>, text:<into the field>,
settings, act:oled, act:lang=xx, act:theme=<id>, offer:<url>, idle:<s>, wait:<s>,
wait-reload (for the load an earlier step started).
A JSON argument is read as webOS launch parameters ({\"launchMode\":\"addRepository\",\"url\":…}).
Keys: arrows, Enter = OK, Escape = Back; typing searches. GITHUB_TOKEN, if set,
is sent to the GitHub API only (development).";

pub struct Args {
    pub lang: String,
    pub live: bool,
    pub record: bool,
    pub fixtures: PathBuf,
    pub data: PathBuf,
    pub size: (u32, u32),
    pub screenshot: Option<PathBuf>,
    pub script: Vec<String>,
    /// From `{"launchMode":"addRepository","url":…}`, the Homebrew Channel's
    /// way for another app or a phone (SSAP) to suggest a repository.
    pub add_url: Option<String>,
}

pub fn parse() -> Result<Args, String> {
    // The checkout, for the preview's defaults. Not in the TV build, so the
    // binary carries no path from the machine that built it.
    #[cfg(not(feature = "webos"))]
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    #[cfg(feature = "webos")]
    let root = PathBuf::new();
    let mut a = Args {
        lang: std::env::var("LANG").unwrap_or_else(|_| "en".into()),
        live: false,
        record: false,
        fixtures: crate::http::fixtures_cache(&root),
        data: root.join("target/preview-data"),
        size: (1280, 720),
        screenshot: None,
        script: Vec::new(),
        add_url: None,
    };
    // On the TV: always live, full screen, data where it survives a reboot.
    #[cfg(feature = "webos")]
    {
        a.live = true;
        a.data = crate::webos::data_dir();
        a.size = (1920, 1080);
    }
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut val = || it.next().ok_or(format!("{flag} needs a value"));
        match flag.as_str() {
            "--lang" => a.lang = val()?,
            "--live" => a.live = true,
            "--record" => {
                a.live = true;
                a.record = true;
            }
            "--fixtures" => a.fixtures = val()?.into(),
            "--data" => a.data = val()?.into(),
            "--screenshot" => a.screenshot = Some(val()?.into()),
            "--script" => {
                a.script = val()?
                    .split(',')
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            "--size" => {
                let v = val()?;
                let size = v
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
                a.size = size.ok_or("--size WxH")?;
            }
            // webOS launches native apps with the launch parameters as a JSON object.
            f if f.starts_with('{') => a.add_url = add_repository(f),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            // On the TV the system decides the arguments: no reason to quit.
            other if cfg!(feature = "webos") => eprintln!("[cli] ignored: {other}"),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    if !a.script.is_empty() && a.screenshot.is_none() {
        return Err("--script needs --screenshot".into());
    }
    Ok(a)
}

/// The URL of an `addRepository` launch, as the Homebrew Channel takes it.
fn add_repository(params: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(params).ok()?;
    if v["launchMode"].as_str()? != "addRepository" {
        return None;
    }
    let url = v["url"].as_str()?.trim();
    is_plain_url(url).then(|| url.to_owned())
}

/// An address fit to ask about: of a sane length and only of characters that
/// show as what they are. Others can make it read as a different one.
pub fn is_plain_url(url: &str) -> bool {
    !url.is_empty() && url.len() <= 2048 && url.chars().all(|c| c.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::add_repository;

    #[test]
    fn reads_the_homebrew_channel_launch_mode() {
        let p = r#"{"launchMode":"addRepository","url":"https://example.com/repo.json"}"#;
        assert_eq!(
            add_repository(p).as_deref(),
            Some("https://example.com/repo.json")
        );
        // What SAM passes on a normal start.
        assert_eq!(
            add_repository(r#"{"nid":"io.github.mbenitez343.homecraft"}"#),
            None
        );
        assert_eq!(
            add_repository(r#"{"launchMode":"addRepository","url":" "}"#),
            None
        );
        assert_eq!(add_repository("{not json"), None);
        // A direction mark can make an address read as another.
        let p = r#"{"launchMode":"addRepository","url":"https://a.b/\u202Emoc"}"#;
        assert_eq!(add_repository(p), None);
    }
}
