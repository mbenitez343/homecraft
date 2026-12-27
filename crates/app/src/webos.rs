//! What only the TV build needs. The approach follows Luma
//! (<https://github.com/ecklf/lg-luma>), which solved the same problems.

use crate::backend::{Backend, Event, Step};
use crate::luna;
use crate::self_update::{self, APP_ID};
use homecraft_core::config;
use sdl2::event::Event as SdlEvent;
use sdl2::keyboard::Keycode;
use serde_json::json;
use std::collections::HashMap;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

/// webOS remote keys arrive with scancodes outside SDL's enum (482 Back,
/// 505 Exit). rust-sdl2 would transmute them into its closed enum and can
/// abort, so the raw event is fixed up first.
pub const BACK: i32 = 482;
pub const EXIT: i32 = 505;

/// Set before SDL video starts: SDL-webOS names its surface after `APPID`,
/// and the hints let the app keep Back and Exit instead of the compositor.
pub fn prepare_sdl() {
    // SAFETY: called at startup, before any other thread exists.
    unsafe {
        std::env::set_var("APPID", APP_ID);
        std::env::set_var("SDL_VIDEO_WAYLAND_WMCLASS", APP_ID);
    }
    sdl2::hint::set("SDL_WEBOS_ACCESS_POLICY_KEYS_BACK", "true");
    sdl2::hint::set("SDL_WEBOS_ACCESS_POLICY_KEYS_EXIT", "true");
}

/// The next SDL event, waiting up to `timeout_ms` (0: do not wait).
pub fn next_event(timeout_ms: i32) -> Option<SdlEvent> {
    let mut raw = MaybeUninit::<sdl2::sys::SDL_Event>::uninit();
    // SAFETY: SDL writes a whole event when it returns 1.
    let got = unsafe {
        if timeout_ms > 0 {
            sdl2::sys::SDL_WaitEventTimeout(raw.as_mut_ptr(), timeout_ms)
        } else {
            sdl2::sys::SDL_PollEvent(raw.as_mut_ptr())
        }
    };
    if got != 1 {
        return None;
    }
    // SAFETY: initialised by SDL above.
    let mut raw = unsafe { raw.assume_init() };
    // SAFETY: the type tag is always set; only key events carry a keysym. The
    // scancode is read as its ABI integer, never as the Rust enum.
    unsafe {
        let key = raw.type_ == sdl2::sys::SDL_EventType::SDL_KEYDOWN as u32
            || raw.type_ == sdl2::sys::SDL_EventType::SDL_KEYUP as u32;
        if key {
            let code = std::ptr::addr_of!(raw.key.keysym.scancode)
                .cast::<i32>()
                .read();
            let (scancode, sym) = match code {
                BACK => (
                    sdl2::sys::SDL_Scancode::SDL_SCANCODE_AC_BACK,
                    i32::from(Keycode::AcBack),
                ),
                EXIT => (
                    sdl2::sys::SDL_Scancode::SDL_SCANCODE_ESCAPE,
                    i32::from(Keycode::Escape),
                ),
                // SDL2's own discriminants pass; anything else becomes unknown.
                0 | 4..=129 | 133..=164 | 176..=221 | 224..=231 | 257..=290 | 512 => {
                    (raw.key.keysym.scancode, raw.key.keysym.sym)
                }
                _ => (sdl2::sys::SDL_Scancode::SDL_SCANCODE_UNKNOWN, 0),
            };
            raw.key.keysym.scancode = scancode;
            raw.key.keysym.sym = sym;
        }
    }
    Some(SdlEvent::from_ll(raw))
}

/// Where homebrew apps are installed on a rooted TV.
const APPS_DIR: &str = "/media/developer/apps/usr/palm/applications";

const HBC_INSTALL: &str = "luna://org.webosbrew.hbchannel.service/install";
const HBC_UNINSTALL: &str = "luna://org.webosbrew.hbchannel.service/uninstall";
const HBC_EXEC: &str = "luna://org.webosbrew.hbchannel.service/exec";
const LAUNCH: &str = "luna://com.webos.applicationManager/launch";

/// Installs go through the Homebrew Channel's service, which downloads, checks
/// the sha256 and installs as root, the way its own screen does. What is
/// installed comes from the apps' own `appinfo.json`: `listApps` needs more
/// than an app is allowed.
pub struct Hbc;

