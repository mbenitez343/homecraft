//! Homecraft. On the desktop this is the preview: the TV's screens and
//! renderer, fed from recorded answers (or the real sources with `--live`) and
//! a simulated Homebrew Channel, so nothing ever touches a TV. `--help` lists
//! the flags.

mod backend;
mod cli;
mod companion;
mod http;
mod icons;
#[cfg(feature = "webos")]
mod luna;
mod repos;
mod script;
mod self_update;
mod state;
#[cfg(feature = "webos")]
mod webos;

use cli::Args;
use homecraft_core::config::{Config, ConfigStore, LoadedFrom};
use homecraft_ui::app::{Action, App, H, Key, W};
use homecraft_ui::gfx::{Color, Gfx};
use homecraft_ui::text::Fonts;
use http::Http;
use icons::IconStore;
use sdl2::VideoSubsystem;
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod};
use sdl2::mouse::MouseButton;
use sdl2::video::{GLProfile, Window};
use state::{Setup, State};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    let args = match cli::parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("homecraft: {e} (try --help)");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args) {
        eprintln!("homecraft: {e}");
        std::process::exit(1);
    }
}

/// The TV build: full screen, GLES, the remote and the system keyboard.
const TV: bool = cfg!(feature = "webos");

fn run(args: Args) -> Result<(), String> {
    #[cfg(feature = "webos")]
    webos::prepare_sdl();
    let sdl = sdl2::init()?;
    let video = sdl.video()?;
    let window = open_window(&video, &args)?;
    let _ctx = window.gl_create_context()?;
    gl::load_with(|s| video.gl_get_proc_address(s) as *const _);
    let _ = video.gl_set_swap_interval(1);

    let mut gfx = Gfx::new(TV)?;
    let mut fonts = Fonts::new();
    let mut icons = IconStore::new(args.data.join("icons"));
    let (repos_tx, repos_rx) = channel();
    let mut st = State::new(setup(&args, repos_tx)?);
    if let Some(url) = args.add_url.clone() {
        st.app.offer_source(url);
    }

    if args.screenshot.is_some() {
        let shot = script::Shot {
            st: &mut st,
            gfx: &mut gfx,
            fonts: &mut fonts,
            icons: &mut icons,
            repos: &repos_rx,
        };
        return shot.run(&args);
    }
    clean_caches(&args);

    let mut pump = sdl.event_pump()?;
    let mut keyboard = Keyboard::new(&video);
    let mut presses = Presses::default();
    let mut last = Instant::now();
    let mut dirty = true;
    loop {
        // Nothing moving: sleep until an event, but wake to pick up workers' results.
        let animating = dirty || st.app.update(0.0) || icons.busy() || keyboard.waiting();
        let first = next_event(&mut pump, if animating { 0 } else { 250 });
        for ev in first
            .into_iter()
            .chain(std::iter::from_fn(|| next_event(&mut pump, 0)))
        {
            dirty = true;
            if is_exit(&ev) {
                return Ok(());
            }
            if !keyboard.allows(&ev, &mut st.app) {
                continue;
            }
            match input(&mut st.app, &mut presses, ev, window.size()) {
                // Back pressed twice at the top level: leave, as the Exit key does.
                Some(Action::Exit) => return Ok(()),
                Some(a) => st.act(a),
                None => {}
            }
        }
        dirty |= keyboard.sync(&mut st.app);
        if let Ok(l) = repos_rx.try_recv() {
            st.loaded(l);
            dirty = true;
        }
        dirty |= st.pump();
        dirty |= icons.poll(&mut gfx);
        let now = Instant::now();
        // Real time, for what counts seconds; animations cap their own step. A
        // long gap is the TV having stopped the app, not somebody idle.
        let dt = (now - last).as_secs_f32().min(1.0);
        last = now;
        if st.app.update(dt) || dirty {
            let (dw, dh) = window.drawable_size();
            let (w, h) = letterbox((dw, dh));
            gfx.origin = ((dw as i32 - w) / 2, (dh as i32 - h) / 2);
            draw(&mut gfx, &mut fonts, &mut icons, &mut st.app, w, h);
            window.gl_swap_window();
            dirty = false;
        }
    }
}

/// Old saved answers and images go, on a thread of their own.
fn clean_caches(args: &Args) {
    if args.live && !args.record {
        let data = args.data.clone();
        std::thread::spawn(move || {
            Http::live(data.join("http")).prune();
            icons::prune(&data.join("icons"));
        });
    }
}

