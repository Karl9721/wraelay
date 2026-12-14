//! Where builds come from: codes, links, pages of websites, and files on this computer.

use crate::{game, net, pob, sheet, sys};
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Debug, PartialEq)]
pub enum Source {
    Code(String),
    /// Address of the plain code behind a link to one of the websites that share builds.
    Link(String),
    /// Any other page that has a build, or a link to one.
    Page(String),
    /// The content of a `.build` file.
    Text(String),
    File(PathBuf),
}

/// A build that is ready to be saved.
#[derive(Debug)]
pub struct Found {
    /// The name that its author gave it, or empty.
    pub name: String,
    pub code: String,
}

/// Websites that share codes: start of the address, and the address of the code for the rest of it.
const SITES: &[(&str, &str, &str)] = &[
    ("maxroll.gg/poe2/pob/", "https://maxroll.gg/poe2/api/pob/", ""),
    ("pob.codes/b/", "https://api.pob.codes/", "/raw"),
    ("pobb.in/", "https://pobb.in/pob/", ""),
    ("poe.ninja/poe2/pob/", "https://poe.ninja/poe2/pob/raw/", ""),
    ("poe2.ninja/pob/", "https://poe.ninja/poe2/pob/raw/", ""),
    ("poe2db.tw/pob/", "https://poe2db.tw/pob/", "/raw"),
    ("poe2db.tw/us/pob/", "https://poe2db.tw/pob/", "/raw"),
    ("pastebin.com/", "https://pastebin.com/raw/", ""),
    ("pastebinp.com/", "https://pastebinp.com/raw/", ""),
    ("rentry.co/", "https://rentry.co/paste/", "/raw"),
];

const PLANNER: &str = "maxroll.gg/poe2/planner/";
const MOBALYTICS: &str = "mobalytics.gg/poe-2/";

/// Addresses that surely are about a build, so the overlay offers them when they were copied.
fn is_build_page(rest: &str) -> bool {
    let after = |start: &str| rest.strip_prefix(start).is_some_and(|r| !r.trim_matches('/').is_empty());
    after(PLANNER)
        || after("maxroll.gg/poe2/build-guides/")
        || after("mobalytics.gg/poe-2/builds/")
        || after("mobalytics.gg/poe-2/profile/") && rest.contains("/builds/")
        || after("app.solvedexile.com/b/")
}

/// An address without `https://` and `www.`
fn bare(text: &str) -> Option<&str> {
    let rest = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://"))?;
    Some(rest.strip_prefix("www.").unwrap_or(rest))
}

/// The address of the code if `rest` starts with a link to a website that shares codes.
fn shared(rest: &str) -> Option<String> {
    let (start, raw, end) = SITES.iter().find(|(s, ..)| rest.starts_with(s))?;
    let id: String = rest[start.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || "-_/".contains(*c)).collect();
    let rest = &rest[start.len() + id.len()..];
    let id = id.trim_end_matches('/');
    let fine = !id.is_empty() && id.len() < 80 && !rest.starts_with(['.', '%']);
    fine.then(|| format!("{raw}{id}{end}"))
}

/// Understands a code, a build file or a link to a build. `None` for any other text.
pub fn source(text: &str) -> Option<Source> {
    let text = text.trim();
    if let Some(rest) = bare(text) {
        if text.contains(char::is_whitespace) {
            return None;
        }
        return shared(rest).map(Source::Link).or_else(|| is_build_page(rest).then(|| Source::Page(text.into())));
    }
    if sheet::is_planner_file(text) {
        return Some(Source::Text(text.into()));
    }
    // Packed XML always starts like this.
    let code: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let packed = code.len() > 200 && (code.starts_with("eN") || code.starts_with("eJ") || code.starts_with("eA"));
    let fine = packed && code.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_+/=".contains(&b));
    fine.then_some(Source::Code(code))
}

