//! Prices from poe.ninja: the currency exchange and unique items.

use crate::net::{self, HOUR};
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc};

/// Categories of the exchange with the names that poe.ninja uses for them.
const EXCHANGE: [(&str, &str); 15] = [
    ("Currency", "Currency"),
    ("Fragments", "Fragments"),
    ("Essences", "Essences"),
    ("Runes", "Runes"),
    ("Soul cores", "SoulCores"),
    ("Idols", "Idols"),
    ("Omens", "Ritual"),
    ("Breach", "Breach"),
    ("Delirium", "Delirium"),
    ("Expedition", "Expedition"),
    ("Abyss", "Abyss"),
    ("Verisium", "Verisium"),
    ("Forgemarks", "Forgemarks"),
    ("Uncut gems", "UncutGems"),
    ("Lineage gems", "LineageSupportGems"),
];
const UNIQUE: [(&str, &str); 8] = [
    ("Unique weapons", "UniqueWeapons"),
    ("Unique armour", "UniqueArmours"),
    ("Unique accessories", "UniqueAccessories"),
    ("Unique jewels", "UniqueJewels"),
    ("Unique flasks", "UniqueFlasks"),
    ("Unique charms", "UniqueCharms"),
    ("Unique tablets", "UniqueTablets"),
    ("Unique relics", "UniqueSanctumRelics"),
];

pub struct Price {
    pub name: String,
    /// Base type of a unique item.
    pub base: String,
    pub category: &'static str,
    pub icon: Arc<str>,
    /// Value in Divine Orbs.
    pub divine: f64,
    /// Change over the last seven days in percent.
    pub change: f32,
    /// Change compared to the first of seven days; days without trades are missing.
    pub trend: [Option<f32>; 7],
}

