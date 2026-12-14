//! Programs that are shown inside the overlay: Path of Building and a web browser.

use crate::{
    config::Config,
    embed::{Embedded, News, Place},
    pobfiles, sys, theme,
};
use egui::{Rect, Sense, Ui, pos2, vec2};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const POB: &str = "pob";
pub const BROWSER: &str = "browser";

/// After this time out of sight a program is paused.
const PAUSE: Duration = Duration::from_secs(10);

/// A program and everything that is needed to start it.
#[derive(Clone)]
pub struct Launch {
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

pub struct Guest {
    /// Name of its window.
    pub key: &'static str,
    pub name: String,
    prog: Embedded,
    /// Areas where it is visible, in overlay units.
    pub holes: Vec<Rect>,
    hidden: Option<Instant>,
}

impl Guest {
    pub fn start(key: &'static str, l: &Launch) -> Result<Guest, String> {
        let place = Place { x: 0, y: 0, w: 960, h: 600, shown: false, keyboard: false };
        let log = sys::state_dir().join(format!("{key}.log"));
        let prog = Embedded::start(&l.program, &l.args, &l.env, place, &log)?;
        Ok(Guest { key, name: l.name.clone(), prog, holes: Vec::new(), hidden: None })
    }

    /// Runs the program again with other arguments, for example to open another page in a
    /// browser that is already running.
    pub fn again(&mut self, l: &Launch) -> Result<(), String> {
        self.prog.resume();
        self.prog.run(&l.program, &l.args, &l.env)
    }

    pub fn title(&self) -> String {
        match self.prog.title() {
            t if t.is_empty() || self.key == POB => self.name.clone(),
            t => t,
        }
    }

    /// A message if the program is gone; it is empty when everything went as it should.
    pub fn ended(&self) -> Option<String> {
        let gone = self.prog.ended();
        match self.prog.error() {
            Some(e) => Some(format!("{}: {e}", self.name)),
            None if gone && !self.prog.was_visible() && self.lacks_graphics() => {
                Some("Path of Building does not support the graphics card of this computer. Its web version is at pob.cool, in the Web window.".into())
            }
            None if gone && !self.prog.was_visible() => {
                Some(format!("{} ended without opening a window. Its messages are in {}.", self.name, self.prog.log.display()))
            }
            None => gone.then(String::new),
        }
    }

    /// Path of Building ended because the graphics driver cannot do what it needs.
    fn lacks_graphics(&self) -> bool {
        let log = std::fs::read_to_string(&self.prog.log).unwrap_or_default();
        self.key == POB && log.contains("Unsupported features were requested")
    }

    pub fn news(&self) -> News {
        self.prog.news()
    }

    pub fn close(&mut self) {
        self.prog.close();
    }

    pub fn set_keyboard(&mut self, on: bool) {
        let p = self.prog.current();
        self.prog.place(Place { keyboard: on && p.shown, ..p });
    }

    pub fn show(&mut self, on: bool) {
        let p = self.prog.current();
        self.prog.place(Place { shown: on, keyboard: on && p.keyboard, ..p });
        self.hidden = if on { None } else { Some(Instant::now()) };
        self.holes.clear();
    }

    /// Pauses a program that has been out of sight for a while.
    pub fn rest(&mut self, allowed: bool) {
        if allowed && self.hidden.is_some_and(|t| t.elapsed() >= PAUSE) {
            self.hidden = None;
            if self.key == POB && !pobfiles::complete() {
                // It is still getting its files.
                return;
            }
            self.prog.pause();
        }
    }

    /// Time until `rest` has something to do.
    pub fn rest_in(&self) -> Option<Duration> {
        self.hidden.map(|t| PAUSE.saturating_sub(t.elapsed()))
    }

