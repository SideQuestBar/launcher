// SPDX-License-Identifier: GPL-3.0-or-later
//! Short on-screen notifications that show over a running game: a screenshot
//! was taken, a message from the platform (`cmd/notify`).
//!
//! The launcher's own window is behind the game while one runs, so a toast is
//! a separate, small window drawn by a helper process: this same binary
//! started with [`TOAST_FLAG`]. The helper runs on X11 (XWayland in a Wayland
//! session) because only there can a window be an override-redirect popup,
//! which every window manager - KWin included - stacks above a fullscreen
//! window without giving it focus. A Wayland toplevel can do neither.

use crate::util::lock_or_recover;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `sidequest-launcher --toast '<json>'`: draw one toast and exit.
pub const TOAST_FLAG: &str = "--toast";

pub const DEFAULT_SECS: u64 = 6;
pub const MAX_SECS: u64 = 60;
const MAX_TITLE_CHARS: usize = 80;
const MAX_BODY_CHARS: usize = 300;

/// A toast others wait behind makes way for the next one after this long.
const SHOWN_AT_LEAST: Duration = Duration::from_secs(4);
/// Toasts that wait; past this the oldest one goes.
const MAX_WAITING: usize = 5;
/// How often it is checked whether the toast on screen is done.
const CHECK_EVERY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Toast {
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// A picture shown next to the text (the screenshot just taken).
    #[serde(default)]
    pub image: Option<PathBuf>,
    #[serde(default = "default_secs")]
    pub secs: u64,
}

fn default_secs() -> u64 {
    DEFAULT_SECS
}

fn clip(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

impl Toast {
    pub fn new(title: &str, body: &str) -> Self {
        Self {
            title: clip(title, MAX_TITLE_CHARS),
            body: clip(body, MAX_BODY_CHARS),
            image: None,
            secs: DEFAULT_SECS,
        }
    }

    pub fn with_image(mut self, image: Option<PathBuf>) -> Self {
        self.image = image;
        self
    }

    /// A `cmd/notify` payload: `{"message": "…", "title": "…", "durationSecs": 10}`
    /// (only `message` is required) or the message as plain text.
    pub fn from_command(
        payload: &[u8],
        parsed: &Option<serde_json::Value>,
    ) -> Result<Self, String> {
        let field = |key: &str| {
            parsed
                .as_ref()
                .and_then(|v| v.get(key))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        };
        let plain = match parsed {
            Some(serde_json::Value::String(s)) => Some(s.trim().to_string()),
            Some(_) => None,
            None => std::str::from_utf8(payload)
                .ok()
                .map(|s| s.trim().to_string()),
        };
        let message = field("message")
            .map(String::from)
            .or(plain)
            .filter(|m| !m.is_empty())
            .ok_or("notify needs a message")?;
        let secs = parsed
            .as_ref()
            .and_then(|v| v.get("durationSecs"))
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_SECS)
            .clamp(2, MAX_SECS);
        // With a title the message is the smaller line under it; alone it is
        // the headline.
        let mut toast = match field("title") {
            Some(title) => Self::new(title, &message),
            None => Self::new(&clip(&message, MAX_TITLE_CHARS), ""),
        };
        if toast.body.is_empty() && message.chars().count() > MAX_TITLE_CHARS {
            toast = Self::new("", &message);
        }
        toast.secs = secs;
        Ok(toast)
    }
}

/// The messages the launcher itself shows, in the UI language (`ui.language`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Message {
    ScreenshotSaved,
    ScreenshotSignIn,
    ScreenshotFailed,
    SystemUpdate,
}

/// (title, body) of `message` in `language` (`en` for an unknown one).
pub fn text(message: Message, language: &str) -> (&'static str, &'static str) {
    use Message::*;
    match (language, message) {
        ("de", ScreenshotSaved) => (
            "Screenshot gespeichert",
            "Du findest ihn in deinem SideQuest-Profil.",
        ),
        ("de", ScreenshotSignIn) => (
            "Melde dich an, um Screenshots zu speichern",
            "Es wurde kein Screenshot aufgenommen. Melde dich im Hauptmenü des Launchers an, dann landen deine Screenshots in deinem Profil.",
        ),
        ("de", ScreenshotFailed) => (
            "Der Screenshot konnte nicht aufgenommen werden",
            "Versuch es gleich noch einmal.",
        ),
        ("fr", ScreenshotSaved) => (
            "Capture d'écran enregistrée",
            "Tu la retrouveras sur ton profil SideQuest.",
        ),
        ("fr", ScreenshotSignIn) => (
            "Connecte-toi pour enregistrer tes captures d'écran",
            "Aucune capture n'a été prise. Connecte-toi depuis le menu principal du launcher et tes captures arriveront sur ton profil.",
        ),
        ("fr", ScreenshotFailed) => (
            "La capture d'écran a échoué",
            "Réessaie dans un instant.",
        ),
        ("de", SystemUpdate) => (
            "Updates werden installiert",
            "Diese Station startet jetzt neu und ist in ein paar Minuten wieder da.",
        ),
        ("fr", SystemUpdate) => (
            "Installation des mises à jour",
            "Cette borne redémarre maintenant et sera de retour dans quelques minutes.",
        ),
        (_, SystemUpdate) => (
            "Installing updates",
            "This station restarts now and is back in a few minutes.",
        ),
        (_, ScreenshotSaved) => (
            "Screenshot saved",
            "You'll find it on your SideQuest profile.",
        ),
        (_, ScreenshotSignIn) => (
            "Sign in to save screenshots",
            "No screenshot was taken. Sign in from the launcher's main screen and your screenshots land on your profile.",
        ),
        (_, ScreenshotFailed) => (
            "The screenshot couldn't be taken",
            "Try again in a moment.",
        ),
    }
}

