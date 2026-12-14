//! The passive tree and a plan on it: which passives are taken, the way to a new one, and
//! what they add up to.

use egui::{Pos2, Vec2, pos2};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    io::Read,
    sync::LazyLock,
};

/// Points from levels and from quests. A point from a quest can be spent once for each weapon set.
pub const LEVEL_POINTS: usize = 99;
pub const SET_POINTS: usize = 24;
pub const ASCENDANCY_POINTS: usize = 8;

/// The ascendancy is drawn in the middle of the tree, a little smaller so that it fits
/// between the starting nodes.
const INNER: f32 = 0.86;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Small,
    Attribute,
    Notable,
    Keystone,
    Jewel,
    Start,
    AscendancyStart,
    /// One of several choices that belong to the passive before it.
    Choice,
    /// Only the name of a group of passives.
    Label,
}

pub struct Node {
    pub id: u32,
    pub at: Pos2,
    pub kind: Kind,
    /// Index of the ascendancy that has this node.
    pub ascendancy: Option<u8>,
    name: &'static str,
    texts: &'static str,
    variants: Vec<Variant>,
    needs: Option<Needs>,
}

/// How a node looks for one class or ascendancy, or after a choice.
struct Variant {
    who: Who,
    name: &'static str,
    texts: &'static str,
}

