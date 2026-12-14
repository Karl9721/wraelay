//! Reads the text that the game puts in the clipboard when an item is copied (Ctrl+C, or
//! Ctrl+Alt+C with modifier names and tiers).

use crate::poe2db::{Kind, template};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
    Implicit,
    Explicit,
    Rune,
    Enchant,
    Crafted,
    Fractured,
    Desecrated,
    Skill,
}

impl Origin {
    /// Group name in the statistics list of the trade site.
    pub fn trade_group(self) -> &'static str {
        match self {
            Origin::Implicit => "implicit",
            Origin::Explicit => "explicit",
            Origin::Rune => "rune",
            Origin::Enchant => "enchant",
            Origin::Crafted => "crafted",
            Origin::Fractured => "fractured",
            Origin::Desecrated => "desecrated",
            Origin::Skill => "skill",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mod {
    pub text: String,
    pub origin: Origin,
    /// `Prefix`, `Suffix` or empty, only known from an advanced copy.
    pub side: String,
    pub name: String,
    pub tier: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    pub class: String,
    pub rarity: String,
    pub name: String,
    pub base: String,
    /// Name and value of the lines above the modifiers, such as `Energy Shield` and `212`.
    pub props: Vec<(String, String)>,
    pub requires: String,
    pub level: Option<u32>,
    pub sockets: usize,
    pub mods: Vec<Mod>,
    /// `Corrupted`, `Mirrored` and similar.
    pub marks: Vec<String>,
    pub unidentified: bool,
    /// Number of prefixes and suffixes, only known from an advanced copy.
    pub affixes: Option<(usize, usize)>,
}

const MARKS: &[&str] = &["Corrupted", "Twice Corrupted", "Mirrored", "Split", "Sanctified", "Unmodifiable", "Hinekora's Lock"];

/// True if the text looks like a copied item. Cheap enough for every clipboard change.
pub fn is_item(text: &str) -> bool {
    let mut l = text.lines().map(str::trim);
    let first = l.next().unwrap_or_default();
    (first.starts_with("Item Class: ") && l.next().is_some_and(|s| s.starts_with("Rarity: "))) || first.starts_with("Rarity: ")
}

pub fn parse(text: &str) -> Option<Item> {
    if !is_item(text) {
        return None;
    }
    let text = text.replace("\r\n", "\n");
    let mut sections = text.split("--------").map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>());
    let mut it = Item::default();
    // One modifier can have several lines, but always one line like this above them.
    let heads = || text.lines().map(str::trim).filter(|l| l.starts_with('{'));
    let of = |side: &str| heads().filter(|l| l.split('"').next().unwrap_or_default().contains(side)).count();
    it.affixes = heads().next().map(|_| (of("Prefix Modifier"), of("Suffix Modifier")));
    let mut names = Vec::new();
    for l in sections.next()? {
        if let Some(v) = l.strip_prefix("Item Class: ") {
            it.class = v.into();
        } else if let Some(v) = l.strip_prefix("Rarity: ") {
            it.rarity = v.into();
        } else if !l.starts_with("You cannot use this item") {
            names.push(l.to_string());
        }
    }
    it.name = names.first()?.clone();
    it.base = names.get(1).cloned().unwrap_or_default();
    if it.base.is_empty() {
        it.base = it.name.clone();
    }

    let rest: Vec<Vec<&str>> = sections.filter(|s| !s.is_empty()).collect();
    // Where the modifiers begin: after the item level, or after the last line of the
    // `Name: value` kind for items without one.
    let level_at = rest.iter().position(|s| s[0].starts_with("Item Level:"));
    let is_prop = |l: &str| {
        l.split_once(':').is_some_and(|(k, _)| k.len() < 40 && !k.contains(['%', '+', '{', '"']) && !k.chars().any(|c| c.is_ascii_digit()) && !k.starts_with("Grants Skill"))
    };
    let mut explicit_seen = false;
    for (i, s) in rest.iter().enumerate() {
        if s[0] == "Unidentified" {
            it.unidentified = true;
            continue;
        }
        if s.len() == 1 && MARKS.contains(&s[0]) {
            it.marks.push(s[0].into());
            continue;
        }
        if s[0] == "Requirements:" {
            it.requires = s[1..].iter().map(|l| l.replace(" (unmet)", "").replace(" (augmented)", "")).collect::<Vec<_>>().join(", ");
            continue;
        }
        if let Some(r) = s[0].strip_prefix("Requires: ").or_else(|| s[0].strip_prefix("Requires ")) {
            it.requires = r.replace(" (unmet)", "").replace(" (augmented)", "");
            continue;
        }
        if let Some(v) = s[0].strip_prefix("Sockets:") {
            it.sockets = v.split_whitespace().count();
            continue;
        }
        if Some(i) == level_at {
            it.level = s[0].rsplit(' ').next().and_then(|n| n.parse().ok());
            continue;
        }
        let before_mods = level_at.map_or(!explicit_seen, |l| i < l);
        if before_mods && s.iter().any(|l| is_prop(l)) {
            for l in s {
                match l.split_once(':') {
                    Some((k, v)) if is_prop(l) => it.props.push((k.trim().into(), v.replace("(augmented)", "").trim().into())),
                    _ => it.props.push((l.to_string(), String::new())),
                }
            }
            continue;
        }
        if level_at.is_some_and(|l| i < l) {
            continue;
        }
        explicit_seen |= read_mods(s, &mut it.mods);
    }
    Some(it)
}

/// Reads one section as modifiers. Returns false if it is something else (flavour, help text).
fn read_mods(lines: &[&str], out: &mut Vec<Mod>) -> bool {
    let advanced = lines.iter().any(|l| l.starts_with('{'));
    let mut head: Option<(Origin, String, String, Option<u32>)> = None;
    let before = out.len();
    let tail = [
        ("(implicit)", Origin::Implicit),
        ("(rune)", Origin::Rune),
        ("(augment)", Origin::Rune),
        ("(enchant)", Origin::Enchant),
        ("(crafted)", Origin::Crafted),
        ("(fractured)", Origin::Fractured),
        ("(desecrated)", Origin::Desecrated),
    ];
    let mut marked = false;
    let mut found = Vec::new();
    for l in lines {
        if l.starts_with('{') {
            head = Some(read_head(l));
            continue;
        }
        // Explanations in an advanced copy stand in parentheses.
        if l.starts_with('(') && l.ends_with(')') && advanced {
            continue;
        }
        let mut text = l.to_string();
        let mut origin = None;
        for (t, o) in tail {
            if let Some(s) = text.strip_suffix(t) {
                text = s.trim().to_string();
                origin = Some(o);
                marked = true;
            }
        }
        if text.starts_with("Grants Skill:") {
            origin = Some(Origin::Skill);
            marked = true;
        }
        let (o, side, name, tier) = head.clone().unwrap_or((Origin::Explicit, String::new(), String::new(), None));
        found.push(Mod { text: text.replace(" — Unscalable Value", ""), origin: origin.unwrap_or(o), side, name, tier });
    }
    // Flavour text and usage hints have no numbers and come without any marks.
    let looks_like_mods = marked || advanced || found.iter().any(|m| m.text.chars().any(|c| c.is_ascii_digit()));
    let prose = found.iter().all(|m| m.text.starts_with('"') || m.text.starts_with("Right click") || m.text.starts_with("Place into") || m.text.starts_with("Shift click"));
    if prose || (!looks_like_mods && before > 0) {
        return false;
    }
    if !looks_like_mods && found.iter().all(|m| !KNOWN_WORDS.iter().any(|w| m.text.contains(w))) {
        return false;
    }
    out.extend(found);
    true
}

/// Words that appear in modifiers without numbers.
const KNOWN_WORDS: &[&str] = &["Damage", "Skill", "Enem", "Life", "Mana", "Hit", "Cannot", "cannot", "You ", "Your ", "Charge", "Flask", "Minion", "Rune", "Monsters ", "Players ", "Area "];

/// `{ Prefix Modifier "Tyrannical" (Tier: 1) — Damage, Physical }`
fn read_head(l: &str) -> (Origin, String, String, Option<u32>) {
    let origin = [
        ("Implicit", Origin::Implicit),
        ("Crafted", Origin::Crafted),
        ("Fractured", Origin::Fractured),
        ("Desecrated", Origin::Desecrated),
        ("Enchant", Origin::Enchant),
        ("Rune", Origin::Rune),
        ("Augment", Origin::Rune),
    ]
    .into_iter()
    .find(|(w, _)| l.split('"').next().unwrap_or_default().contains(w))
    .map_or(Origin::Explicit, |x| x.1);
    let side = ["Prefix", "Suffix"].into_iter().find(|w| l.contains(w)).unwrap_or_default().to_string();
    let name = l.split('"').nth(1).unwrap_or_default().to_string();
    let tier = l.split("Tier: ").nth(1).and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
    (origin, side, name, tier)
}

/// All numbers of a text, without the ranges that an advanced copy adds: `178(170-179)%`.
pub fn numbers(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    let mut prev = ' ';
    for c in text.chars().chain(" ".chars()) {
        if c == '(' {
            depth += 1;
        }
        if depth == 0 && (c.is_ascii_digit() || (c == '.' && !cur.is_empty()) || (c == '-' && cur.is_empty() && !prev.is_ascii_alphanumeric() && prev != ')')) {
            cur.push(c);
        } else if !cur.is_empty() {
            out.extend(cur.trim_end_matches('.').parse::<f64>().ok());
            cur.clear();
        }
        if c == ')' && depth > 0 {
            depth -= 1;
        }
        prev = c;
    }
    out
}

impl Mod {
    /// The text as the trade site writes it: `#% increased Physical Damage`.
    pub fn key(&self) -> String {
        key(&self.text)
    }

