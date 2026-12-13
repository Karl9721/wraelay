//! Regex: puts together search strings for the search box of stash tabs and vendors.
//!
//! What the game understands: text in quotes must be found, `!` at its start means that it
//! must not be found, several quoted parts must all be true, and inside the quotes is a
//! regular expression that looks at one line of the item at a time and ignores case.

use crate::{
    config::Saved,
    hub::{Action, Hub},
    theme::{self, ASH, BONE, CANDLE, EMBER, MOSS, SLATE, icon},
};
use egui::{Align2, ComboBox, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};

/// The search box of the game takes no more than this.
const LIMIT: usize = 250;

/// One line of a modifier, with `#` for numbers.
struct Mod {
    classes: u64,
    /// The values that its number can have, if it has one number.
    span: &'static str,
    text: &'static str,
}

struct Mods {
    classes: Vec<&'static str>,
    list: Vec<Mod>,
}

/// Made by `data/mods.py`. The first two classes are waystones and tablets.
static MODS: LazyLock<Mods> = LazyLock::new(|| {
    let mut lines = include_str!("../assets/mods.tsv").lines();
    let classes = lines.next().unwrap_or_default().split('\t').collect();
    let list = lines.filter_map(|l| {
        let mut f = l.splitn(3, '\t');
        Some(Mod { classes: u64::from_str_radix(f.next()?, 16).ok()?, span: f.next()?, text: f.next()? })
    });
    Mods { classes, list: list.collect() }
});

const WAYSTONES: u64 = 1;
const TABLETS: u64 = 2;

/// Other text on items that a short fragment must not match by accident.
const OTHER_TEXT: &str = "item class: waystones\nitem class: tablet\nrarity: normal\nrarity: magic\nrarity: rare\nrarity: unique\nwaystone (tier #)
monster level: #\nrevives available: #\npack size: +#%\nitem rarity: +#%\nmonster rarity: +#%\nmonster effectiveness: +#%\nwaystone drop chance: +#%
can be used in a map device, allowing you to enter a map. waystones can only be used once\nitem level: #\ncorrupted\nmirrored\nunidentified
requires: level #, # str, # dex, # int\nquality: +#%\nsockets: s s\narmour: #\nevasion rating: #\nenergy shield: #\nblock chance: #%\nspirit: #
physical damage: #-#\nelemental damage: #-#, #-#\ncritical hit chance: #%\nattacks per second: #\nreload time: #\nweapon range: #
place into an allocated jewel socket on the passive skill tree. right click to remove from the socket\nnote: ~price # divine";

#[derive(Clone, Copy, PartialEq)]
enum View {
    Waystones,
    Tablets,
    Gear,
    Saved,
}

/// A chosen modifier.
#[derive(Clone)]
struct Pick {
    avoid: bool,
    min: String,
}

#[derive(Default)]
struct Choice {
    picks: BTreeMap<usize, Pick>,
    /// All wanted modifiers are needed, not just one of them.
    all: bool,
    filter: String,
}

pub struct RegexTool {
    view: View,
    way: Choice,
    tablet: Choice,
    gear: Choice,
    tier: [String; 2],
    /// Least values of the waystone properties in `PROPS`.
    props: [String; 5],
    clean: bool,
    class: Option<usize>,
    /// Normal, magic, rare.
    rarity: [bool; 3],
    level: String,
    sockets: bool,
    name: String,
    own: String,
    fragments: HashMap<usize, Fragment>,
}

const PROPS: [&str; 5] = ["Item Rarity", "Pack Size", "Monster Rarity", "Monster Effectiveness", "Waystone Drop Chance"];

impl Default for RegexTool {
    fn default() -> Self {
        RegexTool {
            view: View::Waystones,
            way: Choice::default(),
            tablet: Choice::default(),
            gear: Choice::default(),
            tier: Default::default(),
            props: Default::default(),
            clean: false,
            class: None,
            rarity: [false; 3],
            level: String::new(),
            sockets: false,
            name: String::new(),
            own: String::new(),
            fragments: HashMap::new(),
        }
    }
}

