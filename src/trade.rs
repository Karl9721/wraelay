//! Price check on the official trade site (pathofexile.com/trade2).

use crate::{
    item::{self, Item, Mod, Origin},
    net::{self, DAY},
    sys,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

const API: &str = "https://www.pathofexile.com/api/trade2";

// ---------------------------------------------------------------- statistics

/// All modifiers that the trade site can search for, by their text.
pub struct Stats {
    by_key: HashMap<String, Vec<Stat>>,
    /// From a simplified text to its key, for texts that the game writes a little differently.
    loose: HashMap<String, String>,
}

struct Stat {
    /// Such as `explicit.stat_3299347043`.
    id: String,
    /// `Local`, `Jewel`, … when several statistics have the same text.
    tag: String,
}

impl Stats {
    pub fn fetch() -> Result<Stats, String> {
        net::get(&format!("{API}/data/stats"), DAY).and_then(|b| Stats::parse(&b))
    }

    fn parse(data: &[u8]) -> Result<Stats, String> {
        #[derive(Deserialize)]
        struct Reply {
            result: Vec<Group>,
        }
        #[derive(Deserialize)]
        struct Group {
            entries: Vec<Entry>,
        }
        #[derive(Deserialize)]
        struct Entry {
            id: String,
            text: String,
        }
        let r: Reply = serde_json::from_slice(data).map_err(|e| format!("the trade site sent its modifier list in an unexpected form: {e}"))?;
        let mut by_key: HashMap<String, Vec<Stat>> = HashMap::new();
        for e in r.result.into_iter().flat_map(|g| g.entries) {
            let (text, tag) = match e.text.strip_suffix(')').and_then(|t| t.rsplit_once(" (")) {
                Some((t, tag)) if !tag.contains('#') => (t, tag),
                _ => (e.text.as_str(), ""),
            };
            by_key.entry(item::key(text)).or_default().push(Stat { tag: tag.into(), id: e.id });
        }
        let loose = by_key.keys().map(|k| (loose(k), k.clone())).collect();
        Ok(Stats { by_key, loose })
    }

    /// Finds a modifier. The second value is -1 if the site counts it the other way round
    /// (`10% reduced` is searched as -10% increased).
    fn find(&self, text: &str, origin: Origin, class: &str) -> Option<(&str, f64)> {
        let pick = |key: &str| {
            let all = self.by_key.get(key)?;
            let fits = |s: &&Stat| match s.tag.as_str() {
                "" => 1,
                "Local" if is_weapon(class) || is_armour(class) => 2,
                t if class.starts_with(t) || class.ends_with(&format!("{t}s")) => 2,
                "Global" => 1,
                _ => 0,
            };
            let in_group = |g: &str| all.iter().filter(|s| s.id.split('.').next() == Some(g)).max_by_key(fits);
            in_group(origin.trade_group()).or_else(|| in_group("explicit")).map(|s| s.id.as_str())
        };
        let key = item::key(text);
        if let Some(id) = pick(&key) {
            return Some((id, 1.0));
        }
        for (a, b) in [("reduced", "increased"), ("less", "more"), ("increased", "reduced")] {
            if text.contains(a)
                && let Some(id) = pick(&item::key(&text.replace(a, b)))
            {
                return Some((id, -1.0));
            }
        }
        self.loose.get(&loose(&key)).and_then(|k| pick(k)).map(|id| (id, 1.0))
    }
}

/// `Has # Charm Slots` and `# Charm Slot` are the same thing.
fn loose(key: &str) -> String {
    let key = key.to_lowercase();
    let words = key.strip_prefix("has ").unwrap_or(&key).split(' ').map(|w| match w {
        "a" | "an" => "#",
        w if w.len() > 3 => w.strip_suffix('s').unwrap_or(w),
        w => w,
    });
    words.collect::<Vec<_>>().join(" ")
}

fn is_weapon(class: &str) -> bool {
    category(class).is_some_and(|c| c.starts_with("weapon"))
}

fn is_armour(class: &str) -> bool {
    category(class).is_some_and(|c| c.starts_with("armour"))
}

/// The site's category for an item class.
fn category(class: &str) -> Option<&'static str> {
    Some(match class {
        "Claws" => "weapon.claw",
        "Daggers" => "weapon.dagger",
        "One Hand Swords" => "weapon.onesword",
        "One Hand Axes" => "weapon.oneaxe",
        "One Hand Maces" => "weapon.onemace",
        "Spears" => "weapon.spear",
        "Flails" => "weapon.flail",
        "Two Hand Swords" => "weapon.twosword",
        "Two Hand Axes" => "weapon.twoaxe",
        "Two Hand Maces" => "weapon.twomace",
        "Quarterstaves" => "weapon.warstaff",
        "Talismans" => "weapon.talisman",
        "Bows" => "weapon.bow",
        "Crossbows" => "weapon.crossbow",
        "Wands" => "weapon.wand",
        "Sceptres" => "weapon.sceptre",
        "Staves" => "weapon.staff",
        "Traps" => "weapon.trap",
        "Fishing Rods" => "weapon.rod",
        "Helmets" => "armour.helmet",
        "Body Armours" => "armour.chest",
        "Gloves" => "armour.gloves",
        "Boots" => "armour.boots",
        "Quivers" => "armour.quiver",
        "Shields" => "armour.shield",
        "Foci" => "armour.focus",
        "Bucklers" => "armour.buckler",
        "Amulets" => "accessory.amulet",
        "Belts" => "accessory.belt",
        "Rings" => "accessory.ring",
        "Jewels" => "jewel",
        "Life Flasks" => "flask.life",
        "Mana Flasks" => "flask.mana",
        "Charms" => "flask.charm",
        "Waystones" => "map.waystone",
        "Tablet" | "Tablets" => "map.tablet",
        "Relics" => "sanctum.relic",
        _ => return None,
    })
}

