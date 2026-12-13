//! Finds niri's configuration, reads which keys are taken and adds or removes our own key.

use crate::sys;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const OWN_FILE: &str = "wraelay.kdl";
const INCLUDE: &str = "include \"wraelay.kdl\"";
const INCLUDE_NOTE: &str = "// Path of Exile 2 overlay, added by \"wraelay install\".";
const BEGIN: &str = "// wraelay begin";
const END: &str = "// wraelay end";

/// Keys that are tried one after the other if the user did not ask for a certain one.
const KEYS: [&str; 5] = ["Mod+G", "Mod+Shift+G", "Mod+F1", "Mod+Alt+G", "Mod+Shift+F1"];

/// `(26, 4)` for niri 26.04.
pub fn version() -> Option<(u32, u32)> {
    parse_version(&sys::capture("niri", &["--version"], Duration::from_secs(5))?)
}

fn parse_version(text: &str) -> Option<(u32, u32)> {
    let mut n = text.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty());
    Some((n.next()?.parse().ok()?, n.next()?.parse().ok()?))
}

/// Whether keys belong into the niri configuration: in a niri session, and where no other desktop
/// is known, for example in a text console.
pub fn here() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    std::env::var_os("NIRI_SOCKET").is_some() || (config().is_some() && (desktop.is_empty() || desktop.split(':').any(|d| d == "niri")))
}

/// The file that niri reads. A file in `/etc` cannot be changed by us.
pub fn config() -> Option<PathBuf> {
    let env = std::env::var_os("NIRI_CONFIG").filter(|v| !v.is_empty()).map(PathBuf::from);
    let user = sys::config_home().join("niri/config.kdl");
    [env, Some(user), Some("/etc/niri/config.kdl".into())].into_iter().flatten().find(|p| p.is_file())
}

#[derive(Debug, PartialEq, Clone)]
enum Token {
    /// A bare word or a string.
    Word(String),
    Open,
    Close,
    /// The end of a node: a line break or `;`.
    End,
    /// `/-`, which turns off what follows.
    Off,
}

/// Splits KDL into tokens with the position behind each of them.
fn tokens(text: &str) -> Vec<(Token, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let rest = &text[i..];
        match b[i] {
            b'\n' | b';' => {
                i += 1;
                out.push((Token::End, i));
            }
            // A backslash joins the next line to this one.
            b'\\' => i += rest.find('\n').map_or(rest.len(), |n| n + 1),
            b'{' => {
                i += 1;
                out.push((Token::Open, i));
            }
            b'}' => {
                i += 1;
                out.push((Token::Close, i));
            }
            b'/' if rest.starts_with("//") => i += rest.find('\n').unwrap_or(rest.len()),
            b'/' if rest.starts_with("/*") => {
                let mut depth = 0;
                while i < b.len() {
                    if text[i..].starts_with("/*") {
                        (depth, i) = (depth + 1, i + 2);
                    } else if text[i..].starts_with("*/") {
                        (depth, i) = (depth - 1, i + 2);
                        if depth == 0 {
                            break;
                        }
                    } else {
                        i += text[i..].chars().next().map_or(1, char::len_utf8);
                    }
                }
            }
            b'/' if rest.starts_with("/-") => {
                i += 2;
                out.push((Token::Off, i));
            }
            b'"' => {
                let mut s = String::new();
                let mut chars = rest.char_indices().skip(1);
                let mut len = rest.len();
                while let Some((at, c)) = chars.next() {
                    match c {
                        '"' => {
                            len = at + 1;
                            break;
                        }
                        '\\' => s.extend(chars.next().map(|x| x.1)),
                        c => s.push(c),
                    }
                }
                i += len;
                out.push((Token::Word(s), i));
            }
            b'r' | b'#' if raw_string(rest).is_some() => {
                let (s, len) = raw_string(rest).unwrap_or_default();
                i += len;
                out.push((Token::Word(s.into()), i));
            }
            c if c.is_ascii_whitespace() => i += 1,
            _ => {
                let len = rest.find(|c: char| c.is_whitespace() || "{};\"".contains(c)).unwrap_or(rest.len());
                i += len;
                out.push((Token::Word(rest[..len].into()), i));
            }
        }
    }
    out
}