    /// Draws the content of the window: a hole through which the program can be seen.
    pub fn ui(&mut self, ui: &mut Ui, zoom: f32) {
        let room = ui.max_rect();
        ui.allocate_rect(room, Sense::hover());
        self.holes.clear();
        let old = self.prog.current();
        let [x, y] = [room.min.x, room.min.y].map(|v| (v * zoom).round() as i32);
        // Programs are slow to resize, so they follow when the mouse button is released.
        let moving = ui.input(|i| i.pointer.any_down()) && self.prog.visible();
        let [w, h] = [room.width(), room.height()].map(|v| (v * zoom).floor() as i32);
        let (w, h) = if moving { (old.w, old.h) } else { (w, h) };
        self.prog.place(Place { x, y, w, h, shown: true, keyboard: old.keyboard });
        self.hidden = None;
        if !self.prog.visible() {
            ui.scope_builder(egui::UiBuilder::new().max_rect(room.shrink(14.0)), |ui| {
                theme::spinner(ui, &format!("Starting {}", self.name));
            });
            return;
        }
        let area = |[x, y, w, h]: [i32; 4]| Rect::from_min_size(pos2(x as f32, y as f32) / zoom, vec2(w as f32, h as f32) / zoom);
        let main = area([x, y, w, h]).intersect(room);
        theme::erase(ui.painter(), main);
        self.holes.push(main);
        // Menus may reach beyond the window.
        let free = ui.painter().with_clip_rect(Rect::EVERYTHING);
        for [px, py, pw, ph] in self.prog.popups() {
            let r = area([x + px, y + py, pw, ph]);
            theme::erase(&free, r);
            self.holes.push(r);
        }
    }
}

/// The browsers we know how to start with their own profile, best first.
const CHROMIUM: [&str; 14] = [
    "chromium", "chromium-browser", "chromium-bin", "google-chrome-stable", "google-chrome", "ungoogled-chromium",
    "brave", "brave-browser", "brave-bin", "vivaldi", "vivaldi-stable", "microsoft-edge-stable", "microsoft-edge", "thorium-browser",
];
const FIREFOX: [&str; 9] =
    ["firefox", "firefox-bin", "firefox-esr", "librewolf", "librewolf-bin", "waterfox", "floorp", "zen-browser", "zen"];

fn is_firefox(program: &Path) -> bool {
    let name = program.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    ["firefox", "librewolf", "waterfox", "floorp", "zen"].iter().any(|f| name.contains(f))
}

/// All supported browsers that are installed.
pub fn browsers() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for b in FIREFOX.iter().chain(&CHROMIUM) {
        if let Some(p) = sys::which(b) {
            let real = p.canonicalize().unwrap_or_else(|_| p.clone());
            if !found.iter().any(|f| f.canonicalize().is_ok_and(|r| r == real)) {
                found.push(p);
            }
        }
    }
    found
}

/// How to open `url` in the browser of the overlay. It has its own profile, so it never
/// touches the windows, tabs and logins of the user's normal browser.
pub fn browser(cfg: &Config, url: &str) -> Option<Launch> {
    let program = match cfg.browser.as_str() {
        "" => browsers().into_iter().next()?,
        b => sys::which(b)?,
    };
    let name = program.file_name()?.to_string_lossy().into_owned();
    let family = if is_firefox(&program) { "firefox" } else { "chromium" };
    let profile = sys::data_home().join("wraelay").join(format!("browser-{family}"));
    std::fs::create_dir_all(&profile).ok()?;
    let dir = profile.display().to_string();
    let args = if family == "firefox" {
        let prefs = profile.join("user.js");
        if !prefs.exists() {
            std::fs::write(&prefs, USER_JS).ok();
        }
        vec!["--profile".into(), dir, "--new-tab".into(), url.into()]
    } else {
        vec![
            format!("--user-data-dir={dir}"),
            "--ozone-platform=wayland".into(),
            "--no-first-run".into(),
            "--no-default-browser-check".into(),
            url.into(),
        ]
    };
    Some(Launch { name, program, args, env: vec![("MOZ_ENABLE_WAYLAND".into(), "1".into())] })
}

/// No welcome pages and no question about the default browser.
const USER_JS: &str = r#"user_pref("browser.aboutwelcome.enabled", false);
user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.startup.homepage", "about:blank");
user_pref("browser.tabs.warnOnClose", false);
user_pref("datareporting.policy.dataSubmissionEnabled", false);
user_pref("datareporting.policy.firstRunURL", "");
"#;

/// Libraries that Path of Building loads while it starts.
pub const POB_LIBS: [&str; 3] = ["libwayland-client.so.0", "libxkbcommon.so.0", "libvulkan.so.1"];

/// The Path of Building program: the chosen one, the one that came with the overlay, or one
/// from the system.
pub fn pob(cfg: &Config) -> Option<Launch> {
    const NAME: &str = "rusty-path-of-building";
    let near = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join(NAME)));
    let own = sys::data_home().join("wraelay").join(NAME);
    let program = match cfg.pob.as_str() {
        "" => [near, Some(own)].into_iter().flatten().find(|p| p.is_file()).or_else(|| sys::which(NAME))?,
        p => sys::which(p)?,
    };
    Some(Launch { name: "Path of Building".into(), program, args: vec!["poe2".into()], env: Vec::new() })
}
