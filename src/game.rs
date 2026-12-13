//! Finds the installed game and reads its log file. The overlay never looks into the memory
//! of the game and never sends input to it.

use crate::sys;
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub struct Area {
    pub name: &'static str,
    pub act: u8,
    pub level: u8,
    pub town: bool,
}

/// Areas by the code that the log uses for them.
pub static AREAS: LazyLock<HashMap<&'static str, Area>> = LazyLock::new(|| {
    include_str!("../assets/areas.tsv")
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            let code = f.next()?;
            Some((code, Area { name: f.next()?, act: f.next()?.parse().ok()?, level: f.next()?.parse().ok()?, town: f.next()? == "1" }))
        })
        .collect()
});

const GAME: &str = "steamapps/common/Path of Exile 2";

/// Steam's library folders, the main one first.
fn libraries() -> Vec<PathBuf> {
    let home = sys::home();
    let mut out: Vec<PathBuf> = Vec::new();
    for root in [".local/share/Steam", ".steam/steam", ".steam/root", ".var/app/com.valvesoftware.Steam/.local/share/Steam", "snap/steam/common/.local/share/Steam"] {
        let root = home.join(root);
        let mut add = |p: PathBuf| {
            let real = p.canonicalize().unwrap_or(p);
            if real.is_dir() && !out.contains(&real) {
                out.push(real);
            }
        };
        let list = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        add(root);
        library_paths(&list).into_iter().for_each(add);
    }
    out
}

/// The values of `"path"` in Steam's `libraryfolders.vdf`.
fn library_paths(vdf: &str) -> Vec<PathBuf> {
    vdf.lines()
        .filter_map(|l| {
            let mut q = l.split('"').skip(1).step_by(2);
            (q.next()? == "path").then(|| PathBuf::from(q.next().unwrap_or_default().replace("\\\\", "\\")))
        })
        .collect()
}

/// The folder of the game: the chosen one, or the first one in Steam's libraries.
pub fn dir(chosen: &str) -> Option<PathBuf> {
    if !chosen.is_empty() {
        let p = match chosen.strip_prefix("~/") {
            Some(r) => sys::home().join(r),
            None => PathBuf::from(chosen),
        };
        return p.is_dir().then_some(p);
    }
    libraries().into_iter().map(|l| l.join(GAME)).find(|p| p.is_dir())
}

/// What the log says about the character that is being played.
#[derive(Default)]
pub struct Log {
    path: PathBuf,
    at: u64,
    rest: String,
    /// Code of the current area.
    pub area: String,
    pub area_level: u32,
    pub name: String,
    pub class: String,
    pub level: u32,
}

impl Log {
    pub fn open(game: &Path) -> Log {
        Log { path: game.join("logs/Client.txt"), ..Default::default() }
    }

    pub fn exists(&self) -> bool {
        self.path.is_file()
    }

    /// Reads what was added since the last time. Returns true if something is different now.
    pub fn read(&mut self) -> bool {
        const FIRST: u64 = 4 << 20;
        let Ok(size) = std::fs::metadata(&self.path).map(|m| m.len()) else { return false };
        if size == self.at {
            return false;
        }
        if size < self.at {
            // The player emptied or deleted the file.
            (self.at, self.rest) = (0, String::new());
        }
        // Only the end of a file that may have grown for years is of interest.
        self.at = self.at.max(size.saturating_sub(FIRST));
        let Ok(mut f) = File::open(&self.path) else { return false };
        let mut data = Vec::new();
        if f.seek(SeekFrom::Start(self.at)).is_err() || f.take(size - self.at).read_to_end(&mut data).is_err() {
            return false;
        }
        self.at += data.len() as u64;
        self.rest.push_str(&String::from_utf8_lossy(&data));
        let text = std::mem::take(&mut self.rest);
        let (lines, rest) = text.rsplit_once('\n').unwrap_or(("", &text));
        self.rest = rest.to_string();
        lines.lines().filter(|l| self.line(l)).count() > 0
    }

    fn line(&mut self, l: &str) -> bool {
        // `[DEBUG Client 1] Generating level 12 area "G1_13_1" with seed 1`
        if let Some(r) = l.split("] Generating level ").nth(1) {
            let mut q = r.split('"');
            let level = q.next().and_then(|n| n.split(' ').next()?.parse().ok());
            if let (Some(level), Some(code)) = (level, q.next()) {
                self.area = code.to_string();
                self.area_level = level;
                return true;
            }
        }
        // `[INFO Client 1] : Name (Ranger) is now level 12`. Chat lines have text before the colon.
        if let Some(r) = l.split("] : ").nth(1)
            && let Some((who, level)) = r.split_once(" is now level ")
            && let Some((name, class)) = who.rsplit_once(" (")
            && let Ok(level) = level.trim().parse()
        {
            self.name = name.to_string();
            self.class = class.trim_end_matches(')').to_string();
            self.level = level;
            return true;
        }
        false
    }
}

/// A passive that was taken or given back, with the time in front of the line.
#[derive(PartialEq, Debug)]
struct Step {
    time: String,
    name: String,
    taken: bool,
}

/// The passives that the log mentions.
pub struct Passives {
    path: PathBuf,
    at: u64,
    rest: Vec<u8>,
    steps: Vec<Step>,
}

impl Passives {
    pub fn open(game: &Path) -> Passives {
        Passives { path: game.join("logs/Client.txt"), at: 0, rest: Vec::new(), steps: Vec::new() }
    }