impl RegexTool {
    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, saved: &mut Vec<Saved>, pins: bool) {
        if pins {
            let text = self.build();
            ui.label(if text.is_empty() { saved.iter().map(|s| format!("{}: {}", s.name, s.code)).collect::<Vec<_>>().join("\n") } else { text });
            return;
        }
        theme::tabs(ui, &mut self.view, &[(View::Waystones, "Waystones"), (View::Tablets, "Tablets"), (View::Gear, "Gear"), (View::Saved, "Saved")]);
        ui.add_space(8.0);
        match self.view {
            View::Saved => return self.saved(ui, hub, saved),
            View::Waystones => self.waystone_fields(ui),
            View::Gear => self.gear_fields(ui),
            View::Tablets => {}
        }
        let classes = self.classes();
        let choice = match self.view {
            View::Waystones => &mut self.way,
            View::Tablets => &mut self.tablet,
            _ => &mut self.gear,
        };
        list(ui, choice, classes);
        self.result(ui, hub, saved);
    }

    /// The modifiers of the chosen view, as a mask of item classes.
    fn classes(&self) -> u64 {
        match (self.view, self.class) {
            (View::Waystones, _) => WAYSTONES,
            (View::Tablets, _) => TABLETS,
            (_, Some(c)) => 1 << c,
            _ => !(WAYSTONES | TABLETS),
        }
    }

    fn waystone_fields(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Tier");
            small_field(ui, &mut self.tier[0], "");
            ui.label("to");
            small_field(ui, &mut self.tier[1], "");
            ui.add_space(14.0);
            ui.checkbox(&mut self.clean, "Not corrupted");
        });
        ui.label(theme::dim("At least this many percent"));
        let mut fields = ["Item Rarity", "Pack Size", "Monster Rarity", "Effectiveness", "Drop Chance"].into_iter().zip(&mut self.props);
        for _ in 0..2 {
            ui.horizontal(|ui| {
                for (name, v) in fields.by_ref().take(3) {
                    ui.label(name);
                    small_field(ui, v, "");
                    ui.add_space(8.0);
                }
            });
        }
        ui.add_space(4.0);
    }

    fn gear_fields(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let names = &MODS.classes;
            let shown = self.class.map_or("Any item class", |c| names[c]);
            ComboBox::from_id_salt("class").width(150.0).height(420.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.class, None, "Any item class");
                for (i, n) in names.iter().enumerate().skip(2) {
                    ui.selectable_value(&mut self.class, Some(i), *n);
                }
            });
            for (n, on) in ["Normal", "Magic", "Rare"].iter().zip(&mut self.rarity) {
                if theme::chip(ui, *on, n).clicked() {
                    *on = !*on;
                }
            }
            if theme::chip(ui, self.sockets, "Has a socket").clicked() {
                self.sockets = !self.sockets;
            }
        });
        ui.horizontal(|ui| {
            ui.label("Item level from");
            small_field(ui, &mut self.level, "");
        });
        ui.add_space(4.0);
    }

    /// The finished string for the current view.
    fn build(&mut self) -> String {
        let mut parts: Vec<String> = Vec::new();
        let least = |text: &str| text.trim().trim_end_matches('%').parse::<u32>().ok().filter(|n| *n > 0);
        let choice = match self.view {
            View::Waystones => {
                let (lo, hi) = (least(&self.tier[0]), least(&self.tier[1]));
                if lo.is_some() || hi.is_some() {
                    let (lo, hi) = (lo.unwrap_or(1), hi.unwrap_or(16));
                    if lo <= hi {
                        parts.push(format!("tier {}\\)", either(&between(lo, hi))));
                    }
                }
                for (name, v) in PROPS.iter().zip(&self.props) {
                    if let Some(n) = least(v) {
                        parts.push(format!("{}: \\+{}", name.to_lowercase(), either(&at_least(n))));
                    }
                }
                if self.clean {
                    parts.push("!corrupted".into());
                }
                &self.way
            }
            View::Tablets => &self.tablet,
            View::Gear => {
                if let Some(c) = self.class {
                    parts.push(format!("class: {}", MODS.classes[c].to_lowercase()));
                }
                let r: Vec<String> = self.rarity.iter().zip(["normal", "magic", "rare"]).filter(|x| *x.0).map(|x| x.1.into()).collect();
                if !r.is_empty() && r.len() < 3 {
                    parts.push(format!("rarity: {}", either(&r)));
                }
                if let Some(n) = least(&self.level) {
                    parts.push(format!("item level: {}", either(&at_least(n))));
                }
                if self.sockets {
                    parts.push("sockets: s".into());
                }
                &self.gear
            }
            View::Saved => return String::new(),
        };
        let classes = self.classes();
        let (mut want, mut avoid) = (Vec::new(), Vec::new());
        for (&i, p) in choice.picks.iter().filter(|(i, _)| MODS.list[**i].classes & classes != 0) {
            let f = self.fragments.entry(i).or_insert_with(|| Fragment::find(i));
            let text = f.with(least(&p.min));
            if p.avoid { &mut avoid } else { &mut want }.push(text);
        }
        if choice.all {
            parts.append(&mut want);
        } else if !want.is_empty() {
            parts.push(want.join("|"));
        }
        if !avoid.is_empty() {
            parts.push(format!("!{}", avoid.join("|")));
        }
        parts.iter().map(|p| format!("\"{p}\"")).collect::<Vec<_>>().join(" ")
    }

    fn result(&mut self, ui: &mut Ui, hub: &mut Hub, saved: &mut Vec<Saved>) {
        ui.add_space(4.0);
        theme::rect(ui.painter(), Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 1.0)), SLATE);
        ui.add_space(8.0);
        let text = self.build();
        let n = text.chars().count();
        ui.horizontal(|ui| {
            let mut shown = text.as_str();
            let edit = egui::TextEdit::singleline(&mut shown)
                .hint_text(RichText::new("Choose something above").color(ASH))
                .desired_width(ui.available_width() - 84.0)
                .margin(egui::Margin::symmetric(9, 5));
            ui.add(edit);
            let color = if n > LIMIT { EMBER } else { ASH };
            ui.label(RichText::new(format!("{n} of {LIMIT}")).color(color)).on_hover_text("The search box of the game takes no more than 250 characters");
        });
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(n > 0, |ui| theme::main_button(ui, "Copy")).inner.clicked() {
                copy(hub, &text);
            }
            theme::field(ui, &mut self.name, "Name", 170.0);
            let ok = n > 0 && !self.name.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new("Save")).on_disabled_hover_text("Type a name first").clicked() {
                put(saved, std::mem::take(&mut self.name), text);
                self.view = View::Saved;
            }
            if ui.button("Clear").clicked() {
                let (view, name) = (self.view, std::mem::take(&mut self.name));
                *self = RegexTool { view, name, fragments: std::mem::take(&mut self.fragments), ..Default::default() };
            }
        });
    }

    fn saved(&mut self, ui: &mut Ui, hub: &mut Hub, saved: &mut Vec<Saved>) {
        let mut remove = None;
        ScrollArea::vertical().auto_shrink(false).max_height(ui.available_height() - 44.0).show(ui, |ui| {
            if saved.is_empty() {
                ui.label(theme::dim("Strings that you save appear here, ready to copy."));
            }
            for (i, s) in saved.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                let p = ui.painter();
                theme::line(p, pos2(r.min.x, r.min.y + 13.0), r.max.x - 120.0, &s.name, theme::medium(16.0), BONE);
                theme::line(p, pos2(r.min.x, r.min.y + 33.0), r.max.x - 120.0, &s.code, theme::body(14.5), ASH);
                let tools = Rect::from_min_max(pos2(r.max.x - 112.0, r.min.y + 8.0), pos2(r.max.x, r.max.y - 10.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(tools).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
                    if theme::icon_button(ui, icon::TRASH, "Delete", false).clicked() {
                        remove = Some(i);
                    }
                    if ui.button("Copy").clicked() {
                        copy(hub, &s.code);
                    }
                });
            }
        });
        if let Some(i) = remove {
            saved.remove(i);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            theme::field(ui, &mut self.name, "Name", 130.0);
            let w = ui.available_width() - 62.0;
            theme::field(ui, &mut self.own, "Your own search string", w);
            let ok = !self.name.trim().is_empty() && !self.own.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new("Add")).clicked() {
                put(saved, std::mem::take(&mut self.name), std::mem::take(&mut self.own));
            }
        });
    }
}

