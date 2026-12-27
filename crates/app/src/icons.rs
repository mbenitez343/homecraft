//! App icons: fetched and decoded on a worker thread, cached on disk by URL,
//! uploaded into the image atlas on the render thread. The render thread never
//! waits for any of it; a card shows its placeholder until the icon arrives.

use crate::http::{self, USER_AGENT, write_whole};
use homecraft_ui::app::{Icons, Picture};
use homecraft_ui::gfx::{Gfx, IMAGE_SLOT, IMAGE_SLOTS, PICTURE_H, PICTURE_W};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

const MAX_BYTES: u64 = 4 * 1024 * 1024;
/// Larger images are refused: a small file can unpack to a gigabyte.
const MAX_SIDE: u32 = 4096;
const MAX_ALLOC: u64 = 96 * 1024 * 1024;
/// A saved image is asked for again after a week, in case it changed.
const REFRESH: Duration = Duration::from_secs(7 * 24 * 3600);
/// A request for a screenshot rather than an icon carries this before its URL.
const PICTURE: &str = "picture:";
/// The same for a picture that may be no screenshot (`cover_vetted`).
const VETTED: &str = "vetted:";
/// And whole, to fill the screen: of either kind.
const LARGE: &str = "large:";
const LARGE_VETTED: &str = "large-vetted:";
const SCREEN: (u32, u32) = (1920, 1080);
/// Decoded screenshots kept in memory, so cycling through an app's is instant.
const KEEP_PICTURES: usize = 4;

enum State {
    Pending,
    Ready(usize),
    Failed,
}

/// The picture that fills the screen.
struct Large {
    url: String,
    /// Once it is in its texture.
    size: Option<(f32, f32)>,
}

/// What a worker made of an address: pixels, and how many across and down when
/// that is not known beforehand.
type Made = Option<((u32, u32), Vec<u8>)>;

pub struct IconStore {
    state: HashMap<String, State>,
    /// The icon in each atlas slot, and when it was last on screen.
    slots: Vec<(String, u64)>,
    /// Goes up with every frame.
    clock: u64,
    tx: Sender<String>,
    rx: Receiver<(String, Made)>,
    in_flight: usize,
    /// Screenshots: decoded ones by URL (None: failed), the one asked for last,
    /// and the one the picture texture holds.
    pictures: HashMap<String, Option<Vec<u8>>>,
    picture_order: Vec<String>,
    /// Screenshots asked for and not here yet.
    pending: HashSet<String>,
    wanted: Option<String>,
    shown: Option<String>,
    large: Option<Large>,
}