impl Backend for Hbc {
    fn space(&self) -> Option<(u64, u64)> {
        let dir = std::ffi::CString::new(APPS_DIR).ok()?;
        let mut s = MaybeUninit::<libc::statvfs>::uninit();
        // SAFETY: `dir` ends in NUL, and the call fills `s` when it returns 0.
        let s = unsafe {
            if libc::statvfs(dir.as_ptr(), s.as_mut_ptr()) != 0 {
                return None;
            }
            s.assume_init()
        };
        // The fields are of other sizes on other systems.
        #[allow(clippy::unnecessary_cast)]
        let bytes = |blocks| blocks as u64 * s.f_frsize as u64;
        Some((bytes(s.f_bavail), bytes(s.f_blocks)))
    }

    fn installed(&self) -> HashMap<String, String> {
        let Ok(dir) = std::fs::read_dir(APPS_DIR) else {
            return HashMap::new();
        };
        dir.filter_map(|e| {
            let info = std::fs::read(e.ok()?.path().join("appinfo.json")).ok()?;
            let v: serde_json::Value = serde_json::from_slice(&info).ok()?;
            Some((
                v["id"].as_str()?.to_owned(),
                v["version"].as_str()?.to_owned(),
            ))
        })
        .collect()
    }

    fn install(&self, id: &str, version: &str, ipk_url: &str, sha256: &str, events: Sender<Event>) {
        let (id, version) = (id.to_owned(), version.to_owned());
        let payload = json!({"id": id, "ipkUrl": ipk_url, "ipkHash": sha256, "subscribe": true});
        thread::spawn(move || {
            // The installer kills the app it replaces, this one included.
            if id == APP_ID
                && let Err(e) = reopen_when_installed(&version)
            {
                eprintln!("[update] Homecraft will not reopen by itself: {e}");
            }
            let mut handed_over = false;
            let mut result = luna::subscribe(HBC_INSTALL, &payload, INSTALL_TIMEOUT, |r| {
                if r["returnValue"].as_bool() == Some(false) {
                    return Err(luna::error_text(&r));
                }
                if r["finished"].as_bool() == Some(true) {
                    return Ok(false);
                }
                // Its last words before it replaces itself.
                if r["statusText"].as_str() == Some("Self-update") {
                    handed_over = true;
                    return Ok(false);
                }
                let step = match r["statusText"].as_str() {
                    Some(t) if t.starts_with("Downloading") => Step::Download,
                    _ => Step::Install,
                };
                let fraction = r["progress"].as_f64().map(|p| (p / 100.0) as f32);
                let _ = events.send(Event::Progress {
                    id: id.clone(),
                    fraction: fraction.filter(|_| step == Step::Download),
                    step,
                });
                Ok(true)
            });
            if handed_over {
                result = wait_for_version(&id, &version);
            }
            let _ = events.send(Event::Finished {
                id,
                step: Step::Install,
                result,
            });
        });
    }

    fn uninstall(&self, id: &str, events: Sender<Event>) {
        let id = id.to_owned();
        thread::spawn(move || {
            let payload = json!({"id": id, "subscribe": true});
            let result = luna::subscribe(HBC_UNINSTALL, &payload, UNINSTALL_TIMEOUT, |r| {
                match r["returnValue"].as_bool() {
                    Some(false) => Err(luna::error_text(&r)),
                    // Progress replies carry only a status; the last one says it is done.
                    _ if r["statusText"].as_str() == Some("Finished.") => Ok(false),
                    _ => Ok(true),
                }
            });
            let _ = events.send(Event::Finished {
                id,
                step: Step::Uninstall,
                result,
            });
        });
    }

    fn launch(&self, id: &str, events: Sender<Event>) {
        let payload = json!({"id": id});
        thread::spawn(move || {
            if let Err(e) = luna::call(LAUNCH, &payload, Duration::from_secs(5)) {
                let _ = events.send(Event::NotLaunched(e));
            }
        });
    }

    fn hbc_settings(&self, scratch: &Path, events: Sender<Event>) {
        let scratch = scratch.to_owned();
        thread::spawn(move || {
            let _ = events.send(Event::HbcSettings(hbc_settings(&scratch)));
        });
    }
}