/// `r#"text"#` with any number of `#`, and its length.
fn raw_string(s: &str) -> Option<(&str, usize)> {
    let t = s.strip_prefix('r').unwrap_or(s);
    let hashes = t.len() - t.trim_start_matches('#').len();
    let body = t[hashes..].strip_prefix('"')?;
    let end = format!("\"{}", "#".repeat(hashes));
    let n = body.find(&end)?;
    Some((&body[..n], s.len() - body.len() + n + end.len()))
}

/// Key combination and the words of its action.
type Bind = (String, Vec<String>);

/// What we need to know about a configuration file.
#[derive(Default)]
struct Scan {
    binds: Vec<Bind>,
    includes: Vec<String>,
    /// Position behind `binds {`.
    binds_at: Option<usize>,
    alt_is_mod: bool,
}

fn scan(text: &str) -> Scan {
    let mut out = Scan::default();
    // Names of the sections that we are in, and the words of the current node.
    let mut path: Vec<(String, bool)> = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut off = false;
    for (t, at) in tokens(text) {
        match t {
            Token::Word(w) => words.push(w),
            // Only whole nodes matter here, not single arguments that are turned off.
            Token::Off => off |= words.is_empty(),
            Token::Open => {
                let hidden = off || path.last().is_some_and(|p| p.1);
                let name = words.first().cloned().unwrap_or_default();
                if path.is_empty() && name == "binds" && !hidden {
                    out.binds_at.get_or_insert(at);
                }
                if path.len() == 1 && path[0].0 == "binds" && !hidden {
                    out.binds.push((name.clone(), Vec::new()));
                }
                path.push((name, hidden));
                words.clear();
                off = false;
            }
            Token::End | Token::Close => {
                let hidden = off || path.last().is_some_and(|p| p.1);
                if !words.is_empty() && !hidden {
                    let names: Vec<&str> = path.iter().map(|p| p.0.as_str()).collect();
                    match (&names[..], words[0].as_str()) {
                        ([], "include") => out.includes.extend(words.iter().skip(1).find(|w| !w.starts_with("optional=")).cloned()),
                        (["binds", _], _) => {
                            if let Some(b) = out.binds.last_mut() {
                                b.1.append(&mut words);
                            }
                        }
                        (["input"], "mod-key") => out.alt_is_mod = words.get(1).is_some_and(|k| k.eq_ignore_ascii_case("alt")),
                        _ => {}
                    }
                }
                words.clear();
                off = false;
                if t == Token::Close {
                    path.pop();
                }
            }
        }
    }
    out
}

/// The configuration together with everything it includes.
fn scan_all(file: &Path, depth: u32) -> Scan {
    scan_text(&std::fs::read_to_string(file).unwrap_or_default(), file, depth)
}

fn scan_text(text: &str, file: &Path, depth: u32) -> Scan {
    let mut all = scan(text);
    if depth < 8 {
        for name in all.includes.clone() {
            let path = match name.strip_prefix("~/") {
                Some(r) => sys::home().join(r),
                None => file.parent().unwrap_or(Path::new("/")).join(&name),
            };
            let more = scan_all(&path, depth + 1);
            all.binds.extend(more.binds);
            all.includes.extend(more.includes);
            all.alt_is_mod |= more.alt_is_mod;
        }
    }
    all
}

/// Modifiers and key in a form that can be compared.
fn combo(keys: &str, alt_is_mod: bool) -> (BTreeSet<String>, String) {
    let mut parts: Vec<String> = keys.to_lowercase().split('+').map(String::from).collect();
    let key = parts.pop().unwrap_or_default();
    let mods = parts.into_iter().map(|m| match m.as_str() {
        "mod" if alt_is_mod => "alt".into(),
        "mod" | "win" => "super".into(),
        "control" => "ctrl".into(),
        _ => m,
    });
    (mods.collect(), key)
}

/// Whether the user includes our file in their own way. `text` is the configuration without
/// our lines.
fn included(text: &str, file: &Path) -> bool {
    scan_text(text, file, 0).includes.iter().any(|i| Path::new(i).file_name().is_some_and(|n| n == OWN_FILE))
}

fn opens(b: &Bind) -> bool {
    b.1.iter().any(|w| w.contains("wraelay"))
}

/// Whether the program in a command is still there. A name without a folder is left alone.
fn works(command: &str) -> bool {
    !command.starts_with('/') || [command, command.split(' ').next().unwrap_or(command)].iter().any(|p| Path::new(p).is_file())
}