fn open_window(video: &VideoSubsystem, args: &Args) -> Result<Window, String> {
    let attr = video.gl_attr();
    if TV {
        attr.set_context_profile(GLProfile::GLES);
        attr.set_context_version(2, 0);
    } else {
        attr.set_context_profile(GLProfile::Core);
        attr.set_context_version(3, 2);
        attr.set_context_flags().forward_compatible().set();
    }
    let mut builder = video.window("Homecraft", args.size.0, args.size.1);
    builder
        .opengl()
        .allow_highdpi()
        .resizable()
        .position_centered();
    if args.screenshot.is_some() {
        builder.hidden();
    }
    if TV {
        builder.fullscreen();
    }
    builder.build().map_err(|e| e.to_string())
}

/// The largest 16:9 area that fits, so the logical 1920×1080 layout always does.
fn letterbox((w, h): (u32, u32)) -> (i32, i32) {
    let (w, h) = if w * 9 > h * 16 {
        (h * 16 / 9, h)
    } else {
        (w, w * 9 / 16)
    };
    (w as i32, h as i32)
}

/// The window closed, the remote's Exit key (Escape on the desktop is Back) or
/// Cmd/Super+Q.
fn is_exit(ev: &Event) -> bool {
    match ev {
        Event::Quit { .. } => true,
        Event::KeyDown {
            keycode: Some(Keycode::Escape),
            ..
        } => TV,
        Event::KeyDown {
            keycode: Some(Keycode::Q),
            keymod,
            ..
        } => keymod.intersects(Mod::LGUIMOD | Mod::RGUIMOD),
        _ => false,
    }
}

/// Hand an event to the UI. `window` is the window's size in points, which
/// pointer positions come in.
fn input(app: &mut App, presses: &mut Presses, ev: Event, window: (u32, u32)) -> Option<Action> {
    // The 16:9 picture, centred in the window.
    let (ww, wh) = (window.0 as f32, window.1 as f32);
    let shown = ww.min(wh * W / H);
    let (left, top) = ((ww - shown) / 2.0, (wh - shown * H / W) / 2.0);
    let logical = |x: i32, y: i32| ((x as f32 - left) * W / shown, (y as f32 - top) * W / shown);
    match ev {
        Event::KeyDown {
            keycode: Some(k),
            repeat,
            ..
        } => {
            // Held down, the arrows repeat. OK and Back must not: they would
            // open an app and press its first button, or leave altogether.
            let key = key_of(k).filter(|k| !repeat || !matches!(k, Key::Ok | Key::Back));
            if key == Some(Key::Ok) && !presses.ok(Instant::now()) {
                return None;
            }
            return key.and_then(|k| app.key(k));
        }
        Event::TextInput { text, .. } => app.text_input(&text),
        // The TV keyboard's delete key comes as an empty edit.
        Event::TextEditing {
            text,
            start,
            length,
            ..
        } if text.is_empty() => app.delete_text(start, length),
        Event::MouseMotion { x, y, .. } => {
            let (x, y) = logical(x, y);
            app.pointer_move(x, y);
        }
        Event::MouseButtonDown {
            mouse_btn: MouseButton::Left,
            ..
        } => presses.down(Instant::now()),
        Event::MouseButtonUp {
            mouse_btn: MouseButton::Left,
            x,
            y,
            ..
        } if presses.up(Instant::now()) => {
            let (x, y) = logical(x, y);
            return app.pointer_click(x, y);
        }
        // Whole notches in `y`, or the finer movement some devices report.
        Event::MouseWheel { y, precise_y, .. } => {
            let fine = precise_y.is_finite() && precise_y != 0.0;
            app.wheel(if fine { precise_y } else { y as f32 });
        }
        _ => {}
    }
    None
}

/// Pressing the Magic Remote's wheel can send a click and an OK for the same
/// press, in either order. Only the first one counts: the second would land on
/// whatever the first opened, such as an app's Install button.
#[derive(Default)]
struct Presses {
    /// The pointer's button is down since then.
    pointer: Option<Instant>,
    clicked: Option<Instant>,
    ok: Option<Instant>,
    /// The click in progress is the echo of an OK.
    echo: bool,
}