/// The same for what somebody typed: also any other website, and the path of a file.
pub fn typed(text: &str) -> Option<Source> {
    let text = text.trim();
    if let Some(s) = source(text) {
        return Some(s);
    }
    if text.contains('\n') {
        return None;
    }
    let path = text.strip_prefix("file://").unwrap_or(text);
    if path.ends_with(".build") || path.ends_with(".zip") && bare(path).is_none() {
        return match path.strip_prefix("~/") {
            Some(r) => Some(Source::File(sys::home().join(r))),
            None => path.starts_with('/').then(|| Source::File(path.into())),
        };
    }
    if text.contains(char::is_whitespace) {
        return None;
    }
    if bare(text).is_some() {
        return Some(Source::Page(text.into()));
    }
    // An address from the address bar of some browsers.
    let site = text.split('/').next().unwrap_or_default();
    let named = text.contains('/') && site.contains('.') && !site.starts_with('.') && site.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c));
    named.then(|| format!("https://{text}")).and_then(|t| source(&t).or(Some(Source::Page(t))))
}

/// Gets the build. Takes as long as the website does.
pub fn fetch(s: Source) -> Result<Found, String> {
    match s {
        Source::Code(code) => checked(String::new(), code),
        Source::Link(raw) => code_at(&raw),
        Source::Page(url) => page(&url),
        Source::Text(text) => from_sheet(sheet::planner_file(&text)?),
        Source::File(path) => file(&path),
    }
}

fn checked(name: String, code: String) -> Result<Found, String> {
    pob::parse(&code).map(|_| Found { name: name.trim().chars().take(80).collect(), code })
}

fn from_sheet(s: sheet::Sheet) -> Result<Found, String> {
    checked(s.name.clone(), s.code()?)
}

fn code_at(raw: &str) -> Result<Found, String> {
    match source(&net::get_text(raw, net::DAY)?) {
        Some(Source::Code(c)) => checked(String::new(), c),
        _ => Err("There is no build behind this link.".into()),
    }
}

/// Build files are small. Anything larger is something else.
const LARGEST: u64 = 4 << 20;

fn file(path: &Path) -> Result<Found, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let fail = |e: std::io::Error| format!("{name} cannot be read: {e}.");
    if std::fs::metadata(path).map_err(fail)?.len() > LARGEST {
        return Err(format!("{name} is too large for a build."));
    }
    let data = std::fs::read(path).map_err(fail)?;
    if is_zip(path) {
        // One file for each stage of a build.
        let parts: Vec<sheet::Sheet> = builds_in_zip(&data).into_iter().filter_map(|(n, t)| Some((n, sheet::planner_file(&t).ok()?))).map(|(n, s)| s.called(&n)).collect();
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        return from_sheet(sheet::join(&stem, parts).ok_or_else(|| format!("{name} has no build file of the game."))?);
    }
    let text = String::from_utf8_lossy(&data).into_owned();
    if !sheet::is_planner_file(&text) {
        return Err(format!("{name} is no build file of the game."));
    }
    from_sheet(sheet::planner_file(&text)?)
}

fn is_zip(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

/// The `.build` files in a zip archive with their names. Damaged parts are left out.
fn builds_in_zip(data: &[u8]) -> Vec<(String, String)> {
    let two = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as usize);
    let four = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
    // The list of files is at the end, before a comment that is usually empty.
    let last = data.len().saturating_sub(22);
    let Some(end) = (last.saturating_sub(65_535)..=last).rev().find(|at| data.get(*at..at + 4) == Some(b"PK\x05\x06")) else { return Vec::new() };
    let one = |at: usize| -> Option<(usize, Option<(String, String)>)> {
        if data.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let (method, packed, size) = (two(at + 10)?, four(at + 20)?, four(at + 24)?);
        let (name, extra, comment, place) = (two(at + 28)?, two(at + 30)?, two(at + 32)?, four(at + 42)?);
        let next = at + 46 + name + extra + comment;
        let name = String::from_utf8_lossy(data.get(at + 46..at + 46 + name)?).into_owned();
        let Some(stem) = name.strip_suffix(".build").filter(|_| size as u64 <= LARGEST) else { return Some((next, None)) };
        let stem = stem.rsplit(['/', '\\']).next().unwrap_or(stem).to_string();
        let start = place + 30 + two(place + 26)? + two(place + 28)?;
        let raw = data.get(start..start + packed)?;
        let mut text = Vec::new();
        let fine = match method {
            0 => {
                text.extend_from_slice(raw);
                true
            }
            8 => flate2::read::DeflateDecoder::new(raw).take(LARGEST).read_to_end(&mut text).is_ok(),
            _ => false,
        };
        Some((next, fine.then(|| (stem, String::from_utf8_lossy(&text).into_owned()))))
    };
    let mut out = Vec::new();
    let Some(mut at) = four(end + 16) else { return out };
    for _ in 0..two(end + 10).unwrap_or(0).min(60) {
        let Some((next, found)) = one(at) else { break };
        out.extend(found);
        at = next;
    }
    out
}