impl IconStore {
    pub fn new(cache_dir: PathBuf) -> Self {
        let (req_tx, req_rx) = channel::<String>();
        let (res_tx, res_rx) = channel();
        // Two workers is enough to fill a screen quickly without hogging the TV's CPU.
        let req_rx = std::sync::Arc::new(std::sync::Mutex::new(req_rx));
        for _ in 0..2 {
            let req_rx = req_rx.clone();
            let res_tx = res_tx.clone();
            let cache_dir = cache_dir.clone();
            thread::spawn(move || {
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(12)))
                    .user_agent(USER_AGENT)
                    .build()
                    .into();
                // An address from a README must not lead to a device at home,
                // and those have no https.
                let strict: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(12)))
                    .user_agent(USER_AGENT)
                    .https_only(true)
                    .build()
                    .into();
                loop {
                    let Ok(url) = req_rx.lock().unwrap().recv() else {
                        return;
                    };
                    // A decoder that panics costs its image, not the worker.
                    let rgba = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let fixed = |px| ((0, 0), px);
                        if let Some(u) = url.strip_prefix(PICTURE) {
                            obtain(&agent, &cache_dir, u, |i| Some(cover(i))).map(fixed)
                        } else if let Some(u) = url.strip_prefix(VETTED) {
                            obtain(&strict, &cache_dir, u, cover_vetted).map(fixed)
                        } else if let Some(u) = url.strip_prefix(LARGE) {
                            obtain(&agent, &cache_dir, u, |i| Some(whole(i)))
                        } else if let Some(u) = url.strip_prefix(LARGE_VETTED) {
                            obtain(&strict, &cache_dir, u, |i| Some(whole(i)))
                        } else {
                            obtain(&agent, &cache_dir, &url, |i| Some(fit(i))).map(fixed)
                        }
                    }))
                    .ok()
                    .flatten();
                    if res_tx.send((url, rgba)).is_err() {
                        return;
                    }
                }
            });
        }
        IconStore {
            state: HashMap::new(),
            slots: Vec::new(),
            clock: 0,
            tx: req_tx,
            rx: res_rx,
            in_flight: 0,
            pictures: HashMap::new(),
            picture_order: Vec::new(),
            pending: HashSet::new(),
            wanted: None,
            shown: None,
            large: None,
        }
    }

    /// Upload whatever the workers finished. Returns true if anything changed.
    pub fn poll(&mut self, gfx: &mut Gfx) -> bool {
        let mut changed = false;
        self.clock += 1;
        while let Ok((url, rgba)) = self.rx.try_recv() {
            self.in_flight -= 1;
            if let Some(u) = url
                .strip_prefix(LARGE)
                .or_else(|| url.strip_prefix(LARGE_VETTED))
            {
                // Unless the person has gone on to another meanwhile.
                if let Some(large) = self.large.as_mut().filter(|l| l.url == u)
                    && let Some(((w, h), px)) = rgba
                {
                    gfx.upload_large(w as i32, h as i32, &px);
                    large.size = Some((w as f32, h as f32));
                    changed = true;
                }
                continue;
            }
            let rgba = rgba.map(|(_, px)| px);
            if let Some(u) = url
                .strip_prefix(PICTURE)
                .or_else(|| url.strip_prefix(VETTED))
            {
                self.pending.remove(u);
                self.picture_order.push(u.to_owned());
                self.pictures.insert(u.to_owned(), rgba);
                if self.picture_order.len() > KEEP_PICTURES {
                    let old = self.picture_order.remove(0);
                    self.pictures.remove(&old);
                }
                changed = true;
                continue;
            }
            let state = match rgba.and_then(|px| Some((self.free_slot(&url)?, px))) {
                Some((slot, px)) => {
                    gfx.upload_image(slot, &px);
                    State::Ready(slot)
                }
                None => State::Failed,
            };
            self.state.insert(url, state);
            changed = true;
        }
        if self.large.is_none() {
            gfx.drop_large();
        }
        // Put the wanted picture in the texture once it is decoded.
        if let Some(want) = self.wanted.clone()
            && self.shown.as_ref() != Some(&want)
            && let Some(Some(px)) = self.pictures.get(&want)
        {
            gfx.upload_picture(px);
            self.shown = Some(want);
            changed = true;
        }
        changed
    }

    /// A slot for `url`: a new one, or the one longest off screen, whose icon is
    /// loaded again when it comes back. None if all of them are on screen.
    fn free_slot(&mut self, url: &str) -> Option<usize> {
        if self.slots.len() < IMAGE_SLOTS {
            self.slots.push((url.to_owned(), self.clock));
            return Some(self.slots.len() - 1);
        }
        let (slot, (_, seen)) = self
            .slots
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, seen))| *seen)?;
        if seen + 2 > self.clock {
            return None;
        }
        let (old, _) = std::mem::replace(&mut self.slots[slot], (url.to_owned(), self.clock));
        self.state.remove(&old);
        Some(slot)
    }

    pub fn busy(&self) -> bool {
        // Or a picture is here and only has to be put on screen.
        let waiting = self.wanted != self.shown
            && self
                .wanted
                .as_ref()
                .is_some_and(|u| matches!(self.pictures.get(u), Some(Some(_))));
        self.in_flight > 0 || waiting
    }

    /// Ask for a screenshot, or count it as used if it is here.
    fn ask_picture(&mut self, url: &str, vet: bool) {
        if let Some(k) = self.picture_order.iter().position(|u| u == url) {
            let u = self.picture_order.remove(k);
            self.picture_order.push(u);
        } else if self.pending.insert(url.to_owned()) {
            self.in_flight += 1;
            let kind = if vet { VETTED } else { PICTURE };
            let _ = self.tx.send(format!("{kind}{url}"));
        }
    }
}

