//! Binds the key in GNOME, where shortcuts are settings and not a file.

use crate::sys;
use std::{collections::BTreeSet, path::Path, time::Duration};

const KEYS: &str = "org.gnome.settings-daemon.plugins.media-keys";
const ONE: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
const FOLDER: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/";
/// Our own entry in that folder.
const OWN: &str = "wraelay/";

/// Keys that are tried one after the other if the user did not ask for a certain one.
const WISHES: [&str; 5] = ["Super+G", "Super+Shift+G", "Super+F1", "Super+Alt+G", "Super+Shift+F1"];

/// Whether this is a GNOME session.
pub fn here() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    std::env::var_os("NIRI_SOCKET").is_none() && desktop.split(':').any(|d| d.eq_ignore_ascii_case("gnome"))
}

fn gsettings(args: &[&str]) -> Result<String, String> {
    if sys::which("gsettings").is_none() {
        return Err("the program gsettings is missing (it belongs to glib)".into());
    }
    sys::capture("gsettings", args, Duration::from_secs(5)).ok_or(format!("gsettings {} failed", args.join(" ")))
}

fn at(path: &str) -> String {
    format!("{ONE}:{path}")
}

/// The texts in a list such as `['a', 'b']` or `@as []`.
fn texts(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut now: Option<(char, String)> = None;
    let mut chars = list.chars();
    while let Some(c) = chars.next() {
        match &mut now {
            None if c == '\'' || c == '"' => now = Some((c, String::new())),
            None => {}
            Some((end, t)) if c == *end => {
                out.push(std::mem::take(t));
                now = None;
            }
            Some((_, t)) => t.extend(if c == '\\' { chars.next() } else { Some(c) }),
        }
    }
    out
}