/// Where the picture of a screenshot toast is kept: the capture itself moves
/// into the upload queue and is gone once uploaded. One file, overwritten.
pub fn preview_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("sidequest-toast-{}.jpg", std::process::id()))
}

/// The toast on screen and those that come after it.
struct Screen {
    /// Pid of the helper drawing the current toast. The child is reaped and
    /// its entry cleared under the same lock, so this never names a process of
    /// somebody else.
    current: Option<u32>,
    waiting: VecDeque<Toast>,
}

static SCREEN: Mutex<Screen> = Mutex::new(Screen {
    current: None,
    waiting: VecDeque::new(),
});

impl Screen {
    fn wait(&mut self, toast: Toast) {
        if self.waiting.len() >= MAX_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back(toast);
    }

    /// Whether the current toast, on screen for `shown`, makes way.
    fn is_over(&self, shown: Duration) -> bool {
        !self.waiting.is_empty() && shown >= SHOWN_AT_LEAST
    }

    /// Ends the helper of the current toast; its watcher sees it go.
    fn end_current(&self) -> bool {
        let Some(pid) = self.current else {
            return false;
        };
        // SAFETY: plain kill(2) of a child this process started and hasn't
        // reaped yet (see `current`).
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        true
    }

    fn start(&mut self, toast: &Toast) {
        self.current = spawn_helper(toast);
    }
}

/// Takes the toast on screen away, if any; `true` when there was one (it
/// needs a moment to disappear - see the screenshot capture). Those that wait
/// come once the next one was shown.
pub fn dismiss() -> bool {
    let mut screen = lock_or_recover(&SCREEN);
    let ended = screen.end_current();
    screen.current = None;
    ended
}

/// Shows `toast` right away, replacing the one on screen: the answer to
/// something the player just did. Never blocks; a failure is only logged (a
/// toast is feedback, nothing depends on it).
pub fn show(toast: &Toast) {
    let mut screen = lock_or_recover(&SCREEN);
    screen.end_current();
    screen.start(toast);
}

/// Shows `toast` once the one on screen, and those before it, could be read:
/// messages that come at the same time (an achievement and the medal it
/// earned) are all seen.
pub fn queue(toast: Toast) {
    let mut screen = lock_or_recover(&SCREEN);
    screen.wait(toast);
    if screen.current.is_none() {
        if let Some(next) = screen.waiting.pop_front() {
            screen.start(&next);
        }
    }
}

/// Starts the helper process that draws `toast`; its pid.
fn spawn_helper(toast: &Toast) -> Option<u32> {
    let json = serde_json::to_string(toast).ok()?;
    let exe = std::env::current_exe()
        .map_err(|e| log::warn!("toast: cannot find the launcher binary: {e}"))
        .ok()?;
    let child = Command::new(exe)
        .arg(TOAST_FLAG)
        .arg(json)
        .env("GDK_BACKEND", "x11")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| log::warn!("toast: cannot start the helper: {e}"))
        .ok()?;
    let pid = child.id();
    std::thread::Builder::new()
        .name("toast".into())
        .spawn(move || watch(child))
        .map_err(|e| log::warn!("toast: cannot watch the helper: {e}"))
        .ok()?;
    Some(pid)
}