impl Presses {
    const TOGETHER: Duration = Duration::from_millis(250);
    /// A button held for longer was let go without us hearing of it.
    const LOST: Duration = Duration::from_secs(2);

    fn near(then: Option<Instant>, now: Instant, within: Duration) -> bool {
        then.is_some_and(|t| now.saturating_duration_since(t) < within)
    }

    /// OK was pressed. Returns whether it counts.
    fn ok(&mut self, now: Instant) -> bool {
        let echo = Self::near(self.pointer, now, Self::LOST)
            || Self::near(self.clicked, now, Self::TOGETHER);
        if !echo {
            self.ok = Some(now);
        }
        !echo
    }

    fn down(&mut self, now: Instant) {
        self.pointer = Some(now);
        self.echo = Self::near(self.ok, now, Self::TOGETHER);
    }

    /// The button is up, which is what makes a click. Returns whether it counts.
    fn up(&mut self, now: Instant) -> bool {
        self.pointer = None;
        if std::mem::take(&mut self.echo) {
            return false;
        }
        self.clicked = Some(now);
        true
    }
}

/// Text input. On the desktop it stays on, so typing anywhere starts a search.
/// On the TV starting it opens the system keyboard over the app, so it follows
/// the text field that has the cursor.
struct Keyboard {
    input: sdl2::keyboard::TextInputUtil,
    typing: Typing,
}

impl Keyboard {
    fn new(video: &VideoSubsystem) -> Self {
        let input = video.text_input();
        if TV {
            input.stop();
        } else {
            input.start();
        }
        let typing = Typing::default();
        Keyboard { input, typing }
    }

    /// An event is on its way to the app. Returns whether it should get there.
    fn allows(&mut self, ev: &Event, app: &mut App) -> bool {
        if !TV {
            return true;
        }
        let now = Instant::now();
        match ev {
            Event::KeyDown {
                keycode: Some(k),
                keymod,
                ..
            } => {
                if let Some(letter) = letter_of(*k, *keymod)
                    && let Some(before) = self.typing.pressed(letter, now)
                {
                    type_on_tv(app, &before);
                }
                true
            }
            Event::TextInput { text, .. } => {
                self.typing.text(now);
                type_on_tv(app, text);
                false
            }
            _ => true,
        }
    }

    /// A key waits to see whether its text comes.
    fn waiting(&self) -> bool {
        self.typing.key.is_some()
    }

    /// Returns true if the UI changed.
    fn sync(&mut self, app: &mut App) -> bool {
        if !TV {
            return false;
        }
        let now = Instant::now();
        let was = app.typing();
        let letter = self.typing.due(now);
        if let Some(letter) = &letter {
            type_on_tv(app, letter);
        }
        match self.typing.step(now, self.input.is_active(), app) {
            Panel::Open => self.input.start(),
            Panel::Close => self.input.stop(),
            Panel::Leave => {}
        }
        // SDL-webOS turns every text event off along with its keyboard. A real
        // one is still there.
        if !self.input.is_active() {
            // SAFETY: SDL is up, and this only sets a flag of its own.
            unsafe {
                let text = sdl2::sys::SDL_EventType::SDL_TEXTINPUT as u32;
                sdl2::sys::SDL_EventState(text, sdl2::sys::SDL_ENABLE as i32);
            }
        }
        letter.is_some() || was != app.typing()
    }
}

/// Text from a keyboard on the TV. The remote's number keys are text too, and
/// they must not start a search.
fn type_on_tv(app: &mut App, text: &str) {
    if app.typing() || text.chars().all(char::is_alphabetic) {
        app.text_input(text);
    }
}

/// What `k` writes on a US keyboard, for a TV that does not say.
fn letter_of(k: Keycode, held: Mod) -> Option<String> {
    let c = u8::try_from(i32::from(k)).ok()?;
    if !(b' '..127).contains(&c) {
        return None;
    }
    let other = Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LALTMOD | Mod::LGUIMOD | Mod::RGUIMOD;
    if held.intersects(other) {
        return None;
    }
    let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
    let mut c = c as char;
    if c.is_ascii_alphabetic() {
        if shift != held.contains(Mod::CAPSMOD) {
            c = c.to_ascii_uppercase();
        }
    } else if shift {
        let plain = "1234567890-=[]\\;',./`";
        let shifted = b"!@#$%^&*()_+{}|:\"<>?~";
        c = plain.find(c).map_or(c, |i| shifted[i] as char);
    }
    Some(c.to_string())
}