#[derive(PartialEq)]
enum Who {
    /// Name of a class or an ascendancy.
    Name(&'static str),
    Choice(u32),
}

/// The node is only there when these are taken.
struct Needs {
    ascendancy: &'static str,
    nodes: Vec<u32>,
    choice: Option<u32>,
}

pub struct Edge {
    pub a: u16,
    pub b: u16,
    /// Middle of the circle that the line is a part of.
    pub arc: Option<Pos2>,
}

pub struct Class {
    /// Number of the class inside the game and in Path of Building.
    pub number: u8,
    pub name: &'static str,
    pub start: u16,
    /// Strength, dexterity and intelligence at level 1.
    pub attributes: [i32; 3],
}

pub struct Ascendancy {
    pub id: &'static str,
    pub name: &'static str,
    pub class: u8,
    /// Index of the ascendancy that the nodes belong to. One ascendancy borrows them.
    nodes: u8,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    links: Vec<Vec<u16>>,
    by_id: HashMap<u32, u16>,
    by_log: HashMap<&'static str, u16>,
    pub classes: Vec<Class>,
    pub ascendancies: Vec<Ascendancy>,
}

/// Made by `data/tree.py`, unpacked when it is needed for the first time.
pub static TREE: LazyLock<Tree> = LazyLock::new(|| {
    let mut text = String::with_capacity(700_000);
    flate2::read::GzDecoder::new(&include_bytes!("../assets/tree.tsv.gz")[..]).read_to_string(&mut text).expect("the tree is part of the program");
    Tree::read(text.leak()).expect("the tree is part of the program")
});

impl Tree {
    fn read(text: &'static str) -> Option<Tree> {
        let mut t = Tree { nodes: Vec::new(), edges: Vec::new(), links: Vec::new(), by_id: HashMap::new(), by_log: HashMap::new(), classes: Vec::new(), ascendancies: Vec::new() };
        let mut starts = Vec::new();
        for line in text.lines() {
            let f: Vec<&'static str> = line.split('\t').collect();
            match *f.first()? {
                "C" => {
                    starts.push(f.get(3)?.parse::<u32>().ok()?);
                    let n = |i: usize| f.get(i).and_then(|v| v.parse().ok());
                    t.classes.push(Class { number: f[1].parse().ok()?, name: f[2], start: 0, attributes: [n(4)?, n(5)?, n(6)?] });
                }
                "A" => t.ascendancies.push(Ascendancy { id: f.get(1)?, name: f.get(2)?, class: f.get(3)?.parse().ok()?, nodes: t.ascendancies.len() as u8 }),
                "N" => {
                    let kind = match *f.get(4)? {
                        "s" => Kind::Small,
                        "t" => Kind::Attribute,
                        "n" => Kind::Notable,
                        "k" => Kind::Keystone,
                        "j" => Kind::Jewel,
                        "r" => Kind::Start,
                        "a" => Kind::AscendancyStart,
                        "c" => Kind::Choice,
                        _ => Kind::Label,
                    };
                    let ascendancy = t.ascendancies.iter().position(|a| a.id == f[5]).map(|i| i as u8);
                    let at = pos2(f[2].parse().ok()?, f[3].parse().ok()?);
                    let at = if ascendancy.is_some() { (at.to_vec2() * INNER).to_pos2() } else { at };
                    let id = f[1].parse().ok()?;
                    t.by_id.insert(id, t.nodes.len() as u16);
                    if let Some(log) = f.get(8).filter(|l| !l.is_empty()) {
                        t.by_log.insert(log, t.nodes.len() as u16);
                    }
                    t.nodes.push(Node { id, at, kind, ascendancy, name: f.get(6)?, texts: f.get(7)?, variants: Vec::new(), needs: None });
                }
                "V" => {
                    let who = f[1].parse().map_or(Who::Name(f[1]), Who::Choice);
                    t.nodes.last_mut()?.variants.push(Variant { who, name: f.get(2)?, texts: f.get(3)? });
                }
                "U" => {
                    let nodes = f.get(2)?.split(',').filter_map(|n| n.parse().ok()).collect();
                    t.nodes.last_mut()?.needs = Some(Needs { ascendancy: f[1], nodes, choice: f.get(3).and_then(|c| c.parse().ok()) });
                }
                "E" => {
                    let n = |i: usize| f.get(i).and_then(|v| v.parse::<f32>().ok());
                    let (a, b): (u16, u16) = (f.get(1)?.parse().ok()?, f.get(2)?.parse().ok()?);
                    let inner = if t.nodes.get(a as usize)?.ascendancy.is_some() { INNER } else { 1.0 };
                    let arc = n(3).zip(n(4)).map(|(x, y)| pos2(x * inner, y * inner));
                    t.edges.push(Edge { a, b, arc });
                }
                _ => return None,
            }
        }
        for (c, start) in t.classes.iter_mut().zip(starts) {
            c.start = *t.by_id.get(&start)?;
        }
        for i in 0..t.ascendancies.len() {
            if !t.nodes.iter().any(|n| n.ascendancy == Some(i as u8)) {
                let lender = t.ascendancies[i].id.trim_end_matches('b');
                t.ascendancies[i].nodes = t.ascendancies.iter().position(|a| a.id == lender)? as u8;
            }
        }
        t.links = vec![Vec::new(); t.nodes.len()];
        for e in &t.edges {
            t.links[e.a as usize].push(e.b);
            t.links[e.b as usize].push(e.a);
        }
        Some(t)
    }

    pub fn index(&self, id: u32) -> Option<u16> {
        self.by_id.get(&id).copied()
    }

    /// The passive that the log of the game calls by this name.
    pub fn logged(&self, name: &str) -> Option<u16> {
        self.by_log.get(name).copied()
    }

    #[cfg(test)]
    pub fn log_name(&self, i: u16) -> &'static str {
        self.by_log.iter().find(|(_, n)| **n == i).map_or("", |(k, _)| k)
    }

    /// The same for names from websites, which have small letters and `-` for `_`.
    pub fn logged_lower(&self, name: &str) -> Option<u16> {
        let alike = |k: &str| k.len() == name.len() && k.bytes().zip(name.bytes()).all(|(a, b)| a.eq_ignore_ascii_case(&b) || a == b'_' && b == b'-');
        self.by_log.iter().find(|(k, _)| alike(k)).map(|(_, i)| *i)
    }

