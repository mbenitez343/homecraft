//! What the UI asks of the TV: which apps are installed, install, uninstall,
//! launch. On the TV this goes through `org.webosbrew.hbchannel.service`.
//! The desktop build uses `Simulated`, which behaves like the service
//! without touching anything: progress, a short pause, then a result.

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug)]
pub enum Event {
    Progress {
        id: String,
        fraction: Option<f32>,
        step: Step,
    },
    Finished {
        id: String,
        step: Step,
        result: Result<(), String>,
    },
    /// An app did not open, and why.
    #[cfg_attr(not(feature = "webos"), allow(dead_code))]
    NotLaunched(String),
    /// The Homebrew Channel's settings, as `Backend::hbc_settings` found them.
    HbcSettings(Result<Option<String>, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Download,
    Install,
    Uninstall,
}

pub trait Backend {
    fn installed(&self) -> HashMap<String, String>;
    /// Bytes free where apps are installed, and how many there are in all.
    fn space(&self) -> Option<(u64, u64)>;
    fn install(&self, id: &str, version: &str, ipk_url: &str, sha256: &str, events: Sender<Event>);
    fn uninstall(&self, id: &str, events: Sender<Event>);
    /// Open an app. Reports only a failure.
    fn launch(&self, id: &str, events: Sender<Event>);
    /// Read the Homebrew Channel's `repositoriesConfig` JSON, on a first start.
    /// The answer comes as an event: its service may take a while to wake up.
    /// `scratch` is Homecraft's own data directory.
    fn hbc_settings(&self, scratch: &Path, events: Sender<Event>);
}

#[cfg_attr(feature = "webos", allow(dead_code))]
pub struct Simulated {
    installed: Arc<Mutex<HashMap<String, String>>>,
}

#[cfg_attr(feature = "webos", allow(dead_code))]
impl Simulated {
    /// Starts with a few apps installed, some of them old, so the preview shows
    /// installed apps and pending updates the way a TV would.
    pub fn new() -> Self {
        let installed = [
            ("org.webosbrew.hbchannel", "0.7.3"),
            ("com.ecklf.luma", "2.8.5"),
            ("youtube.leanback.v4", "0.5.3"),
            ("space.nuvio.webos", "0.1.0"),
            (crate::self_update::APP_ID, crate::self_update::VERSION),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
        Simulated {
            installed: Arc::new(Mutex::new(installed)),
        }
    }
}

impl Backend for Simulated {
    fn installed(&self) -> HashMap<String, String> {
        self.installed.lock().unwrap().clone()
    }

    fn space(&self) -> Option<(u64, u64)> {
        Some((3_650_722_201, 6_012_954_214))
    }

    fn install(
        &self,
        id: &str,
        version: &str,
        _ipk_url: &str,
        _sha256: &str,
        events: Sender<Event>,
    ) {
        let (id, version, installed) = (id.to_owned(), version.to_owned(), self.installed.clone());
        thread::spawn(move || {
            for i in 0..=20 {
                let fraction = Some(i as f32 / 20.0);
                let _ = events.send(Event::Progress {
                    id: id.clone(),
                    fraction,
                    step: Step::Download,
                });
                thread::sleep(Duration::from_millis(60));
            }
            let _ = events.send(Event::Progress {
                id: id.clone(),
                fraction: None,
                step: Step::Install,
            });
            thread::sleep(Duration::from_millis(900));
            installed.lock().unwrap().insert(id.clone(), version);
            let _ = events.send(Event::Finished {
                id,
                step: Step::Install,
                result: Ok(()),
            });
        });
    }

    fn uninstall(&self, id: &str, events: Sender<Event>) {
        let (id, installed) = (id.to_owned(), self.installed.clone());
        thread::spawn(move || {
            let _ = events.send(Event::Progress {
                id: id.clone(),
                fraction: None,
                step: Step::Uninstall,
            });
            thread::sleep(Duration::from_millis(700));
            installed.lock().unwrap().remove(&id);
            let _ = events.send(Event::Finished {
                id,
                step: Step::Uninstall,
                result: Ok(()),
            });
        });
    }

    fn launch(&self, id: &str, _: Sender<Event>) {
        eprintln!("[preview] launch {id}");
    }

    /// A Homebrew Channel with three repositories added by hand.
    fn hbc_settings(&self, _scratch: &Path, events: Sender<Event>) {
        let repos = [
            "https://raw.githubusercontent.com/NuvioMedia/NuvioTVWebOS/main/webosbrew/apps.json",
            "https://raw.githubusercontent.com/NicholasBly/youtube-webos/main/repo.json",
            "https://raw.githubusercontent.com/GuiDev1994/aurora-tv/main/repo.json",
        ];
        let repos: Vec<_> = repos
            .iter()
            .map(|u| serde_json::json!({"url": u}))
            .collect();
        let json = serde_json::json!({"repositories": repos}).to_string();
        let _ = events.send(Event::HbcSettings(Ok(Some(json))));
    }
}