/// Saves a string; one with the same name is replaced.
fn put(saved: &mut Vec<Saved>, name: String, code: String) {
    let new = Saved { name: name.trim().to_string(), code };
    match saved.iter_mut().find(|s| s.name == new.name) {
        Some(s) => *s = new,
        None => saved.push(new),
    }
}

fn copy(hub: &mut Hub, text: &str) {
    hub.act.push(Action::Copy(text.to_string(), "Copied. In the game, click the search box and press Ctrl+V."));
}

fn small_field(ui: &mut Ui, text: &mut String, hint: &str) {
    theme::field(ui, text, hint, 40.0);
}

/// The modifiers with the switches for wanted and avoided.
fn list(ui: &mut Ui, c: &mut Choice, classes: u64) {
    ui.horizontal(|ui| {
        let w = ui.available_width() - 196.0;
        theme::field(ui, &mut c.filter, "Filter modifiers", w);
        ui.label(theme::dim("Wanted"));
        for (all, text) in [(false, "any"), (true, "all")] {
            if theme::chip(ui, c.all == all, text).clicked() {
                c.all = all;
            }
        }
    });
    let words: Vec<String> = c.filter.to_lowercase().split_whitespace().map(String::from).collect();
    let mut rows: Vec<usize> = (0..MODS.list.len())
        .filter(|i| MODS.list[*i].classes & classes != 0)
        .filter(|i| {
            let t = MODS.list[*i].text.to_lowercase();
            c.picks.contains_key(i) || words.iter().all(|w| t.contains(w))
        })
        .collect();
    // What is chosen stays in view.
    rows.sort_by_key(|i| !c.picks.contains_key(i));
    const ROW: f32 = 32.0;
    if rows.is_empty() {
        ui.label(theme::dim("No modifier has these words."));
    }
    theme::rows(ui, ui.available_height() - 88.0, false, ROW, rows.len(), |ui, i| {
        let i = rows[i];
        let m = &MODS.list[i];
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        if resp.contains_pointer() {
            theme::rect(ui.painter(), r, SLATE);
        }
        let state = c.picks.get(&i).map(|p| p.avoid);
        for (k, (avoid, glyph, hint, color)) in [(false, icon::CHECK, "Wanted", MOSS), (true, icon::PROHIBIT, "Avoid", EMBER)].into_iter().enumerate() {
            let hit = Rect::from_center_size(pos2(r.min.x + 16.0 + 30.0 * k as f32, r.center().y), vec2(28.0, 28.0));
            let b = ui.interact(hit, ui.id().with((i, k)), Sense::click());
            theme::name(&b, hint);
            let on = state == Some(avoid);
            ui.painter().text(hit.center(), Align2::CENTER_CENTER, glyph, theme::body(18.0), if on { color } else if b.hovered() { BONE } else { theme::SEAM });
            if b.clicked() {
                if on {
                    c.picks.remove(&i);
                } else {
                    c.picks.entry(i).or_insert(Pick { avoid, min: String::new() }).avoid = avoid;
                }
            }
        }
        let has_min = state.is_some() && m.text.contains('#');
        let end = r.max.x - if has_min { 72.0 } else { 4.0 };
        let color = match state {
            Some(false) => CANDLE,
            Some(true) => EMBER,
            None => BONE,
        };
        let text = if m.span.is_empty() { m.text.to_string() } else { m.text.replacen('#', m.span, 1) };
        theme::line(ui.painter(), pos2(r.min.x + 66.0, r.center().y), end, text, theme::body(15.5), color);
        if has_min && let Some(pick) = c.picks.get_mut(&i) {
            let field = Rect::from_min_size(pos2(r.max.x - 66.0, r.min.y + 3.0), vec2(62.0, 26.0));
            let mut sub = ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(field));
            theme::field(&mut sub, &mut pick.min, "min", 44.0);
        }
    });
}

