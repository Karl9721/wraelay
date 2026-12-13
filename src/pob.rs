//! Path of Building codes: reading a shared build, and writing one with a tree from here.
//! A code is the XML file of a build, packed with zlib and written as base64.

use crate::{
    net,
    tree::{Plan, TREE},
};
use base64::{Engine, alphabet, engine::DecodePaddingMode, engine::general_purpose::GeneralPurposeConfig};
use roxmltree::{Document, Node};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Read, Write},
};

/// The version of the passive tree that codes from here are for.
const TREE_VERSION: &str = "1_0";
/// A build is far smaller than this. More would only be meant to fill the memory.
const LARGEST: u64 = 12 << 20;

const URL_SAFE: base64::engine::GeneralPurpose =
    base64::engine::GeneralPurpose::new(&alphabet::URL_SAFE, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent));

#[derive(Debug, PartialEq)]
pub enum Source {
    Code(String),
    /// Address of the plain code behind a link to one of the websites that share builds.
    Link(String),
}

/// Websites that share builds: start of the address, and the address of the code for the rest of it.
const SITES: &[(&str, &str, &str)] = &[
    ("maxroll.gg/poe2/pob/", "https://maxroll.gg/poe2/api/pob/", ""),
    ("pob.codes/b/", "https://api.pob.codes/", "/raw"),
    ("pobb.in/", "https://pobb.in/pob/", ""),
    ("poe.ninja/poe2/pob/", "https://poe.ninja/poe2/pob/raw/", ""),
    ("poe2.ninja/pob/", "https://poe.ninja/poe2/pob/raw/", ""),
    ("poe2db.tw/pob/", "https://poe2db.tw/pob/", "/raw"),
    ("poe2db.tw/us/pob/", "https://poe2db.tw/pob/", "/raw"),
    ("pastebin.com/", "https://pastebin.com/raw/", ""),
    ("rentry.co/", "https://rentry.co/paste/", "/raw"),
];

/// Understands a code or a link. `None` for any other text.
pub fn source(text: &str) -> Option<Source> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")) {
        let rest = rest.strip_prefix("www.").unwrap_or(rest);
        let (start, raw, end) = SITES.iter().find(|(s, ..)| rest.starts_with(s))?;
        let id = rest[start.len()..].split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
        let fine = !id.is_empty() && id.len() < 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_/".contains(c));
        return fine.then(|| Source::Link(format!("{raw}{id}{end}")));
    }
    // Packed XML always starts like this.
    let code: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let packed = code.len() > 200 && (code.starts_with("eN") || code.starts_with("eJ") || code.starts_with("eA"));
    let fine = packed && code.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_+/=".contains(&b));
    fine.then_some(Source::Code(code))
}

/// Downloads the code behind a link.
pub fn fetch(raw: &str) -> Result<String, String> {
    let text = net::get_text(raw, net::DAY)?;
    match source(&text) {
        Some(Source::Code(c)) => parse(&c).map(|_| c),
        _ => Err("There is no build behind this link.".into()),
    }
}

/// The XML inside a code.
fn unpack(code: &str) -> Result<String, String> {
    let bad = "This is not a complete Path of Building code.";
    let code: String = code.chars().filter(|c| !c.is_whitespace()).map(|c| if c == '+' { '-' } else if c == '/' { '_' } else { c }).collect();
    let packed = URL_SAFE.decode(code).map_err(|_| bad)?;
    let mut xml = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[..]).take(LARGEST).read_to_end(&mut xml).map_err(|_| bad)?;
    // Control characters are not allowed in XML, but names that players chose may have them.
    Ok(String::from_utf8_lossy(&xml).chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r')).collect())
}

fn pack(xml: &str) -> String {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    let packed = z.write_all(xml.as_bytes()).and_then(|_| z.finish()).unwrap_or_default();
    URL_SAFE.encode(packed)
}

#[derive(Default)]
pub struct Build {
    pub class: String,
    pub ascendancy: String,
    pub level: u32,
    /// Results that Path of Building stored, such as `Life`.
    pub stats: HashMap<String, f64>,
    /// Passive trees with their titles.
    pub trees: Vec<(String, Plan)>,
    pub tree: usize,
    pub gear: Vec<Gear>,
    pub skills: Vec<Group>,
    pub notes: String,
}