// ---------------------------------------------------------------- what to search for

pub enum What {
    Stat(String),
    /// A value of the whole item: filter group and name.
    Filter(&'static str, &'static str),
}

/// One condition that the user can switch on and off.
pub struct Line {
    pub text: String,
    pub note: String,
    /// `None`: the site does not know this modifier.
    pub what: Option<What>,
    pub min: String,
    pub on: bool,
    pub origin: Option<Origin>,
}

/// The lowest value that still counts as similar.
fn at_least(v: f64) -> String {
    let m = match v {
        v if v >= 10.0 && v.fract() == 0.0 => (v * 0.9).floor(),
        v if v > 0.0 && v.fract() != 0.0 => (v * 9.0).floor() / 10.0,
        v => v,
    };
    format!("{m}")
}

const ELEMENTAL: [&str; 3] = ["#% to Fire Resistance", "#% to Cold Resistance", "#% to Lightning Resistance"];

pub fn lines(it: &Item, stats: &Stats) -> Vec<Line> {
    let mut out = Vec::new();
    let unique = it.rarity == "Unique";
    let mut whole = |text: String, name: &'static str, v: f64, on: bool| {
        out.push(Line { text, note: String::new(), what: Some(What::Filter("equipment_filters", name)), min: at_least(v), on, origin: None });
    };
    let weapon = it.dps();
    if let Some((phys, ele, chaos)) = weapon {
        let total = phys + ele + chaos;
        whole(format!("Damage per second {total:.0}"), "dps", total.round(), !unique);
        if phys > 0.0 && ele > 0.0 {
            whole(format!("Physical {phys:.0}"), "pdps", phys.round(), false);
            whole(format!("Elemental {ele:.0}"), "edps", ele.round(), false);
        }
    }
    for (prop, name) in [
        ("Armour", "ar"),
        ("Evasion Rating", "ev"),
        ("Energy Shield", "es"),
        ("Runic Ward", "ward"),
        ("Block chance", "block"),
        ("Spirit", "spirit"),
    ] {
        if let Some(v) = it.prop(prop).and_then(|p| item::numbers(p).first().copied()) {
            whole(format!("{prop} {v}"), name, v, false);
        }
    }

    // Resistances are interchangeable, so their sum says more than the single ones.
    let sum: f64 = it
        .mods
        .iter()
        .map(|m| {
            let k = m.key();
            let n = if ELEMENTAL.contains(&k.as_str()) { 1.0 } else if k == "#% to all Elemental Resistances" { 3.0 } else { 0.0 };
            n * m.value().unwrap_or(0.0)
        })
        .sum();
    let summed = sum > 0.0 && !unique;
    if summed {
        out.push(Line {
            text: format!("{sum}% elemental resistances together"),
            note: String::new(),
            what: Some(What::Stat("pseudo.pseudo_total_elemental_resistance".into())),
            min: at_least(sum),
            on: true,
            origin: None,
        });
    }

    let mut i = 0;
    while i < it.mods.len() {
        let m = &it.mods[i];
        let mut text = m.short();
        let mut hit = stats.find(&m.text, m.origin, &it.class);
        // Some modifiers have two lines.
        if hit.is_none()
            && let Some(next) = it.mods.get(i + 1)
        {
            hit = stats.find(&format!("{} {}", m.text, next.text), m.origin, &it.class);
            if hit.is_some() {
                text = format!("{text} {}", next.short());
                i += 1;
            }
        }
        i += 1;
        let key = m.key();
        let in_total = summed && (ELEMENTAL.contains(&key.as_str()) || key == "#% to all Elemental Resistances");
        let in_dps = weapon.is_some() && m.origin != Origin::Skill && (key.ends_with(" Damage") || key.ends_with("increased Attack Speed"));
        let usual = matches!(m.origin, Origin::Explicit | Origin::Fractured | Origin::Desecrated | Origin::Crafted);
        out.push(Line {
            text,
            note: note(m),
            on: hit.is_some() && usual && !unique && !in_total && !in_dps,
            min: m.value().zip(hit).map(|(v, (_, sign))| at_least(v * sign)).unwrap_or_default(),
            what: hit.map(|(id, _)| What::Stat(id.into())),
            origin: Some(m.origin),
        });
    }
    out
}

