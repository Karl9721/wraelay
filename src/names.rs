//! What build websites call by number or code, as readable names. `data/names.py` makes the table.

use std::{
    collections::{BTreeMap, HashMap},
    io::Read,
    sync::LazyLock,
};

pub struct Names {
    gems: HashMap<&'static str, &'static str>,
    /// Gems by a name like `ice-shot`, as websites write it in addresses.
    slugs: HashMap<String, &'static str>,
    bases: HashMap<&'static str, &'static str>,
    /// Base of a unique item by its name.
    uniques: HashMap<&'static str, &'static str>,
    pictures: HashMap<&'static str, &'static str>,
    mods: HashMap<&'static str, Vec<&'static str>>,
    jewels: HashMap<&'static str, &'static str>,
}

/// It is only unpacked when a build is added, which happens rarely.
pub static NAMES: LazyLock<Names> = LazyLock::new(|| {
    let mut text = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("../assets/names.tsv.gz")[..]).read_to_string(&mut text).expect("the names are part of the program");
    Names::read(text.leak())
});

/// `Beira's Anguish` as `beiras-anguish`.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().filter(|c| !matches!(c, '\'' | '’')).flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').into()
}

impl Names {
    fn read(text: &'static str) -> Names {
        let mut n = Names {
            gems: HashMap::new(),
            slugs: HashMap::new(),
            bases: HashMap::new(),
            uniques: HashMap::new(),
            pictures: HashMap::new(),
            mods: HashMap::new(),
            jewels: HashMap::new(),
        };
        for l in text.lines() {
            let f: Vec<&'static str> = l.split('\t').collect();
            match f[..] {
                ["G", id, name] => {
                    n.gems.insert(id, name);
                    n.slugs.entry(slug(name)).or_insert(id);
                }
                ["B", id, name] => drop(n.bases.insert(id, name)),
                ["U", name, base, pictures] => {
                    n.uniques.insert(name, base);
                    n.pictures.extend(pictures.split(',').filter(|p| !p.is_empty()).map(|p| (p, name)));
                }
                ["M", stats, text] => n.mods.entry(stats).or_default().push(text),
                ["J", id, text] => drop(n.jewels.insert(id, text)),
                _ => {}
            }
        }
        n
    }