#[derive(Default, Debug, PartialEq)]
pub struct Gear {
    pub slot: String,
    /// `NORMAL`, `MAGIC`, `RARE`, `UNIQUE` or `RELIC`.
    pub rarity: String,
    pub name: String,
    pub base: String,
    /// Such as `Energy Shield` and `118`.
    pub props: Vec<(String, String)>,
    pub implicits: Vec<String>,
    pub mods: Vec<String>,
}

pub struct Group {
    pub label: String,
    pub on: bool,
    pub gems: Vec<Gem>,
}

pub struct Gem {
    pub name: String,
    pub level: u32,
    pub quality: u32,
    pub on: bool,
    pub support: bool,
}

pub fn parse(code: &str) -> Result<Build, String> {
    read(&unpack(code)?)
}

fn read(xml: &str) -> Result<Build, String> {
    let doc = Document::parse(xml).map_err(|e| format!("The build cannot be read: {e}."))?;
    let root = doc.root_element();
    if root.tag_name().name() == "PathOfBuilding" {
        return Err("This build is for the first Path of Exile.".into());
    }
    let child = |name: &str| root.children().find(|n| n.has_tag_name(name));
    let head = child("Build").ok_or("This code has no build in it.")?;
    let text = |n: &Node, a: &str| n.attribute(a).filter(|v| *v != "nil").unwrap_or_default().to_string();
    let number = |n: &Node, a: &str| n.attribute(a).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u32;
    let mut b = Build { class: text(&head, "className"), ascendancy: text(&head, "ascendClassName"), level: number(&head, "level"), ..Build::default() };
    if b.ascendancy == "None" {
        b.ascendancy.clear();
    }
    for s in head.children().filter(|n| n.has_tag_name("PlayerStat")) {
        if let Some(v) = s.attribute("value").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()) {
            b.stats.insert(text(&s, "stat"), v);
        }
    }
    if let Some(t) = child("Tree") {
        b.tree = (number(&t, "activeSpec") as usize).saturating_sub(1);
        for (i, spec) in t.children().filter(|n| n.has_tag_name("Spec")).enumerate() {
            let title = text(&spec, "title");
            b.trees.push((if title.is_empty() { format!("Tree {}", i + 1) } else { title }, plan(&spec, &b.class, &b.ascendancy)));
        }
        b.tree = b.tree.min(b.trees.len().saturating_sub(1));
    }
    if let Some(items) = child("Items") {
        b.gear = gear(&items);
    }
    if let Some(s) = child("Skills") {
        let active = text(&s, "activeSkillSet");
        let sets: Vec<_> = s.children().filter(|n| n.has_tag_name("SkillSet")).collect();
        let set = sets.iter().find(|n| n.attribute("id") == Some(&active)).or(sets.first()).copied().unwrap_or(s);
        for g in set.children().filter(|n| n.has_tag_name("Skill")) {
            let gems = g.children().filter(|n| n.has_tag_name("Gem")).map(|m| Gem {
                name: text(&m, "nameSpec"),
                level: number(&m, "level"),
                quality: number(&m, "quality"),
                on: m.attribute("enabled") != Some("false"),
                support: m.attribute("skillId").is_some_and(|s| s.starts_with("Support")) || m.attribute("gemId").is_some_and(|s| s.contains("/SupportGem")),
            });
            let gems: Vec<Gem> = gems.filter(|m| !m.name.is_empty()).collect();
            if !gems.is_empty() {
                b.skills.push(Group { label: plain(&text(&g, "label")), on: g.attribute("enabled") != Some("false"), gems });
            }
        }
    }
    b.notes = plain(child("Notes").and_then(|n| n.text()).unwrap_or_default().trim());
    Ok(b)
}

/// Removes the colour codes of Path of Building: `^7` and `^xFFAA00`.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('^') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        rest = match after.as_bytes() {
            [b'x' | b'X', hex @ ..] if hex.len() >= 6 && hex[..6].iter().all(u8::is_ascii_hexdigit) => &after[7..],
            [b'0'..=b'9', ..] => &after[1..],
            _ => {
                out.push('^');
                after
            }
        };
    }
    out + rest
}

