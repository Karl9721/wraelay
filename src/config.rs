//! Settings (`~/.config/wraelay/config.json`) and remembered state (`~/.local/state/wraelay/state.json`).

use crate::{guest, route::Marks, sys, tree::Plan};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    thread::JoinHandle,
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// League for prices. Empty: the current challenge league.
    pub league: String,
    /// Size of text and controls. 0: follow the height of the screen.
    pub ui_scale: f32,
    /// How dark the game gets behind the overlay, 0 to 0.95.
    pub dim: f32,
    /// Opacity of windows that stay pinned over the game.
    pub pin_opacity: f32,
    pub animations: bool,
    /// Go straight to the item check when a copied item is in the clipboard.
    pub item_on_open: bool,
    /// Folder of the game. Empty: look in the Steam libraries.
    pub game_dir: String,
    /// Browser program. Empty: the first supported one that is installed.
    pub browser: String,
    /// Path of Building program. Empty: the bundled one.
    pub pob: String,
    /// Show programs inside the overlay. Off: open them as normal windows.
    pub embed: bool,
    /// Pause those programs while the overlay is closed, so they cost no processor time.
    pub pause_programs: bool,
    /// Install new versions from GitHub without asking.
    pub auto_update: bool,
    pub links: Vec<Link>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub url: String,
}

impl Default for Config {
    fn default() -> Self {
        let link = |name: &str, url: &str| Link { name: name.into(), url: url.into() };
        Config {
            league: String::new(),
            ui_scale: 0.0,
            dim: 0.62,
            pin_opacity: 0.88,
            animations: true,
            item_on_open: true,
            game_dir: String::new(),
            browser: String::new(),
            pob: String::new(),
            embed: true,
            pause_programs: true,
            auto_update: true,
            links: vec![
                link("poe2db", "https://poe2db.tw/us/"),
                link("Trade", "https://www.pathofexile.com/trade2"),
                link("poe.ninja builds", "https://poe.ninja/poe2/builds"),
                link("Path of Building web", "https://pob.cool/"),
                link("Maxroll", "https://maxroll.gg/poe2"),
                link("Mobalytics", "https://mobalytics.gg/poe-2"),
                link("poe2.re", "https://poe2.re/"),
                link("Wiki", "https://www.poe2wiki.net/"),
                link("Patch notes", "https://www.pathofexile.com/forum/view-forum/2212"),
            ],
        }
    }
}

/// Where a window is and whether it is in use.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Win {
    pub open: bool,
    pub pinned: bool,
    /// x, y, width, height in overlay units.
    pub rect: Option<[f32; 4]>,
}

/// What the player thinks of a modifier on a waystone or tablet.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Good,
    Careful,
    Deadly,
}