/// Waits for the helper to end - by itself, or because others wait - and then
/// shows the next toast, unless another one took its place.
fn watch(mut child: Child) {
    let pid = child.id();
    let since = Instant::now();
    loop {
        std::thread::sleep(CHECK_EVERY);
        let mut screen = lock_or_recover(&SCREEN);
        let ended = match child.try_wait() {
            Ok(None) => {
                if screen.current == Some(pid) && screen.is_over(since.elapsed()) {
                    screen.end_current();
                }
                continue;
            }
            Ok(Some(status)) => Some(status),
            Err(_) => None,
        };
        if screen.current == Some(pid) {
            screen.current = None;
            if let Some(next) = screen.waiting.pop_front() {
                screen.start(&next);
            }
        }
        drop(screen);
        // Ended by a signal is the normal end of a replaced toast.
        if let Some(status) = ended.filter(|s| !s.success() && s.code().is_some()) {
            let mut stderr = String::new();
            if let Some(mut pipe) = child.stderr.take() {
                let _ = pipe.read_to_string(&mut stderr);
            }
            log::warn!("toast: the helper failed ({status}): {}", stderr.trim());
        }
        return;
    }
}

/// Handles `--toast <json>` when this process was started as the helper:
/// the exit code to end with, or `None` for a normal launcher start.
pub fn run_from_args(mut args: impl Iterator<Item = String>) -> Option<i32> {
    if args.next().as_deref() != Some(TOAST_FLAG) {
        return None;
    }
    let toast = args
        .next()
        .ok_or_else(|| format!("{TOAST_FLAG} expects the toast as JSON"))
        .and_then(|json| serde_json::from_str::<Toast>(&json).map_err(|e| e.to_string()));
    Some(match toast.and_then(|t| window::run(&t)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("toast: {e}");
            1
        }
    })
}

mod window {
    use super::Toast;
    use gtk::prelude::*;
    use gtk::{gdk, gdk_pixbuf, glib};