    /// Reads what was added since the last time, a large file in several turns.
    /// Returns true if there are new passives.
    pub fn read(&mut self) -> bool {
        const TURN: u64 = 16 << 20;
        let Ok(size) = std::fs::metadata(&self.path).map(|m| m.len()) else { return false };
        if size == self.at {
            return false;
        }
        let mut any = false;
        if size < self.at {
            // The player emptied or deleted the file.
            any = !self.steps.is_empty();
            (self.at, self.rest, self.steps) = (0, Vec::new(), Vec::new());
        }
        let Ok(mut f) = File::open(&self.path) else { return any };
        let before = self.rest.len();
        if f.seek(SeekFrom::Start(self.at)).is_err() || f.take(TURN.min(size - self.at)).read_to_end(&mut self.rest).is_err() {
            self.rest.truncate(before);
            return any;
        }
        self.at += (self.rest.len() - before) as u64;
        let Some(end) = self.rest.iter().rposition(|b| *b == b'\n') else { return any };
        let lines: Vec<u8> = self.rest.drain(..=end).collect();
        let known = self.steps.len();
        self.steps.extend(lines.split(|b| *b == b'\n').filter_map(|l| step(std::str::from_utf8(l).ok()?)));
        any || known != self.steps.len()
    }

    /// The names of the passives that were taken after a time and not given back.
    pub fn taken(&self, after: &str) -> HashSet<&str> {
        let mut all = HashSet::new();
        for s in self.steps.iter().filter(|s| s.time.as_str() > after) {
            if s.taken {
                all.insert(s.name.as_str());
            } else {
                all.remove(s.name.as_str());
            }
        }
        all
    }

    /// The time of the last one.
    pub fn last(&self) -> Option<&str> {
        self.steps.last().map(|s| s.time.as_str())
    }
}

/// `2026/12/13 17:20:12 1 f4 [INFO Client 308] Successfully allocated passive skill id: spells18, name: Spell Damage`
fn step(l: &str) -> Option<Step> {
    let (head, text) = l.split_once("] ")?;
    let (what, rest) = text.strip_prefix("Successfully ")?.split_once(" passive skill id: ")?;
    let taken = match what {
        "allocated" => true,
        "unallocated" | "deallocated" | "refunded" => false,
        _ => return None,
    };
    let name = rest.split(", name: ").next()?.trim();
    Some(Step { time: head.get(..19)?.to_string(), name: name.to_string(), taken })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_log() {
        let dir = std::env::temp_dir().join(format!("wraelay-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let file = dir.join("logs/Client.txt");
        let start = "2026/12/13 12:00:00 1 2caa [DEBUG Client 1] Generating level 1 area \"G1_1\" with seed 28\r\n2026/12/13 12:01:00 1 2caa [INFO Client 1] : Abc (Ranger) is now level 2\r\n";
        std::fs::write(&file, start).unwrap();
        let mut l = Log::open(&dir);
        assert!(l.exists() && l.read());
        assert_eq!((l.area.as_str(), l.area_level, l.name.as_str(), l.class.as_str(), l.level), ("G1_1", 1, "Abc", "Ranger", 2));
        assert!(!l.read());
        // A line that is only half written must wait for its end.
        std::fs::write(&file, format!("{start}x [DEBUG Client 1] Generating level 12 area \"G1_")).unwrap();
        assert!(!l.read());
        std::fs::write(&file, format!("{start}x [DEBUG Client 1] Generating level 12 area \"G1_13_1\" with seed 1\n")).unwrap();
        assert!(l.read());
        assert_eq!((l.area.as_str(), AREAS[l.area.as_str()].name, AREAS[l.area.as_str()].act), ("G1_13_1", "Ogham Farmlands", 1));
        std::fs::write(&file, "x [INFO Client 1] #Troll: ] : Me (Monk) is now level 99x\n").unwrap();
        assert!(!l.read());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn passives_from_the_log() {
        let dir = std::env::temp_dir().join(format!("wraelay-passives-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let file = dir.join("logs/Client.txt");
        let line = |time: &str, what: &str, id: &str| format!("2026/12/13 {time} 25500930 f4ab5b1d [INFO Client 308] Successfully {what} passive skill id: {id}, name: Spell Damage\r\n");
        let mut p = Passives::open(&dir);
        assert!(!p.read());
        let mut text = line("17:20:12", "allocated", "spells18") + "\u{feff}chat [INFO Client 308] #Troll: ] Successfully allocated passive skill id: x, name: y\n" + &line("18:24:54", "allocated", "spells15");
        std::fs::write(&file, &text).unwrap();
        assert!(p.read() && !p.read());
        assert_eq!(p.taken(""), HashSet::from(["spells18", "spells15"]));
        // Half a line waits for its end.
        let next = line("18:25:03", "allocated", "spell_criticals2__");
        std::fs::write(&file, format!("{text}{}", &next[..70])).unwrap();
        assert!(!p.read());
        text += &next;
        std::fs::write(&file, &text).unwrap();
        assert!(p.read());
        assert_eq!(p.taken("").len(), 3);
        // A new character starts after the last one.
        let last = p.last().unwrap().to_string();
        assert_eq!((last.as_str(), p.taken(&last).len()), ("2026/12/13 18:25:03", 0));
        text += &line("18:30:00", "unallocated", "spells18");
        std::fs::write(&file, &text).unwrap();
        assert!(p.read());
        assert_eq!(p.taken(""), HashSet::from(["spells15", "spell_criticals2__"]));
        // An emptied file.
        std::fs::write(&file, "").unwrap();
        assert!(p.read() && p.taken("").is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn steam_libraries() {
        let v = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/a/.local/share/Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"/mnt/games\"\n\t}\n}\n";
        assert_eq!(library_paths(v), [PathBuf::from("/home/a/.local/share/Steam"), "/mnt/games".into()]);
    }
}