    /// The text without the ranges of an advanced copy.
    pub fn short(&self) -> String {
        strip_ranges(&self.text)
    }

    /// How high the numbers are between the lowest and the highest that this tier can have, from
    /// 0 to 1. Only an advanced copy says it: `178(170-179)%`.
    pub fn roll(&self) -> Option<f64> {
        let parts: Vec<f64> = self
            .text
            .match_indices('(')
            .filter_map(|(i, _)| {
                let (a, b) = range(self.text[i + 1..].split(')').next()?)?;
                let own = self.text[..i].rsplit(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | '-')).next()?.parse::<f64>().ok()?;
                // Catalysts can lift a number above its range.
                (a != b).then(|| ((own - a.min(b)) / (a - b).abs()).clamp(0.0, 1.0))
            })
            .collect();
        (!parts.is_empty()).then(|| parts.iter().sum::<f64>() / parts.len() as f64)
    }

    pub fn value(&self) -> Option<f64> {
        let n = numbers(&self.text);
        // `Adds 10 to 20 Damage` is searched by its average.
        match n.as_slice() {
            [] => None,
            [a, b] if self.text.starts_with("Adds") => Some((a + b) / 2.0),
            [a, ..] => Some(*a),
        }
    }
}

/// `170-179`, `-20--10` or `1.5–2`.
fn range(text: &str) -> Option<(f64, f64)> {
    let (at, dash) = text.char_indices().skip(1).find(|(_, c)| matches!(c, '-' | '–'))?;
    Some((text[..at].parse().ok()?, text[at + dash.len_utf8()..].parse().ok()?))
}