/// The key that opens the overlay, if the configuration has one.
pub fn shortcut() -> Option<String> {
    scan_all(&config()?, 0).binds.into_iter().find(opens).map(|b| b.0)
}

fn bind(key: &str, program: &Path, indent: &str, props: &str) -> String {
    let program = program.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    format!("{indent}{key}{props} {{\n{indent}    spawn \"{program}\" \"toggle\"\n{indent}}}\n")
}

/// The text without anything that `add_key` put there.
fn without_own(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.split_inclusive('\n') {
        match line.trim() {
            BEGIN => inside = true,
            END => inside = false,
            INCLUDE | INCLUDE_NOTE => {}
            _ if inside => {}
            _ => out.push_str(line),
        }
    }
    if out.len() < text.len() {
        // The empty line in front of our lines was ours as well.
        out.truncate(out.trim_end().len());
        out.push('\n');
    }
    out
}

fn valid(file: &Path) -> Result<(), String> {
    let niri = sys::which("niri").ok_or("the program niri was not found")?;
    let out = Command::new(niri).arg("validate").arg("-c").arg(file).env("NO_COLOR", "1").output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let text = [out.stderr, out.stdout].concat();
    Err(String::from_utf8_lossy(&text).trim().to_string())
}

fn backup(file: &Path) -> PathBuf {
    file.with_extension("kdl.before-wraelay")
}

/// Writes through links, so that a configuration kept elsewhere stays where it is.
fn write(file: &Path, text: &str) -> Result<(), String> {
    let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    sys::write_atomic(&real, text.as_bytes()).map_err(|e| format!("{} cannot be written: {e}", real.display()))
}

/// Adds the key that opens the overlay. Returns the key and a sentence for every step.
pub fn add_key(wish: Option<&str>, program: &Path) -> Result<(String, Vec<String>), String> {
    let file = config().ok_or("niri has no configuration file yet (~/.config/niri/config.kdl)")?;
    if file.starts_with("/etc") {
        return Err(format!("niri uses {}, which only root can change. Copy it to ~/.config/niri/config.kdl first.", file.display()));
    }
    let before = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    valid(&file).map_err(|e| format!("the niri configuration already has an error, so it was not changed:\n{e}"))?;
    let own = file.parent().unwrap_or(Path::new("/")).join(OWN_FILE);
    let own_before = std::fs::read_to_string(&own).ok();
    let clean = without_own(&before);

    let all = scan_all(&file, 0);
    // A key from an earlier installation stays, and so does one that the user wrote.
    if wish.is_none()
        && let Some((key, action)) = all.binds.iter().find(|b| opens(b))
        && action.iter().any(|w| w.contains("wraelay") && works(w))
    {
        return Ok((key.clone(), vec![format!("{key} opens the overlay, as before")]));
    }
    let taken = |key: &str| {
        let same = |b: &&Bind| combo(&b.0, all.alt_is_mod) == combo(key, all.alt_is_mod);
        all.binds.iter().filter(|b| !opens(b)).find(same)
    };
    let key = match wish {
        Some(k) => match taken(k) {
            Some((_, action)) => return Err(format!("{k} is already in use for \"{}\". Choose another key with --key.", action.join(" "))),
            None => k.to_string(),
        },
        None => KEYS.iter().find(|k| taken(k).is_none()).ok_or("all the usual keys are in use; choose one with --key")?.to_string(),
    };

    let includes = version().is_some_and(|v| v >= (25, 11));
    let already = included(&clean, &file);
    let put_back = || {
        write(&file, &before)?;
        match &own_before {
            Some(t) => write(&own, t),
            None => {
                std::fs::remove_file(&own).ok();
                Ok(())
            }
        }
    };
    let mut problem = String::new();
    // Old versions do not know the properties.
    for props in [" allow-inhibiting=false repeat=false hotkey-overlay-title=\"Path of Exile 2 overlay\"", " allow-inhibiting=false repeat=false", ""] {
        let text = if includes {
            write(&own, &format!("// Made by \"wraelay install\". \"wraelay uninstall\" removes it.\nbinds {{\n{}}}\n", bind(&key, program, "    ", props)))?;
            if already { clean.clone() } else { format!("{}\n\n{INCLUDE_NOTE}\n{INCLUDE}\n", clean.trim_end()) }
        } else {
            let lines = format!("\n    {BEGIN}\n{}    {END}\n", bind(&key, program, "    ", props));
            match scan(&clean).binds_at {
                Some(at) => format!("{}{lines}{}", &clean[..at], clean[at..].trim_start_matches([' ', '\t']).trim_start_matches('\n')),
                None => format!("{}\n\nbinds {{{lines}}}\n", clean.trim_end()),
            }
        };
        if let Err(e) = write(&file, &text) {
            put_back().ok();
            return Err(e);
        }
        match valid(&file) {
            Ok(()) => {
                let mut steps = Vec::new();
                if clean == before {
                    let copy = backup(&file);
                    if sys::write_atomic(&copy, before.as_bytes()).is_ok() {
                        steps.push(format!("The old configuration was kept as {}", copy.display()));
                    }
                }
                steps.push(format!("{key} opens the overlay ({})", if includes { own.display() } else { file.display() }));
                return Ok((key, steps));
            }
            Err(e) => problem = e,
        }
    }
    put_back()?;
    Err(format!("niri does not accept the new key, so its configuration was put back as it was:\n{problem}"))
}