/// The shortest part of a modifier that no other text on such items has.
#[derive(Clone, Debug, PartialEq)]
struct Fragment {
    text: String,
    /// The first number comes before the text, not after it.
    number_first: bool,
    /// Matches only together with everything from the start of the line.
    whole: Option<&'static str>,
}

impl Fragment {
    fn find(index: usize) -> Fragment {
        let me = &MODS.list[index];
        // Waystones, tablets and everything else never lie in the same list.
        let family = [WAYSTONES, TABLETS, !(WAYSTONES | TABLETS)].into_iter().filter(|f| f & me.classes != 0).fold(0, |a, b| a | b);
        let others: Vec<String> = MODS
            .list
            .iter()
            .enumerate()
            .filter(|(i, m)| *i != index && m.classes & family != 0)
            .map(|(_, m)| m.text.to_lowercase())
            .chain(OTHER_TEXT.lines().map(String::from))
            .collect();
        let text = me.text.to_lowercase();
        let mut best: Option<(usize, Fragment)> = None;
        for (n, piece) in text.split('#').enumerate() {
            let last = n == text.matches('#').count();
            let at: Vec<usize> = piece.char_indices().map(|c| c.0).chain([piece.len()]).collect();
            for a in 0..at.len() {
                for b in a + 7..at.len() {
                    let part = &piece[at[a]..at[b]];
                    if part.starts_with(' ') || part.ends_with(' ') || part.contains(|c: char| !(c.is_alphanumeric() || " %',:-".contains(c))) {
                        continue;
                    }
                    // Whole words are easier to read and do not match the name of an item by chance.
                    let mid_word = |i: usize| piece[..at[i]].ends_with(char::is_alphanumeric) && piece[at[i]..].starts_with(char::is_alphanumeric);
                    let mut cost = b - a + if mid_word(a) { 5 } else { 0 } + if mid_word(b) { 1 } else { 0 } + if part.contains(' ') { 0 } else { 3 };
                    let end = last && b + 1 == at.len();
                    let unique = !others.iter().any(|o| o.contains(part));
                    let unique_at_end = !unique && end && !others.iter().any(|o| o.ends_with(part));
                    if !unique && !unique_at_end {
                        continue;
                    }
                    cost += usize::from(unique_at_end);
                    if best.as_ref().is_none_or(|(c, _)| cost < *c) {
                        let text = if unique { part.to_string() } else { format!("{part}$") };
                        best = Some((cost, Fragment { text, number_first: n > 0, whole: None }));
                    }
                }
            }
        }
        best.map_or(Fragment { text: String::new(), number_first: false, whole: Some(me.text) }, |b| b.1)
    }