impl Icons for IconStore {
    fn large(&mut self, url: &str, vet: bool) -> Option<(f32, f32)> {
        if self.large.as_ref().is_none_or(|l| l.url != url) {
            self.large = Some(Large {
                url: url.to_owned(),
                size: None,
            });
            self.in_flight += 1;
            let kind = if vet { LARGE_VETTED } else { LARGE };
            let _ = self.tx.send(format!("{kind}{url}"));
        }
        self.large.as_ref()?.size
    }

    fn close_large(&mut self) {
        self.large = None;
    }

    fn preload(&mut self, url: &str, vet: bool) {
        self.ask_picture(url, vet);
    }

    fn picture(&mut self, url: &str, vet: bool) -> Picture {
        if self.wanted.as_deref() != Some(url) {
            self.wanted = Some(url.to_owned());
            self.ask_picture(url, vet);
        }
        if self.shown.as_deref() == Some(url) {
            Picture::Ready
        } else if matches!(self.pictures.get(url), Some(None)) {
            // Said once: asking again tries again.
            self.pictures.remove(url);
            self.picture_order.retain(|u| u != url);
            self.wanted = None;
            Picture::Failed
        } else {
            Picture::Loading
        }
    }

    fn slot(&mut self, url: &str) -> Option<usize> {
        match self.state.get(url) {
            Some(State::Ready(s)) => {
                self.slots[*s].1 = self.clock;
                Some(*s)
            }
            Some(_) => None,
            None => {
                self.state.insert(url.to_owned(), State::Pending);
                self.in_flight += 1;
                let _ = self.tx.send(url.to_owned());
                None
            }
        }
    }
}

/// The image at `url`, shaped by `shape`: from the disk if it is there and
/// recent, else from the network, else from the disk however old. Only what
/// decodes is saved, so a bad answer is not kept.
fn obtain<T>(
    agent: &ureq::Agent,
    cache_dir: &Path,
    url: &str,
    shape: fn(image::RgbaImage) -> Option<T>,
) -> Option<T> {
    if let Some(data) = url.strip_prefix("data:") {
        return decode(&decode_data_uri(data)?).and_then(shape);
    }
    let path = cache_dir.join(format!("{:016x}", fnv(url)));
    let recent = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < REFRESH);
    let saved = || decode(&std::fs::read(&path).ok()?);
    if recent && let Some(img) = saved() {
        return shape(img);
    }
    let fetched = download(agent, url).and_then(|bytes| {
        let img = decode(&bytes)?;
        let _ = write_whole(&path, &bytes);
        Some(img)
    });
    fetched.or_else(saved).and_then(shape)
}

fn download(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    let mut answer = agent.get(url).call().ok()?;
    let body = answer.body_mut().with_config().limit(MAX_BYTES);
    body.read_to_vec().ok()
}

fn decode(bytes: &[u8]) -> Option<image::RgbaImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    Some(reader.decode().ok()?.into_rgba8())
}

/// Delete the images nobody has seen in two months.
pub fn prune(cache_dir: &Path) {
    http::prune(cache_dir, |name| vec![name.to_owned()]);
}

/// A screenshot, scaled to cover the picture size (cropped at the edges if its
/// shape differs).
fn cover(img: image::RgbaImage) -> Vec<u8> {
    image::DynamicImage::ImageRgba8(img)
        .resize_to_fill(
            PICTURE_W as u32,
            PICTURE_H as u32,
            image::imageops::FilterType::Triangle,
        )
        .into_rgba8()
        .into_raw()
}

/// The whole image over black, no larger than the screen, and its size.
fn whole(img: image::RgbaImage) -> ((u32, u32), Vec<u8>) {
    let (w, h) = img.dimensions();
    let mut img = image::DynamicImage::ImageRgba8(img);
    if w > SCREEN.0 || h > SCREEN.1 {
        img = img.resize(SCREEN.0, SCREEN.1, image::imageops::FilterType::Triangle);
    }
    let mut img = img.into_rgba8();
    for p in img.pixels_mut() {
        let a = u16::from(p[3]);
        for c in 0..3 {
            p[c] = (u16::from(p[c]) * a / 255) as u8;
        }
        p[3] = 255;
    }
    (img.dimensions(), img.into_raw())
}