/// A search string for the game.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub name: String,
    pub code: String,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedBuild {
    pub name: String,
    /// Path of Building code. Empty for a plan that was started here.
    pub code: String,
    /// The passive tree with the changes that were made here.
    pub plan: Option<Plan>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Countdown {
    pub name: String,
    pub seconds: u64,
    /// Unix time when it rings.
    pub ends: Option<u64>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub windows: BTreeMap<String, Win>,
    /// poe2db pages, newest first.
    pub recent: Vec<String>,
    pub starred: Vec<String>,
    pub notes: String,
    pub campaign: BTreeSet<String>,
    /// Steps of the story that were ticked by hand.
    pub story: Marks,
    pub timers: Vec<Countdown>,
    pub builds: Vec<SavedBuild>,
    /// Which build is shown.
    pub build: usize,
    /// Passives that the log has up to this time belong to an older character.
    pub passives_after: String,
    pub regex: Vec<Saved>,
    /// Modifiers of waystones and tablets, as the player judges them.
    pub map_mods: BTreeMap<String, Verdict>,
    /// When the list of maps was cleared, as the log writes the time.
    pub maps_after: u64,
    /// Size of the screen in logical pixels when the overlay was last open.
    pub screen: Option<[f32; 2]>,
    /// The files of Path of Building are wanted but not complete yet.
    pub pob_files: bool,
    /// The version that ran last, to tell about an update.
    pub version: String,
}

fn config_path() -> PathBuf {
    sys::config_dir().join("config.json")
}

fn state_path() -> PathBuf {
    sys::state_dir().join("state.json")
}

/// Reads a JSON file. A file that cannot be understood is kept under another name.
fn load<T: DeserializeOwned + Default>(path: &Path) -> (T, Option<String>) {
    let Ok(text) = std::fs::read(path) else { return (T::default(), None) };
    match serde_json::from_slice(&text) {
        Ok(v) => (v, None),
        Err(e) => {
            let kept = path.with_extension("broken.json");
            std::fs::rename(path, &kept).ok();
            (T::default(), Some(format!("{} has an error ({e}). Defaults are in use and the file was kept as {}.", path.display(), kept.display())))
        }
    }
}

/// Both files together with the last saved copy, so that only real changes are written.
pub struct Store {
    pub cfg: Config,
    pub state: State,
    saved_cfg: Config,
    saved_state: State,
    /// Writes the files, because a busy disk can take its time.
    writer: Option<JoinHandle<Result<(), String>>>,
    /// The last attempt to write did not succeed.
    failed: bool,
    problem: Option<String>,
}

impl Store {
    pub fn load() -> Store {
        let (mut cfg, p1) = load::<Config>(&config_path());
        let (mut state, p2) = load::<State>(&state_path());
        cfg.sanitize();
        // What these windows showed did not survive the restart.
        state.windows.iter_mut().filter(|(k, _)| k.starts_with("page") || *k == guest::POB || *k == guest::BROWSER).for_each(|(_, w)| w.open = false);
        Store { saved_cfg: cfg.clone(), saved_state: state.clone(), cfg, state, writer: None, failed: false, problem: p1.or(p2) }
    }

    /// Writes what changed, in the background.
    pub fn save(&mut self) {
        self.cfg.sanitize();
        let mut files = Vec::new();
        if self.failed || self.cfg != self.saved_cfg {
            files.push((config_path(), serde_json::to_vec_pretty(&self.cfg)));
        }
        if self.failed || self.state != self.saved_state {
            files.push((state_path(), serde_json::to_vec(&self.state)));
        }
        if files.is_empty() {
            return;
        }
        // Never two at the same time: the newer text has to win.
        self.settle();
        self.failed = false;
        self.saved_cfg.clone_from(&self.cfg);
        self.saved_state.clone_from(&self.state);
        self.writer = Some(std::thread::spawn(move || {
            files.into_iter().try_for_each(|(path, json)| {
                let done = json.map_err(std::io::Error::from).and_then(|j| sys::write_atomic(&path, &j));
                done.map_err(|e| format!("{} cannot be saved: {e}", path.display()))
            })
        }));
    }

    /// A problem with the files that the user should see.
    pub fn take_problem(&mut self) -> Option<String> {
        if self.writer.as_ref().is_some_and(JoinHandle::is_finished) {
            self.settle();
        }
        self.problem.take()
    }

    /// Waits until everything is on the disk.
    pub fn settle(&mut self) {
        let Some(result) = self.writer.take().map(JoinHandle::join) else { return };
        if let Err(e) = result.unwrap_or_else(|_| Err("the settings cannot be saved".into())) {
            self.failed = true;
            self.problem = Some(e);
        }
    }
}

impl Config {
    /// Brings hand-written values into the range that the interface can handle.
    fn sanitize(&mut self) {
        let fix = |v: f32, lo: f32, hi: f32, or: f32| if v.is_finite() { v.clamp(lo, hi) } else { or };
        self.dim = fix(self.dim, 0.0, 0.95, 0.62);
        self.pin_opacity = fix(self.pin_opacity, 0.2, 1.0, 0.88);
        self.ui_scale = if self.ui_scale == 0.0 { 0.0 } else { fix(self.ui_scale, 0.6, 3.0, 0.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_config_keeps_defaults() {
        let mut c: Config = serde_json::from_str(r#"{"dim": 7, "league": "Standard"}"#).unwrap();
        c.sanitize();
        assert_eq!(c.dim, 0.95);
        assert_eq!(c.league, "Standard");
        assert!(!c.links.is_empty() && c.embed);
    }
}