fn plan(spec: &Node, class: &str, ascendancy: &str) -> Plan {
    let ids = |list: Option<&str>| -> Vec<u32> { list.unwrap_or_default().split(',').filter_map(|n| n.trim().parse().ok()).collect() };
    let by_number = spec.attribute("classInternalId").and_then(|n| n.parse::<u8>().ok()).and_then(|n| TREE.classes.iter().find(|c| c.number == n));
    let class = by_number.or_else(|| TREE.classes.iter().find(|c| c.name == class)).unwrap_or(&TREE.classes[0]);
    let mut p = Plan::new(class.number);
    p.ascendancy = match spec.attribute("ascendancyInternalId") {
        Some(id) if TREE.ascendancy(id).is_some() => id.to_string(),
        Some("") => String::new(),
        _ => TREE.ascendancies.iter().find(|a| a.name == ascendancy && a.class == class.number).map(|a| a.id.to_string()).unwrap_or_default(),
    };
    p.taken = ids(spec.attribute("nodes")).into_iter().map(|n| (n, 0)).collect();
    for n in spec.children() {
        let set = match n.tag_name().name() {
            "WeaponSet1" => 1,
            "WeaponSet2" => 2,
            "Overrides" => {
                for o in n.children() {
                    for (list, choice) in [("strNodes", 1), ("dexNodes", 2), ("intNodes", 3)] {
                        p.choices.extend(ids(o.attribute(list)).into_iter().map(|id| (id, choice)));
                    }
                    let number = |a: &str| o.attribute(a).and_then(|v| v.parse().ok());
                    if let (Some(node), Some(effect)) = (number("nodeId"), number("effectId")) {
                        p.choices.insert(node, effect);
                    }
                }
                continue;
            }
            _ => continue,
        };
        for id in ids(n.attribute("nodes")) {
            p.taken.insert(id, set);
        }
    }
    // The starting nodes are part of the list in some codes, and passives of older versions are gone.
    p.taken.retain(|id, _| TREE.index(*id).is_some_and(|i| !matches!(TREE.node(i).kind, crate::tree::Kind::Start | crate::tree::Kind::AscendancyStart)));
    p
}

fn gear(items: &Node) -> Vec<Gear> {
    let mut all: HashMap<&str, Gear> = HashMap::new();
    for i in items.children().filter(|n| n.has_tag_name("Item")) {
        let raw: String = i.children().filter(|n| n.is_text()).filter_map(|n| n.text()).collect::<Vec<_>>().join("\n");
        if let Some(g) = item(&raw) {
            all.insert(i.attribute("id").unwrap_or_default(), g);
        }
    }
    let active = items.attribute("activeItemSet").unwrap_or_default();
    let sets: Vec<_> = items.children().filter(|n| n.has_tag_name("ItemSet")).collect();
    let set = sets.iter().find(|n| n.attribute("id") == Some(active)).or(sets.first()).copied().unwrap_or(*items);
    let mut out = Vec::new();
    for s in set.children().filter(|n| n.has_tag_name("Slot")) {
        if let Some(mut g) = s.attribute("itemId").and_then(|id| all.remove(id)) {
            g.slot = match s.attribute("name").unwrap_or_default() {
                "Weapon 1" => "Main hand".into(),
                "Weapon 2" => "Off hand".into(),
                "Weapon 1 Swap" => "Main hand, set II".into(),
                "Weapon 2 Swap" => "Off hand, set II".into(),
                "Flask 1" => "Life flask".into(),
                "Flask 2" => "Mana flask".into(),
                other => other.into(),
            };
            out.push(g);
        }
    }
    // Jewels sit in the tree.
    let tree = items.parent().into_iter().flat_map(|r| r.children()).find(|n| n.has_tag_name("Tree"));
    let spec = tree.and_then(|t| {
        let specs: Vec<_> = t.children().filter(|n| n.has_tag_name("Spec")).collect();
        let n = t.attribute("activeSpec").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
        specs.get(n.saturating_sub(1)).or(specs.first()).copied()
    });
    for s in spec.into_iter().flat_map(|s| s.descendants()).filter(|n| n.has_tag_name("Socket")) {
        if let Some(mut g) = s.attribute("itemId").and_then(|id| all.remove(id)) {
            g.slot = "Jewel".into();
            out.push(g);
        }
    }
    out
}