/// The id of a build in the planner of Maxroll.
fn planner_id(rest: &str) -> Option<&str> {
    let id = rest.strip_prefix(PLANNER)?.split(|c: char| !c.is_ascii_alphanumeric()).next()?;
    (id.len() == 8).then_some(id)
}

fn planner(id: &str) -> Result<Found, String> {
    let json = net::get_text(&format!("https://planners.maxroll.gg/profiles/poe2/{id}"), net::HOUR)?;
    from_sheet(sheet::maxroll(&json)?)
}

/// A page with a build, or with links to builds on other websites.
fn page(url: &str) -> Result<Found, String> {
    let rest = bare(url).ok_or("This is no web address.")?;
    if let Some(id) = planner_id(rest) {
        return planner(id);
    }
    let html = net::get_text(&format!("https://{}", url.split_once("://").map_or(url, |u| u.1)), net::HOUR)
        .map_err(|e| if e.contains("refused") { refused(url) } else { format!("{e}.") })?;
    if rest.starts_with(MOBALYTICS) {
        return from_sheet(sheet::mobalytics(&html)?);
    }
    let html = html.replace("\\u002F", "/").replace("\\/", "/").replace("&#x2F;", "/").replace("&amp;", "&");
    if let Some(found) = code_in(&html) {
        return Ok(found);
    }
    let links = links(&html);
    // More than this is a list of builds and not one of them.
    if links.len() > 6 {
        return Err("This page has links to many builds. Open the one that you want and copy its link.".into());
    }
    let mut problem = None;
    for l in links {
        match if let Some(id) = planner_id(&l) { planner(id) } else { shared(&l).map_or_else(|| Err(String::new()), |raw| code_at(&raw)) } {
            Ok(f) => return Ok(f),
            Err(e) => problem = problem.or(Some(e)),
        }
    }
    let host = net::host(url);
    Err(match host {
        "poe.ninja" => "For a character on poe.ninja, press Copy next to its code for Path of Building on that page, then add it here.".into(),
        _ => problem.unwrap_or_else(|| format!("Wraelay found no build on this page of {host}. If the page has a code for Path of Building or a build file for the game, use that.")),
    })
}

/// Some websites only talk to browsers. Their pages have buttons for people, though.
fn refused(url: &str) -> String {
    match net::host(url) {
        "mobalytics.gg" => "Mobalytics does not let other programs read its pages. Open the page and press \"Download Build File\" there. The file then shows up here by itself.".into(),
        host => format!("{host} does not let other programs read its pages. Open the page and look for a code for Path of Building to copy, or for a build file (.build) to download. The file then shows up here by itself."),
    }
}

/// A code that is written into a page.
fn code_in(html: &str) -> Option<Found> {
    let part = |c: char| c.is_ascii_alphanumeric() || "-_+/=".contains(c);
    html.split(|c: char| !part(c)).filter(|w| w.len() > 500 && (w.starts_with("eN") || w.starts_with("eJ"))).find_map(|w| checked(String::new(), w.into()).ok())
}

/// Links to builds in a page, each one once and without `https://`.
fn links(html: &str) -> Vec<String> {
    let mut found: Vec<(usize, String)> = Vec::new();
    for start in SITES.iter().map(|s| s.0).chain([PLANNER]) {
        for (at, _) in html.match_indices(start) {
            // `poe2.ninja/pob/` is no part of a longer name.
            if !html[..at].ends_with(['/', '.', '"', '\'', ' ', '>', '(']) {
                continue;
            }
            let link: String = html[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || "-_/.".contains(*c)).collect();
            let link = link.trim_end_matches(['.', '/']);
            let id = link.rsplit('/').next().unwrap_or_default();
            // `pastebin.com/search` and other pages of the websites themselves are no builds.
            let fine = if start == PLANNER { planner_id(link).is_some() } else { shared(link).is_some() && id.len() > 4 && id.bytes().any(|b| b.is_ascii_digit() || b.is_ascii_uppercase()) };
            if fine && !found.iter().any(|f| f.1 == link) {
                found.push((at, link.into()));
            }
        }
    }
    found.sort();
    found.into_iter().map(|f| f.1).collect()
}