    /// Sizes are in 1080p pixels and follow the height of the screen.
    fn css(px: &dyn Fn(f64) -> i32) -> String {
        format!(
            "window {{ background-color: transparent; }}
             .toast {{
               background-color: rgba(14, 15, 19, 0.95);
               border: {b}px solid rgba(255, 255, 255, 0.14);
               border-radius: {r}px;
               padding: {pv}px {ph}px;
               font-family: Inter, 'Noto Sans', sans-serif;
             }}
             .toast-title {{ color: #ffffff; font-weight: 700; font-size: {title}px; }}
             .toast-body {{ color: rgba(255, 255, 255, 0.74); font-size: {body}px; }}",
            b = px(1.0),
            r = px(20.0),
            pv = px(16.0),
            ph = px(22.0),
            title = px(22.0),
            body = px(17.0),
        )
    }

    fn label(text: &str, class: &str, chars: i32) -> gtk::Label {
        let l = gtk::Label::new(Some(text));
        l.style_context().add_class(class);
        l.set_xalign(0.0);
        // A wrapping label asks for the height of its narrowest layout, which
        // leaves the toast far too tall: wrap only text that needs it, at a
        // fixed width.
        if text.chars().count() as i32 > chars {
            l.set_line_wrap(true);
            l.set_width_chars(chars);
            l.set_max_width_chars(chars);
        }
        l
    }

    pub fn run(toast: &Toast) -> Result<(), String> {
        gdk::set_allowed_backends("x11");
        gtk::init().map_err(|e| format!("no X11 display to draw on ({e})"))?;
        let display = gdk::Display::default().ok_or("no display")?;
        let monitor = display
            .primary_monitor()
            .or_else(|| display.monitor(0))
            .ok_or("no monitor")?;
        let area = monitor.geometry();
        let scale = f64::from(area.height()) / 1080.0;
        let px = move |v: f64| ((v * scale).round() as i32).max(1);

        // Popup = override-redirect on X11: above everything, never focused.
        let window = gtk::Window::new(gtk::WindowType::Popup);
        window.set_app_paintable(true);
        if let Some(visual) = GtkWindowExt::screen(&window).and_then(|s| s.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
        window.connect_draw(|_, cr| {
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.0);
            cr.set_operator(gtk::cairo::Operator::Source);
            let _ = cr.paint();
            cr.set_operator(gtk::cairo::Operator::Over);
            glib::Propagation::Proceed
        });

        let provider = gtk::CssProvider::new();
        provider
            .load_from_data(css(&px).as_bytes())
            .map_err(|e| e.to_string())?;
        if let Some(screen) = gdk::Screen::default() {
            gtk::StyleContext::add_provider_for_screen(
                &screen,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }

        let row = gtk::Box::new(gtk::Orientation::Horizontal, px(18.0));
        row.style_context().add_class("toast");
        // A picture that can't be read (already uploaded and removed) is left out.
        let picture = toast.image.as_ref().and_then(|path| {
            gdk_pixbuf::Pixbuf::from_file_at_scale(path, px(224.0), px(126.0), true).ok()
        });
        if let Some(pixbuf) = &picture {
            row.pack_start(&gtk::Image::from_pixbuf(Some(pixbuf)), false, false, 0);
        }
        let text = gtk::Box::new(gtk::Orientation::Vertical, px(4.0));
        text.set_valign(gtk::Align::Center);
        if !toast.title.is_empty() {
            text.pack_start(&label(&toast.title, "toast-title", 44), false, false, 0);
        }
        if !toast.body.is_empty() {
            text.pack_start(&label(&toast.body, "toast-body", 56), false, false, 0);
        }
        row.pack_start(&text, true, true, 0);
        window.add(&row);
        row.show_all();

        // Top centre, under where the launcher has its notch.
        let (_, natural) = window.preferred_size();
        window.move_(
            area.x() + (area.width() - natural.width) / 2,
            area.y() + px(44.0),
        );
        window.show();

        glib::timeout_add_local_once(std::time::Duration::from_secs(toast.secs), gtk::main_quit);
        gtk::main();
        Ok(())
    }
}

/// How long a dismissed toast may still be on screen.
pub const DISMISS_SETTLE: Duration = Duration::from_millis(200);

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(payload: &str) -> Result<Toast, String> {
        let parsed = serde_json::from_str::<serde_json::Value>(payload).ok();
        Toast::from_command(payload.as_bytes(), &parsed)
    }

    #[test]
    fn a_notify_command_takes_json_or_plain_text() {
        let t =
            parse(r#"{"title":"Closing soon","message":"Last games!","durationSecs":20}"#).unwrap();
        assert_eq!(
            (t.title.as_str(), t.body.as_str()),
            ("Closing soon", "Last games!")
        );
        assert_eq!(t.secs, 20);

        let t = parse("Tournament starts in 5 minutes").unwrap();
        assert_eq!(t.title, "Tournament starts in 5 minutes");
        assert_eq!((t.body.as_str(), t.secs), ("", DEFAULT_SECS));

        assert_eq!(parse(r#""quoted""#).unwrap().title, "quoted");
        assert_eq!(parse(r#"{"message":"only"}"#).unwrap().title, "only");
    }

    #[test]
    fn a_notify_command_without_a_message_is_refused() {
        assert!(parse("").is_err());
        assert!(parse("{}").is_err());
        assert!(parse(r#"{"title":"no body"}"#).is_err());
        assert!(parse(r#"{"message":"  "}"#).is_err());
    }

    #[test]
    fn notify_text_and_duration_are_bounded() {
        let long = "x".repeat(1000);
        let t = parse(&json!({ "title": long, "message": long, "durationSecs": 9999 }).to_string())
            .unwrap();
        assert_eq!(t.title.chars().count(), MAX_TITLE_CHARS);
        assert_eq!(t.body.chars().count(), MAX_BODY_CHARS);
        assert!(t.body.ends_with('…'));
        assert_eq!(t.secs, MAX_SECS);
        assert_eq!(
            parse(r#"{"message":"m","durationSecs":0}"#).unwrap().secs,
            2
        );

        // A long message without a title is shown whole, as the body.
        let t = parse(&json!({ "message": "y".repeat(120) }).to_string()).unwrap();
        assert_eq!((t.title.as_str(), t.body.chars().count()), ("", 120));
    }

    #[test]
    fn a_toast_makes_way_once_it_could_be_read_and_somebody_waits() {
        let mut screen = Screen {
            current: None,
            waiting: VecDeque::new(),
        };
        assert!(!screen.is_over(Duration::from_secs(60)), "nobody waits");
        screen.wait(Toast::new("Achievement unlocked", "First blood"));
        assert!(!screen.is_over(Duration::from_secs(1)));
        assert!(screen.is_over(SHOWN_AT_LEAST));

        for i in 0..MAX_WAITING {
            screen.wait(Toast::new(&format!("message {i}"), ""));
        }
        assert_eq!(screen.waiting.len(), MAX_WAITING);
        assert_eq!(screen.waiting[0].title, "message 0", "the oldest one went");
    }

    #[test]
    fn every_message_is_translated() {
        for message in [
            Message::ScreenshotSaved,
            Message::ScreenshotSignIn,
            Message::ScreenshotFailed,
            Message::SystemUpdate,
        ] {
            let en = text(message, "en");
            assert_eq!(text(message, "xx"), en, "unknown language falls back");
            for lang in ["de", "fr"] {
                let (title, body) = text(message, lang);
                assert!(!title.is_empty() && !body.is_empty());
                assert_ne!((title, body), en, "{lang} {message:?}");
            }
        }
    }

    #[test]
    fn only_the_toast_flag_starts_the_helper() {
        assert_eq!(run_from_args(["--config".to_string()].into_iter()), None);
        assert_eq!(run_from_args(std::iter::empty()), None);
        assert_eq!(run_from_args([TOAST_FLAG.to_string()].into_iter()), Some(1));
        assert_eq!(
            run_from_args([TOAST_FLAG.to_string(), "not json".to_string()].into_iter()),
            Some(1)
        );
    }
}