    pub fn gem(&self, id: &str) -> Option<&'static str> {
        self.gems.get(id).copied()
    }

    /// The same id as one that is part of the program, if there is such a gem.
    pub fn gem_id(&self, id: &str) -> Option<&'static str> {
        self.gems.get_key_value(id).map(|(k, _)| *k)
    }

    /// Id of the gem that a website calls `ice-shot`. Supports of the first grade may lack their `-i`.
    pub fn gem_by_slug(&self, slug: &str) -> Option<&'static str> {
        self.slugs.get(slug).or_else(|| self.slugs.get(&format!("{slug}-i"))).copied()
    }

    pub fn base(&self, id: &str) -> Option<&'static str> {
        self.bases.get(id).copied()
    }

    pub fn is_base(&self, name: &str) -> bool {
        self.bases.values().any(|b| *b == name)
    }

    pub fn base_by_slug(&self, wanted: &str) -> Option<&'static str> {
        self.bases.values().find(|b| slug(b) == wanted).copied()
    }

    /// Name and base of a unique item that a website calls `beiras-anguish`.
    pub fn unique_by_slug(&self, wanted: &str) -> Option<(&'static str, &'static str)> {
        self.uniques.iter().find(|(n, _)| slug(n) == wanted).map(|(n, b)| (*n, *b))
    }

    /// Base of a unique item, empty if it is not known. `None` if there is no such item.
    pub fn unique(&self, name: &str) -> Option<&'static str> {
        self.uniques.get(name).copied()
    }

    /// Name of a unique item by the id of its picture.
    pub fn pictured(&self, id: &str) -> Option<&'static str> {
        self.pictures.get(id.trim_end_matches('_')).copied()
    }

    pub fn jewel_mod(&self, id: &str) -> Option<&'static str> {
        self.jewels.get(id).copied()
    }

    /// The lines of a modifier with these stats.
    pub fn modifier(&self, stats: &BTreeMap<String, f64>) -> Option<Vec<String>> {
        let used: Vec<(&String, &f64)> = stats.iter().filter(|(_, v)| **v != 0.0).collect();
        let key = used.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(" ");
        let all = self.mods.get(key.as_str())?;
        let less = used.iter().any(|(_, v)| **v < 0.0);
        let text = all.iter().find(|t| t.contains("{-") == less).or(all.first())?;
        let mut out = String::new();
        let mut rest = *text;
        while let Some((before, after)) = rest.split_once('{') {
            let (place, after) = after.split_once('}')?;
            out.push_str(before);
            let (n, by) = place.split_once('/').unwrap_or((place, "1"));
            let sign = if n.starts_with('-') { -1.0 } else { 1.0 };
            let v = sign * used.get(n.trim_start_matches('-').parse::<usize>().ok()?)?.1 / by.parse::<f64>().ok()?;
            // Two places are as exact as the game, and `+-5` is no number.
            if v < 0.0 && out.ends_with('+') {
                out.pop();
            }
            out.push_str(&((v * 100.0).round() / 100.0).to_string());
            rest = after;
        }
        out.push_str(rest);
        Some(out.split('|').map(str::to_string).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(all: &[(&str, f64)]) -> BTreeMap<String, f64> {
        all.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Beira's Anguish"), "beiras-anguish");
        assert_eq!(slug("Rapid Attacks II"), "rapid-attacks-ii");
        assert_eq!(slug(" Herald of Ash (1) "), "herald-of-ash-1");
    }

    #[test]
    fn names() {
        assert_eq!(NAMES.gem("Metadata/Items/Gems/SkillGemEarthshatter"), Some("Earthshatter"));
        assert_eq!(NAMES.gem_by_slug("ice-shot").and_then(|g| NAMES.gem(g)), Some("Ice Shot"));
        assert_eq!(NAMES.gem_by_slug("durability").and_then(|g| NAMES.gem(g)), Some("Durability I"));
        assert_eq!(NAMES.gem_by_slug("no-such-gem"), None);
        assert_eq!(NAMES.base("Metadata/Items/Belts/FourBelt1"), Some("Rawhide Belt"));
        assert_eq!(NAMES.unique("Astramentis"), Some("Stellar Amulet"));
        assert_eq!(NAMES.pictured("FourUniqueBootsInt3"), NAMES.pictured("FourUniqueBootsInt3_"));
        assert_eq!(NAMES.pictured("FourUniqueBootsInt3"), Some("Bones of Ullr"));
    }

    #[test]
    fn modifiers() {
        let text = |all: &[(&str, f64)]| NAMES.modifier(&stats(all)).map(|l| l.join("|"));
        assert_eq!(text(&[("base_maximum_life", 70.0)]).unwrap(), "+70 to maximum Life");
        assert_eq!(text(&[("base_movement_velocity_+%", 25.0)]).unwrap(), "25% increased Movement Speed");
        assert_eq!(text(&[("base_movement_velocity_+%", -10.0)]).unwrap(), "10% reduced Movement Speed");
        assert_eq!(text(&[("additional_strength", -5.0)]).unwrap(), "-5 to Strength");
        assert_eq!(text(&[("local_flask_gain_X_charges_every_minute", 15.0)]).unwrap(), "Gains 0.25 Charges per Second");
        let two = [("attack_maximum_added_physical_damage", 20.0), ("attack_minimum_added_physical_damage", 14.0)];
        assert_eq!(text(&two).unwrap(), "Adds 14 to 20 Physical Damage to Attacks");
        assert_eq!(text(&[("no_such_stat", 1.0)]), None);
        assert_eq!(text(&[]), None);
    }
}
