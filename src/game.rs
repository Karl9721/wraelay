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

/// The folders in which the Build Planner of the game looks for files. Each Steam program has a
/// Windows of its own, and a game that was added by hand has another number.
pub fn planner_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for l in libraries() {
        for one in std::fs::read_dir(l.join("steamapps/compatdata")).into_iter().flatten().flatten() {
            let dir = one.path().join("pfx/drive_c/users/steamuser/Documents/My Games/Path of Exile 2/BuildPlanner");
            if dir.is_dir() {
                out.push(dir);
            }
        }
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
    /// The game started or somebody logged in, so this can be another character now.
    fresh: bool,
    /// Somebody else who gained the last level.
    other: String,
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

    pub fn line(&mut self, l: &str) -> bool {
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
        if is_login(l) {
            self.fresh = true;
            return false;
        }
        // `[INFO Client 1] : Name (Ranger) is now level 12`. Chat lines have text before the colon.
        if let Some(r) = l.split("] : ").nth(1)
            && let Some((who, level)) = r.split_once(" is now level ")
            && let Some((name, class)) = who.rsplit_once(" (")
            && let Ok(level) = level.trim().parse()
        {
            // The same line appears for others in the party. A new character, or one that gains two
            // levels while the old one gains none, is more likely the player's own.
            if !self.fresh && !self.name.is_empty() && self.name != name && level != 2 && self.other != name {
                self.other = name.to_string();
                return false;
            }
            self.fresh = false;
            self.other.clear();
            self.name = name.to_string();
            self.class = class.trim_end_matches(')').to_string();
            self.level = level;
            return true;
        }
        false
    }
}

/// The line was written when the game started, or before somebody chose a character.
pub fn is_login(l: &str) -> bool {
    match l.split_once("] ") {
        None => l.trim_end().ends_with("***** LOG FILE OPENING *****"),
        Some((_, text)) => text.starts_with("***** LOG FILE OPENING") || text.strip_prefix("Connected to ").is_some_and(|s| s.split(' ').next().is_some_and(|s| s.contains(".login."))),
    }
}

/// `+10% to Cold Resistance` for `+10% to [Resistances|Cold Resistance].`
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text.trim();
    while let Some((before, (inside, after))) = rest.split_once('[').and_then(|(b, r)| Some((b, r.split_once(']')?))) {
        out += before;
        out += inside.rsplit('|').next().unwrap_or_default();
        rest = after;
    }
    (out + rest).trim_end_matches('.').to_string()
}

/// A permanent bonus that the game gave to the character.
#[derive(PartialEq, Debug)]
struct Gain {
    time: String,
    /// Code of the area where it happened.
    area: String,
    text: String,
}

/// A passive that was taken or given back, with the time in front of the line.
#[derive(PartialEq, Debug)]
struct Step {
    time: String,
    name: String,
    taken: bool,
}

/// Reads the whole log file once and after that what is added to it.
pub struct Tail {
    path: PathBuf,
    at: u64,
    rest: Vec<u8>,
    /// There was more than fits into one turn.
    pub behind: bool,
}

impl Tail {
    pub fn open(game: &Path) -> Tail {
        Tail { path: game.join("logs/Client.txt"), at: 0, rest: Vec::new(), behind: true }
    }

    /// The next complete lines, a large file in several turns. The first value is true if the
    /// file was emptied, so that everything known from it is gone.
    pub fn lines(&mut self) -> (bool, Vec<u8>) {
        const TURN: u64 = 16 << 20;
        let size = std::fs::metadata(&self.path).map_or(0, |m| m.len());
        let emptied = size < self.at;
        if emptied {
            (self.at, self.rest) = (0, Vec::new());
        }
        self.behind = false;
        if size == self.at {
            return (emptied, Vec::new());
        }
        let Ok(mut f) = File::open(&self.path) else { return (emptied, Vec::new()) };
        let before = self.rest.len();
        if f.seek(SeekFrom::Start(self.at)).is_err() || f.take(TURN.min(size - self.at)).read_to_end(&mut self.rest).is_err() {
            self.rest.truncate(before);
            return (emptied, Vec::new());
        }
        self.at += (self.rest.len() - before) as u64;
        self.behind = self.at < size;
        match self.rest.iter().rposition(|b| *b == b'\n') {
            Some(end) => (emptied, self.rest.drain(..=end).collect()),
            None => (emptied, Vec::new()),
        }
    }
}