/// Reads the text of one item. Uniques can have several versions in one text; only the chosen one counts.
fn item(raw: &str) -> Option<Gear> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let mut g = Gear { rarity: lines.next()?.strip_prefix("Rarity: ")?.to_string(), name: plain(lines.next()?), ..Gear::default() };
    let mut lines = lines.peekable();
    if matches!(g.rarity.as_str(), "RARE" | "UNIQUE" | "RELIC") {
        g.base = lines.next().unwrap_or_default().to_string();
    }
    let (mut variants, mut groups, mut version, mut base) = (HashSet::new(), HashMap::new(), None, None);
    let mut implicits: Option<usize> = None;
    const SHOWN: &[&str] = &["Quality", "Armour", "Evasion", "Energy Shield", "Runic Ward", "Spirit", "Charm Slots", "Radius", "Limited to"];
    for l in lines {
        if implicits.is_none() {
            if let Some((key, value)) = l.split_once(": ").filter(|(k, _)| !k.starts_with('{')) {
                match key {
                    "Implicits" => implicits = value.parse().ok().or(Some(0)),
                    "Selected Version" => version = Some(value.to_string()),
                    "Selected Base Variant" => base = Some(value.to_string()),
                    "Selected Variant Group" => {
                        groups.extend(value.split_once('=').map(|(g, v)| (g.to_string(), v.to_string())));
                    }
                    k if k.starts_with("Selected Variant") || k.starts_with("Selected Alt Variant") => {
                        variants.insert(value.to_string());
                    }
                    k if SHOWN.contains(&k) && value != "0" => g.props.push((k.to_string(), value.to_string())),
                    _ => {}
                }
            }
            continue;
        }
        let (tags, text) = tags(l);
        let list = |name: &str| tags.get(name).map(|v| v.split(',').collect::<Vec<_>>());
        let has = |name: &str, chosen: &Option<String>| list(name).is_none_or(|l| chosen.as_deref().is_none_or(|c| l.contains(&c)));
        let mut shown = has("version", &version) && has("base", &base);
        if let Some(v) = list("variant") {
            shown &= match list("group") {
                Some(gs) => gs.iter().any(|g| groups.get(*g).is_some_and(|c| v.contains(&c.as_str()))),
                None => variants.is_empty() || v.iter().any(|x| variants.contains(*x)),
            };
        }
        let left = implicits.unwrap_or(0);
        if left > 0 {
            implicits = Some(left - 1);
        }
        if shown && !tags.contains_key("disabled") && !text.is_empty() {
            let text = ranges(text, tags.get("range").copied());
            if left > 0 { g.implicits.push(text) } else { g.mods.push(text) }
        }
    }
    Some(g)
}

/// `{crafted}{range:0.5}text` as its tags and the text.
fn tags(mut l: &str) -> (BTreeMap<&str, &str>, &str) {
    let mut tags = BTreeMap::new();
    while let Some((tag, rest)) = l.strip_prefix('{').and_then(|r| r.split_once('}')) {
        let (k, v) = tag.split_once(':').unwrap_or((tag, ""));
        tags.insert(k, v);
        l = rest;
    }
    (tags, l)
}