fn note(m: &Mod) -> String {
    let side = match m.side.as_str() {
        "Prefix" => "prefix",
        "Suffix" => "suffix",
        _ => match m.origin {
            Origin::Explicit => "",
            Origin::Implicit => "implicit",
            Origin::Rune => "rune",
            Origin::Enchant => "enchant",
            Origin::Crafted => "crafted",
            Origin::Fractured => "fractured",
            Origin::Desecrated => "desecrated",
            Origin::Skill => "",
        },
    };
    let tier = m.tier.map(|t| format!("T{t}")).unwrap_or_default();
    let place = [tier.as_str(), side].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    let roll = m.roll().map(|r| format!("{:.0}% of its range", r * 100.0));
    [place, roll.unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

/// Further conditions that are not modifiers.
pub struct Options {
    /// How many of the chosen modifiers must match.
    pub needed: usize,
    /// Only this base type.
    pub base: Option<String>,
    pub level: Option<u32>,
    /// Also listings whose seller has to be online and met in person.
    pub in_person: bool,
}

/// The query as the site expects it.
pub fn query(it: &Item, lines: &[Line], o: &Options) -> Value {
    let min = |l: &Line| l.min.trim().replace(',', ".").parse::<f64>().ok().map_or(json!({}), |m| json!({ "min": m }));
    let mut filters = serde_json::Map::new();
    let mut add = |group: &str, name: &str, v: Value| {
        let g = filters.entry(group.to_string()).or_insert_with(|| json!({ "filters": {} }));
        g["filters"][name] = v;
    };
    let mut q = json!({ "status": { "option": if o.in_person { "available" } else { "securable" } } });
    let stats: Vec<Value> = lines
        .iter()
        .filter(|l| l.on)
        .filter_map(|l| match l.what.as_ref()? {
            What::Stat(id) => Some(json!({ "id": id, "value": min(l) })),
            What::Filter(group, name) => {
                add(group, name, min(l));
                None
            }
        })
        .collect();
    let gem = it.rarity == "Gem" || it.class.ends_with("Gems");
    let plain = it.name.trim_start_matches("Superior ");
    if it.rarity == "Unique" {
        if !it.unidentified {
            q["name"] = json!(plain);
        }
        q["type"] = json!(it.base.trim_start_matches("Superior "));
    } else if gem || category(&it.class).is_none() {
        q["type"] = json!(plain);
    } else {
        match &o.base {
            Some(b) => q["type"] = json!(b),
            None => add("type_filters", "category", json!({ "option": category(&it.class) })),
        }
        add("type_filters", "rarity", json!({ "option": if it.rarity == "Normal" { "normal" } else { "nonunique" } }));
    }
    if let Some(l) = o.level {
        add("type_filters", "ilvl", json!({ "min": l }));
    }
    if gem {
        let n = |p: &str| it.prop(p).and_then(|v| item::numbers(v).first().copied());
        if let Some(l) = n("Level") {
            add("misc_filters", "gem_level", json!({ "min": l }));
        }
        if let Some(v) = n("Quality") {
            add("type_filters", "quality", json!({ "min": v }));
        }
    }
    let n = stats.len();
    q["stats"] = if o.needed > 0 && o.needed < n {
        json!([{ "type": "count", "value": { "min": o.needed }, "filters": stats }])
    } else {
        json!([{ "type": "and", "filters": stats }])
    };
    if !filters.is_empty() {
        q["filters"] = filters.into();
    }
    json!({ "query": q, "sort": { "price": "asc" } })
}

// ---------------------------------------------------------------- asking the site

/// The two kinds of requests have separate limits. The earliest time for the next one:
static NEXT: Mutex<[Option<Instant>; 2]> = Mutex::new([None, None]);

#[derive(Clone, Copy)]
enum Ask {
    Search = 0,
    Fetch = 1,
}

/// Sends a request, but never faster than the site allows.
fn ask(kind: Ask, url: &str, body: Option<&str>) -> Result<Vec<u8>, String> {
    let next = NEXT.lock().unwrap()[kind as usize];
    if let Some(wait) = next.and_then(|t| t.checked_duration_since(Instant::now())) {
        if wait > Duration::from_secs(11) {
            return Err(format!("The trade site allows the next search in {} seconds.", wait.as_secs() + 1));
        }
        std::thread::sleep(wait);
    }
    let r = net::request(url, body)?;
    let wait = match r.status {
        429 => r.header("retry-after").and_then(|v| v.parse().ok()).or(Some(60)),
        _ => limit_wait(r.header("x-rate-limit-ip"), r.header("x-rate-limit-ip-state")),
    };
    if let Some(s) = wait {
        NEXT.lock().unwrap()[kind as usize] = Some(Instant::now() + Duration::from_secs(s));
        if r.status == 429 {
            return Err(format!("The trade site allows the next search in {s} seconds."));
        }
    }
    if r.status == 400 {
        let why = serde_json::from_slice::<Value>(&r.body).ok().and_then(|v| Some(v["error"]["message"].as_str()?.to_string()));
        return Err(format!("The trade site did not accept this search: {}", why.unwrap_or_default()));
    }
    r.ok(url)
}

/// How many seconds to wait. Both headers are lists of `count:period:penalty`: what is allowed
/// and what was used.
fn limit_wait(rules: Option<&str>, state: Option<&str>) -> Option<u64> {
    let read = |s: &str| -> Vec<[u64; 3]> {
        s.split(',')
            .filter_map(|p| {
                let mut n = p.split(':').map(|x| x.trim().parse::<u64>());
                Some([n.next()?.ok()?, n.next()?.ok()?, n.next()?.ok()?])
            })
            .collect()
    };
    let (rules, state) = (read(rules?), read(state?));
    rules
        .iter()
        .zip(&state)
        .filter_map(|([allowed, period, _], [used, _, penalty])| match *penalty {
            0 => (used >= allowed).then_some(*period),
            p => Some(p),
        })
        .max()
}

pub struct Offer {
    pub amount: f64,
    pub currency: String,
    pub seller: String,
    /// Unix time.
    pub listed: u64,
    pub level: u64,
    pub mods: Vec<String>,
}

pub struct Found {
    pub total: u64,
    pub offers: Vec<Offer>,
    pub link: String,
}

pub fn link(league: &str, rest: &str) -> String {
    format!("https://www.pathofexile.com/trade2/search/poe2/{}{rest}", net::encode(league))
}

/// Searches and reads the cheapest ten offers.
pub fn search(league: &str, q: &Value) -> Result<Found, String> {
    let bad = |_| "The trade site answered in an unexpected form.".to_string();
    let url = format!("{API}/search/poe2/{}", net::encode(league));
    let r: Value = serde_json::from_slice(&ask(Ask::Search, &url, Some(&q.to_string()))?).map_err(bad)?;
    let id = r["id"].as_str().unwrap_or_default();
    let ids: Vec<&str> = r["result"].as_array().into_iter().flatten().filter_map(Value::as_str).take(10).collect();
    let mut f = Found { total: r["total"].as_u64().unwrap_or(0), offers: Vec::new(), link: link(league, &format!("/{id}")) };
    if ids.is_empty() {
        return Ok(f);
    }
    let url = format!("{API}/fetch/{}?query={id}&realm=poe2", ids.join(","));
    let r: Value = serde_json::from_slice(&ask(Ask::Fetch, &url, None)?).map_err(bad)?;
    f.offers = r["result"].as_array().into_iter().flatten().filter_map(offer).collect();
    Ok(f)
}

fn offer(v: &Value) -> Option<Offer> {
    let (l, it) = (&v["listing"], &v["item"]);
    let mut mods = Vec::new();
    for group in ["implicitMods", "explicitMods", "fracturedMods", "craftedMods", "desecratedMods", "runeMods", "enchantMods"] {
        for m in it[group].as_array().into_iter().flatten() {
            let text = m.as_str().or_else(|| m["description"].as_str())?;
            mods.push(plain(text));
        }
    }
    Some(Offer {
        amount: l["price"]["amount"].as_f64()?,
        currency: l["price"]["currency"].as_str()?.to_string(),
        seller: l["account"]["name"].as_str().unwrap_or_default().split('#').next().unwrap_or_default().to_string(),
        listed: l["indexed"].as_str().and_then(sys::parse_time).unwrap_or(0),
        level: it["ilvl"].as_u64().unwrap_or(0),
        mods,
    })
}

/// Removes the site's markup: `[ItemRarity|Rarity of Items]` becomes `Rarity of Items`.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(a) = rest.find('[') {
        let Some(b) = rest[a..].find(']').map(|b| a + b) else { break };
        out.push_str(&rest[..a]);
        out.push_str(rest[a + 1..b].rsplit('|').next().unwrap_or_default());
        rest = &rest[b + 1..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats() -> Stats {
        Stats::parse(
            br##"{"result":[{"id":"explicit","entries":[
            {"id":"explicit.stat_1","text":"# to maximum Life"},{"id":"explicit.stat_2","text":"#% increased Attack Speed"},
            {"id":"explicit.stat_3","text":"#% increased Attack Speed (Local)"},{"id":"explicit.stat_4","text":"#% to Fire Resistance"},
            {"id":"explicit.stat_5","text":"Spells fire # additional Projectiles\nSpells fire Projectiles in a circle"},
            {"id":"explicit.stat_6","text":"Ignites spread to enemies within 1.5 metres"},{"id":"explicit.stat_7","text":"Adds # to # Cold Damage"}]},
            {"id":"implicit","entries":[{"id":"implicit.stat_1","text":"# to maximum Life"},{"id":"implicit.stat_2","text":"# Charm Slot (Global)"}]}]}"##,
        )
        .unwrap()
    }

    fn item(class: &str, mods: &str) -> Item {
        item::parse(&format!("Item Class: {class}\nRarity: Rare\nDoom Loop\nGold Ring\n--------\nItem Level: 80\n--------\n{mods}\n")).unwrap()
    }

    #[test]
    fn finds_statistics() {
        let s = stats();
        assert_eq!(s.find("+54(40-60) to maximum Life", Origin::Explicit, "Rings"), Some(("explicit.stat_1", 1.0)));
        assert_eq!(s.find("+54 to maximum Life", Origin::Implicit, "Rings"), Some(("implicit.stat_1", 1.0)));
        assert_eq!(s.find("+54 to maximum Life", Origin::Fractured, "Rings"), Some(("explicit.stat_1", 1.0)));
        assert_eq!(s.find("12% increased Attack Speed", Origin::Explicit, "Rings"), Some(("explicit.stat_2", 1.0)));
        assert_eq!(s.find("12% increased Attack Speed", Origin::Explicit, "Bows"), Some(("explicit.stat_3", 1.0)));
        assert_eq!(s.find("5% reduced Attack Speed", Origin::Explicit, "Rings"), Some(("explicit.stat_2", -1.0)));
        assert_eq!(s.find("Ignites spread to enemies within 1.5 metres", Origin::Explicit, "Rings"), Some(("explicit.stat_6", 1.0)));
        assert_eq!(s.find("Has 2(1-3) Charm Slots", Origin::Implicit, "Belts"), Some(("implicit.stat_2", 1.0)));
        assert_eq!(s.find("Something new", Origin::Explicit, "Rings"), None);
    }

    #[test]
    fn builds_a_query() {
        let it = item("Rings", "+90 to maximum Life\n+34% to Fire Resistance\n5% reduced Attack Speed\nSpells fire 2 additional Projectiles\nSpells fire Projectiles in a circle\nUnknown thing 7");
        let l = lines(&it, &stats());
        let show: Vec<_> = l.iter().map(|l| (l.text.as_str(), l.min.as_str(), l.on)).collect();
        assert_eq!(
            show,
            [
                ("34% elemental resistances together", "30", true),
                ("+90 to maximum Life", "81", true),
                ("+34% to Fire Resistance", "30", false),
                ("5% reduced Attack Speed", "-5", true),
                ("Spells fire 2 additional Projectiles Spells fire Projectiles in a circle", "2", true),
                ("Unknown thing 7", "", false),
            ]
        );
        let q = query(&it, &l, &Options { needed: 3, base: None, level: Some(80), in_person: false });
        assert_eq!(q["query"]["filters"]["type_filters"]["filters"], json!({"category":{"option":"accessory.ring"},"rarity":{"option":"nonunique"},"ilvl":{"min":80}}));
        assert_eq!(q["query"]["stats"][0]["type"], "count");
        assert_eq!(q["query"]["stats"][0]["filters"][1], json!({"id":"explicit.stat_1","value":{"min":81.0}}));
        let all = query(&it, &l, &Options { needed: 4, base: Some("Gold Ring".into()), level: None, in_person: true });
        assert_eq!((&all["query"]["stats"][0]["type"], &all["query"]["type"], &all["query"]["status"]["option"]), (&json!("and"), &json!("Gold Ring"), &json!("available")));
    }

    #[test]
    fn notes() {
        let it = item("Rings", "{ Prefix Modifier \"Virile\" (Tier: 3) — Life }\n+54(40-60) to maximum Life\n{ Suffix Modifier \"of X\" (Tier: 1) }\nSomething without numbers of Life");
        assert_eq!(it.mods.iter().map(note).collect::<Vec<_>>(), ["T3 prefix, 70% of its range", "T1 suffix"]);
    }

    #[test]
    fn waits_as_told() {
        let rules = Some("5:10:60,15:60:300");
        assert_eq!(limit_wait(rules, Some("1:10:0,1:60:0")), None);
        assert_eq!(limit_wait(rules, Some("5:10:0,5:60:0")), Some(10));
        assert_eq!(limit_wait(rules, Some("5:10:0,15:60:0")), Some(60));
        assert_eq!(limit_wait(rules, Some("6:10:60,7:60:0")), Some(60));
        assert_eq!(limit_wait(None, None), None);
    }

    #[test]
    fn markup() {
        assert_eq!(plain("13% increased [ItemRarity|Rarity of Items] found by [Cold]"), "13% increased Rarity of Items found by Cold");
    }

    #[test]
    fn reads_an_offer() {
        let o = offer(&json!({"listing":{"indexed":"2026-12-13T13:19:28Z","price":{"amount":1,"currency":"chaos"},"account":{"name":"Abc#2124"}},
            "item":{"baseType":"Gold Ring","ilvl":80,"explicitMods":[{"description":"+90 to maximum Life"},"+1 to [X|Y]"]}})).unwrap();
        assert_eq!((o.amount, o.currency.as_str(), o.seller.as_str(), o.level), (1.0, "chaos", "Abc", 80));
        assert_eq!((o.listed, o.mods), (1_797_167_968, vec!["+90 to maximum Life".to_string(), "+1 to Y".into()]));
    }
}