/// About how much of the experience of an area a character gets, in percent, and by how many
/// levels the area is too low (negative) or too high. Nobody outside knows the real formula. This
/// is the one that players worked out: an area may be a few levels too high, but every level
/// that it is too low costs something.
pub fn experience(level: u32, area: u32) -> (u32, i32) {
    let gap = area as i32 - level as i32;
    let off = if gap > 0 { (gap - 3 - level as i32 / 16).max(0) } else { gap };
    let own = f64::from(level) + 5.0;
    let part = (own / (own + f64::from(off.abs()).powf(2.5))).powf(1.3);
    (((part * 100.0).round() as u32).max(1), off)
}

/// The lines that are text.
pub fn each(lines: &[u8]) -> impl Iterator<Item = &str> {
    lines.split(|b| *b == b'\n').filter_map(|l| std::str::from_utf8(l).ok())
}

/// The passives that the log mentions.
pub struct Passives {
    tail: Tail,
    steps: Vec<Step>,
}

impl Passives {
    pub fn open(game: &Path) -> Passives {
        Passives { tail: Tail::open(game), steps: Vec::new() }
    }

    /// Reads what was added since the last time. Returns true if there are new passives.
    pub fn read(&mut self) -> bool {
        let (emptied, lines) = self.tail.lines();
        let lost = emptied && !self.steps.is_empty();
        if emptied {
            self.steps.clear();
        }
        let known = self.steps.len();
        self.steps.extend(each(&lines).filter_map(step));
        lost || known != self.steps.len()
    }