/// Puts the value in place of `(10-20)`. `at` says where between the two ends, one number per span.
fn ranges(text: &str, at: Option<&str>) -> String {
    let at: Vec<f64> = at.unwrap_or("0.5").split(',').filter_map(|v| v.parse().ok()).collect();
    let mut out = String::new();
    let mut rest = text;
    let mut n = 0;
    while let Some(open) = rest.find('(') {
        let inside = rest[open + 1..].split(')').next().unwrap_or_default();
        let cut = inside.char_indices().skip(1).find(|(i, c)| *c == '-' && inside[..*i].ends_with(|c: char| c.is_ascii_digit())).map(|(i, _)| i);
        let ends = cut.and_then(|c| Some((inside[..c].parse::<f64>().ok()?, inside[c + 1..].parse::<f64>().ok()?)));
        out.push_str(&rest[..open]);
        match ends {
            Some((a, b)) => {
                let v = a + at.get(n).or(at.last()).unwrap_or(&0.5) * (b - a);
                n += 1;
                let digits = inside.split('-').filter_map(|p| p.split_once('.')).map(|(_, d)| d.len()).max().unwrap_or(0);
                out.push_str(&format!("{v:.digits$}"));
                rest = rest[open + 1 + inside.len()..].strip_prefix(')').unwrap_or_default();
            }
            None => {
                out.push('(');
                rest = &rest[open + 1..];
            }
        }
    }
    out + rest
}