/// Takes out everything that `add_key` added. Returns whether there was anything.
pub fn remove_key() -> Result<bool, String> {
    let Some(file) = config() else { return Ok(false) };
    let before = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let clean = without_own(&before);
    let changed = clean != before;
    if changed {
        write(&file, &clean)?;
    }
    if std::fs::read_to_string(backup(&file)).is_ok_and(|t| t == clean) {
        std::fs::remove_file(backup(&file)).ok();
    }
    let own = file.parent().unwrap_or(Path::new("/")).join(OWN_FILE);
    if own.is_file() && included(&clean, &file) {
        // Without the file niri would reject the whole configuration.
        write(&own, "// Wraelay was removed. This file can go as soon as the configuration no longer includes it.\n")?;
        return Ok(true);
    }
    Ok(std::fs::remove_file(own).is_ok() || changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"
input { mod-key "Super"; }
// binds { Mod+X { quit; } }
/* binds { Mod+Y { quit; } } */
include optional=true "more.kdl"
binds {
    Mod+T hotkey-overlay-title="a { b" { spawn "alacritty"; }
    /-Mod+G { quit; }
    Mod+Shift+G repeat=false {
        spawn "sh" "-c" r#"echo "}" "#
    }
    Win+F1 { close-window; }
}
"##;

    #[test]
    fn reads_binds() {
        let s = scan(SAMPLE);
        let keys: Vec<&str> = s.binds.iter().map(|b| b.0.as_str()).collect();
        assert_eq!(keys, ["Mod+T", "Mod+Shift+G", "Win+F1"]);
        assert_eq!(s.binds[1].1, ["spawn", "sh", "-c", "echo \"}\" "]);
        assert_eq!(s.includes, ["more.kdl"]);
        assert!(SAMPLE[..s.binds_at.unwrap()].ends_with("\nbinds {"));
        assert_eq!(combo("Mod+Shift+G", false), combo("shift+Super+g", false));
        assert_ne!(combo("Mod+G", true), combo("Super+G", true));
        assert_eq!(parse_version("niri 25.11 (abc)"), Some((25, 11)));
        let file = Path::new("/nowhere/config.kdl");
        assert!(included("include \"./wraelay.kdl\" // mine\n", file));
        assert!(!included("// include \"wraelay.kdl\"\ninclude \"keys.kdl\"\n", file));
    }

    #[test]
    fn own_lines_can_be_removed() {
        let base = "binds {\n    Mod+T { quit; }\n}\n";
        assert_eq!(without_own(&format!("{}\n\n{INCLUDE_NOTE}\n{INCLUDE}\n", base.trim_end())), base);
        let at = scan(base).binds_at.unwrap();
        let lines = format!("\n    {BEGIN}\n{}    {END}\n", bind("Mod+G", Path::new("/a/wraelay"), "    ", ""));
        let with = format!("{}{lines}{}", &base[..at], base[at..].trim_start_matches('\n'));
        assert_eq!(scan(&with).binds.iter().map(|b| b.0.as_str()).collect::<Vec<_>>(), ["Mod+G", "Mod+T"]);
        assert_eq!(without_own(&with), base);
        assert_eq!(without_own(base), base);
    }
}