    /// A large file is not read to its end yet.
    pub fn behind(&self) -> bool {
        self.tail.behind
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

/// Where the character has been, as far as the log tells.
pub struct Journey {
    tail: Tail,
    /// Areas with the time of the last visit.
    visits: HashMap<String, String>,
    /// When the character that is being played began, or empty.
    pub start: String,
    /// The last time that The Riverbank was entered, where every character begins.
    river: String,
    /// When an area of the endgame was entered last.
    endgame: String,
    /// The time of the last line that counted.
    pub last: String,
    /// The current area.
    area: String,
    gains: Vec<Gain>,
    /// Who reached level 2 since `start`. More than one only in a party.
    names: Vec<String>,
}

impl Journey {
    pub fn open(game: &Path) -> Journey {
        let none = String::new;
        Journey { tail: Tail::open(game), visits: HashMap::new(), start: none(), river: none(), endgame: none(), last: none(), area: none(), gains: Vec::new(), names: Vec::new() }
    }

    /// Reads what was added since the last time. Returns true if something is different now.
    pub fn read(&mut self) -> bool {
        let before = self.tail.behind;
        let (emptied, lines) = self.tail.lines();
        if emptied {
            self.visits.clear();
            self.gains.clear();
            self.names.clear();
            [&mut self.start, &mut self.river, &mut self.endgame, &mut self.last, &mut self.area].into_iter().for_each(String::clear);
        }
        let any = each(&lines).filter(|l| self.line(l)).count() > 0;
        emptied || any || before != self.tail.behind
    }

    pub fn behind(&self) -> bool {
        self.tail.behind
    }

    fn line(&mut self, l: &str) -> bool {
        // The same two lines that `Log` knows, but here the time counts too.
        let Some((head, text)) = l.split_once("] ") else { return false };
        let Some(time) = head.get(..19) else { return false };
        if let Some(r) = text.strip_prefix("Generating level ") {
            let mut q = r.split('"');
            let level = q.next().and_then(|n| n.split(' ').next()?.parse::<u32>().ok());
            let (Some(level), Some(code)) = (level, q.next()) else { return false };
            if code == "G1_1" {
                self.river = time.to_string();
            }
            if level >= 65 {
                self.endgame = time.to_string();
            }
            self.last = time.to_string();
            self.area = code.to_string();
            self.visits.insert(code.to_string(), time.to_string());
            return true;
        }
        // Nobody reaches level 2 twice, so this is a new character and not a walk back.
        let Some(text) = text.strip_prefix(": ").map(str::trim_end) else { return false };
        if let Some(who) = text.strip_suffix(") is now level 2") {
            let new = !self.river.is_empty() && self.start != self.river;
            if new {
                self.start.clone_from(&self.river);
                self.names.clear();
            }
            if !self.start.is_empty() && self.start == self.river {
                self.names.extend(who.rsplit_once(" (").map(|w| w.0.to_string()));
            }
            return new;
        }
        // `: Name has received +20 to maximum Life.` or `: You have received ...`
        if let Some((who, what)) = text.split_once(" received ")
            && let Some(name) = who.strip_suffix(" has").or(who.strip_suffix(" have"))
            && !name.contains([' ', ':'])
            && (name == "You" || self.names.is_empty() || self.names.iter().any(|n| n == name))
        {
            self.last = time.to_string();
            self.gains.push(Gain { time: time.to_string(), area: self.area.clone(), text: plain(what) });
            return true;
        }
        false
    }

    /// The bonuses that this character received, with the code of the area.
    pub fn gains(&self, after: &str) -> impl Iterator<Item = (&str, &str)> {
        self.gains.iter().filter(move |g| self.counts(&g.time, after)).map(|g| (g.area.as_str(), g.text.as_str()))
    }

    /// Whether this character has been in one of these areas. Visits up to the time `after`
    /// belong to an older one.
    pub fn been(&self, codes: &[&str], after: &str) -> bool {
        codes.iter().any(|c| self.visits.get(*c).is_some_and(|t| self.counts(t, after)))
    }

    /// The last act in which this character has been, or 7 for the endgame.
    pub fn act(&self, after: &str) -> u8 {
        if !self.endgame.is_empty() && self.counts(&self.endgame, after) {
            return 7;
        }
        let act = |c: &str| c.strip_prefix('G')?.split_once('_')?.0.parse::<u8>().ok();
        self.visits.iter().filter(|(_, t)| self.counts(t, after)).filter_map(|(c, _)| act(c)).filter(|a| *a <= 6).max().unwrap_or(0)
    }

    fn counts(&self, time: &str, after: &str) -> bool {
        time > after && time >= self.start.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn experience_by_level() {
        assert_eq!([experience(20, 20), experience(20, 24), experience(50, 56)], [(100, 0); 3]);
        assert_eq!([experience(20, 18).1, experience(20, 26).1, experience(50, 58).1], [-2, 2, 2]);
        // (25 / (25 + 2^2.5))^1.3
        assert_eq!((experience(20, 18).0, experience(20, 26).0), (77, 77));
        assert_eq!(experience(20, 19).0, 95);
        assert_eq!(experience(2, 90).0, 1);
    }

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
        // Others in the party gain levels too. After a login it can be another character.
        let mut text = std::fs::read_to_string(&file).unwrap();
        for (more, name) in [("x [INFO Client 1] : Pal (Monk) is now level 30\n", "Abc"), ("x [INFO Client 1] : New (Monk) is now level 2\n", "New"), ("x [INFO Client 1] : Abc (Ranger) is now level 3\n", "New"), ("x [INFO Client 1] : Abc (Ranger) is now level 4\n", "Abc"), ("x [INFO Client 1] Connected to fra.login.pathofexile2.com in 32ms.\nx [INFO Client 1] : Alt (Monk) is now level 9\n", "Alt"), ("2026/12/13 ***** LOG FILE OPENING *****\nx [INFO Client 1] : Abc (Ranger) is now level 3\n", "Abc")] {
            text += more;
            std::fs::write(&file, &text).unwrap();
            l.read();
            assert_eq!(l.name, name);
        }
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
    fn journey_from_the_log() {
        let dir = std::env::temp_dir().join(format!("wraelay-journey-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let file = dir.join("logs/Client.txt");
        let area = |time: &str, level: u32, code: &str| format!("2026/12/13 {time} 1 2caa [DEBUG Client 1] Generating level {level} area \"{code}\" with seed 28\r\n");
        let level = |time: &str, n: u32| format!("2026/12/13 {time} 1 2caa [INFO Client 1] : Abc (Ranger) is now level {n}\r\n");
        let mut text_all = String::new();
        let text_line = |t: &mut String, time: &str, what: &str| *t += &format!("2026/12/13 {time} 1 2caa [INFO Client 1] : {what}\r\n");
        let mut j = Journey::open(&dir);
        assert!(j.behind() && j.read() && !j.behind() && !j.read());
        let mut text = area("10:00:00", 1, "G1_1") + &level("10:02:00", 2) + &area("10:10:00", 15, "G1_town") + &area("11:00:00", 46, "G4_7") + &area("12:00:00", 66, "MapX");
        std::fs::write(&file, &text).unwrap();
        assert!(j.read());
        assert!(j.been(&["G1_1"], "") && j.been(&["nothing", "G4_7"], "") && !j.been(&["G1_2"], ""));
        assert_eq!((j.act(""), j.act("2026/12/13 12:00:00")), (7, 0));
        // Going back to the first area is not a new character, and neither is level 20.
        text += &(area("13:00:00", 1, "G1_1") + &level("13:01:00", 20));
        std::fs::write(&file, &text).unwrap();
        assert!(j.read());
        assert!(j.been(&["G4_7"], ""));
        // This is one.
        text += &(area("14:00:00", 1, "G1_1") + &level("14:05:00", 2) + &area("14:10:00", 15, "G1_town"));
        std::fs::write(&file, &text).unwrap();
        assert!(j.read());
        assert!(!j.been(&["G4_7"], "") && j.been(&["G1_1"], "") && j.been(&["G1_town"], ""));
        assert_eq!((j.act(""), j.start.as_str(), j.last.as_str()), (1, "2026/12/13 14:00:00", "2026/12/13 14:10:00"));
        // Bonuses of this character, not of others.
        for (time, text) in [("14:20:00", "Abc has received +10% to [Resistances|Cold Resistance]."), ("14:21:00", "Other has received +20 to maximum Life."), ("14:22:00", "You have received 2 Weapon Set Passive Skill Points."), ("14:23:00", "Abc (Ranger) is now level 3")] {
            text_line(&mut text_all, time, text);
        }
        text += &text_all;
        std::fs::write(&file, &text).unwrap();
        assert!(j.read());
        assert_eq!(j.gains("").collect::<Vec<_>>(), [("G1_town", "+10% to Cold Resistance"), ("G1_town", "2 Weapon Set Passive Skill Points")]);
        assert_eq!((j.gains("2026/12/13 14:20:00").count(), j.last.as_str()), (1, "2026/12/13 14:22:00"));
        // What somebody writes in the chat does not count.
        text += "2026/12/13 15:00:00 1 2caa [INFO Client 1] #Me: You have received +20 to maximum Life.\n";
        text += "2026/12/13 15:00:00 1 2caa [INFO Client 1] #Me: ] Generating level 46 area \"G5_2\"\n";
        std::fs::write(&file, &text).unwrap();
        assert!(!j.read() && !j.been(&["G5_2"], ""));
        std::fs::write(&file, "").unwrap();
        assert!(j.read() && j.act("") == 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn steam_libraries() {
        let v = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/a/.local/share/Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"/mnt/games\"\n\t}\n}\n";
        assert_eq!(library_paths(v), [PathBuf::from("/home/a/.local/share/Steam"), "/mnt/games".into()]);
    }
}
