//! Builds in the forms that websites and the game itself use: the planner of Maxroll, pages of
//! Mobalytics, and the `.build` files of the Build Planner in the game. All of them become a Path of
//! Building code, so everything else has to know only that one form.

use crate::{
    names::{NAMES, slug},
    pob::{Gear, escape, pack, spec},
    tree::{Kind, Plan, TREE},
};
use serde_json::{Deserializer, Value};
use std::collections::BTreeMap;

/// More text than this is no note to a build.
const LONGEST: usize = 20_000;

#[derive(Default)]
pub struct Sheet {
    pub name: String,
    notes: String,
    /// Number of the class. 0: not known, the tree tells.
    class: u8,
    ascendancy: String,
    /// Title, passives, and the items in the jewel sockets.
    trees: Vec<(String, Plan, Vec<(u32, usize)>)>,
    items: Vec<Gear>,
    /// Title, and the items in the slots, which have the names of Path of Building.
    gear: Vec<(String, Vec<(&'static str, usize)>)>,
    skills: Vec<(String, Vec<Skill>)>,
}

/// A skill with its supports. The first gem is the skill.
#[derive(Default)]
struct Skill {
    label: String,
    gems: Vec<Stone>,
}

#[derive(Default)]
struct Stone {
    /// Id in the game.
    id: &'static str,
    /// 0: not known.
    level: u64,
    quality: u64,
    note: String,
}

impl Sheet {
    /// The same build as a Path of Building code.
    pub fn code(mut self) -> Result<String, String> {
        self.trees.retain(|t| !t.1.taken.is_empty());
        self.skills.retain(|s| !s.1.is_empty());
        self.gear.retain(|g| !g.1.is_empty());
        if self.trees.is_empty() && self.skills.is_empty() && self.gear.is_empty() {
            return Err("There is no tree, no skill and no gear in this build.".into());
        }
        let asc = TREE.ascendancy(&self.ascendancy);
        let class = match asc {
            Some(a) => a.class,
            None if self.class != 0 => self.class,
            None => self.trees.iter().find_map(|t| TREE.class_for(&t.1.taken)).unwrap_or(TREE.classes[0].number),
        };
        for (_, plan, _) in &mut self.trees {
            plan.class = class;
            plan.ascendancy = asc.map_or_else(String::new, |a| a.id.to_string());
            tidy(plan);
        }
        let level = self.trees.iter().map(|t| crate::build::level(&t.1, 1)).max().unwrap_or(1);
        let mut x = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><PathOfBuilding2><Build level="{level}" targetVersion="0_1" className="{}" ascendClassName="{}" mainSocketGroup="1" viewMode="TREE"/><Tree activeSpec="1">"#,
            TREE.class(class).name,
            asc.map_or("None", |a| a.name),
        );
        for (title, plan, jewels) in &self.trees {
            x += &spec(title, plan);
            if !jewels.is_empty() {
                x += "<Sockets>";
                for (node, item) in jewels {
                    x += &format!(r#"<Socket nodeId="{node}" itemId="{}"/>"#, item + 1);
                }
                x += "</Sockets>";
            }
            x += "</Spec>";
        }
        x += r#"</Tree><Skills activeSkillSet="1">"#;
        for (i, (title, skills)) in self.skills.iter().enumerate() {
            x += &format!(r#"<SkillSet id="{}" title="{}">"#, i + 1, escape(title));
            for s in skills {
                x += &format!(r#"<Skill enabled="true" label="{}" mainActiveSkill="1">"#, escape(&s.label));
                for g in &s.gems {
                    let name = NAMES.gem(g.id).unwrap_or_default();
                    // Path of Building needs a level, so one that nobody gave is marked.
                    let guess = if g.level == 0 { r#" levelGiven="false""# } else { "" };
                    let note = if g.note.is_empty() { String::new() } else { format!(r#" note="{}""#, escape(&g.note)) };
                    x += &format!(
                        r#"<Gem nameSpec="{}" gemId="{}" level="{}" quality="{}" enabled="true" count="1"{guess}{note}/>"#,
                        escape(name),
                        escape(g.id),
                        g.level.max(1),
                        g.quality
                    );
                }
                x += "</Skill>";
            }
            x += "</SkillSet>";
        }
        x += r#"</Skills><Items activeItemSet="1">"#;
        for (i, g) in self.items.iter().enumerate() {
            x += &format!(r#"<Item id="{}">{}</Item>"#, i + 1, escape(&text(g)));
        }
        for (i, (title, slots)) in self.gear.iter().enumerate() {
            x += &format!(r#"<ItemSet id="{}" title="{}" useSecondWeaponSet="false">"#, i + 1, escape(title));
            for (slot, item) in slots {
                x += &format!(r#"<Slot name="{slot}" itemId="{}"/>"#, item + 1);
            }
            x += "</ItemSet>";
        }
        x += &format!("</Items><Notes>{}</Notes></PathOfBuilding2>", escape(self.notes.trim()));
        Ok(pack(&x))
    }

    fn item(&mut self, g: Gear) -> usize {
        self.items.push(g);
        self.items.len() - 1
    }

    fn note(&mut self, title: &str, text: &str) {
        let text = text.trim();
        if !text.is_empty() && self.notes.len() + text.len() < LONGEST {
            if !self.notes.is_empty() {
                self.notes += "\n\n";
            }
            if !title.is_empty() {
                self.notes += &format!("{title}\n");
            }
            self.notes += text;
        }
    }
}

impl Sheet {
    /// The same build as a stage with this name.
    pub fn called(mut self, stage: &str) -> Sheet {
        let put = |t: &mut String, alone: bool| *t = title(stage, t, alone);
        let alone = (self.trees.len() == 1, self.skills.len() == 1, self.gear.len() == 1);
        self.trees.iter_mut().for_each(|t| put(&mut t.0, alone.0));
        self.skills.iter_mut().for_each(|t| put(&mut t.0, alone.1));
        self.gear.iter_mut().for_each(|t| put(&mut t.0, alone.2));
        self
    }
}

/// Puts the stages of a build together. `None` if there are none.
pub fn join(name: &str, parts: Vec<Sheet>) -> Option<Sheet> {
    let mut parts = parts.into_iter();
    let mut all = parts.next()?;
    all.name = name.into();
    for p in parts {
        let before = all.items.len();
        all.items.extend(p.items);
        let moved = |i: usize| i + before;
        all.trees.extend(p.trees.into_iter().map(|(t, plan, j)| (t, plan, j.into_iter().map(|(n, i)| (n, moved(i))).collect())));
        all.gear.extend(p.gear.into_iter().map(|(t, s)| (t, s.into_iter().map(|(n, i)| (n, moved(i))).collect())));
        all.skills.extend(p.skills);
        if all.ascendancy.is_empty() {
            all.ascendancy = p.ascendancy;
        }
        if !all.notes.contains(&p.notes) {
            all.note("", &p.notes);
        }
    }
    Some(all)
}

/// An item as Path of Building writes it.
fn text(g: &Gear) -> String {
    let mut t = format!("Rarity: {}\n{}\n", g.rarity, g.name);
    if matches!(g.rarity.as_str(), "RARE" | "UNIQUE") {
        t += &format!("{}\n", if g.base.is_empty() { &g.name } else { &g.base });
    }
    for (k, v) in &g.props {
        t += &format!("{k}: {v}\n");
    }
    t += &format!("Implicits: {}\n", g.implicits.len());
    for l in g.implicits.iter().chain(&g.mods) {
        t += &format!("{l}\n");
    }
    t
}

/// Some sites list the chosen effect of a passive like a passive of its own.
fn tidy(plan: &mut Plan) {
    for id in plan.taken.keys().copied().filter(|id| TREE.index(*id).is_none()).collect::<Vec<_>>() {
        let set = plan.taken.remove(&id).unwrap_or(0);
        if let Some(n) = TREE.with_choice(id) {
            plan.taken.insert(n.id, set);
            plan.choices.insert(n.id, id);
        }
    }
    plan.taken.retain(|id, _| TREE.index(*id).is_some_and(|i| !matches!(TREE.node(i).kind, Kind::Start | Kind::AscendancyStart | Kind::Label)));
}

fn str<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default().trim()
}

fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// The text of the editor that both websites use for notes.
fn rich(v: &Value) -> String {
    fn walk(v: &Value, out: &mut String) {
        let kind = v["type"].as_str().unwrap_or_default();
        match kind {
            "text" => out.push_str(v["text"].as_str().unwrap_or_default()),
            "linebreak" => out.push('\n'),
            "listitem" => out.push_str("- "),
            _ => {
                if let Some(l) = v["label"].as_str() {
                    out.push_str(l);
                }
            }
        }
        for c in list(&v["children"]) {
            walk(c, out);
        }
        if matches!(kind, "paragraph" | "heading" | "listitem" | "quote" | "tablerow") && !out.ends_with('\n') {
            out.push('\n');
        }
    }
    let mut out = String::new();
    walk(if v["root"].is_object() { &v["root"] } else { v }, &mut out);
    out.trim().into()
}

/// `profile: part`, or only the profile if it has just one part.
fn title(profile: &str, part: &str, alone: bool) -> String {
    match (profile.trim(), part.trim()) {
        ("", "") => "Build".into(),
        (p, "") => p.into(),
        ("", p) => p.into(),
        (p, _) if alone => p.into(),
        (p, q) => format!("{p}: {q}"),
    }
}

/// A build of the planner on maxroll.gg, as the planner itself loads it.
pub fn maxroll(json: &str) -> Result<Sheet, String> {
    let bad = "Maxroll sent this build in a form that Wraelay does not know.";
    let head: Value = serde_json::from_str(json).map_err(|_| bad)?;
    let data: Value = serde_json::from_str(head["data"].as_str().ok_or(bad)?).map_err(|_| bad)?;
    let profiles = list(&data["profiles"]);
    if profiles.is_empty() {
        return Err("This Maxroll link shows only a part of a build. Use the link of the whole planner.".into());
    }
    let mut s = Sheet { name: str(&head, "name").into(), ..Sheet::default() };
    s.ascendancy = profiles.iter().map(|p| str(p, "ascendancy")).chain([str(&head, "class")]).find(|a| TREE.ascendancy(a).is_some()).unwrap_or_default().into();
    let class = str(&profiles[0], "class");
    let names = [("IntFourb", 7), ("IntFour", 1), ("DexFourb", 8), ("DexFour", 2), ("StrFourb", 6), ("StrDexFourb", 9), ("StrDexFour", 3), ("DexIntFourb", 10), ("DexIntFour", 4), ("StrIntFourb", 11), ("StrIntFour", 11)];
    s.class = names.iter().find(|(n, _)| *n == class).map_or(0, |n| n.1);

    let mut known: BTreeMap<String, usize> = BTreeMap::new();
    let mut get = |s: &mut Sheet, number: &Value| {
        let key = number.as_u64()?.to_string();
        if let Some(i) = known.get(&key) {
            return Some(*i);
        }
        let i = s.item(maxroll_item(&data["items"][&key])?);
        known.insert(key, i);
        Some(i)
    };
    for p in profiles {
        let name = str(p, "name");
        let trees = list(&p["passives"]["variants"]);
        for v in trees {
            let mut plan = Plan::default();
            history(&v["history"], 0, &mut plan);
            for (id, a) in v["attributes"].as_object().into_iter().flatten() {
                if let (Ok(id), Some(a @ 0..=2)) = (id.parse(), a.as_u64()) {
                    plan.choices.insert(id, a as u32 + 1);
                }
            }
            let mut jewels = Vec::new();
            for (node, item) in v["jewels"].as_object().into_iter().flatten() {
                if let (Ok(node), Some(i)) = (node.parse(), get(&mut s, item)) {
                    jewels.push((node, i));
                }
            }
            s.trees.push((title(name, str(v, "name"), trees.len() == 1), plan, jewels));
        }
        let steps = list(&p["skills"]["steps"]);
        for v in steps {
            let mut skills = Vec::new();
            for k in list(&v["skills"]) {
                let gem = |g: &Value| {
                    let id = NAMES.gem_id(str(g, "id"))?;
                    Some(Stone { id, level: g["level"].as_u64().unwrap_or(0), quality: g["quality"].as_u64().unwrap_or(0), note: String::new() })
                };
                let label = match k["weaponSet"].as_u64() {
                    Some(1) => "Weapon set I",
                    Some(2) => "Weapon set II",
                    _ => "",
                };
                skills.push(Skill { label: label.into(), gems: list(&k["gems"]).iter().filter_map(gem).collect() });
            }
            skills.retain(|k| !k.gems.is_empty());
            s.skills.push((title(name, str(v, "name"), steps.len() == 1), skills));
        }
        let sets = list(&p["equipment"]["variants"]);
        for v in sets {
            let mut slots = Vec::new();
            for (slot, item) in v["items"].as_object().into_iter().flatten() {
                let slot = match slot.as_str() {
                    "Weapon" => "Weapon 1",
                    "Offhand" => "Weapon 2",
                    "Weapon2" => "Weapon 1 Swap",
                    "Offhand2" => "Weapon 2 Swap",
                    "Helm" => "Helmet",
                    "Ring" => "Ring 1",
                    other => match SLOTS.iter().find(|s| s.0.trim_end_matches('1') == other || s.0 == other || slug(s.1).replace('-', "") == other.to_lowercase()) {
                        Some(s) => s.1,
                        None => continue,
                    },
                };
                if let Some(i) = get(&mut s, item) {
                    slots.push((slot, i));
                }
            }
            in_order(&mut slots);
            s.gear.push((title(name, str(v, "name"), sets.len() == 1), slots));
        }
        for (part, v) in p["widgetNotes"].as_object().into_iter().flatten() {
            s.note(&format!("{name}: {part}"), &rich(v));
        }
    }
    s.note("", &rich(&data["globalNotes"]));
    Ok(s)
}

/// Passives in the order in which they are taken. Later steps can give some back.
fn history(v: &Value, set: u8, plan: &mut Plan) {
    match v {
        Value::Number(n) => {
            if let Some(id) = n.as_u64().and_then(|n| u32::try_from(n).ok()) {
                plan.taken.insert(id, set);
            }
        }
        Value::Array(all) => all.iter().for_each(|v| history(v, set, plan)),
        Value::Object(o) => {
            let set = v["set"].as_u64().filter(|s| *s <= 2).map_or(set, |s| s as u8);
            for id in list(&v["remove"]).iter().filter_map(Value::as_u64) {
                plan.taken.remove(&(id as u32));
            }
            for id in [o.get("id"), o.get("add")].into_iter().flatten() {
                history(id, set, plan);
            }
        }
        _ => {}
    }
}

fn maxroll_item(v: &Value) -> Option<Gear> {
    let base = NAMES.base(str(v, "base"));
    let unique = NAMES.pictured(str(v, "unique"));
    let base = base.or_else(|| unique.and_then(|u| NAMES.unique(u)).filter(|b| !b.is_empty()))?;
    let mut g = Gear { base: base.into(), name: unique.unwrap_or(base).into(), ..Gear::default() };
    if let Some(q) = v["quality"].as_u64().filter(|q| *q > 0) {
        g.props.push(("Quality".into(), q.to_string()));
    }
    let values = |v: &Value| -> BTreeMap<String, f64> { v.as_object().into_iter().flatten().filter_map(|(k, n)| Some((k.clone(), n.as_f64()?))).collect() };
    for (part, tag) in [("enchant", "{enchant}"), ("implicit", "")] {
        for m in v["mods"][part].as_object().into_iter().flatten() {
            g.implicits.extend(modifier(&values(m.1)).into_iter().map(|l| format!("{tag}{l}")));
        }
    }
    // Runes have one sum for each stat, not one text for each rune.
    for (k, n) in values(&v["stats"]["rune"]) {
        g.implicits.extend(modifier(&BTreeMap::from([(k, n)])).into_iter().map(|l| format!("{{enchant}}{{rune}}{l}")));
    }
    for part in ["explicit", "fractured", "crafted"] {
        for m in v["mods"][part].as_object().into_iter().flatten() {
            g.mods.extend(modifier(&values(m.1)));
        }
    }
    g.rarity = match str(v, "rarity") {
        _ if unique.is_some() => "UNIQUE",
        _ if g.mods.is_empty() => "NORMAL",
        "magic" => "MAGIC",
        _ => "RARE",
    }
    .into();
    Some(g)
}

/// The lines of a modifier. One that the table does not have shows its stats, so that it is not lost.
fn modifier(stats: &BTreeMap<String, f64>) -> Vec<String> {
    if let Some((_, hash)) = stats.iter().find(|(k, _)| k.contains("granted_passive_hash") || k.contains("grants_notable_hash") || k.contains("around_keystone_hash")) {
        let name = TREE.index(*hash as u32).map_or("a passive", |i| TREE.node(i).plain_name());
        let near = stats.keys().any(|k| k.contains("around_keystone"));
        return vec![if near { format!("Passives in Radius of {name} can be Allocated without being connected to your tree") } else { format!("Allocates {name}") }];
    }
    NAMES.modifier(stats).unwrap_or_else(|| {
        let shown = stats.iter().filter(|(k, v)| **v != 0.0 && !k.contains("override") && !k.contains("hash") && !k.ends_with("_skill"));
        shown.map(|(k, v)| format!("{}: {v}", k.trim_start_matches("local_").replace('_', " ").replace(" +", "").trim())).collect()
    })
}

/// A build page of mobalytics.gg. The page brings everything along in one piece of JSON.
pub fn mobalytics(html: &str) -> Result<Sheet, String> {
    let bad = "There is no build on this Mobalytics page.";
    let at = html.find("__PRELOADED_STATE__").ok_or(bad)?;
    let start = at + html[at..].find('{').ok_or(bad)?;
    let state: Value = Deserializer::from_str(&html[start..]).into_iter().next().and_then(Result::ok).ok_or(bad)?;
    let doc = document(&state).ok_or(bad)?;
    let data = &doc["data"];
    let mut s = Sheet { name: str(data, "name").into(), ..Sheet::default() };
    let author = str(&doc["author"], "name");
    if !author.is_empty() {
        s.note("", &format!("By {author} on Mobalytics"));
    }
    for t in list(&doc["tags"]["data"]) {
        match str(t, "groupSlug") {
            "class" => s.class = TREE.classes.iter().find(|c| slug(c.name) == str(t, "slug")).map_or(0, |c| c.number),
            "ascendancy" => s.ascendancy = TREE.ascendancies.iter().find(|a| slug(a.name) == str(t, "slug")).map_or_else(String::new, |a| a.id.into()),
            _ => {}
        }
    }
    let mut titles: Vec<(&str, &str)> = Vec::new();
    for w in list(&doc["content"]) {
        for v in list(&w["data"]["childrenVariants"]) {
            titles.push((str(v, "id"), str(v, "title")));
            s.note(str(v, "title"), &rich(&v["description"]["value"]));
        }
        s.note(str(&w["data"], "title"), &rich(&w["data"]["simplifiedContent"]["value"]));
    }
    let all = list(&data["buildVariants"]["values"]);
    // The order of the page, not that in which the author made them.
    let place = |v: &Value| titles.iter().position(|t| t.0 == str(v, "id")).unwrap_or(titles.len());
    let mut all: Vec<&Value> = all.iter().collect();
    all.sort_by_key(|v| place(v));
    for (n, v) in all.iter().enumerate() {
        let name = titles.get(place(v)).map(|t| t.1).filter(|t| !t.is_empty()).map_or_else(|| format!("Variant {}", n + 1), str::to_string);
        s.mobalytics_variant(&name, v);
    }
    Ok(s)
}

/// The part of the state that has the variants of a build, wherever it is.
fn document(v: &Value) -> Option<&Value> {
    match v {
        Value::Object(o) => {
            if v["data"]["buildVariants"]["values"].is_array() {
                return Some(v);
            }
            o.values().find_map(document)
        }
        Value::Array(a) => a.iter().find_map(document),
        _ => None,
    }
}

impl Sheet {
    fn mobalytics_variant(&mut self, name: &str, v: &Value) {
        let tree = &v["passiveTree"];
        let number = |s: &str| s.strip_prefix("node-")?.parse::<u32>().ok();
        let mut plan = Plan::default();
        for (part, set) in [("mainTree", 0), ("ascendancyTree", 0), ("set1Tree", 1), ("set2Tree", 2)] {
            for id in list(&tree[part]["selectedSlugs"]).iter().filter_map(|n| number(n.as_str()?)) {
                plan.taken.entry(id).or_insert(set);
            }
        }
        for a in list(&tree["attributeNodes"]) {
            let choice = match str(a, "attribute") {
                "str" => 1,
                "dex" => 2,
                "int" => 3,
                _ => continue,
            };
            if let Some(id) = number(str(a, "nodeSlug")) {
                plan.choices.insert(id, choice);
            }
        }
        for c in list(&tree["choiceNodes"]) {
            // `passive-ascendancyduelist1style3choice1notable1` is a passive of its own.
            let option = str(c, "optionSlug").trim_start_matches("passive-");
            if let Some(n) = TREE.logged_lower(option).map(|i| TREE.node(i)).filter(|n| n.kind == Kind::Choice) {
                plan.taken.insert(n.id, 0);
            }
        }
        let mut jewels = Vec::new();
        for j in list(&tree["jewels"]) {
            let Some(node) = number(str(j, "nodeSlug")) else { continue };
            let kind = str(j, "jewelSlug");
            let mut g = match NAMES.unique_by_slug(kind) {
                Some((name, base)) => Gear { rarity: "UNIQUE".into(), name: name.into(), base: base.into(), ..Gear::default() },
                None => {
                    let Some(base) = NAMES.base_by_slug(kind) else { continue };
                    Gear { rarity: "RARE".into(), name: base.into(), base: base.into(), ..Gear::default() }
                }
            };
            for m in list(&j["prefixSlugs"]).iter().chain(list(&j["suffixSlugs"])).filter_map(Value::as_str) {
                g.mods.extend(NAMES.jewel_mod(m).into_iter().flat_map(|t| t.split('|')).map(|l| format!("{{range:0.5}}{l}")));
            }
            jewels.push((node, self.item(g)));
        }
        self.trees.push((name.into(), plan, jewels));

        let mut skills = Vec::new();
        for g in list(&v["skillGems"]["gems"]) {
            let stone = |v: &Value| Some(Stone { id: NAMES.gem_by_slug(str(v, "gemSlug"))?, level: v["level"].as_u64().unwrap_or(0), ..Stone::default() });
            let gems: Vec<Stone> = std::iter::once(&g["activeSkill"]).chain(list(&g["subSkills"])).filter_map(stone).collect();
            if !gems.is_empty() {
                skills.push(Skill { label: String::new(), gems });
            }
        }
        self.skills.push((name.into(), skills));

        let worn = &v["equipment"];
        let mut slots = Vec::new();
        let places = [
            ("mainHand", "Weapon 1"), ("offHand", "Weapon 2"), ("helmet", "Helmet"), ("body", "Body Armour"), ("gloves", "Gloves"), ("boots", "Boots"),
            ("amulet", "Amulet"), ("leftRing", "Ring 1"), ("rightRing", "Ring 2"), ("extraRing", "Ring 3"), ("belt", "Belt"),
            ("flask1", "Flask 1"), ("flask2", "Flask 2"), ("charm1", "Charm 1"), ("charm2", "Charm 2"), ("charm3", "Charm 3"),
        ];
        for (key, slot) in places {
            let hands: &[(&Value, &'static str)] = match slot {
                "Weapon 1" => &[(&worn[key]["set1"], "Weapon 1"), (&worn[key]["set2"], "Weapon 1 Swap")],
                "Weapon 2" => &[(&worn[key]["set1"], "Weapon 2"), (&worn[key]["set2"], "Weapon 2 Swap")],
                _ => &[(&worn[key], slot)],
            };
            for (v, slot) in hands {
                if let Some(g) = mobalytics_item(v) {
                    slots.push((*slot, self.item(g)));
                }
            }
        }
        in_order(&mut slots);
        self.gear.push((name.into(), slots));
    }
}

fn mobalytics_item(v: &Value) -> Option<Gear> {
    let i = &v["commonItem"];
    let name = Some(str(i, "name")).filter(|n| !n.is_empty())?;
    let mut g = Gear { name: name.into(), base: name.into(), ..Gear::default() };
    let lines = list(&i["explicitDescriptions"]).iter().map(|d| str(d, "description")).filter(|d| !d.is_empty());
    g.mods = lines.flat_map(str::lines).map(|l| l.trim().to_string()).collect();
    if let Some(p) = str(&v["anointment"], "slug").strip_prefix("anointment-").and_then(|p| TREE.logged_lower(p)) {
        g.implicits.push(format!("{{enchant}}Allocates {}", TREE.node(p).plain_name()));
    }
    g.rarity = if i["isUnique"] == true {
        g.base = NAMES.unique(name).unwrap_or_default().into();
        "UNIQUE"
    } else if g.mods.is_empty() {
        "NORMAL"
    } else {
        "RARE"
    }
    .into();
    Some(g)
}

/// Slots in the files of the game, with their names in Path of Building.
const SLOTS: [(&str, &str); 19] = [
    ("Weapon1", "Weapon 1"), ("Offhand1", "Weapon 2"), ("Weapon2", "Weapon 1 Swap"), ("Offhand2", "Weapon 2 Swap"),
    ("Helm1", "Helmet"), ("BodyArmour1", "Body Armour"), ("Gloves1", "Gloves"), ("Boots1", "Boots"), ("Amulet1", "Amulet"),
    ("Ring1", "Ring 1"), ("Ring2", "Ring 2"), ("Ring3", "Ring 3"), ("Belt1", "Belt"),
    ("Flask1", "Flask 1"), ("Flask1 1", "Flask 2"), ("Flask1 2", "Charm 1"), ("Flask1 3", "Charm 2"), ("Flask1 4", "Charm 3"), ("Trinket1", "Trinket"),
];

fn in_order(slots: &mut [(&'static str, usize)]) {
    slots.sort_by_key(|(s, _)| SLOTS.iter().position(|o| o.1 == *s));
}

/// Whether a text looks like a `.build` file.
pub fn is_planner_file(text: &str) -> bool {
    text.trim_start_matches('\u{feff}').trim_start().starts_with('{') && ["\"passives\"", "\"skills\"", "\"inventory_slots\""].iter().any(|k| text.contains(k))
}

/// Removes the markup of the game: `<m>{<red>{Strength}}`.
fn unmarked(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(['<', '{', '}']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // `<` is only markup when the tag is followed by its text.
        let tag = rest.find('>').filter(|e| rest.starts_with('<') && rest[e + 1..].starts_with('{'));
        if tag.is_none() && rest.starts_with('<') {
            out.push('<');
        }
        rest = &rest[tag.unwrap_or(0) + 1..];
    }
    (out + rest).trim().into()
}

/// The levels that a part of a `.build` file is for.
fn levels(v: &Value) -> (u64, u64) {
    let v = &v["level_interval"];
    match (v.as_u64(), list(v)) {
        (Some(from), _) => (from, u64::MAX),
        (_, [from, to, ..]) => (from.as_u64().unwrap_or(0), to.as_u64().unwrap_or(u64::MAX)),
        (_, [from]) => (from.as_u64().unwrap_or(0), u64::MAX),
        _ => (0, u64::MAX),
    }
}

/// The levels at which something changes, with titles. A file without levels is one stage.
fn stages(parts: &[Value]) -> Vec<(String, u64)> {
    let mut from: Vec<u64> = parts.iter().flat_map(|p| {
        let (a, b) = levels(p);
        [Some(a), b.checked_add(1)]
    }).flatten().filter(|l| (2..=100).contains(l)).collect();
    from.sort();
    from.dedup();
    if from.is_empty() || from.len() > 14 {
        return vec![("Whole build".into(), 100)];
    }
    let mut out = vec![("From level 1".to_string(), 1)];
    out.extend(from.into_iter().map(|l| (format!("From level {l}"), l)));
    out
}

/// A `.build` file, which the Build Planner of the game reads.
pub fn planner_file(text: &str) -> Result<Sheet, String> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}').trim()).map_err(|e| format!("This build file has an error: {e}."))?;
    let mut s = Sheet { name: unmarked(str(&v, "name")), ascendancy: str(&v, "ascendancy").into(), ..Sheet::default() };
    let by = unmarked(str(&v, "author"));
    if !by.is_empty() {
        s.note("", &format!("By {by}"));
    }
    s.note("", &unmarked(str(&v, "description")));
    s.note("", str(&v, "link"));
    let inside = |v: &Value, level: u64| {
        let (a, b) = levels(v);
        a <= level && level <= b
    };
    let id = |v: &Value| v.as_str().or(v["id"].as_str()).unwrap_or_default().to_string();

    let passives = list(&v["passives"]);
    let mut hints = String::new();
    for (title, level) in stages(passives) {
        let mut plan = Plan::default();
        for p in passives.iter().filter(|p| inside(p, level)) {
            let Some(n) = TREE.logged(&id(p)).map(|i| TREE.node(i)) else { continue };
            plan.taken.insert(n.id, p["weapon_set"].as_u64().filter(|s| *s <= 2).unwrap_or(0) as u8);
            let hint = unmarked(str(p, "additional_text"));
            if n.kind == Kind::Attribute {
                let lower = hint.to_lowercase();
                let named: Vec<u32> = [("strength", 1), ("dexterity", 2), ("intelligence", 3)].iter().filter(|(w, _)| lower.contains(w)).map(|w| w.1).collect();
                if let [one] = named[..] {
                    plan.choices.insert(n.id, one);
                }
            } else if !hint.is_empty() && !hints.contains(&hint) {
                hints += &format!("{}: {hint}\n", n.plain_name());
            }
        }
        s.trees.push((title, plan, Vec::new()));
    }
    s.note("Passives", &hints);

    let skills = list(&v["skills"]);
    for (title, level) in stages(skills) {
        let mut all = Vec::new();
        for k in skills.iter().filter(|k| inside(k, level)) {
            let stone = |v: &Value| {
                let note = unmarked(str(v, "additional_text"));
                // Path of Building writes the level into the text, because the file has no place for it.
                let number = |after: &str| note.split_once(after)?.1.trim_start().split(|c: char| !c.is_ascii_digit()).next()?.parse().ok();
                Some(Stone { id: NAMES.gem_id(&id(v))?, level: number("Level ").filter(|l| *l <= 40).unwrap_or(0), quality: 0, note: note.clone() })
            };
            let gems: Vec<Stone> = std::iter::once(k).chain(list(&k["support_skills"]).iter().filter(|g| inside(g, level))).filter_map(stone).collect();
            if !gems.is_empty() {
                all.push(Skill { label: String::new(), gems });
            }
        }
        s.skills.push((title, all));
    }

    let worn = list(&v["inventory_slots"]);
    let mut hints = String::new();
    for (title, level) in stages(worn) {
        let mut slots = Vec::new();
        for w in worn.iter().filter(|w| inside(w, level)) {
            let x = w["slot_x"].as_u64().unwrap_or(0);
            let key = if x == 0 { str(w, "inventory_id").to_string() } else { format!("{} {x}", str(w, "inventory_id")) };
            let Some(slot) = SLOTS.iter().find(|s| s.0 == key).map(|s| s.1) else { continue };
            let hint = unmarked(str(w, "additional_text"));
            let unique = unmarked(str(w, "unique_name"));
            if let Some(base) = NAMES.unique(&unique) {
                let i = s.item(Gear { rarity: "UNIQUE".into(), name: unique.clone(), base: base.into(), ..Gear::default() });
                slots.push((slot, i));
            } else if let Some(g) = written_item(&hint) {
                let i = s.item(g);
                slots.push((slot, i));
                continue;
            }
            let hint = if hint.is_empty() && NAMES.unique(&unique).is_none() { unique } else { hint };
            let line = format!("{slot}: {}\n", hint.trim());
            if !hint.trim().is_empty() && !hints.contains(&line) {
                hints += &line;
            }
        }
        in_order(&mut slots);
        s.gear.push((title, slots));
    }
    s.note("Gear", &hints);
    if s.name.is_empty() {
        s.name = "Build".into();
    }
    Ok(s)
}

/// An item that a program wrote into the hint of a slot: its name, its base, then its modifiers.
fn written_item(hint: &str) -> Option<Gear> {
    let l: Vec<&str> = hint.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let at = l.iter().take(2).position(|l| NAMES.is_base(l))?;
    let mods: Vec<String> = l[at + 1..].iter().map(|l| l.to_string()).collect();
    let name = l[0];
    let rarity = match () {
        _ if NAMES.unique(name).is_some() => "UNIQUE",
        _ if mods.is_empty() => "NORMAL",
        _ => "RARE",
    };
    Some(Gear { rarity: rarity.into(), name: name.into(), base: l[at].into(), mods, ..Gear::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pob::{Build, parse};

    fn build(s: Sheet) -> Build {
        parse(&s.code().unwrap()).unwrap()
    }

    #[test]
    fn reads_the_planner_of_maxroll() {
        let data = r#"{"profiles":[
            {"name":"Campaign","class":"StrFourb","ascendancy":"Warrior2","level":100,
             "passives":{"variants":[{"name":"Leveling","history":[3936,46325,{"id":30118,"set":1},{"remove":[46325]},{"add":[33556,{"id":55473,"set":2}]}],"attributes":{"4527":0,"8600":2},"jewels":{"2491":3}}]},
             "skills":{"steps":[
                {"name":"Act 1","skills":[{"gems":[{"id":"Metadata/Items/Gems/SkillGemBoneshatter","level":3,"quality":0},null,{"id":"Metadata/Items/Gems/NoSuchGem"}],"weaponSet":1}]},
                {"name":"Act 2","skills":[{"gems":[{"id":"Metadata/Items/Gems/SkillGemEarthshatter","level":7,"quality":5}]}]}]},
             "equipment":{"variants":[{"name":"Example","items":{"Weapon":1,"Ring2":2,"Ring":2,"Flask1":9,"Jewel":4}}]}},
            {"name":"Endgame","passives":{"variants":[{"name":"","history":[3936]}]}}],
            "items":{
              "1":{"base":"Metadata/Items/Belts/FourBelt1","rarity":"rare","quality":7,"mods":{"implicit":{"a":{"local_charm_slots":2}},"explicit":{"b":{"base_maximum_life":84},"c":{"a_strange_+%":5}}},"stats":{"rune":{"base_fire_damage_resistance_%":14}}},
              "2":{"base":"Metadata/Items/Amulets/FourAmulet4","unique":"FourUniqueBootsInt3","rarity":"unique","mods":{}},
              "3":{"base":"Metadata/Items/Belts/FourBelt1","rarity":"magic","mods":{"explicit":{"g":{"mod_granted_passive_hash":42416}}}}}}"#;
        let json = serde_json::json!({ "name": "A & <b>", "class": "Warrior2", "data": data }).to_string();
        let s = maxroll(&json).unwrap();
        assert_eq!(s.name, "A & <b>");
        let b = build(s);
        assert_eq!((b.class.as_str(), b.ascendancy.as_str()), ("Warrior", "Warbringer"));
        assert_eq!(b.trees.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["Campaign", "Endgame"]);
        let p = &b.trees[0].1;
        assert_eq!(p.taken, BTreeMap::from([(3936, 0), (30118, 1), (33556, 0), (55473, 2)]));
        assert_eq!(b.skills.iter().map(|s| (s.0.as_str(), s.1.len())).collect::<Vec<_>>(), [("Campaign: Act 1", 1), ("Campaign: Act 2", 1)]);
        let gem = &b.skills[0].1[0].gems;
        assert_eq!((gem.len(), gem[0].name.as_str(), gem[0].level, gem[0].support), (1, "Boneshatter", 3, false));
        let worn = &b.gear[0].1;
        assert_eq!(worn.iter().map(|g| (g.slot.as_str(), g.name.as_str())).collect::<Vec<_>>(), [("Main hand", "Rawhide Belt"), ("Ring 1", "Bones of Ullr"), ("Ring 2", "Bones of Ullr"), ("Jewel", "Rawhide Belt")]);
        assert_eq!(worn[0].mods, ["+84 to maximum Life", "a strange%: 5"]);
        assert_eq!(worn[0].implicits[1], "+14% to Fire Resistance");
        assert_eq!(worn[0].props, [("Quality".to_string(), "7".to_string())]);
        assert!(worn[3].mods[0].starts_with("Allocates "));
        assert_eq!(crate::pob::kin(b.skills.iter().map(|s| &s.0), "Campaign"), Some(0));

        assert!(maxroll("<html>").is_err());
        assert!(maxroll(r#"{"data":"{\"embeds\":[]}"}"#).is_err());
        assert!(maxroll(r#"{"data":"{\"profiles\":[{}]}"}"#).unwrap().code().is_err());
    }

    #[test]
    fn reads_a_page_of_mobalytics() {
        let state = r#"{"poe2State":{"x":[0,{"document":{"data":{"data":{"name":"Ice Shot","buildVariants":{"values":[
            {"id":"9","passiveTree":{"mainTree":{"selectedSlugs":["node-50459","node-4"]}}},
            {"id":"2","passiveTree":{"mainTree":{"selectedSlugs":["node-4","node-x"]},"set1Tree":null,"set2Tree":{"selectedSlugs":["node-52"]},"ascendancyTree":{"selectedSlugs":["node-42416","node-41875"]},
                "attributeNodes":[{"attribute":"any","nodeSlug":"node-1"},{"attribute":"dex","nodeSlug":"node-1140"}],"choiceNodes":null,
                "jewels":[{"jewelSlug":"emerald","nodeSlug":"node-2491","isUnique":false,"prefixSlugs":["JewelIgniteChance"],"suffixSlugs":[]}]},
             "skillGems":{"gems":[{"activeSkill":{"gemSlug":"ice-shot","level":null},"subSkills":[{"gemSlug":"rapid-attacks-ii"},{"gemSlug":"nothing"}]}]},
             "equipment":{"amulet":{"commonItem":{"name":"Stellar Amulet","isUnique":false,"explicitDescriptions":[{"description":"+30 to Spirit"}]},"anointment":{"slug":"anointment-melee31"}},
                "mainHand":{"set1":{"commonItem":{"name":"Obliterator Bow","isUnique":false,"explicitDescriptions":[]}},"set2":null},
                "flask2":{"commonItem":{"name":"Astramentis","isUnique":true,"explicitDescriptions":[]}},"extraRing":null}}]}},
            "author":{"name":"Somebody"},
            "tags":{"data":[{"groupSlug":"class","slug":"ranger"},{"groupSlug":"ascendancy","slug":"deadeye"}]},
            "content":[{"data":{"childrenVariants":[{"id":"2","title":"ACT 1","description":{"value":{"root":{"children":[{"type":"paragraph","children":[{"type":"text","text":"Take "},{"type":"static-data-widget","label":"Ice Shot"}]}]}}}},{"id":"9","title":"ACT 2"}]}}]}}}]}}"#;
        let b = build(mobalytics(&format!("<script>window.__PRELOADED_STATE__ = {state};</script>")).unwrap());
        assert_eq!((b.class.as_str(), b.ascendancy.as_str()), ("Ranger", "Deadeye"));
        assert_eq!(b.trees.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["ACT 1", "ACT 2"]);
        let p = &b.trees[0].1;
        assert_eq!(p.taken, BTreeMap::from([(4, 0), (52, 2), (42416, 0)]));
        assert_eq!(p.choices.get(&42416), Some(&41875));
        let gems = &b.skills[0].1[0].gems;
        assert_eq!(gems.iter().map(|g| (g.name.as_str(), g.level, g.support)).collect::<Vec<_>>(), [("Ice Shot", 0, false), ("Rapid Attacks II", 0, true)]);
        let worn = &b.gear[0].1;
        assert_eq!(worn.iter().map(|g| (g.slot.as_str(), g.rarity.as_str(), g.name.as_str())).collect::<Vec<_>>(), [("Main hand", "NORMAL", "Obliterator Bow"), ("Amulet", "RARE", "Stellar Amulet"), ("Mana flask", "UNIQUE", "Astramentis"), ("Jewel", "RARE", "Emerald")]);
        assert_eq!(worn[1].mods, ["+30 to Spirit"]);
        assert!(worn[1].implicits[0].starts_with("Allocates "));
        assert_eq!(worn[3].mods, ["15% increased Flammability Magnitude"]);
        assert!(b.notes.contains("Somebody") && b.notes.contains("Take Ice Shot"));
        assert!(mobalytics("<html>").is_err());
        assert!(mobalytics("__PRELOADED_STATE__={\"a\":1}").is_err());
    }

    #[test]
    fn reads_files_of_the_game() {
        let file = r#"{"name":"Titan Warrior","author":"GGG","ascendancy":"Warrior1","description":"<b>{Hit} things",
            "passives":["melee17",{"id":"strength17","additional_text":"<m>{<red>{Strength +5 is recommended}}"},{"id":"melee18","level_interval":[10,100],"weapon_set":1},{"id":"nonsense"}],
            "skills":["Metadata/Items/Gems/SkillGemBoneshatter",{"id":"Metadata/Items/Gems/SkillGemEarthshatter","additional_text":"Level 7, 20% Quality","support_skills":["Metadata/Items/Gems/SupportGemMagnifiedEffect"]}],
            "inventory_slots":[{"inventory_id":"Flask1","slot_x":1,"additional_text":"<b>{Any} mana flask"},{"inventory_id":"Amulet1","unique_name":"Astramentis"},
                {"inventory_id":"Belt1","additional_text":"<rgb(255,255,119)>{<b>{Good Belt\nRawhide Belt}}\n\n<blue>{+80 to maximum Life}"}]}"#;
        assert!(is_planner_file(file) && is_planner_file(&format!("\u{feff} {file}")));
        let s = planner_file(file).unwrap();
        assert_eq!(s.name, "Titan Warrior");
        let b = build(s);
        assert_eq!((b.class.as_str(), b.ascendancy.as_str()), ("Warrior", "Titan"));
        assert_eq!(b.trees.iter().map(|t| (t.0.as_str(), t.1.taken.len())).collect::<Vec<_>>(), [("From level 1", 2), ("From level 10", 3)]);
        assert!(b.trees[1].1.taken.values().any(|s| *s == 1));
        assert_eq!(b.trees[0].1.choices.values().collect::<Vec<_>>(), [&1]);
        assert_eq!(b.skills[0].1.iter().map(|g| (g.gems.len(), g.gems[0].level)).collect::<Vec<_>>(), [(1, 0), (2, 7)]);
        let worn = &b.gear[0].1;
        assert_eq!(worn.iter().map(|g| (g.slot.as_str(), g.name.as_str(), g.mods.len())).collect::<Vec<_>>(), [("Amulet", "Astramentis", 0), ("Belt", "Good Belt", 1)]);
        assert!(b.notes.contains("Hit things") && b.notes.contains("Flask 2: Any mana flask"), "{}", b.notes);
        // Without an ascendancy the tree tells the class.
        let start = &TREE.classes.iter().find(|c| c.name == "Ranger").unwrap();
        let first = TREE.edges.iter().find_map(|e| if e.a == start.start { Some(e.b) } else if e.b == start.start { Some(e.a) } else { None }).unwrap();
        let file = format!(r#"{{"name":"","passives":["{}"]}}"#, TREE.log_name(first));
        assert_eq!(build(planner_file(&file).unwrap()).class, "Ranger");
        assert!(planner_file(r#"{"passives":["#).is_err());
        assert!(planner_file(r#"{"passives":[]}"#).unwrap().code().is_err());
    }

    #[test]
    fn markup() {
        assert_eq!(unmarked("<m>{<red>{Strength}} < 5 {x}"), "Strength < 5 x");
        assert_eq!(unmarked("a <b> c"), "a <b> c");
        assert_eq!(unmarked("<"), "<");
        assert_eq!(unmarked("ä<i>{õ}"), "äõ");
    }

    /// Run by hand with files from the websites: SHEET_SAMPLES=folder
    #[test]
    fn samples() {
        let Ok(dir) = std::env::var("SHEET_SAMPLES") else { return };
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().map(|f| f.path()).collect();
        files.sort();
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            let sheet = match f.extension().and_then(|e| e.to_str()) {
                Some("json") => maxroll(&text),
                Some("html") => mobalytics(&text),
                Some("build") => planner_file(&text),
                _ => continue,
            };
            println!("== {}", f.file_name().unwrap().to_string_lossy());
            let sheet = match sheet {
                Ok(s) => s,
                Err(e) => {
                    println!("   {e}");
                    continue;
                }
            };
            let wanted: Vec<usize> = sheet.trees.iter().map(|t| t.1.taken.len()).collect();
            println!("   {}", sheet.name);
            let b = build(sheet);
            println!("   {} {} {}, notes {}", b.class, b.ascendancy, b.level, b.notes.len());
            for (i, t) in b.trees.iter().enumerate() {
                let hidden = t.1.taken.keys().filter(|id| !t.1.shows(TREE.node(TREE.index(**id).unwrap()))).count();
                let p = t.1.points();
                println!("   tree {:?}: {} of {}, hidden {hidden}, used {} asc {} sets {:?}, choices {}", t.0, t.1.taken.len(), wanted.get(i).unwrap_or(&0), p.used, p.ascendancy, p.sets, t.1.choices.len());
            }
            for s in &b.skills {
                println!("   skills {:?}: {}", s.0, s.1.iter().map(|g| format!("{}+{}", g.gems[0].name, g.gems.len() - 1)).collect::<Vec<_>>().join(", "));
            }
            for s in &b.gear {
                println!("   gear {:?}: {}", s.0, s.1.iter().map(|g| format!("{}={} [{}] {}/{}", g.slot, g.name, g.rarity, g.implicits.len(), g.mods.len())).collect::<Vec<_>>().join(", "));
            }
            if std::env::var("SHEET_LONG").is_ok() {
                for g in &b.gear[b.gear.len() - 1].1 {
                    println!("     {} | {} | {:?} | {:?}", g.name, g.base, g.implicits, g.mods);
                }
                println!("{}", b.notes);
            }
        }
    }
}