fn quoted(t: &str) -> String {
    format!("'{}'", t.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `Super+Shift+G` or `<Shift><Super>g` as a set of modifiers and a key.
fn combo(keys: &str) -> (BTreeSet<String>, String) {
    let parts: Vec<String> = keys.split(['<', '>', '+']).map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    let (key, mods) = parts.split_last().map_or((String::new(), &[][..]), |(k, m)| (k.clone(), m));
    let name = |m: &String| match m.as_str() {
        "mod" | "mod4" | "win" => "super".to_string(),
        "ctrl" | "primary" => "control".to_string(),
        "mod1" => "alt".to_string(),
        m => m.to_string(),
    };
    (mods.iter().map(name).collect(), key)
}

/// As GNOME writes it: `<Shift><Super>g`.
fn written(keys: &str) -> Result<String, String> {
    let (mods, key) = combo(keys);
    let known = |m: &str| ["super", "shift", "control", "alt"].contains(&m);
    if key.is_empty() || !mods.iter().all(|m| known(m)) {
        return Err(format!("\"{keys}\" is not a key. Examples: Super+G, Super+Shift+F1"));
    }
    // Function keys and the like have names with a capital letter.
    let key = if key.len() == 1 { key } else { key[..1].to_uppercase() + &key[1..] };
    Ok(mods.iter().map(|m| format!("<{}{}>", m[..1].to_uppercase(), &m[1..])).collect::<String>() + &key)
}

/// As people write it: `Super+Shift+G`.
fn shown(keys: &str) -> String {
    let (mods, key) = combo(keys);
    let word = |w: &str| w.chars().take(1).flat_map(char::to_uppercase).chain(w.chars().skip(1)).collect::<String>();
    let order = ["super", "control", "alt", "shift"].into_iter().filter(|m| mods.contains(*m));
    order.map(word).chain([word(&key)]).collect::<Vec<_>>().join("+")
}

fn entries() -> Result<Vec<String>, String> {
    Ok(texts(&gsettings(&["get", KEYS, "custom-keybindings"])?))
}

fn value(path: &str, name: &str) -> String {
    let text = gsettings(&["get", &at(path), name]).unwrap_or_default();
    texts(&text).into_iter().next().unwrap_or_default()
}

/// The key that opens the overlay, also one that the user has bound.
pub fn shortcut() -> Option<String> {
    let all = entries().ok()?;
    let opens = |p: &String| value(p, "command").contains("wraelay") && !value(p, "binding").is_empty();
    all.iter().find(|p| opens(p)).map(|p| shown(&value(p, "binding")))
}

/// What already uses a key: names of settings with the keys in them.
fn taken() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for schema in ["org.gnome.desktop.wm.keybindings", "org.gnome.shell.keybindings", "org.gnome.mutter.keybindings", "org.gnome.mutter.wayland.keybindings", KEYS] {
        for line in gsettings(&["list-recursively", schema]).unwrap_or_default().lines() {
            let mut words = line.splitn(3, ' ');
            let (Some(_), Some(name), Some(list)) = (words.next(), words.next(), words.next()) else { continue };
            out.extend(texts(list).into_iter().filter(|t| !t.is_empty() && !t.starts_with('/')).map(|t| (t, name.to_string())));
        }
    }
    for p in entries().unwrap_or_default().iter().filter(|p| !p.ends_with(OWN)) {
        out.push((value(p, "binding"), value(p, "name")));
    }
    out
}

/// Binds a key and says what was done.
pub fn add_key(wish: Option<&str>, program: &Path) -> Result<Vec<String>, String> {
    let all = entries()?;
    if wish.is_none()
        && let Some(k) = shortcut()
        && all.iter().any(|p| value(p, "command").split_whitespace().next().is_some_and(|w| Path::new(w.trim_matches(['"', '\''])) == program))
    {
        return Ok(vec![format!("{k} opens the overlay, as before")]);
    }
    let taken = taken();
    let user = |key: &str| taken.iter().find(|(k, _)| combo(k) == combo(key)).map(|t| &t.1);
    let key = match wish {
        Some(k) => match user(k) {
            Some(name) => return Err(format!("{k} is already in use for \"{name}\". Choose another key with --key.")),
            None => k,
        },
        None => WISHES.into_iter().find(|k| user(k).is_none()).ok_or("all the usual keys are in use; choose one with --key")?,
    };
    let own = format!("{FOLDER}{OWN}");
    let binding = written(key)?;
    for (name, text) in [("name", "Path of Exile 2 overlay"), ("command", &format!("{} toggle", program.display())), ("binding", &binding)] {
        gsettings(&["set", &at(&own), name, &quoted(text)])?;
    }
    if !all.contains(&own) {
        set_entries(all.iter().chain([&own]))?;
    }
    Ok(vec![format!("{} opens the overlay (GNOME settings, Keyboard, Custom Shortcuts)", shown(key))])
}

fn set_entries<'a>(all: impl Iterator<Item = &'a String>) -> Result<(), String> {
    let list: Vec<String> = all.map(|p| quoted(p)).collect();
    let list = if list.is_empty() { "@as []".into() } else { format!("[{}]", list.join(", ")) };
    gsettings(&["set", KEYS, "custom-keybindings", &list]).map(drop)
}

/// Removes our entry. Returns whether there was one.
pub fn remove_key() -> Result<bool, String> {
    let Ok(all) = entries() else { return Ok(false) };
    let own = format!("{FOLDER}{OWN}");
    if !all.contains(&own) {
        return Ok(false);
    }
    set_entries(all.iter().filter(|p| **p != own))?;
    gsettings(&["reset-recursively", &at(&own)])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lists() {
        assert!(texts("@as []").is_empty());
        assert_eq!(texts("['<Super>g', \"it's\", 'a\\'b']"), ["<Super>g", "it's", "a'b"]);
        assert_eq!(quoted("it's"), "'it\\'s'");
    }

    #[test]
    fn compares_and_writes_keys() {
        assert_eq!(combo("Mod+Shift+G"), combo("<Shift><Super>g"));
        assert_eq!(combo("Ctrl+F1"), combo("<Primary>F1"));
        assert_ne!(combo("<Super>g"), combo("<Super><Alt>g"));
        assert_eq!(written("Super+Shift+G").unwrap(), "<Shift><Super>g");
        assert_eq!(written("mod+f1").unwrap(), "<Super>F1");
        assert!(written("Hyper+G").is_err() && written("").is_err());
        assert_eq!(shown("<Shift><Super>g"), "Super+Shift+G");
    }
}