/// A code with this tree. Everything else comes from `code`, if there is one.
pub fn write(code: &str, plan: &Plan, level: u32) -> Result<String, String> {
    let class = TREE.class(plan.class);
    let asc = TREE.ascendancy(&plan.ascendancy);
    let list = |f: &dyn Fn(&u32, &u8) -> bool| plan.taken.iter().filter(|(id, set)| f(id, set)).map(|(id, _)| id.to_string()).collect::<Vec<_>>().join(",");
    let chosen = |c: u32| list(&|id, _| plan.choices.get(id) == Some(&c) && is_attribute(*id));
    let mut spec = format!(
        r#"<Spec title="From Wraelay" treeVersion="{TREE_VERSION}" classInternalId="{}" ascendancyInternalId="{}" classId="{}" ascendClassId="{}" secondaryAscendClassId="0" masteryEffects="" nodes="{}">"#,
        class.number,
        asc.map_or("", |a| a.id),
        TREE.classes.iter().position(|c| c.number == class.number).unwrap_or(0) + 1,
        asc.map_or(0, |a| TREE.ascendancies.iter().filter(|b| b.class == a.class).position(|b| b.id == a.id).unwrap_or(0) + 1),
        list(&|_, _| true),
    );
    for set in [1, 2] {
        let own = list(&|_, s| *s == set);
        if !own.is_empty() {
            spec += &format!(r#"<WeaponSet{set} nodes="{own}"/>"#);
        }
    }
    spec += &format!(r#"<Overrides><AttributeOverride strNodes="{}" dexNodes="{}" intNodes="{}"/>"#, chosen(1), chosen(2), chosen(3));
    for (id, effect) in plan.choices.iter().filter(|(id, _)| plan.taken.contains_key(id) && !is_attribute(**id)) {
        spec += &format!(r#"<VariantOverride nodeId="{id}" effectId="{effect}"/>"#);
    }
    spec += "</Overrides>";

    if code.is_empty() {
        let head = format!(r#"level="{}" targetVersion="0_1" className="{}" ascendClassName="{}" mainSocketGroup="1" viewMode="TREE""#, level.max(1), class.name, asc.map_or("None", |a| a.name));
        return Ok(pack(&format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><PathOfBuilding2><Build {head}/><Tree activeSpec="1">{spec}</Spec></Tree></PathOfBuilding2>"#
        )));
    }
    let xml = unpack(code)?;
    let doc = Document::parse(&xml).map_err(|e| e.to_string())?;
    let tree = doc.root_element().children().find(|n| n.has_tag_name("Tree")).ok_or("This build has no tree.")?;
    let specs: Vec<_> = tree.children().filter(|n| n.has_tag_name("Spec")).collect();
    let active = tree.attribute("activeSpec").and_then(|n| n.parse::<usize>().ok()).unwrap_or(1);
    let old = specs.get(active.saturating_sub(1)).or(specs.first()).ok_or("This build has no tree.")?;
    // The jewels stay in their sockets.
    if let Some(s) = old.children().find(|n| n.has_tag_name("Sockets")) {
        spec += &xml[s.range()];
    }
    let r = old.range();
    Ok(pack(&format!("{}{spec}</Spec>{}", &xml[..r.start], &xml[r.end..])))
}

fn is_attribute(id: u32) -> bool {
    TREE.index(id).is_some_and(|i| TREE.node(i).kind == crate::tree::Kind::Attribute)
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<PathOfBuilding2>
	<Build ascendClassName="Deadeye" className="Ranger" level="71" targetVersion="0_1">
		<PlayerStat stat="Life" value="2103"/><PlayerStat stat="ChaosMaximumHitTaken" value="inf"/>
	</Build>
	<Tree activeSpec="2">
		<Spec title="Act 1" ascendancyInternalId="" classInternalId="2" nodes="50459"/>
		<Spec ascendancyInternalId="Ranger1" classInternalId="2" nodes="50459,4,52,1140" treeVersion="1_0">
			<WeaponSet1 nodes="52"/>
			<Sockets><Socket itemId="3" nodeId="344"/></Sockets>
			<Overrides><AttributeOverride dexNodes="1140" intNodes="" strNodes=""/></Overrides>
		</Spec>
	</Tree>
	<Notes>^7Buy ^xE05030a bow^8</Notes>
	<Skills activeSkillSet="1"><SkillSet id="1">
		<Skill enabled="true" label="">
			<Gem nameSpec="Lightning Arrow" level="19" quality="20" enabled="true" skillId="LightningArrowPlayer" gemId="Metadata/Items/Gems/SkillGemLightningArrow"/>
			<Gem nameSpec="Martial Tempo" level="1" quality="0" enabled="false" skillId="SupportFasterAttackPlayer"/>
		</Skill>
	</SkillSet></Skills>
	<Items activeItemSet="1">
		<Item id="1">
			Rarity: RARE
Sorrow Tread
Bound Sandals
Energy Shield: 118
Quality: 0
Implicits: 1
{enchant}{rune}+14% to Fire Resistance
{range:0.5}+(30-40) to maximum Life
{crafted}35% increased Movement Speed
			<ModRange id="4" range="0.5"/>
		</Item>
		<Item id="2">Rarity: UNIQUE
Some Belt
Heavy Belt
Variant: Before 0.2
Variant: Current
Selected Variant: 2
Implicits: 0
{variant:1}+10 to Strength
{variant:2}{range:1}+(20-30) to Strength
		</Item>
		<Item id="3">Rarity: MAGIC
Fine Ruby
Implicits: 0
5% increased Damage</Item>
		<ItemSet id="1"><Slot itemId="1" name="Boots"/><Slot itemId="0" name="Helmet"/><Slot itemId="2" name="Belt"/></ItemSet>
	</Items>
</PathOfBuilding2>"#;

    #[test]
    fn reads_a_build() {
        let b = parse(&pack(XML)).unwrap();
        assert_eq!((b.class.as_str(), b.ascendancy.as_str(), b.level), ("Ranger", "Deadeye", 71));
        assert_eq!(b.stats.len(), 1);
        assert_eq!((b.trees.len(), b.tree, b.trees[0].0.as_str(), b.trees[1].0.as_str()), (2, 1, "Act 1", "Tree 2"));
        let p = &b.trees[1].1;
        assert_eq!((p.class, p.ascendancy.as_str()), (2, "Ranger1"));
        assert_eq!(p.taken, BTreeMap::from([(4, 0), (52, 1), (1140, 0)]));
        assert_eq!(p.choices, BTreeMap::from([(1140, 2)]));
        assert_eq!(b.notes, "Buy a bow");
        assert_eq!(b.skills.len(), 1);
        assert!(!b.skills[0].gems[0].support && b.skills[0].gems[1].support && !b.skills[0].gems[1].on);
        let slots: Vec<_> = b.gear.iter().map(|g| (g.slot.as_str(), g.name.as_str())).collect();
        assert_eq!(slots, [("Boots", "Sorrow Tread"), ("Belt", "Some Belt"), ("Jewel", "Fine Ruby")]);
        assert_eq!(b.gear[0].props, [("Energy Shield".to_string(), "118".to_string())]);
        assert_eq!(b.gear[0].implicits, ["+14% to Fire Resistance"]);
        assert_eq!(b.gear[0].mods, ["+35 to maximum Life", "35% increased Movement Speed"]);
        assert_eq!(b.gear[1].mods, ["+30 to Strength"]);
    }

    #[test]
    fn writes_what_it_reads() {
        let code = pack(XML);
        let mut p = parse(&code).unwrap().trees[1].1.clone();
        p.taken.insert(16, 0);
        p.taken.remove(&52);
        let new = write(&code, &p, 71).unwrap();
        let b = parse(&new).unwrap();
        assert_eq!(b.trees[1].1, p);
        assert_eq!(b.trees[0].0, "Act 1");
        // Items, jewels and notes are still there.
        assert_eq!((b.gear.len(), b.notes.as_str()), (3, "Buy a bow"));
        let alone = parse(&write("", &p, 40).unwrap()).unwrap();
        assert_eq!((alone.class.as_str(), alone.ascendancy.as_str(), alone.level), ("Ranger", "Deadeye", 40));
        assert_eq!(alone.trees[0].1, p);
    }

    #[test]
    fn recognises_links_and_codes() {
        let link = |s: &str| match source(s) {
            Some(Source::Link(l)) => l,
            x => format!("{x:?}"),
        };
        assert_eq!(link("https://pobb.in/mXimQTD9K2Wv"), "https://pobb.in/pob/mXimQTD9K2Wv");
        assert_eq!(link(" https://poe.ninja/poe2/pob/2d232?x=1 "), "https://poe.ninja/poe2/pob/raw/2d232");
        assert_eq!(link("https://pob.codes/b/-B2C_01c6kG"), "https://api.pob.codes/-B2C_01c6kG/raw");
        assert_eq!(link("https://maxroll.gg/poe2/pob/abc/"), "https://maxroll.gg/poe2/api/pob/abc");
        assert_eq!(source("https://example.com/eNabc"), None);
        assert_eq!(source("https://pobb.in/../x?"), None);
        assert_eq!(source("hello there"), None);
        assert!(matches!(source(&pack(XML)), Some(Source::Code(_))));
    }

    #[test]
    fn refuses_what_is_not_a_build() {
        assert!(parse("eNabc").is_err());
        assert_eq!(parse(&pack("<PathOfBuilding><Build/></PathOfBuilding>")).err().unwrap(), "This build is for the first Path of Exile.");
        assert!(parse(&pack("<PathOfBuilding2></PathOfBuilding2>")).is_err());
        assert!(parse(&pack("no xml")).is_err());
    }

    #[test]
    fn spans_become_values() {
        assert_eq!(ranges("(10-20)% increased (5-9) to (x)", Some("0.5,1")), "15% increased 9 to (x)");
        assert_eq!(ranges("+(1.5-2.5)% and (-10--5)", Some("0")), "+1.5% and -10");
        assert_eq!(ranges("no span (Max)", None), "no span (Max)");
        assert_eq!(plain("^7a^xFF00aab^c"), "ab^c");
    }

    /// Run by hand with codes of real builds: POB_SAMPLES=folder
    #[test]
    fn samples() {
        let Ok(dir) = std::env::var("POB_SAMPLES") else { return };
        for f in std::fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "code")) {
            let code = std::fs::read_to_string(f.path()).unwrap();
            match parse(&code) {
                Ok(b) => {
                    let p = &b.trees[b.tree].1;
                    let lost: usize = p.taken.len() - p.taken.keys().filter(|id| p.shows(TREE.node(TREE.index(**id).unwrap()))).count();
                    println!("{:?}: {} {} {}, {:?}, hidden {lost}, {} gear, {} skills, {} stats, notes {}", f.file_name(), b.class, b.ascendancy, b.level, p.points(), b.gear.len(), b.skills.len(), b.stats.len(), b.notes.len());
                    println!("   {:?}", b.gear.iter().map(|g| format!("{}={}", g.slot, g.name)).collect::<Vec<_>>());
                    let again = parse(&write(&code, p, b.level).unwrap()).unwrap();
                    assert_eq!(&again.trees[again.tree].1.taken, &p.taken);
                }
                Err(e) => println!("{:?}: {e}", f.file_name()),
            }
        }
    }
}