/// What to do with the TV's on-screen keyboard.
#[derive(Debug, PartialEq)]
enum Panel {
    Open,
    Close,
    Leave,
}

/// Tells the TV's on-screen keyboard from a real one. The TV hides its own at
/// the first key of a real one, which must not end the typing; when the person
/// hides it (its Done, or Back), it does.
#[derive(Default)]
struct Typing {
    /// The on-screen keyboard is up.
    panel: bool,
    /// The app has a field open, as of the last step.
    field: bool,
    /// When the last text, or the last key that writes, arrived.
    last: Option<Instant>,
    /// The letter of a key whose text has not come, and until when it may. Some
    /// TVs do not tell SDL what the keys write: then there is only the key.
    key: Option<(String, Instant)>,
}

impl Typing {
    /// How close to a letter the on-screen keyboard has to go away, for the
    /// letter to be the reason.
    const AT_ONCE: Duration = Duration::from_millis(500);
    /// How long the on-screen keyboard may take to write the letter of a key
    /// itself. Without it, the text comes along with the key or not at all.
    const TEXT_LATE: Duration = Duration::from_millis(150);

    /// A key that writes `letter`. Returns the one before, if its text never came.
    fn pressed(&mut self, letter: String, now: Instant) -> Option<String> {
        self.last = Some(now);
        let until = if self.panel {
            now + Self::TEXT_LATE
        } else {
            now
        };
        self.key.replace((letter, until)).map(|(before, _)| before)
    }

    /// Text arrived: the key needs nothing more.
    fn text(&mut self, now: Instant) {
        self.last = Some(now);
        self.key = None;
    }

    /// The letter of a key whose text is not going to come.
    fn due(&mut self, now: Instant) -> Option<String> {
        self.key
            .take_if(|(_, until)| *until <= now)
            .map(|(letter, _)| letter)
    }

    /// `active` is false when SDL-webOS has turned text off: its keyboard went
    /// away, without always sending a key for it.
    fn step(&mut self, now: Instant, active: bool, app: &mut App) -> Panel {
        let by_hand = self
            .last
            .is_some_and(|t| now.saturating_duration_since(t) < Self::AT_ONCE);
        if self.panel && !active {
            self.panel = false;
            if !by_hand {
                app.keyboard_closed();
            }
        }
        let opened = app.typing() && !self.field;
        self.field = app.typing();
        // A field that a real keyboard opened by typing does not need another.
        if opened && !self.panel && !by_hand {
            self.panel = true;
            return Panel::Open;
        }
        if self.panel && !self.field {
            self.panel = false;
            return Panel::Close;
        }
        Panel::Leave
    }
}

/// Where the config and caches live, and the config to start from.
fn setup(args: &Args, repos_tx: std::sync::mpsc::Sender<repos::Loaded>) -> Result<Setup, String> {
    let headless = args.screenshot.is_some();
    let http = if args.record {
        Http::live(args.fixtures.clone())
    } else if args.live {
        Http::live(args.data.join("http"))
    } else {
        Http::offline(args.fixtures.clone())
    };
    // Live and offline previews keep separate configs, so one does not leak into the other.
    let store = ConfigStore::new(args.data.join(if args.live {
        "config"
    } else {
        "config-fixtures"
    }));
    let mut loaded = store.load();
    for w in &loaded.warnings {
        eprintln!("[config] {w}");
    }
    // Screenshots start from the same fresh config every time.
    if headless || loaded.from == LoadedFrom::Fresh {
        loaded.config = Config::fresh();
    }
    if !headless && loaded.from == LoadedFrom::Fresh {
        store
            .save(&loaded.config)
            .map_err(|e| format!("saving config: {e}"))?;
    }
    Ok(Setup {
        backend: backend(),
        badge: match (TV, self_update::feed()) {
            (false, _) => Some("preview"),
            // Built by hand: it will not find its own updates.
            (true, None) => Some("test_build"),
            (true, Some(_)) => None,
        },
        lang: args.lang.clone(),
        http,
        store,
        config: loaded.config,
        persist: !headless,
        data: args.data.clone(),
        repos_tx,
    })
}

#[cfg(feature = "webos")]
fn backend() -> Box<dyn backend::Backend> {
    Box::new(webos::Hbc)
}

#[cfg(not(feature = "webos"))]
fn backend() -> Box<dyn backend::Backend> {
    Box::new(backend::Simulated::new())
}