/// A build file on this computer.
#[derive(Clone, PartialEq, Debug)]
pub struct Local {
    pub name: String,
    pub path: PathBuf,
    pub changed: SystemTime,
}

impl Local {
    pub fn is_new(&self) -> bool {
        self.changed.elapsed().is_ok_and(|t| t < Duration::from_secs(15 * 60))
    }
}

/// The folder for downloads, which can have a translated name.
fn downloads() -> PathBuf {
    let dirs = std::fs::read_to_string(sys::config_home().join("user-dirs.dirs")).unwrap_or_default();
    let line = dirs.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim().trim_matches('"'));
    match line {
        Some(v) if v.starts_with('/') => v.into(),
        Some(v) if v.starts_with("$HOME/") => sys::home().join(&v[6..]),
        _ => sys::home().join("Downloads"),
    }
}

/// Build files in the folder for downloads and in that of the game, the newest first.
pub fn files() -> Vec<Local> {
    let mut dirs = vec![downloads()];
    dirs.extend(game::planner_dirs());
    let mut out: Vec<Local> = Vec::new();
    for f in dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().take(5000) {
        let path = f.path();
        let zip = is_zip(&path);
        if !zip && path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("build")) {
            continue;
        }
        let Some(m) = std::fs::metadata(&path).ok().filter(|m| m.is_file() && m.len() <= LARGEST) else { continue };
        // Archives can be anything, so only those from today are looked into.
        let recent = || m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t < net::DAY);
        if zip && (!recent() || std::fs::read(&path).map_or(true, |d| builds_in_zip(&d).is_empty())) {
            continue;
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        out.push(Local { name, changed: m.modified().unwrap_or(SystemTime::UNIX_EPOCH), path });
    }
    out.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.name.cmp(&b.name)));
    out.truncate(20);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(link("https://pastebinp.com/Ab12Cd34"), "https://pastebinp.com/raw/Ab12Cd34");
        assert_eq!(source("https://example.com/eNabc"), None);
        assert_eq!(source("https://pobb.in/../x?"), None);
        assert_eq!(source("hello there"), None);
        assert_eq!(source("see https://pobb.in/mXimQTD9K2Wv"), None);
        let code = pob::write("", &crate::tree::Plan::new(1), 5).unwrap();
        assert!(matches!(source(&code), Some(Source::Code(_))));
        assert!(matches!(source(r#"{"name":"x","passives":["melee17"]}"#), Some(Source::Text(_))));
        assert_eq!(source(r#"{"name":"x"}"#), None);
    }

    #[test]
    fn recognises_pages() {
        for url in [
            "https://maxroll.gg/poe2/planner/12bdjx07",
            "https://maxroll.gg/poe2/build-guides/thorns-ritualist",
            "https://mobalytics.gg/poe-2/builds/ice-shot-deadeye",
            "https://www.mobalytics.gg/poe-2/profile/someone/builds/a-build",
        ] {
            assert_eq!(source(url), Some(Source::Page(url.into())), "{url}");
        }
        for url in ["https://mobalytics.gg/poe-2/builds", "https://mobalytics.gg/poe-2/profile/someone", "https://maxroll.gg/poe2/planner/", "https://example.com/a"] {
            assert_eq!(source(url), None, "{url}");
        }
        // Somebody who types an address wants to have it.
        assert_eq!(typed("https://example.com/a"), Some(Source::Page("https://example.com/a".into())));
        assert_eq!(typed("pobb.in/mXimQTD9K2Wv"), Some(Source::Link("https://pobb.in/pob/mXimQTD9K2Wv".into())));
        assert_eq!(typed("/tmp/My build.build"), Some(Source::File("/tmp/My build.build".into())));
        assert_eq!(typed("file:///tmp/a.build"), Some(Source::File("/tmp/a.build".into())));
        assert_eq!(typed("ice shot"), None);
        assert_eq!(typed("and/or"), None);
    }

    #[test]
    fn finds_builds_in_pages() {
        let html = r#"<a href="https://pobb.in/cuwhTYEaVEEJ">x</a> <a href="https://maxroll.gg/poe2/planner/5t15c40j?a=1">
            https://pobb.in/cuwhTYEaVEEJ. https://maxroll.gg/poe2/planner/community "https://pastebin.com/search" https://notpobb.in/cuwhTYEaVEE9"#;
        assert_eq!(links(html), ["pobb.in/cuwhTYEaVEEJ", "maxroll.gg/poe2/planner/5t15c40j"]);
        let plan = crate::tree::Plan { taken: crate::tree::TREE.nodes.iter().take(400).map(|n| (n.id, 0)).collect(), ..crate::tree::Plan::new(1) };
        let code = pob::write("", &plan, 5).unwrap();
        assert!(code.len() > 500);
        assert_eq!(code_in(&format!(r#"{{"pob":"{code}","b":1}}"#)).unwrap().code, code);
        assert!(code_in("<html>eN</html>").is_none());
    }

    #[test]
    fn reads_archives() {
        // Made by hand: two files, the first one packed, the second one not, and something else.
        let mut data = Vec::new();
        let mut list = Vec::new();
        let files = [("Act 1.build", r#"{"name":"x","ascendancy":"Warrior1","passives":["melee17"]}"#, 8u16), ("sub/Maps.build", r#"{"name":"x","passives":["melee17","melee18"]}"#, 0), ("read.txt", "hello", 0)];
        for (name, text, method) in files {
            let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut z, text.as_bytes()).unwrap();
            let body = if method == 8 { z.finish().unwrap() } else { text.as_bytes().to_vec() };
            let place = data.len() as u32;
            let (n, b, t) = ((name.len() as u16).to_le_bytes(), (body.len() as u32).to_le_bytes(), (text.len() as u32).to_le_bytes());
            let common = [&[20, 0, 0, 0][..], &method.to_le_bytes(), &[0; 8], &b, &t, &n, &[0; 2]].concat();
            data.extend([&b"PK\x03\x04"[..], &common, name.as_bytes(), &body].concat());
            list.extend([&b"PK\x01\x02\x14\x00"[..], &common, &[0; 10], &place.to_le_bytes(), name.as_bytes()].concat());
        }
        let at = data.len() as u32;
        let count = 3u16.to_le_bytes();
        data.extend([&list[..], b"PK\x05\x06\0\0\0\0", &count, &count, &(list.len() as u32).to_le_bytes(), &at.to_le_bytes(), &[0, 0]].concat());
        let all = builds_in_zip(&data);
        assert_eq!(all.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["Act 1", "Maps"]);
        assert_eq!(all[0].1, files[0].1);
        for cut in 0..data.len() {
            builds_in_zip(&data[..cut]);
            builds_in_zip(&data[cut..]);
        }
        let path = std::env::temp_dir().join(format!("wraelay-share-{}.zip", std::process::id()));
        std::fs::write(&path, &data).unwrap();
        let found = file(&path);
        std::fs::remove_file(&path).unwrap();
        let b = pob::parse(&found.unwrap().code).unwrap();
        assert_eq!(b.trees.iter().map(|t| (t.0.as_str(), t.1.taken.len())).collect::<Vec<_>>(), [("Act 1", 1), ("Maps", 2)]);
        assert_eq!(b.ascendancy, "Titan");
    }

    /// Run by hand against the real websites: SHARE_LIVE="link link"
    #[test]
    fn live() {
        let Ok(all) = std::env::var("SHARE_LIVE") else { return };
        for url in all.split_whitespace() {
            match fetch(typed(url).unwrap()) {
                Ok(f) => {
                    let b = pob::parse(&f.code).unwrap();
                    println!("{url}\n   {:?}: {} {}, {} trees, {} gear, {} skills, notes {}", f.name, b.class, b.ascendancy, b.trees.len(), b.gear.len(), b.skills.len(), b.notes.len());
                }
                Err(e) => println!("{url}\n   {e}"),
            }
        }
    }
}