    /// The passive whose choices include this effect.
    pub fn with_choice(&self, effect: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.variants.iter().any(|v| v.who == Who::Choice(effect)))
    }

    /// The first class whose start touches one of these passives. Some classes share a start.
    pub fn class_for(&self, taken: &BTreeMap<u32, u8>) -> Option<u8> {
        self.classes.iter().find(|c| self.links[c.start as usize].iter().any(|n| taken.contains_key(&self.nodes[*n as usize].id))).map(|c| c.number)
    }

    pub fn node(&self, i: u16) -> &Node {
        &self.nodes[i as usize]
    }

    /// Without any connection. Such passives come from items, not from points.
    pub fn alone(&self, i: u16) -> bool {
        self.links[i as usize].is_empty()
    }

    pub fn class(&self, number: u8) -> &Class {
        self.classes.iter().find(|c| c.number == number).unwrap_or(&self.classes[0])
    }

    pub fn ascendancy(&self, id: &str) -> Option<&Ascendancy> {
        self.ascendancies.iter().find(|a| a.id == id)
    }
}

impl Node {
    /// The name without any choice or class.
    pub fn plain_name(&self) -> &'static str {
        self.name
    }

    pub fn radius(&self) -> f32 {
        match self.kind {
            Kind::Small | Kind::Attribute | Kind::Choice => 27.0,
            Kind::Notable | Kind::Jewel => 41.0,
            Kind::Keystone => 58.0,
            Kind::Start => 70.0,
            Kind::AscendancyStart => 46.0,
            Kind::Label => 0.0,
        }
    }
}

/// Passives that somebody wants to take. Numbers are those of the game.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub class: u8,
    /// Such as `Ranger3`, or empty.
    pub ascendancy: String,
    /// Passive and the weapon set it is for: 0 for both.
    pub taken: BTreeMap<u32, u8>,
    /// What was chosen: 1 strength, 2 dexterity, 3 intelligence, or the number of an effect.
    pub choices: BTreeMap<u32, u32>,
}

/// How many points a plan uses.
#[derive(Default, PartialEq, Debug)]
pub struct Points {
    pub used: usize,
    pub of: usize,
    pub ascendancy: usize,
    pub sets: [usize; 2],
}

impl Plan {
    pub fn new(class: u8) -> Plan {
        Plan { class, ..Plan::default() }
    }

    fn start(&self) -> u16 {
        TREE.class(self.class).start
    }

    /// Index of the ascendancy whose nodes are in the middle.
    pub fn inner(&self) -> Option<u8> {
        TREE.ascendancy(&self.ascendancy).map(|a| a.nodes)
    }

    pub fn set_class(&mut self, class: u8) {
        if class != self.class {
            let same_start = TREE.class(class).start == self.start();
            self.set_ascendancy("");
            self.class = class;
            if !same_start {
                self.taken.clear();
                self.choices.clear();
            }
        }
    }

    pub fn set_ascendancy(&mut self, id: &str) {
        let before = self.inner();
        self.ascendancy = id.to_string();
        if before != self.inner() {
            self.taken.retain(|n, _| TREE.index(*n).is_none_or(|i| TREE.node(i).ascendancy.is_none()));
        }
        self.drop_hidden();
    }

    pub fn has(&self, i: u16) -> bool {
        self.taken.contains_key(&TREE.node(i).id)
    }

    /// How many passives of the plan the character has, and those that can be taken next.
    pub fn progress(&self, have: &HashSet<u16>) -> (usize, HashSet<u16>) {
        let all: Vec<u16> = self.taken.keys().filter_map(|id| TREE.index(*id)).collect();
        let begin = |i: u16| i == self.start() || (TREE.node(i).kind == Kind::AscendancyStart && TREE.node(i).ascendancy == self.inner());
        let next = all.iter().copied().filter(|i| !have.contains(i) && TREE.links[*i as usize].iter().any(|k| begin(*k) || have.contains(k)));
        (all.iter().filter(|i| have.contains(i)).count(), next.collect())
    }