/// Removes `(170-179)` after a number.
fn strip_ranges(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('(') {
        let after_digit = rest[..i].ends_with(|c: char| c.is_ascii_digit());
        let end = rest[i..].find(')').map(|e| i + e + 1);
        match end {
            Some(e) if after_digit && rest[i + 1..e - 1].chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '.' | '–')) => {
                out.push_str(&rest[..i]);
                rest = &rest[e..];
            }
            _ => {
                out.push_str(&rest[..=i]);
                rest = &rest[i + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn key(text: &str) -> String {
    template(&strip_ranges(text).replace("+-", "-")).replace("-#", "#").replace('\n', " ").split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Item {
    pub fn kind(&self) -> Kind {
        match self.rarity.as_str() {
            "Magic" => Kind::Magic,
            "Rare" => Kind::Rare,
            "Unique" => Kind::Unique,
            "Currency" => Kind::Currency,
            "Gem" => Kind::Gem,
            "Quest" => Kind::Quest,
            _ => Kind::Normal,
        }
    }

    pub fn prop(&self, name: &str) -> Option<&str> {
        self.props.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    /// How many prefixes and suffixes still fit on it. `None` if that is not known, or if nothing
    /// can be added any more.
    pub fn free(&self) -> Option<(usize, usize)> {
        let (p, s) = self.affixes?;
        let most = match (self.rarity.as_str(), self.class.as_str()) {
            (_, "Waystones" | "Tablet" | "Tablets") => return None,
            ("Magic", _) => 1,
            ("Rare", "Jewels") => 2,
            ("Rare", _) => 3,
            _ => return None,
        };
        let closed = self.unidentified || self.marks.iter().any(|m| !matches!(m.as_str(), "Split" | "Hinekora's Lock"));
        // `+1 Prefix Modifier allowed` changes the limits.
        let other = p > most || s > most || self.mods.iter().any(|m| m.text.contains("Modifier allowed") || m.text.contains("Modifiers allowed"));
        (!closed && !other).then(|| (most - p, most - s))
    }

    /// Damage per second as (physical, elemental, chaos), from the lines the game prints.
    pub fn dps(&self) -> Option<(f64, f64, f64)> {
        let aps = numbers(self.prop("Attacks per Second")?).first().copied()?;
        // `10-20, 5-60` holds several ranges.
        let avg = |v: &str| -> f64 {
            v.split(',')
                .map(|r| {
                    let n: Vec<f64> = r.split(['-', '–']).filter_map(|x| numbers(x).first().copied()).collect();
                    n.iter().sum::<f64>() / n.len().max(1) as f64
                })
                .sum()
        };
        let mut d = (0.0, 0.0, 0.0);
        for (k, v) in &self.props {
            match k.as_str() {
                "Physical Damage" => d.0 += avg(v),
                "Elemental Damage" | "Fire Damage" | "Cold Damage" | "Lightning Damage" => d.1 += avg(v),
                "Chaos Damage" => d.2 += avg(v),
                _ => {}
            }
        }
        (d.0 + d.1 + d.2 > 0.0).then_some((d.0 * aps, d.1 * aps, d.2 * aps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOW: &str = "Item Class: Bows\r\nRarity: Rare\r\nDusk Thirst\r\nAdvanced Dualstring Bow\r\n--------\r\nQuality: +20% (augmented)\r\nPhysical Damage: 58-109 (augmented)\r\nLightning Damage: 5-95 (lightning)\r\nCritical Hit Chance: 5.00%\r\nAttacks per Second: 1.38 (augmented)\r\n--------\r\nRequires: Level 78, 212 (unmet) Dex\r\n--------\r\nSockets: S S \r\n--------\r\nItem Level: 82\r\n--------\r\n18% increased Physical Damage (rune)\r\n--------\r\n20% chance to Chain an additional time (implicit)\r\n--------\r\nAdds 5 to 95 Lightning Damage\r\n+2 to Level of all Projectile Skills\r\n-10% to Cold Resistance\r\n--------\r\nCorrupted\r\n";

    #[test]
    fn rare_weapon() {
        let i = parse(BOW).unwrap();
        assert_eq!((i.class.as_str(), i.name.as_str(), i.base.as_str()), ("Bows", "Dusk Thirst", "Advanced Dualstring Bow"));
        assert_eq!((i.level, i.sockets), (Some(82), 2));
        assert_eq!(i.requires, "Level 78, 212 Dex");
        assert_eq!(i.marks, ["Corrupted"]);
        let o: Vec<_> = i.mods.iter().map(|m| (m.origin, m.key(), m.value())).collect();
        assert_eq!(o[0], (Origin::Rune, "#% increased Physical Damage".into(), Some(18.0)));
        assert_eq!(o[1].0, Origin::Implicit);
        assert_eq!(o[2], (Origin::Explicit, "Adds # to # Lightning Damage".into(), Some(50.0)));
        assert_eq!(o[3], (Origin::Explicit, "# to Level of all Projectile Skills".into(), Some(2.0)));
        assert_eq!(o[4], (Origin::Explicit, "#% to Cold Resistance".into(), Some(-10.0)));
        let d = i.dps().unwrap();
        assert!((d.0 - 83.5 * 1.38).abs() < 0.01 && (d.1 - 50.0 * 1.38).abs() < 0.01 && d.2 == 0.0, "{d:?}");
    }

    #[test]
    fn advanced_copy() {
        let t = "Item Class: Belts\nRarity: Unique\nHeadhunter\nHeavy Belt\n--------\nRequires: Level 50\n--------\nItem Level: 80\n--------\n{ Implicit Modifier — Charm }\nHas 2(1-3) Charm Slots\n--------\n{ Unique Modifier — Life }\n+54(40-60) to maximum Life\n{ Prefix Modifier \"Tyrannical\" (Tier: 1) — Damage, Physical, Attack }\n178(170-179)% increased Physical Damage\n(Physical damage is reduced by armour)\n--------\n\"A man's soul rules from a cavern of bone\"\n- Lavianga\n";
        let i = parse(t).unwrap();
        assert_eq!(i.kind(), Kind::Unique);
        assert_eq!(i.mods.len(), 3);
        assert_eq!((i.mods[0].origin, i.mods[0].short()), (Origin::Implicit, "Has 2 Charm Slots".into()));
        assert_eq!((i.mods[1].key(), i.mods[1].value()), ("# to maximum Life".into(), Some(54.0)));
        assert_eq!((i.mods[2].side.as_str(), i.mods[2].name.as_str(), i.mods[2].tier), ("Prefix", "Tyrannical", Some(1)));
        assert_eq!(i.mods[2].short(), "178% increased Physical Damage");
    }

    #[test]
    fn rolls() {
        let roll = |text: &str| Mod { text: text.into(), origin: Origin::Explicit, side: String::new(), name: String::new(), tier: None }.roll().map(|r| (r * 100.0).round());
        assert_eq!(roll("178(170-179)% increased Physical Damage"), Some(89.0));
        assert_eq!(roll("Adds 10(8-12) to 25(18-25) Fire Damage"), Some(75.0));
        assert_eq!(roll("-12(-20--10)% to Fire Resistance"), Some(80.0));
        assert_eq!(roll("9(12-8)% reduced Attribute Requirements"), Some(25.0));
        assert_eq!(roll("Regenerate 1.75(1.5–2) Life per second"), Some(50.0));
        assert_eq!((roll("+45(30-40) to Spirit"), roll("+20(20-30)% to Cold Resistance")), (Some(100.0), Some(0.0)));
        assert_eq!([roll("+2(2-2) to Level"), roll("+54 to maximum Life"), roll("Something (like this)"), roll("(1-2)")], [None; 4]);
    }

    #[test]
    fn free_places() {
        let ring = |rarity: &str, class: &str, mods: &str, end: &str| parse(&format!("Item Class: {class}\nRarity: {rarity}\nDoom Loop\nGold Ring\n--------\nItem Level: 80\n--------\n{{ Implicit Modifier }}\n8(6-15)% increased Rarity of Items found (implicit)\n--------\n{mods}\n{end}")).unwrap().free();
        let hybrid = "{ Prefix Modifier \"Squire's\" (Tier: 8) — Damage }\n20(15-24)% increased Physical Damage\n+20(16-20) to Accuracy Rating\n{ Fractured Suffix Modifier \"of Prefix Modifier\" (Tier: 2) }\n+30(26-30)% to Fire Resistance";
        assert_eq!(ring("Rare", "Rings", hybrid, ""), Some((2, 2)));
        assert_eq!(ring("Rare", "Jewels", hybrid, ""), Some((1, 1)));
        assert_eq!(ring("Magic", "Rings", hybrid, ""), Some((0, 0)));
        assert_eq!(ring("Rare", "Rings", hybrid, "--------\nSplit"), Some((2, 2)));
        assert_eq!([ring("Rare", "Rings", hybrid, "--------\nCorrupted"), ring("Unique", "Rings", hybrid, ""), ring("Rare", "Waystones", hybrid, "")], [None; 3]);
        assert_eq!(parse(BOW).unwrap().free(), None);
    }

    #[test]
    fn currency_and_noise() {
        let t = "Item Class: Stackable Currency\nRarity: Currency\nChaos Orb\n--------\nStack Size: 12/20\n--------\nRemoves a random modifier and augments a Rare item with a new random modifier\n--------\nRight click this item then left click a rare item to apply it.\n";
        let i = parse(t).unwrap();
        assert_eq!((i.name.as_str(), i.kind(), i.prop("Stack Size")), ("Chaos Orb", Kind::Currency, Some("12/20")));
        assert!(i.mods.is_empty(), "{:?}", i.mods);
        assert!(parse("hello\nworld").is_none() && parse("").is_none());
        assert!(!is_item("Item Class is a nice word"));
    }

    #[test]
    fn waystone() {
        let t = "Item Class: Waystones\nRarity: Rare\nHollow Journey\nWaystone (Tier 15)\n--------\nRevives Available: 2\nItem Rarity: +20% (augmented)\n--------\nItem Level: 79\n--------\nMonsters are Armoured\nArea has patches of Chilled Ground\n--------\nCan be used in a Map Device, allowing you to enter a Map. Waystones can only be used once.\n";
        let i = parse(t).unwrap();
        assert_eq!(i.mods.iter().map(Mod::key).collect::<Vec<_>>(), ["Monsters are Armoured", "Area has patches of Chilled Ground"]);
        let i = parse(&t.replace("Monsters are Armoured", "24% increased Monster Damage\n-9% maximum Player Resistances")).unwrap();
        assert_eq!(i.mods.len(), 3);
    }

    #[test]
    fn number_reading() {
        assert_eq!(numbers("Adds 10 to 20.5 Damage"), [10.0, 20.5]);
        assert_eq!(numbers("178(170-179)% x"), [178.0]);
        assert_eq!(numbers("-15% to y"), [-15.0]);
        assert_eq!(numbers("none"), Vec::<f64>::new());
    }
}