/// The next event, waiting up to `wait_ms` for one (0: do not wait).
fn next_event(pump: &mut sdl2::EventPump, wait_ms: u32) -> Option<Event> {
    #[cfg(feature = "webos")]
    {
        let _ = pump;
        webos::next_event(wait_ms as i32)
    }
    #[cfg(not(feature = "webos"))]
    if wait_ms > 0 {
        pump.wait_event_timeout(wait_ms)
    } else {
        pump.poll_event()
    }
}

/// One frame. Drawn twice if the glyph atlas filled up halfway through.
pub fn draw(
    gfx: &mut Gfx,
    fonts: &mut Fonts,
    icons: &mut IconStore,
    app: &mut App,
    w: i32,
    h: i32,
) {
    for _ in 0..2 {
        fonts.wiped = false;
        gfx.begin(w, h, W, H, Color::hex(0x0c0e12));
        app.draw(gfx, fonts, icons);
        gfx.flush();
        if !fonts.wiped {
            break;
        }
    }
}

fn key_of(k: Keycode) -> Option<Key> {
    Some(match k {
        Keycode::Up => Key::Up,
        Keycode::Down => Key::Down,
        Keycode::Left => Key::Left,
        Keycode::Right => Key::Right,
        Keycode::Return | Keycode::KpEnter => Key::Ok,
        Keycode::Escape | Keycode::AcBack => Key::Back,
        Keycode::Backspace => Key::Backspace,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use homecraft_ui::i18n::Strings;

    fn press(k: Keycode, repeat: bool) -> Event {
        Event::KeyDown {
            timestamp: 0,
            window_id: 0,
            keycode: Some(k),
            scancode: None,
            keymod: Mod::empty(),
            repeat,
        }
    }

    /// The TV with a real keyboard: a letter arrives, and the TV hides its own
    /// keyboard for it.
    #[test]
    fn a_real_keyboard_types_more_than_one_letter() {
        let mut app = App::new(Strings::new("en"));
        let mut t = Typing::default();
        let mut now = Instant::now();
        let mut letter = |t: &mut Typing, app: &mut App, l: &str| {
            now += Duration::from_secs(1);
            t.last = Some(now);
            app.text_input(l);
            now
        };
        app.start_search();
        assert_eq!(t.step(Instant::now(), true, &mut app), Panel::Open);
        for (k, l) in ["n", "u", "v"].into_iter().enumerate() {
            let now = letter(&mut t, &mut app, l);
            // Only at the first one is there a keyboard to hide.
            assert_eq!(t.step(now, k > 0, &mut app), Panel::Leave, "{l}");
            assert!(app.typing(), "{l}");
        }
        // Enter ends it, and the next letters start again without the panel.
        app.key(Key::Ok);
        let later = Instant::now() + Duration::from_secs(60);
        assert_eq!(t.step(later, true, &mut app), Panel::Leave);
        assert!(!app.typing());
        let now = letter(&mut t, &mut app, "i");
        assert_eq!(t.step(now, true, &mut app), Panel::Leave);
        assert!(app.typing());
    }

    /// A TV that sends the keys and not their text (webOS gives SDL no keymap).
    /// Its own keyboard writes the first letter, and then hides.
    #[test]
    fn keys_without_text_write_their_letter_once() {
        let mut app = App::new(Strings::new("en"));
        let mut t = Typing::default();
        let mut now = Instant::now();
        app.start_search();
        assert_eq!(t.step(now, true, &mut app), Panel::Open);
        // The key, and its text a little later from the on-screen keyboard.
        now += Duration::from_secs(1);
        assert_eq!(t.pressed("n".into(), now), None);
        assert_eq!(t.due(now), None, "its text may still come");
        assert_eq!(t.step(now, false, &mut app), Panel::Leave);
        assert!(app.typing());
        t.text(now + Duration::from_millis(40));
        assert_eq!(t.due(now + Duration::from_secs(1)), None, "not twice");
        // From then on only keys: each writes at once.
        for l in ["u", "v"] {
            now += Duration::from_secs(1);
            assert_eq!(t.pressed(l.into(), now), None);
            assert_eq!(t.due(now).as_deref(), Some(l));
        }
        // Two keys at a time, before anybody asks.
        assert_eq!(t.pressed("i".into(), now), None);
        assert_eq!(t.pressed("o".into(), now).as_deref(), Some("i"));
        // The first letter does not get lost if nobody writes it.
        let mut t = Typing {
            panel: true,
            ..Typing::default()
        };
        t.pressed("x".into(), now);
        assert_eq!(t.due(now + Typing::TEXT_LATE).as_deref(), Some("x"));
    }

    #[test]
    fn keys_write_what_a_us_keyboard_says() {
        let w = |k, m| letter_of(k, m).unwrap_or_default();
        assert_eq!(w(Keycode::N, Mod::empty()), "n");
        assert_eq!(w(Keycode::N, Mod::LSHIFTMOD), "N");
        assert_eq!(w(Keycode::N, Mod::CAPSMOD), "N");
        assert_eq!(w(Keycode::N, Mod::CAPSMOD | Mod::RSHIFTMOD), "n");
        assert_eq!(w(Keycode::Semicolon, Mod::LSHIFTMOD), ":");
        assert_eq!(w(Keycode::Slash, Mod::NUMMOD), "/");
        assert_eq!(w(Keycode::Space, Mod::empty()), " ");
        for (k, m) in [
            (Keycode::N, Mod::LCTRLMOD),
            (Keycode::Return, Mod::empty()),
            (Keycode::Backspace, Mod::empty()),
            (Keycode::Up, Mod::empty()),
            (Keycode::AcBack, Mod::empty()),
        ] {
            assert_eq!(letter_of(k, m), None);
        }
    }

    #[test]
    fn a_remotes_numbers_do_not_start_a_search() {
        let mut app = App::new(Strings::new("en"));
        type_on_tv(&mut app, "5");
        assert!(!app.typing());
        type_on_tv(&mut app, "k");
        assert!(app.typing());
        type_on_tv(&mut app, "5");
        assert!(app.typing());
    }

    #[test]
    fn hiding_the_tvs_own_keyboard_ends_the_typing() {
        let mut app = App::new(Strings::new("en"));
        let mut t = Typing::default();
        let start = Instant::now();
        app.start_search();
        assert_eq!(t.step(start, true, &mut app), Panel::Open);
        t.last = Some(start);
        app.text_input("n");
        let later = start + Duration::from_secs(2);
        assert_eq!(t.step(later, true, &mut app), Panel::Leave);
        assert_eq!(t.step(later, false, &mut app), Panel::Leave);
        assert!(!app.typing());
        // Opened again with the remote, the panel comes back; leaving the field
        // takes it away.
        app.start_search();
        assert_eq!(t.step(later, true, &mut app), Panel::Open);
        app.key(Key::Ok);
        assert_eq!(t.step(later, true, &mut app), Panel::Close);
    }

    #[test]
    fn holding_back_does_not_leave_the_app() {
        let mut app = App::new(Strings::new("en"));
        let size = (1920, 1080);
        let mut presses = Presses::default();
        let mut input = |app: &mut App, ev, size| super::input(app, &mut presses, ev, size);
        input(&mut app, press(Keycode::Left, false), size);
        assert_eq!(input(&mut app, press(Keycode::Escape, false), size), None);
        assert_eq!(input(&mut app, press(Keycode::Escape, true), size), None);
        assert_eq!(
            input(&mut app, press(Keycode::Escape, false), size),
            Some(Action::Exit)
        );
    }

    #[test]
    fn the_picture_is_the_largest_16_9_that_fits() {
        assert_eq!(letterbox((1920, 1080)), (1920, 1080));
        assert_eq!(letterbox((1920, 1200)), (1920, 1080));
        assert_eq!(letterbox((2000, 900)), (1600, 900));
    }

    #[test]
    fn a_wheel_press_that_sends_a_click_and_an_ok_counts_once() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        // The OK during the click, or right after it.
        let mut p = Presses::default();
        p.down(at(0));
        assert!(!p.ok(at(20)));
        assert!(p.up(at(120)));
        assert!(!p.ok(at(140)));
        // The OK first.
        let mut p = Presses::default();
        assert!(p.ok(at(0)));
        p.down(at(15));
        assert!(!p.up(at(130)));
        // Two presses in a row are two presses, whichever way they come.
        p.down(at(600));
        assert!(p.up(at(700)));
        assert!(p.ok(at(1200)));
        // A lost release does not leave OK dead.
        p.down(at(2000));
        assert!(p.ok(at(4500)));
    }
}