/// `cover`, for a picture from a README: nothing if it is too small to be a
/// screenshot of a TV, or not wide like one.
fn cover_vetted(img: image::RgbaImage) -> Option<Vec<u8>> {
    let (w, h) = img.dimensions();
    let wide = w * 10 >= h * 13 && w * 10 <= h * 24;
    (w >= 480 && wide).then(|| cover(img))
}

/// Scale to fit an IMAGE_SLOT square, centred on transparent.
fn fit(img: image::RgbaImage) -> Vec<u8> {
    let s = IMAGE_SLOT as u32;
    let (w, h) = img.dimensions();
    let k = s as f32 / w.max(h).max(1) as f32;
    let (nw, nh) = (
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
    );
    let scaled = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::Triangle);
    let mut out = image::RgbaImage::new(s, s);
    image::imageops::overlay(
        &mut out,
        &scaled,
        ((s - nw) / 2) as i64,
        ((s - nh) / 2) as i64,
    );
    out.into_raw()
}

fn decode_data_uri(data: &str) -> Option<Vec<u8>> {
    let (meta, payload) = data.split_once(',')?;
    if !meta.ends_with(";base64") {
        return None;
    }
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0);
    for c in payload.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        buf = buf << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}

pub fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf29ce484222325, |h, b| {
        (h ^ b as u64).wrapping_mul(0x100000001b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(w, h)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_huge_image_is_refused_before_it_is_unpacked() {
        assert!(decode(&png(64, 64)).is_some());
        assert!(decode(&png(MAX_SIDE + 1, 1)).is_none());
        assert!(decode(b"<html>").is_none());
    }

    #[test]
    fn the_large_picture_is_whole_and_fits_the_screen() {
        let size = |w, h| whole(image::RgbaImage::new(w, h)).0;
        assert_eq!(size(3840, 2160), (1920, 1080));
        assert_eq!(size(1440, 1080), (1440, 1080), "not cut to 16:9");
        assert_eq!(size(800, 450), (800, 450), "nor blown up");
        assert_eq!(size(4000, 1000), (1920, 480));
        let half = image::Rgba([200, 100, 0, 127]);
        let ((w, h), px) = whole(image::RgbaImage::from_pixel(2, 1, half));
        assert_eq!((w, h, &px[..4]), (2, 1, &[99, 49, 0, 255][..]));
    }

    #[test]
    fn a_screenshot_is_asked_for_once_and_the_last_used_stay() {
        let mut s = IconStore::new(std::env::temp_dir().join("homecraft-picture-tests"));
        // Nothing answers: these addresses go nowhere.
        s.tx = channel().0;
        s.preload("two", true);
        assert_eq!(s.picture("two", true), Picture::Loading);
        s.preload("two", true);
        assert_eq!(s.in_flight, 1);
        for u in ["one", "two"] {
            s.pending.remove(u);
            s.pictures.insert(u.into(), Some(Vec::new()));
            s.picture_order.push(u.into());
        }
        s.in_flight = 0;
        assert!(s.busy(), "it is here and not on screen");
        s.preload("one", true);
        assert_eq!(s.picture_order, ["two", "one"]);
    }

    #[test]
    fn a_picture_from_a_readme_must_look_like_a_screenshot() {
        let ok = |w, h| cover_vetted(image::RgbaImage::new(w, h)).is_some();
        assert!(ok(1920, 1080) && ok(640, 480));
        assert!(!ok(320, 180), "too small");
        assert!(!ok(1080, 1920) && !ok(1024, 1024), "not wide");
        assert!(!ok(1600, 300), "a banner");
    }

    #[test]
    fn the_icon_longest_off_screen_gives_up_its_slot() {
        let mut s = IconStore::new(std::env::temp_dir().join("homecraft-icon-tests"));
        for i in 0..IMAGE_SLOTS {
            s.clock = i as u64;
            assert_eq!(s.free_slot(&format!("u{i}")), Some(i));
            s.state.insert(format!("u{i}"), State::Ready(i));
        }
        s.clock += 10;
        assert_eq!(s.slot("u0"), Some(0), "back on screen");
        assert_eq!(s.free_slot("new"), Some(1));
        assert!(!s.state.contains_key("u1"));
        for (_, seen) in &mut s.slots {
            *seen = s.clock;
        }
        assert_eq!(s.free_slot("one too many"), None);
    }
}
