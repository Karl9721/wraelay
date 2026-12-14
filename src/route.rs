//! The main story of the campaign in order, and which part of it comes next. The log of the
//! game does not mention quests, so this is worked out from the areas that were entered:
//! some of them can only be reached when the step before is finished.

use crate::game::{AREAS, Journey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub struct Step {
    pub id: &'static str,
    /// 1 to 6.
    pub act: u8,
    pub goal: &'static str,
    pub how: &'static str,
    /// Where it happens, the place of the goal last.
    pub zones: &'static [&'static str],
    /// Whoever has been in one of these has finished the step.
    past: &'static [&'static str],
    /// Steps that follow each other with the same letter can be done in any order.
    group: char,
}

const fn s(id: &'static str, act: u8, goal: &'static str, how: &'static str, zones: &'static [&'static str], past: &'static [&'static str]) -> Step {
    Step { id, act, goal, how, zones, past, group: ' ' }
}

const fn g(group: char, id: &'static str, act: u8, goal: &'static str, how: &'static str, zones: &'static [&'static str], past: &'static [&'static str]) -> Step {
    Step { id, act, goal, how, zones, past, group }
}

/// Three of the four islands have a piece of the weapon for everybody.
const PIECES: char = 'p';
const PIECES_NEEDED: usize = 3;

const ISLANDS_DONE: &[&str] = &["G4_8a", "G4_8b", "G4_10", "G4_11_1a", "G4_11_1b", "G4_11_2"];

/// From the quests of version 1.0 as poe2db lists them.
pub const STEPS: &[Step] = &[
    s("miller", 1, "Kill the Bloated Miller", "At the end of The Riverbank, in front of the town", &["G1_1"], &["G1_town", "G1_2"]),
    s("clearfell", 1, "Find the way to The Grelwood", "Cross Clearfell", &["G1_2"], &["G1_4"]),
    s("tree", 1, "Find the Tree of Souls", "Call Una there, then look for the way to The Red Vale", &["G1_4"], &["G1_5"]),
    s("rustking", 1, "Kill the Rust King", "Use the three Obelisks of Rust; he guards the last rune. Renly makes spikes from the runes, and with them you free the Hooded One at the Tree of Souls", &["G1_5"], &["G1_7", "G1_8", "G1_9"]),
    s("tangle", 1, "Go through The Grim Tangle", "From The Grelwood. Una clears the roots once the Hooded One is free", &["G1_6"], &["G1_7", "G1_8", "G1_9"]),
    g('a', "asinia", 1, "Kill Asinia, the Praetor's Consort", "The tomb is in the Cemetery of the Eternals. She has half of the key", &["G1_9"], &["G1_11"]),
    g('a', "draven", 1, "Kill Draven, the Eternal Praetor", "The mausoleum is in the Cemetery of the Eternals. He has the other half of the key", &["G1_8"], &["G1_11"]),
    s("lachlann", 1, "Kill Lachlann of Endless Lament", "Open the Memorial Gate with both halves, then bring his ring to Una", &["G1_7"], &["G1_11"]),
    s("hunting", 1, "Cross the Hunting Grounds", "From the Cemetery of the Eternals to the Ogham Farmlands", &["G1_11"], &["G1_13_1"]),
    s("farmlands", 1, "Cross the Ogham Farmlands", "Find the way to Ogham Village", &["G1_13_1"], &["G1_13_2"]),
    s("executioner", 1, "Kill the Executioner", "Free Leitis behind him and talk to her in town", &["G1_13_2"], &["G1_14"]),
    s("ramparts", 1, "Cross The Manor Ramparts", "Find the way into Ogham Manor", &["G1_14"], &["G1_15"]),
    s("geonor", 1, "Kill Count Geonor", "At the bottom of the manor. The Hooded One in town then takes you to Act 2", &["G1_15"], &["G2_1"]),
    s("rathbreaker", 2, "Kill Rathbreaker", "Then talk to Zarka to get onto the caravan", &["G2_1"], &["G2_town"]),
    s("rudja", 2, "Kill Rudja, Dread Engineer", "Through Mawdun Quarry. Talk to Risu behind her, then to Asala in town", &["G2_10_1", "G2_10_2"], &["G2_2"]),
    s("risenking", 2, "Kill Jamanra, the Risen King", "After Rudja: go up Traitor's Passage and help Asala open the gates", &["G2_2", "G2_3a", "G2_3s", "G2_3"], &["G2_4_1", "G2_5_1", "G2_6"]),
    g('h', "tusks", 2, "Kill Ekbab and Iktab", "Through the Mastodon Badlands. Bring the Mastodon Tusks to Zarka", &["G2_5_1", "G2_5_2"], &["G2_8", "G2_8a"]),
    g('h', "zalmarath", 2, "Kill Zalmarath, the Colossus", "Activate the seals in the Valley of the Titans. Bring The Flame Ruby to Zarka", &["G2_6", "G2_7"], &["G2_8", "G2_8a"]),
    g('h', "azarian", 2, "Kill Azarian, the Forsaken Son", "Through Keth and The Lost City. Bring The Essence of Water to Zarka", &["G2_4_1", "G2_4_2", "G2_4_3"], &["G2_8", "G2_8a"]),
    s("horn", 2, "Sound the Horn of the Vastiri", "Zarka makes it from the three things. The Desert Map leads to the sandstorm; then talk to Asala", &[], &["G2_8", "G2_8a"]),
    s("torgul", 2, "Kill Tor Gul, the Defiler", "Go up through Deshar and the Path of Mourning", &["G2_8a", "G2_8", "G2_9_1", "G2_9_2"], &["G2_11", "G2_12"]),
    s("abomination", 2, "Kill Jamanra, the Abomination", "At the end of the Dreadnought. Talk to the Hooded One and Asala to travel on", &["G2_11", "G2_12"], &["G3_1"]),
    s("marsh", 3, "Find the Ziggurat Encampment", "Cross the Sandswept Marsh", &["G3_1"], &["G3_town"]),
    s("chimera", 3, "Kill Xyclucian, the Chimera", "Through the Jungle Ruins and the Infested Barrens. The Machinarium is behind it", &["G3_3", "G3_2_1", "G3_5"], &["G3_6_1"]),
    s("machinarium", 3, "Cross Jiquani's Machinarium", "A small Soul Core opens the stone door", &["G3_6_1"], &["G3_6_2"]),
    s("zicoatl", 3, "Kill Zicoatl, Warden of the Core", "Start the two generators first. Take the Large Soul Core with you", &["G3_6_2"], &["G3_2_2"]),
    s("waterways", 3, "Drain The Matlan Waterways", "The Large Soul Core opens them in the Jungle Ruins. Use the controls to drain them, then talk to Alva in town", &["G3_2_2"], &["G3_8"]),
    s("filth", 3, "Kill the Queen of Filth", "Through The Drowned City. Bring the Temple Door Idol to Alva", &["G3_8", "G3_11"], &["G3_12"]),
    s("ketzuli", 3, "Kill Ketzuli, High Priest of the Sun", "The temple opens in town. Call Alva after the fight", &["G3_12"], &["G3_14"]),
    s("napuatzi", 3, "Kill Viper Napuatzi", "Go through the portal in town into the past", &["G3_14"], &["G3_16"]),
    s("doryani", 3, "Defeat Doryani", "Through Aggorat into The Black Chambers. Then talk to him in town", &["G3_16", "G3_17"], &["G4_town"]),
    g(PIECES, "krutog", 4, "Kill Krutog, Lord of Kin", "Sail to the Isle of Kin. A piece of the weapon; three of the four are enough", &["G4_1_1", "G4_1_2"], ISLANDS_DONE),
    g(PIECES, "scourge", 4, "Kill the Scourge of the Skies", "Sail to Shrike Island. A piece of the weapon; three of the four are enough", &["G4_7"], ISLANDS_DONE),
    g(PIECES, "diamora", 4, "Kill Diamora, Song of Death", "Sail to Whakapanu Island. A piece of the weapon; three of the four are enough", &["G4_3_1", "G4_3_2"], ISLANDS_DONE),
    g(PIECES, "prisoner", 4, "Kill the Prisoner", "Sail to the Abandoned Prison. A piece of the weapon; three of the four are enough", &["G4_5_1", "G4_5_2"], ISLANDS_DONE),
    s("torvian", 4, "Kill Torvian, Hand of the Saviour", "Talk to the Hooded One and Makoru in Kingsmarch, then sail to Arastas", &["G4_8a", "G4_8b"], &["G4_10"]),
    s("benedictus", 4, "Kill Benedictus, First Herald of Utopia", "Go into the Excavation behind Arastas, then talk to Rhodri in Kingsmarch", &["G4_10"], &["G4_11_1a", "G4_11_1b"]),
    s("tavakai", 4, "Defeat Tavakai", "Sail to Ngakanu and find the Heart of the Tribe. Then talk to the Hooded One and Makoru", &["G4_11_1a", "G4_11_1b", "G4_11_2"], &["G5_1"]),
    s("odyg", 5, "Kill Odyg, the Watch Sergeant", "Free Cedrus on the way. The Hideaway is behind Odyg", &["G5_1"], &["G5_town"]),
    s("vermin", 5, "Kill the Vermin Lord", "The Slums of Theopolis lead to the Cisterns", &["G5_2", "G5_3_1"], &["G5_5"]),
    s("plaza", 5, "Cross the Plaza of Patrons", "Find the way to the Eternal Pantheon", &["G5_5"], &["G5_7"]),
    s("pantheon", 5, "Find the Temple of Innocence", "Call Cedrus and the Hooded One there and talk to Innocence", &["G5_7"], &["G5_8_1"]),
    s("tombs", 5, "Cross The Hallowed Tombs", "Find the way to the Gardens of Cecilia", &["G5_8_1"], &["G5_9"]),
    s("gardens", 5, "Cross the Gardens of Cecilia", "Find the way to the Fallen Estates", &["G5_9"], &["G5_10"]),
    s("estates", 5, "Cross the Fallen Estates", "Call Cedrus and Elwynian at the gate", &["G5_10"], &["G5_11"]),
    s("siro", 5, "Kill Siro, the Tortured Beast", "Find the four busts and place them in the dining room", &["G5_11"], &["G5_12"]),
    s("undercroft", 5, "Cross The Undercroft", "Find the way to the Cradle of the Nine", &["G5_12"], &["G5_13"]),
    s("paulius", 5, "Kill Paulius, Protector of the Nine", "He guards the sarcophagus. Talk to Innocence afterwards", &["G5_13"], &["G5_14"]),
    s("nero", 5, "Kill Nero, Pontifex of Utopia", "In the Procession Hall", &["G5_14"], &["G5_15"]),
    s("magnus", 5, "Kill Magnus, Gavel of the Saviour", "He guards the Sea Gate", &["G5_15"], &["G5_16"]),
    s("lumerius", 5, "Kill Lumerius, the Saviour", "Talk to the Hooded One, then go to the Beast", &["G5_16"], &["G6_town", "G6_1"]),
    g('d', "asala", 6, "Free Asala", "Enter her dream from the Corrupted Expanse and defeat her", &["G6_2"], &["G6_5"]),
    g('d', "doryani6", 6, "Free Doryani", "Enter his dream from the Corrupted Expanse and defeat him", &["G6_3"], &["G6_5"]),
    g('d', "tavakai6", 6, "Free Tavakai", "Enter his dream from the Corrupted Expanse and defeat him", &["G6_4"], &["G6_5"]),
    s("oriana6", 6, "Kill Oriana, the Fractured", "Talk to the Hooded One in the Corrupted Expanse to enter her dream", &["G6_5"], &["G6_6_1"]),
    s("beast6", 6, "Kill the Beast", "Through the Domain of the Beast. Then talk to Doryani", &["G6_6_1", "G6_6_2"], &[]),
];

/// What the player ticked by hand, and for which character.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marks {
    /// Overrules what the log says.
    by_hand: BTreeMap<String, bool>,
    /// When the character began to whom that belongs.
    start: String,
    /// Areas that were entered up to this time belong to an older character.
    after: String,
}

impl Marks {
    /// Drops the ticks of an older character, also the `rewards`. Returns true if there were any.
    pub fn follow(&mut self, j: &Journey, rewards: &mut BTreeSet<String>) -> bool {
        // The journey of a large log is only right when all of it was read.
        if j.behind() || j.start <= self.start {
            return false;
        }
        let mut any = !self.by_hand.is_empty();
        if !self.start.is_empty() {
            any |= !rewards.is_empty();
            rewards.clear();
        }
        self.start.clone_from(&j.start);
        self.by_hand.clear();
        any
    }

    /// Starts again for a new character.
    pub fn clear(&mut self, j: Option<&Journey>) {
        self.by_hand.clear();
        if let Some(j) = j {
            self.after.clone_from(&j.last);
        }
    }

    /// What was ticked or taken back by hand.
    pub fn get(&self, id: &str) -> Option<bool> {
        self.by_hand.get(id).copied()
    }

    /// Up to this time everything in the log belongs to an older character.
    pub fn after(&self) -> &str {
        &self.after
    }

    pub fn set(&mut self, id: &str, on: bool) {
        self.by_hand.insert(id.to_string(), on);
    }
}

/// How far the story is.
pub struct Progress {
    pub done: Vec<bool>,
    /// The steps that come next, most often only one.
    pub next: Vec<usize>,
}

pub fn progress(j: Option<&Journey>, m: &Marks) -> Progress {
    let act = j.map_or(0, |j| j.act(&m.after));
    let done: Vec<bool> = STEPS
        .iter()
        .map(|s| m.by_hand.get(s.id).copied().unwrap_or_else(|| act > s.act || j.is_some_and(|j| j.been(s.past, &m.after))))
        .collect();
    let pieces = STEPS.iter().zip(&done).filter(|(s, d)| s.group == PIECES && **d).count();
    let open = |i: &usize| !done[*i] && !(STEPS[*i].group == PIECES && pieces >= PIECES_NEEDED);
    let next = match (0..STEPS.len()).find(open) {
        None => Vec::new(),
        Some(i) if STEPS[i].group == ' ' => vec![i],
        Some(i) => (i..STEPS.len()).take_while(|n| STEPS[*n].group == STEPS[i].group).filter(open).collect(),
    };
    Progress { done, next }
}

impl Progress {
    /// The steps to show first: the one for this area if it is still open, else what comes next.
    pub fn now(&self, area: &str) -> Vec<usize> {
        match (0..STEPS.len()).find(|i| !self.done[*i] && STEPS[*i].zones.contains(&area)) {
            Some(i) => vec![i],
            None => self.next.clone(),
        }
    }
}

impl Step {
    /// The name and level of the place.
    pub fn place(&self) -> Option<(&'static str, u8)> {
        AREAS.get(self.zones.last()?).map(|a| (a.name, a.level))
    }

    /// Whether the character has been at the place of a step that may be done already.
    pub fn been(&self, j: Option<&Journey>, m: &Marks) -> bool {
        self.zones.last().is_some_and(|z| j.is_some_and(|j| j.been(&[z], &m.after)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn journey(codes: &[(&str, u32)]) -> Journey {
        let dir = std::env::temp_dir().join(format!("wraelay-route-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let text: String = codes.iter().enumerate().map(|(i, (c, l))| format!("2026/12/13 10:{:02}:{:02} 1 2caa [DEBUG Client 1] Generating level {l} area \"{c}\" with seed 1\r\n", i / 60, i % 60)).collect();
        std::fs::write(dir.join("logs/Client.txt"), text).unwrap();
        let mut j = Journey::open(&dir);
        j.read();
        std::fs::remove_dir_all(&dir).ok();
        j
    }

    fn next(j: &Journey, m: &Marks) -> Vec<&'static str> {
        progress(Some(j), m).next.iter().map(|i| STEPS[*i].id).collect()
    }

    #[test]
    fn steps_are_consistent() {
        assert_eq!(STEPS.iter().map(|s| s.id).collect::<BTreeSet<_>>().len(), STEPS.len());
        assert!(STEPS.is_sorted_by_key(|s| s.act));
        for s in STEPS {
            for c in s.zones.iter().chain(s.past) {
                assert!(AREAS.contains_key(c), "{c}");
            }
            assert!(s.zones.iter().all(|c| AREAS[c].act == s.act), "{}", s.id);
            assert!(!s.past.iter().any(|c| s.zones.contains(c)), "{}", s.id);
        }
    }

    /// Walks through the whole story: the step for an area must be open when it is entered for
    /// the first time, and everything before it must be behind the character.
    #[test]
    fn walk_through_the_story() {
        let mut codes: Vec<(&str, u32)> = Vec::new();
        let m = Marks::default();
        for (n, s) in STEPS.iter().enumerate() {
            for z in s.zones {
                codes.push((z, AREAS[z].level as u32));
                let p = progress(Some(&journey(&codes)), &m);
                assert!(!p.done[n], "{} is done too early", s.id);
                // Steps that can only be ticked by hand until a later area was entered.
                let loose = |i: usize| s.group != ' ' && STEPS[i].group == s.group || matches!((STEPS[i].id, s.id), ("rustking", "tangle") | ("asinia" | "draven", "lachlann"));
                for i in 0..n {
                    assert!(p.done[i] || loose(i), "{} is still open in {}", STEPS[i].id, s.id);
                }
                assert_eq!(p.now(z), [n], "{}", s.id);
            }
            // Towns are not the place of any step, but reaching one can finish a step.
            codes.extend(s.past.iter().filter(|c| c.ends_with("_town")).map(|c| (*c, 1)));
        }
        codes.push(("MapAnything", 65));
        assert!(next(&journey(&codes), &m).is_empty());
    }

    #[test]
    fn any_order_and_by_hand() {
        let j = journey(&[("G1_1", 1), ("G3_17", 45), ("G4_town", 46), ("G4_7", 46), ("G4_town", 46)]);
        let mut m = Marks::default();
        assert_eq!(next(&j, &m), ["krutog", "scourge", "diamora", "prisoner"]);
        for (id, left) in [("scourge", 3), ("krutog", 2)] {
            m.set(id, true);
            assert_eq!(next(&j, &m).len(), left);
        }
        m.set("prisoner", true);
        assert_eq!(next(&j, &m), ["torvian"]);
        // Wrong guesses can be taken back.
        m.set("doryani", false);
        assert_eq!(next(&j, &m), ["doryani"]);
        m.clear(Some(&j));
        assert_eq!(next(&j, &m), ["miller"]);
        assert_eq!(progress(None, &Marks::default()).next, [0]);
    }
}