pub struct Prices {
    /// How many of these one Divine Orb is worth.
    pub exalted: f64,
    pub chaos: f64,
    pub list: Vec<Price>,
    by_name: HashMap<String, usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reply {
    core: Core,
    lines: Vec<RawLine>,
    #[serde(default)]
    items: Vec<RawItem>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Core {
    rates: HashMap<String, f64>,
    primary: String,
}

/// A line of the exchange refers to an item by `id`, a unique item describes itself.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawLine {
    id: serde_json::Value,
    name: Option<String>,
    base_type: Option<String>,
    icon: Option<String>,
    primary_value: Option<f64>,
    #[serde(alias = "sparkLine")]
    sparkline: Option<Spark>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Spark {
    total_change: Option<f32>,
    data: Vec<Option<f32>>,
}

#[derive(Deserialize)]
struct RawItem {
    id: String,
    name: String,
    image: Option<String>,
}

impl Prices {
    pub fn categories() -> impl Iterator<Item = &'static str> {
        EXCHANGE.iter().chain(&UNIQUE).map(|c| c.0)
    }

    #[cfg(test)]
    pub fn rates(exalted: f64, chaos: f64) -> Prices {
        Prices { exalted, chaos, list: Vec::new(), by_name: HashMap::new() }
    }

    /// Loads everything for a league. Categories that fail are left out.
    pub fn fetch(league: &str) -> Result<Prices, String> {
        let mut p = Prices { exalted: 0.0, chaos: 0.0, list: Vec::new(), by_name: HashMap::new() };
        let mut first_error = None;
        let l = net::encode(league);
        let all = EXCHANGE.iter().map(|c| (c, "exchange/current")).chain(UNIQUE.iter().map(|c| (c, "stash/current/item")));
        for ((name, id), part) in all {
            let url = format!("https://poe.ninja/poe2/api/economy/{part}/overview?league={l}&type={id}");
            match net::get_json::<Reply>(&url, HOUR) {
                Ok(r) => p.add(name, r),
                Err(e) => {
                    first_error.get_or_insert(e);
                    // Without the exchange rates nothing can be shown.
                    if p.list.is_empty() {
                        break;
                    }
                }
            }
        }
        if p.list.is_empty() {
            return Err(first_error.unwrap_or_else(|| format!("poe.ninja has no prices for {league} yet")));
        }
        for (i, x) in p.list.iter().enumerate() {
            p.by_name.entry(x.name.to_lowercase()).or_insert(i);
        }
        Ok(p)
    }

    fn add(&mut self, category: &'static str, r: Reply) {
        // Rates say how many units one `primary` is worth.
        let rate = |c: &str| if r.core.primary == c { Some(1.0) } else { r.core.rates.get(c).copied().filter(|v| *v > 0.0) };
        let Some(divine) = rate("divine") else { return };
        if self.exalted == 0.0 {
            self.exalted = rate("exalted").unwrap_or(0.0) / divine;
            self.chaos = rate("chaos").unwrap_or(0.0) / divine;
        }
        let items: HashMap<String, RawItem> = r.items.into_iter().map(|i| (i.id.clone(), i)).collect();
        for l in r.lines {
            let Some(value) = l.primary_value else { continue };
            let known = l.id.as_str().and_then(|id| items.get(id));
            let Some(name) = l.name.or_else(|| known.map(|k| k.name.clone())) else { continue };
            let spark = l.sparkline.unwrap_or_default();
            let mut trend = [None; 7];
            for (t, v) in trend.iter_mut().zip(&spark.data) {
                *t = *v;
            }
            let icon = l.icon.or_else(|| known.and_then(|k| k.image.clone())).unwrap_or_default();
            self.list.push(Price {
                name,
                base: l.base_type.unwrap_or_default(),
                category,
                icon: icon.into(),
                divine: value * divine,
                change: spark.total_change.unwrap_or(0.0),
                trend,
            });
        }
    }

    pub fn by_name(&self, name: &str) -> Option<&Price> {
        self.by_name.get(&name.to_lowercase()).map(|i| &self.list[*i])
    }

    /// `3.2 div` or `12 ex`, whichever is easier to read.
    pub fn show(&self, divine: f64) -> String {
        if divine >= 0.95 || self.exalted <= 0.0 { format!("{} div", amount(divine)) } else { format!("{} ex", amount(divine * self.exalted)) }
    }

    /// The price of something from the list. A Divine Orb itself is shown in Exalted Orbs.
    pub fn of(&self, p: &Price) -> String {
        if p.name == "Divine Orb" && self.exalted > 0.0 { format!("{} ex", amount(self.exalted)) } else { self.show(p.divine) }
    }

    /// Value of a price from the trade site in Divine Orbs.
    pub fn divines(&self, n: f64, currency: &str) -> Option<f64> {
        let name = match currency {
            "divine" => return Some(n),
            "exalted" => return (self.exalted > 0.0).then(|| n / self.exalted),
            "chaos" => return (self.chaos > 0.0).then(|| n / self.chaos),
            "alch" => "Orb of Alchemy",
            "vaal" => "Vaal Orb",
            "regal" => "Regal Orb",
            "annul" => "Orb of Annulment",
            "aug" => "Orb of Augmentation",
            "transmute" => "Orb of Transmutation",
            "chance" => "Orb of Chance",
            "mirror" => "Mirror of Kalandra",
            _ => return None,
        };
        self.by_name(name).map(|p| p.divine * n)
    }
}

/// A number with as many digits as are useful.
pub fn amount(v: f64) -> String {
    let digits = match v.abs() {
        a if a >= 100.0 => 0,
        a if a >= 10.0 => 1,
        a if a >= 0.1 => 2,
        a if a >= 0.001 => 4,
        _ => 6,
    };
    let s = format!("{v:.digits$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_kinds() {
        let mut p = Prices { exalted: 0.0, chaos: 0.0, list: vec![], by_name: HashMap::new() };
        p.add("Currency", serde_json::from_str(r#"{"core":{"items":[],"rates":{"exalted":95.0,"chaos":20.0},"primary":"divine","secondary":"chaos"},
            "lines":[{"id":"alch","primaryValue":0.01,"volumePrimaryValue":2,"sparkline":{"totalChange":97.5,"data":[null,0,-18.02]}}],
            "items":[{"id":"alch","name":"Orb of Alchemy","image":"https://x/y.webp","category":"Currency","detailsId":"a"}]}"#).unwrap());
        p.add("Unique weapons", serde_json::from_str(r#"{"core":{"items":[],"rates":{"divine":0.01,"chaos":0.2},"primary":"exalted"},
            "lines":[{"id":311,"itemId":"H","name":"Headhunter","baseType":"Heavy Belt","icon":"i","primaryValue":500,"sparkLine":{"totalChange":1,"data":[]}}]}"#).unwrap());
        assert_eq!((p.exalted, p.chaos), (95.0, 20.0));
        assert_eq!((p.list[0].name.as_str(), p.list[0].trend[2], p.show(p.list[0].divine)), ("Orb of Alchemy", Some(-18.02), "0.95 ex".to_string()));
        assert_eq!((p.list[1].base.as_str(), p.list[1].divine.round()), ("Heavy Belt", 5.0));
        assert_eq!(p.divines(190.0, "exalted"), Some(2.0));
    }

    #[test]
    fn amounts() {
        assert_eq!([amount(166.0), amount(12.34), amount(1.5), amount(0.01078), amount(2.0)], ["166", "12.3", "1.5", "0.0108", "2"]);
    }
}