/// WebAppMgr's leveldb is readable by its own user only, and this app is
/// jailed: the Homebrew Channel's service, as root, copies it into our
/// directory and hands the copy over. It is read there and deleted, as it
/// holds every web app's localStorage. The original is never opened.
fn hbc_settings(scratch: &Path) -> Result<Option<String>, String> {
    let copy = scratch.join(STORAGE_COPY);
    let dest = copy
        .to_str()
        .filter(|d| self_update::is_plain(d))
        .ok_or("odd data path")?;
    // SAFETY: plain getters.
    let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
    let command = format!(
        "rm -rf {dest} && mkdir -p {dest} && cp '{WAM_LOCALSTORAGE}'/* {dest}/ && rm -f {dest}/LOCK && chown -R {uid}:{gid} {dest} || {{ rm -rf {dest}; exit 1; }}"
    );
    exec_as_root(&command, Duration::from_secs(20))
        .map_err(|e| format!("copying WebAppMgr's storage: {e}"))?;
    let read = config::read_hbc_leveldb(&copy);
    let _ = std::fs::remove_dir_all(&copy);
    read
}

/// Holds the logins of every web app for a moment: never left behind.
const STORAGE_COPY: &str = "hbc-localstorage";
const WAM_LOCALSTORAGE: &str = "/var/lib/wam/Default/Local Storage/leveldb";

/// Where Homecraft keeps its config and caches: `/media/developer/<id>`, as
/// Luma does. The jail shows the real `/media/developer`, which survives
/// reboots and app updates; `/var/lib` in the jail is the jail's own. If it
/// cannot be written, `/tmp`, which a reboot empties.
pub fn data_dir() -> PathBuf {
    let dir = PathBuf::from("/media/developer").join(APP_ID);
    // From a start that was cut short.
    let _ = std::fs::remove_dir_all(dir.join(STORAGE_COPY));
    let probe = dir.join(".write-probe");
    let ok = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&probe, b"ok"))
        .and_then(|_| std::fs::remove_file(&probe));
    match ok {
        Ok(()) => dir,
        Err(e) => {
            eprintln!(
                "[data] {} not writable ({e}): using /tmp, lost on reboot",
                dir.display()
            );
            PathBuf::from("/tmp/homecraft")
        }
    }
}

/// Without any news: a big app on a slow connection may take longer in all.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);
const UNINSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// The Homebrew Channel's service stops answering when it updates itself: the
/// new version in place is the only sign that it worked.
fn wait_for_version(id: &str, version: &str) -> Result<(), String> {
    for _ in 0..90 {
        thread::sleep(Duration::from_secs(1));
        if Hbc.installed().get(id).is_some_and(|v| v == version) {
            return Ok(());
        }
    }
    Err("the new version did not appear".into())
}

/// Leave a watcher with the Homebrew Channel's service, which outlives this
/// app: once the app's `appinfo.json` says `version`, it launches the app
/// again. If the install fails the version never changes and it gives up
/// after three minutes.
fn reopen_when_installed(version: &str) -> Result<(), String> {
    let command = self_update::reopen_script(APPS_DIR, version).ok_or("unexpected version text")?;
    exec_as_root(&command, Duration::from_secs(10))
}

/// Run a shell command through the Homebrew Channel's service.
fn exec_as_root(command: &str, timeout: Duration) -> Result<(), String> {
    let reply = luna::call(HBC_EXEC, &json!({"command": command}), timeout)?;
    match reply["returnCode"].as_i64().or(reply["exitCode"].as_i64()) {
        Some(0) | None => Ok(()),
        Some(code) => Err(format!("exited with {code}")),
    }
}

/// The webOS SDK's libc has no `getauxval`, which Rust's startup and `ring`
/// call. Answer from the kernel's real auxiliary vector.
#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
extern "C" fn getauxval(kind: libc::c_ulong) -> libc::c_ulong {
    // SAFETY: plain syscalls on a buffer we own; no allocation, so this is
    // safe to run before Rust's runtime is up.
    unsafe {
        let errno = libc::__errno_location();
        let saved = *errno;
        let fd = libc::open(
            c"/proc/self/auxv".as_ptr(),
            libc::O_RDONLY | libc::O_CLOEXEC,
        );
        let mut found = None;
        if fd >= 0 {
            let mut pair = [0 as libc::c_ulong; 2];
            let size = std::mem::size_of_val(&pair);
            while libc::read(fd, pair.as_mut_ptr().cast(), size) == size as isize {
                if pair[0] == 0 {
                    break;
                }
                if pair[0] == kind {
                    found = Some(pair[1]);
                    break;
                }
            }
            libc::close(fd);
        }
        *errno = if found.is_some() { saved } else { libc::ENOENT };
        found.unwrap_or(0)
    }
}