    /// Whether a node can be seen with this class, ascendancy and these choices.
    pub fn shows(&self, n: &Node) -> bool {
        let Some(needs) = &n.needs else { return n.ascendancy.is_none() || n.ascendancy == self.inner() };
        (n.ascendancy.is_none() || n.ascendancy == self.inner())
            && (needs.ascendancy.is_empty() || TREE.ascendancy(&self.ascendancy).is_some_and(|a| a.name == needs.ascendancy))
            && needs.nodes.iter().all(|id| self.taken.contains_key(id) && needs.choice.is_none_or(|c| self.choices.get(id) == Some(&c)))
    }

    fn variant(&self, n: &'static Node) -> Option<&'static Variant> {
        if let Some(c) = self.choices.get(&n.id).filter(|_| n.kind != Kind::Attribute) {
            return n.variants.iter().find(|v| v.who == Who::Choice(*c));
        }
        let (class, asc) = (TREE.class(self.class).name, TREE.ascendancy(&self.ascendancy).map(|a| a.name));
        n.variants.iter().find(|v| matches!(v.who, Who::Name(w) if w == class || Some(w) == asc))
    }

    pub fn name(&self, n: &'static Node) -> &'static str {
        match (n.kind, self.choices.get(&n.id)) {
            (Kind::Start, _) => TREE.class(self.class).name,
            (Kind::Attribute, Some(1)) => "Strength",
            (Kind::Attribute, Some(2)) => "Dexterity",
            (Kind::Attribute, Some(3)) => "Intelligence",
            _ => self.variant(n).map_or(n.name, |v| v.name),
        }
    }

    pub fn texts(&self, n: &'static Node) -> Vec<&'static str> {
        match (n.kind, self.choices.get(&n.id)) {
            (Kind::Attribute, Some(1)) => vec!["+5 to Strength"],
            (Kind::Attribute, Some(2)) => vec!["+5 to Dexterity"],
            (Kind::Attribute, Some(3)) => vec!["+5 to Intelligence"],
            _ => self.variant(n).map_or(n.texts, |v| v.texts).split('|').filter(|t| !t.is_empty()).collect(),
        }
    }

    /// The choices of a passive: number, name and whether it is the current one.
    pub fn options(&self, n: &'static Node) -> Vec<(u32, &'static str, bool)> {
        let now = self.choices.get(&n.id).copied();
        if n.kind == Kind::Attribute {
            return vec![(1, "Strength", now == Some(1)), (2, "Dexterity", now == Some(2)), (3, "Intelligence", now == Some(3))];
        }
        let mut list: Vec<_> = n.variants.iter().filter_map(|v| if let Who::Choice(c) = v.who { Some((c, v.name, now == Some(c))) } else { None }).collect();
        // Some only differ in the skill that they grant.
        if list.len() > 1 && list.iter().all(|o| o.1 == list[0].1) {
            for (o, v) in list.iter_mut().zip(n.variants.iter().filter(|v| matches!(v.who, Who::Choice(_)))) {
                o.1 = v.texts.split('|').next_back().map_or(o.1, |t| t.trim_start_matches("Grants Skill: "));
            }
        }
        list
    }

    pub fn choose(&mut self, id: u32, choice: u32) {
        self.choices.insert(id, choice);
        self.drop_hidden();
    }

    /// Taken passives that the given weapon set can walk over, including the starting nodes.
    fn connected(&self, set: u8) -> HashSet<u16> {
        let begin = std::iter::once(self.start());
        let inner = self.inner();
        let begin = begin.chain(TREE.nodes.iter().enumerate().filter(|(_, n)| n.kind == Kind::AscendancyStart && n.ascendancy == inner && inner.is_some()).map(|(i, _)| i as u16));
        let mut seen: HashSet<u16> = begin.collect();
        let mut queue: Vec<u16> = seen.iter().copied().collect();
        while let Some(i) = queue.pop() {
            for &k in &TREE.links[i as usize] {
                if self.taken.get(&TREE.node(k).id).is_some_and(|s| *s == 0 || *s == set) && seen.insert(k) {
                    queue.push(k);
                }
            }
        }
        seen
    }

    /// The nodes that are needed to reach `to`, which is the last one. Empty if it cannot be reached.
    pub fn way(&self, to: u16, set: u8) -> Vec<u16> {
        let target = TREE.node(to);
        if self.has(to) || !self.shows(target) || matches!(target.kind, Kind::Start | Kind::AscendancyStart | Kind::Label) {
            return Vec::new();
        }
        let from = self.connected(set);
        let mut before: HashMap<u16, u16> = HashMap::new();
        // Sorted, so that of two equally long ways it is always the same one.
        let mut queue: VecDeque<u16> = from.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
        while let Some(i) = queue.pop_front() {
            if i == to {
                let mut way = vec![to];
                while let Some(b) = way.last().and_then(|l| before.get(l)).filter(|b| !from.contains(b)) {
                    way.push(*b);
                }
                way.reverse();
                return way;
            }
            for &k in &TREE.links[i as usize] {
                let n = TREE.node(k);
                let passable = !matches!(n.kind, Kind::Start | Kind::AscendancyStart | Kind::Label) && self.shows(n);
                if passable && !from.contains(&k) && !before.contains_key(&k) {
                    before.insert(k, i);
                    queue.push_back(k);
                }
            }
        }
        Vec::new()
    }

    /// What would go if `i` was given back: `i` and everything that only connects through it.
    pub fn loss(&self, i: u16) -> Vec<u16> {
        let id = TREE.node(i).id;
        if !self.taken.contains_key(&id) {
            return Vec::new();
        }
        let mut without = self.clone();
        without.taken.remove(&id);
        let gone = |set: u8| {
            let after = without.connected(set);
            self.connected(set).into_iter().filter(move |k| !after.contains(k)).collect::<HashSet<_>>()
        };
        let (one, two) = (gone(1), gone(2));
        let mut out: Vec<u16> = self
            .taken
            .iter()
            .filter_map(|(n, set)| Some((TREE.index(*n)?, *set)))
            .filter(|(k, set)| match set {
                1 => one.contains(k),
                2 => two.contains(k),
                _ => one.contains(k) || two.contains(k),
            })
            .map(|(k, _)| k)
            .collect();
        if !out.contains(&i) {
            out.push(i);
        }
        out
    }

    /// Takes a passive with the way to it, or gives it back.
    pub fn click(&mut self, i: u16, set: u8) {
        if self.has(i) {
            for k in self.loss(i) {
                let id = TREE.node(k).id;
                self.taken.remove(&id);
                self.choices.remove(&id);
            }
        } else {
            for k in self.way(i, set) {
                let n = TREE.node(k);
                if n.kind == Kind::Choice {
                    // Only one of the choices can be taken.
                    let others: Vec<u16> = TREE.links[k as usize].iter().flat_map(|p| &TREE.links[*p as usize]).copied().filter(|o| TREE.node(*o).kind == Kind::Choice && self.has(*o)).collect();
                    others.into_iter().flat_map(|o| self.loss(o)).collect::<Vec<_>>().iter().for_each(|o| {
                        self.taken.remove(&TREE.node(*o).id);
                    });
                }
                // The points of a weapon set do not work for these.
                let only_both = n.ascendancy.is_some() || matches!(n.kind, Kind::Keystone | Kind::Jewel);
                let old = self.taken.get(&n.id).copied();
                let set = if only_both || old.is_some_and(|o| o != set) { 0 } else { set };
                self.taken.insert(n.id, set);
            }
        }
        self.drop_hidden();
    }

    /// Gives back passives that are no longer there because something else was given back.
    fn drop_hidden(&mut self) {
        loop {
            let gone: Vec<u32> = self.taken.keys().copied().filter(|id| TREE.index(*id).is_some_and(|i| !self.shows(TREE.node(i)))).collect();
            if gone.is_empty() {
                return;
            }
            gone.iter().for_each(|id| {
                self.taken.remove(id);
            });
        }
    }

    pub fn points(&self) -> Points {
        let mut p = Points { of: LEVEL_POINTS + SET_POINTS, ..Points::default() };
        for (id, set) in &self.taken {
            let Some(i) = TREE.index(*id) else { continue };
            let n = TREE.node(i);
            let free = TREE.alone(i) || matches!(n.kind, Kind::Start | Kind::AscendancyStart | Kind::Choice);
            match n.ascendancy {
                Some(_) => p.ascendancy += usize::from(!free),
                None => p.used += usize::from(!free),
            }
            if let 1 | 2 = set {
                p.sets[*set as usize - 1] += 1;
            }
            for t in self.texts(n) {
                if let Some(more) = t.strip_prefix("Grants ").and_then(|t| t.split_once(" Passive Skill Point")).and_then(|(n, _)| n.parse::<usize>().ok()) {
                    p.of += more;
                }
            }
        }
        // The same points are spent once for each weapon set.
        p.used -= p.sets[0].min(p.sets[1]);
        p
    }

    /// Everything the passives give with one weapon set: keystones, and lines with their numbers added up.
    pub fn totals(&self, set: u8) -> (Vec<u16>, Vec<String>) {
        let mut keystones = Vec::new();
        let mut sums: BTreeMap<String, (usize, f64, &'static str)> = BTreeMap::new();
        for (id, s) in &self.taken {
            if *s != 0 && *s != set {
                continue;
            }
            let Some(i) = TREE.index(*id) else { continue };
            let n = TREE.node(i);
            if n.kind == Kind::Keystone {
                keystones.push(i);
                continue;
            }
            for t in self.texts(n) {
                let (key, value) = split_number(t).unwrap_or((t.to_string(), 0.0));
                let e = sums.entry(key).or_insert((0, 0.0, t));
                e.0 += 1;
                e.1 += value;
            }
        }
        let mut lines: Vec<(usize, String)> = sums
            .into_iter()
            .map(|(key, (n, sum, text))| {
                let line = if key.contains('#') { key.replacen('#', &trimmed(sum), 1) } else { text.to_string() };
                (n, if n > 1 && !key.contains('#') { format!("{line} (x{n})") } else { line })
            })
            .collect();
        lines.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        (keystones, lines.into_iter().map(|(_, l)| l).collect())
    }

    /// Strength, dexterity and intelligence from the class and these passives.
    pub fn attributes(&self, set: u8) -> [i32; 3] {
        let mut sum = TREE.class(self.class).attributes;
        for line in self.totals(set).1 {
            let Some((n, what)) = line.strip_prefix('+').and_then(|l| l.split_once(" to ")) else { continue };
            let Ok(n) = n.parse::<i32>() else { continue };
            match what {
                "Strength" => sum[0] += n,
                "Dexterity" => sum[1] += n,
                "Intelligence" => sum[2] += n,
                "all Attributes" => sum.iter_mut().for_each(|s| *s += n),
                _ => {}
            }
        }
        sum
    }

    /// Nodes whose name or text has all the words.
    pub fn find(&self, words: &str) -> Vec<u16> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        if words.iter().all(|w| w.chars().count() < 2) {
            return Vec::new();
        }
        let hit = |n: &'static Node| {
            let text = format!("{} {}", self.name(n), self.texts(n).join(" ")).to_lowercase();
            words.iter().all(|w| text.contains(w))
        };
        let real = |n: &Node| !matches!(n.kind, Kind::Label | Kind::Start | Kind::AscendancyStart | Kind::Attribute);
        TREE.nodes.iter().enumerate().filter(|(_, n)| real(n) && self.shows(n) && hit(n)).map(|(i, _)| i as u16).collect()
    }

    /// The box around everything that is taken, and the start.
    pub fn bounds(&self) -> egui::Rect {
        let mut r = egui::Rect::from_center_size(TREE.node(self.start()).at, Vec2::splat(4200.0));
        for id in self.taken.keys() {
            if let Some(n) = TREE.index(*id).map(|i| TREE.node(i)).filter(|n| n.ascendancy.is_none()) {
                r.extend_with(n.at);
            }
        }
        r
    }
}

/// A line with exactly one number: the line with `#` in its place, and the number.
fn split_number(text: &str) -> Option<(String, f64)> {
    let digits = |c: char| c.is_ascii_digit() || c == '.';
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let len = text[start..].find(|c: char| !digits(c)).unwrap_or(text.len() - start);
    let number = text[start..start + len].trim_end_matches('.');
    let rest = &text[start + number.len()..];
    if rest.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some((format!("{}#{rest}", &text[..start]), number.parse().ok()?))
}

fn trimmed(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_name(name: &str) -> u16 {
        TREE.nodes.iter().position(|n| n.name == name && n.kind != Kind::Label).unwrap() as u16
    }

    #[test]
    fn tree_is_complete() {
        assert_eq!((TREE.classes.len(), TREE.ascendancies.len()), (10, 27));
        assert!(TREE.nodes.len() > 5000 && TREE.edges.len() > 5000);
        assert_eq!(TREE.ascendancy("Witch3b").unwrap().nodes, TREE.ascendancy("Witch3").unwrap().nodes);
        for c in &TREE.classes {
            let n = TREE.node(c.start);
            assert!(n.kind == Kind::Start && !TREE.links[c.start as usize].is_empty(), "{}", c.name);
        }
        // Every ascendancy has a start with connections, and enough to spend points on.
        for (i, a) in TREE.ascendancies.iter().enumerate().filter(|(i, a)| a.nodes as usize == *i) {
            let own: Vec<_> = TREE.nodes.iter().enumerate().filter(|(_, n)| n.ascendancy == Some(i as u8)).collect();
            assert!(own.len() >= 16, "{}", a.name);
            assert_eq!(own.iter().filter(|(_, n)| n.kind == Kind::AscendancyStart).count(), 1, "{}", a.name);
        }
        // Texts are there.
        assert!(TREE.nodes.iter().filter(|n| n.kind == Kind::Notable && n.texts.is_empty() && n.variants.is_empty()).count() < 15);
    }

    #[test]
    fn every_class_reaches_keystones() {
        let far = by_name("Zealot's Oath");
        for c in &TREE.classes {
            let mut p = Plan::new(c.number);
            let way = p.way(far, 0);
            assert!(way.len() > 3 && way.len() < 60, "{} {}", c.name, way.len());
            assert_eq!(way.last(), Some(&far));
            p.click(far, 0);
            assert_eq!(p.taken.len(), way.len());
            assert_eq!(p.points().used, way.len());
            // The first step connects to the start.
            assert!(TREE.links[c.start as usize].contains(&way[0]), "{}", c.name);
            // Giving the first one back takes everything behind it along.
            p.click(way[0], 0);
            assert!(p.taken.is_empty(), "{} {:?}", c.name, p.taken);
        }
    }

    #[test]
    fn progress_in_the_game() {
        // These names were seen in the log of a Sorceress.
        let log = ["spells18", "spells15", "spell_criticals2__", "spell_criticals1", "witch_sorceress_notable1", "intelligence13", "cast_speed10"];
        let have: HashSet<u16> = log.iter().map(|l| TREE.logged(l).unwrap()).collect();
        assert_eq!(have.len(), 7);
        assert_eq!(TREE.node(TREE.logged("witch_sorceress_notable1").unwrap()).name, "Raw Power");
        assert!(TREE.by_log.len() > 5000 && TREE.logged("no such passive").is_none());
        let mut p = Plan::new(1);
        let far = by_name("Zealot's Oath");
        p.click(far, 0);
        let way: Vec<u16> = p.taken.keys().map(|id| TREE.index(*id).unwrap()).collect();
        // At first only a neighbour of the start can be taken, then what follows.
        let (n, next) = p.progress(&HashSet::new());
        assert!(n == 0 && next.len() == 1);
        let (n, after) = p.progress(&next);
        assert!(n == 1 && after.len() == 1 && after.is_disjoint(&next));
        assert_eq!(p.progress(&way.iter().copied().collect()), (way.len(), HashSet::new()));
    }

    #[test]
    fn weapon_sets_share_points() {
        let mut p = Plan::new(2);
        let start = p.start();
        let first = TREE.links[start as usize][0];
        p.click(first, 0);
        let near: Vec<u16> = TREE.links[first as usize].iter().copied().filter(|k| *k != start && !matches!(TREE.node(*k).kind, Kind::Start | Kind::Keystone)).collect();
        p.click(near[0], 1);
        assert_eq!(p.taken[&TREE.node(near[0]).id], 1);
        assert_eq!(p.points(), Points { used: 2, of: 123, ascendancy: 0, sets: [1, 0] });
        // What one set has is not connected for the other, so it becomes common when both need it.
        let next = TREE.links[near[0] as usize].iter().copied().find(|k| *k != first && !p.has(*k) && p.way(*k, 2).len() == 2);
        if let Some(next) = next {
            p.click(next, 2);
            assert_eq!(p.taken[&TREE.node(near[0]).id], 0);
        }
    }

    #[test]
    fn locked_passives_need_their_key() {
        // Oracle sees extra passives once The Unseen Path is taken.
        let unseen = by_name("The Unseen Path");
        let hidden = TREE.nodes.iter().position(|n| n.needs.as_ref().is_some_and(|x| x.ascendancy == "Oracle")).unwrap() as u16;
        let mut p = Plan::new(11);
        assert!(!p.shows(TREE.node(hidden)) && p.way(unseen, 0).is_empty());
        p.set_ascendancy("Druid1");
        p.click(unseen, 0);
        assert!(p.has(unseen) && p.shows(TREE.node(hidden)));
        assert!(p.points().ascendancy > 0 && p.points().used == 0);
        p.click(hidden, 0);
        assert!(p.has(hidden));
        // Without the key they are gone.
        p.click(unseen, 0);
        assert!(!p.has(hidden) && !p.has(unseen));
    }

    #[test]
    fn choices_replace_each_other() {
        let mut p = Plan::new(3);
        p.set_ascendancy("Duelist1");
        let all: Vec<u16> = TREE.nodes.iter().enumerate().filter(|(_, n)| n.kind == Kind::Choice).map(|(i, _)| i as u16).collect();
        assert_eq!(all.len(), 3);
        p.click(all[0], 0);
        let before = p.points().ascendancy;
        assert!(p.has(all[0]));
        p.click(all[1], 0);
        assert!(p.has(all[1]) && !p.has(all[0]));
        assert_eq!(p.points().ascendancy, before);
        // Every option of every passive can be told from the others.
        for n in &TREE.nodes {
            let names: Vec<_> = p.options(n).iter().map(|o| o.1).collect();
            assert!((1..names.len()).all(|i| !names[..i].contains(&names[i])), "{names:?}");
        }
    }

    #[test]
    fn numbers_add_up() {
        assert_eq!(split_number("10% increased Attack Speed"), Some(("#% increased Attack Speed".into(), 10.0)));
        assert_eq!(split_number("Gain 3 Life per 12 Dexterity"), None);
        assert_eq!(split_number("Regenerate 0.5% of maximum Life per second"), Some(("Regenerate #% of maximum Life per second".into(), 0.5)));
        let mut p = Plan::new(2);
        let attribute: Vec<u32> = TREE.nodes.iter().filter(|n| n.kind == Kind::Attribute).take(3).map(|n| n.id).collect();
        for id in &attribute {
            p.taken.insert(*id, 0);
            p.choose(*id, 2);
        }
        assert_eq!(p.totals(0).1, ["+15 to Dexterity"]);
        assert_eq!(p.attributes(0), [7, 30, 7]);
    }
}