    /// The expression, with a least value for the number if there is one.
    fn with(&self, least: Option<u32>) -> String {
        if let Some(whole) = self.whole {
            let mut out = String::from("^");
            for (n, piece) in whole.to_lowercase().split('#').enumerate() {
                if n == 1 {
                    out += &least.map_or("\\d+".into(), |v| either(&at_least(v)));
                } else if n > 1 {
                    out += "\\d+";
                }
                for c in piece.chars() {
                    if "\\.+*?()[]{}|^$".contains(c) {
                        out.push('\\');
                    }
                    out.push(c);
                }
            }
            return out + "$";
        }
        match least {
            None => self.text.clone(),
            Some(n) if self.number_first => format!("{}.*{}", either(&at_least(n)), self.text),
            Some(n) => format!("{}.*{}", self.text, either(&at_least(n))),
        }
    }
}

fn either(all: &[String]) -> String {
    if let [one] = all { one.clone() } else { format!("({})", all.join("|")) }
}

/// Expressions that together match the whole numbers from `lo` to `hi`.
fn between(mut lo: u32, hi: u32) -> Vec<String> {
    let mut out = Vec::new();
    while lo <= hi {
        // Take the largest block of numbers that differ only in their last digits.
        let (mut size, mut zeros) = (1, 0);
        while lo > 0 && lo.is_multiple_of(size * 10) && lo + size * 10 - 1 <= hi {
            (size, zeros) = (size * 10, zeros + 1);
        }
        let first = lo / size % 10;
        let mut last = first;
        while last < 9 && lo + (last + 1 - first) * size + size - 1 <= hi {
            last += 1;
        }
        let head = match lo / size / 10 {
            0 => String::new(),
            h => h.to_string(),
        };
        let digit = match last - first {
            0 => first.to_string(),
            1 => format!("[{first}{last}]"),
            9 => "\\d".into(),
            _ => format!("[{first}-{last}]"),
        };
        out.push(format!("{head}{digit}{}", "\\d".repeat(zeros)));
        lo += (last + 1 - first) * size;
    }
    out
}

