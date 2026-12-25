//! `--screenshot`: run a script of key presses against the preview, let it
//! settle, and save one frame. This is how UI changes are reviewed.

use crate::cli::Args;
use crate::icons::IconStore;
use crate::repos::Loaded;
use crate::state::State;
use homecraft_ui::app::{Action, Key};
use homecraft_ui::gfx::Gfx;
use homecraft_ui::text::Fonts;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const W: i32 = 1920;
const H: i32 = 1080;
const FRAME: f32 = 1.0 / 60.0;

pub struct Shot<'a> {
    pub st: &'a mut State,
    pub gfx: &'a mut Gfx,
    pub fonts: &'a mut Fonts,
    pub icons: &'a mut IconStore,
    pub repos: &'a Receiver<Loaded>,
}

impl Shot<'_> {
    pub fn run(mut self, args: &Args) -> Result<(), String> {
        self.gfx.use_offscreen(W, H);
        self.wait_repos()?;
        self.settle(0.3);
        for step in &args.script {
            self.step(step)?;
            self.settle(0.25);
        }
        // Icons on screen, then the last animations.
        let deadline = Instant::now() + Duration::from_secs(25);
        while self.icons.busy() && Instant::now() < deadline {
            self.settle(0.1);
        }
        self.settle(0.8);

        let started = Instant::now();
        self.draw();
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        let px = self.gfx.read_pixels(W, H);
        let path = args.screenshot.as_ref().expect("--screenshot");
        image::save_buffer(
            path,
            &px,
            W as u32,
            H as u32,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
        eprintln!(
            "[screenshot] {} ({} draw call(s), {ms:.1} ms CPU for the frame)",
            path.display(),
            self.gfx.draw_calls,
        );
        Ok(())
    }

    fn step(&mut self, step: &str) -> Result<(), String> {
        let key = match step {
            "up" => Some(Key::Up),
            "down" => Some(Key::Down),
            "left" => Some(Key::Left),
            "right" => Some(Key::Right),
            "ok" => Some(Key::Ok),
            "back" => Some(Key::Back),
            _ => None,
        };
        if let Some(k) = key {
            if let Some(a) = self.st.app.key(k) {
                self.st.act(a);
            }
        } else if let Some(a) = step.strip_prefix("act:") {
            let action = match a.strip_prefix("lang=") {
                Some(l) => Action::SetLanguage(Some(l.to_owned())),
                None if a == "oled" => Action::SetOled(true),
                None if a.starts_with("theme=") => Action::SetTheme(a[6..].to_owned()),
                None => return Err(format!("unknown action {a}")),
            };
            self.st.act(action);
        } else if let Some(text) = step.strip_prefix("type:") {
            self.st.app.start_search();
            self.st.app.text_input(text);
            self.st.app.key(Key::Ok);
        } else if let Some(text) = step.strip_prefix("text:") {
            self.st.app.text_input(text);
        } else if let Some(url) = step.strip_prefix("offer:") {
            self.st.app.offer_source(url.to_owned());
        } else if step == "settings" {
            self.st.app.open_settings();
        } else if let Some(s) = step.strip_prefix("idle:") {
            self.st.app.add_idle(seconds(s)?);
        } else if let Some(s) = step.strip_prefix("wait:") {
            self.settle(seconds(s)?);
        } else if step == "wait-reload" {
            self.wait_repos()?;
        } else {
            return Err(format!("unknown script step {step}"));
        }
        Ok(())
    }

    /// Screenshots show the network answer, not the cache-only one before it.
    fn wait_repos(&mut self) -> Result<(), String> {
        // The Homebrew Channel's repositories first: they start another load.
        self.st.pump();
        loop {
            let l = self
                .repos
                .recv_timeout(Duration::from_secs(40))
                .map_err(|_| "repositories did not load in time")?;
            let done = !l.preliminary && l.generation == self.st.generation;
            self.st.loaded(l);
            if done {
                return Ok(());
            }
        }
    }

    /// Run frames for `secs` of animation time.
    fn settle(&mut self, secs: f32) {
        let mut t = 0.0;
        while t < secs {
            self.st.pump();
            self.icons.poll(self.gfx);
            self.st.app.update(FRAME);
            self.draw();
            t += FRAME;
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn draw(&mut self) {
        crate::draw(self.gfx, self.fonts, self.icons, &mut self.st.app, W, H);
    }
}

fn seconds(s: &str) -> Result<f32, String> {
    s.parse()
        .ok()
        .filter(|s| (0.0..=600.0).contains(s))
        .ok_or_else(|| format!("not a number of seconds: {s}"))
}