/// Expressions that match `n` and everything above it.
fn at_least(n: u32) -> Vec<String> {
    let digits = n.max(1).ilog10() + 1;
    let mut out = between(n, 10u32.pow(digits) - 1);
    out.push("\\d".repeat(digits as usize + 1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Just enough of a matcher for the expressions that this file makes for numbers.
    fn matches(exp: &str, text: &str) -> bool {
        let (mut e, mut t) = (exp.chars().peekable(), text.chars());
        while let Some(c) = e.next() {
            let Some(x) = t.next() else { return false };
            let ok = match c {
                '\\' => e.next() == Some('d') && x.is_ascii_digit(),
                '[' => {
                    let set: Vec<char> = e.by_ref().take_while(|c| *c != ']').collect();
                    if let [a, '-', b] = set[..] { (a..=b).contains(&x) } else { set.contains(&x) }
                }
                c => c == x,
            };
            if !ok {
                return false;
            }
        }
        t.next().is_none()
    }

    #[test]
    fn numbers() {
        assert_eq!(at_least(80).join("|"), r"[89]\d|\d\d\d");
        assert_eq!(at_least(55).join("|"), r"5[5-9]|[6-9]\d|\d\d\d");
        assert_eq!(at_least(5).join("|"), r"[5-9]|\d\d");
        assert_eq!(between(11, 16).join("|"), "1[1-6]");
        assert_eq!(between(8, 15).join("|"), "[89]|1[0-5]");
        for lo in (1..130).step_by(3) {
            for hi in (lo..260).step_by(7) {
                let all = between(lo, hi);
                for n in 0..300 {
                    let hits = all.iter().filter(|e| matches(e, &n.to_string())).count();
                    assert_eq!(hits, usize::from((lo..=hi).contains(&n)), "{n} in {lo} to {hi}: {all:?}");
                }
            }
        }
    }

    #[test]
    fn fragments_match_only_their_own_modifier() {
        let texts: Vec<String> = MODS.list.iter().map(|m| m.text.to_lowercase()).collect();
        let (mut whole, mut length) = (Vec::new(), 0);
        for (i, m) in MODS.list.iter().enumerate() {
            let f = Fragment::find(i);
            if f.whole.is_some() {
                whole.push(m.text);
                continue;
            }
            length += f.text.len();
            let (part, at_end) = match f.text.strip_suffix('$') {
                Some(p) => (p, true),
                None => (f.text.as_str(), false),
            };
            for (j, t) in texts.iter().enumerate() {
                let same_kind = (m.classes & 3) & (MODS.list[j].classes & 3) != 0 || (m.classes > 3 && MODS.list[j].classes > 3);
                let hit = if at_end { t.ends_with(part) } else { t.contains(part) };
                assert!(hit == (i == j) || !same_kind, "{part:?} of {:?} also finds {t:?}", m.text);
            }
        }
        println!("{} need the whole line, average length {}", whole.len(), length / (MODS.list.len() - whole.len()));
        for i in (0..MODS.list.len()).step_by(17) {
            println!("{:60} {}", MODS.list[i].text, Fragment::find(i).with(Some(20)));
        }
        assert!(whole.len() < 50);
    }

    #[test]
    fn builds_a_string() {
        let mut r = RegexTool::default();
        let find = |t: &str| MODS.list.iter().position(|m| m.text == t).unwrap();
        r.tier = ["15".into(), "16".into()];
        r.props[1] = "20".into();
        r.way.picks.insert(find("Monsters have #% chance to Poison on Hit"), Pick { avoid: true, min: String::new() });
        r.way.picks.insert(find("#% increased Monster Damage"), Pick { avoid: true, min: "20".into() });
        let s = r.build();
        println!("{s}");
        assert!(s.starts_with(r#""tier 1[56]\)" "pack size: \+([2-9]\d|\d\d\d)" "!"#), "{s}");
        r.view = View::Gear;
        r.class = MODS.classes.iter().position(|c| *c == "Boots");
        r.rarity = [false, true, true];
        r.gear.picks.insert(find("#% increased Movement Speed"), Pick { avoid: false, min: "30".into() });
        let s = r.build();
        println!("{s}");
        assert!(s.starts_with(r#""class: boots" "rarity: (magic|rare)" "([3-9]\d|\d\d\d).*"#), "{s}");
    }
}
