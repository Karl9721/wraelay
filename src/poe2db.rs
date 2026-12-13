//! poe2db.tw: the search index and a reader that turns its pages into simple blocks.

use crate::net;
use scraper::{ElementRef, Html, Node, Selector, node::Element};
use serde::Deserialize;
use std::{collections::HashMap, io::Read, sync::Arc, time::Duration};

pub const SITE: &str = "https://poe2db.tw/us/";
const CDN: &str = "https://cdn.poe2db.tw";
const BUNDLED: &[u8] = include_bytes!("../assets/index.json.gz");

/// What something is; decides its colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub enum Kind {
    #[default]
    Text,
    Dim,
    /// Numbers and other values that should stand out from dim text.
    Value,
    Keyword,
    Normal,
    Magic,
    Rare,
    Unique,
    Gem,
    Currency,
    Quest,
    Corrupted,
    Flavour,
}

// ---------------------------------------------------------------- search index

#[derive(Deserialize)]
struct RawEntry {
    label: String,
    value: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    class: String,
}

pub struct Entry {
    pub label: String,
    pub slug: String,
    pub desc: Arc<str>,
    pub kind: Kind,
    /// `label` folded for searching.
    key: String,
}

pub struct Index {
    pub entries: Vec<Entry>,
    by_slug: HashMap<String, u32>,
}

/// Short names that players use.
const ALIASES: &[(&str, &str)] = &[
    ("hh", "Headhunter"),
    ("div", "Divine Orb"),
    ("divine", "Divine Orb"),
    ("ex", "Exalted Orb"),
    ("exalt", "Exalted Orb"),
    ("chaos", "Chaos Orb"),
    ("annul", "Orb of Annulment"),
    ("alch", "Orb of Alchemy"),
    ("aug", "Orb of Augmentation"),
    ("transmute", "Orb of Transmutation"),
    ("regal", "Regal Orb"),
    ("chance", "Orb of Chance"),
    ("vaal", "Vaal Orb"),
    ("gcp", "Gemcutter's Prism"),
    ("mirror", "Mirror of Kalandra"),
    ("es", "Energy Shield"),
    ("ci", "Chaos Inoculation"),
    ("mom", "Mind Over Matter"),
];

/// Lower case without accents and punctuation, so that `Maelström` is found as `maelstrom`.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\'' | '’' | '.' | ',' | '"' | ':' | '!' => {}
            '-' | '_' | '/' | '(' | ')' | '–' | '—' => out.push(' '),
            'à'..='å' | 'À'..='Å' | 'ā' => out.push('a'),
            'è'..='ë' | 'È'..='Ë' | 'ē' => out.push('e'),
            'ì'..='ï' | 'Ì'..='Ï' | 'ī' => out.push('i'),
            'ò'..='ö' | 'ø' | 'Ò'..='Ö' | 'Ø' | 'ō' => out.push('o'),
            'ù'..='ü' | 'Ù'..='Ü' | 'ū' => out.push('u'),
            'æ' | 'Æ' => out.push_str("ae"),
            'ç' | 'Ç' => out.push('c'),
            'ñ' | 'Ñ' => out.push('n'),
            'ý' | 'ÿ' | 'Ý' => out.push('y'),
            'ð' | 'Ð' => out.push('d'),
            'ß' => out.push_str("ss"),
            c => out.extend(c.to_lowercase()),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Index {
    pub fn bundled() -> Index {
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(BUNDLED).read_to_end(&mut text).expect("bundled index");
        Index::parse(&text).expect("bundled index")
    }

    fn parse(json: &[u8]) -> Result<Index, String> {
        let raw: Vec<RawEntry> = serde_json::from_slice(json).map_err(|e| format!("poe2db index: {e}"))?;
        if raw.len() < 1000 {
            return Err("poe2db index: too short".into());
        }
        let mut descs: HashMap<String, Arc<str>> = HashMap::new();
        let mut entries = Vec::with_capacity(raw.len());
        let mut by_slug = HashMap::with_capacity(raw.len());
        for r in raw {
            let kind = match r.class.as_str() {
                "gemitem" => Kind::Gem,
                "UniqueItem" => Kind::Unique,
                "item_currency" => Kind::Currency,
                "questitem" => Kind::Quest,
                _ => match r.desc.as_str() {
                    "Keywords" | "Gem Tags" => Kind::Keyword,
                    "Omen" | "Augment" => Kind::Currency,
                    "Passive" | "WorldAreas" | "Monster" | "Quest" | "Wiki" | "Achievements" | "Archnemesis" | "Ascendancy" | "Character" => {
                        Kind::Text
                    }
                    _ => Kind::Normal,
                },
            };
            let desc = descs.entry(r.desc).or_insert_with_key(|k| pretty_desc(k).into()).clone();
            by_slug.entry(r.value.clone()).or_insert(entries.len() as u32);
            entries.push(Entry { key: fold(&r.label), label: r.label, slug: r.value, desc, kind });
        }
        Ok(Index { entries, by_slug })
    }

    /// The newest index from the site. Its file name changes with every game patch.
    pub fn download() -> Result<Index, String> {
        let fail = || "poe2db has changed and its search list was not found; the built-in list stays in use".to_string();
        let between = |s: &str, a: &str, b: &str| {
            let i = s.find(a)? + a.len();
            Some(s[i..i + s[i..].find(b)?].to_string())
        };
        let home = net::get_text(SITE, net::DAY)?;
        let script = between(&home, "/js/poedb_header.", "\"").ok_or_else(fail)?;
        let script = net::get_text(&format!("{CDN}/js/poedb_header.{script}"), 30 * net::DAY)?;
        let file = between(&script, "'autocompletecb_us.json': '", "'").ok_or_else(fail)?;
        Index::parse(&net::get(&format!("{CDN}/json/{file}"), 30 * net::DAY)?)
    }

    pub fn by_slug(&self, slug: &str) -> Option<&Entry> {
        self.by_slug.get(slug).map(|i| &self.entries[*i as usize])
    }

    pub fn by_label(&self, label: &str) -> Option<&Entry> {
        self.entries.iter().filter(|e| e.label == label).max_by_key(|e| rank_kind(e))
    }

    /// Best matches first.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&Entry> {
        let q = fold(query);
        let words: Vec<&str> = q.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let alias = ALIASES.iter().find(|(a, _)| *a == q).map(|(_, l)| *l);
        let mut hits: Vec<(i32, &Entry)> = self
            .entries
            .iter()
            .filter_map(|e| {
                if alias == Some(e.label.as_str()) {
                    return Some((10_000 + rank_kind(e), e));
                }
                score(e, &q, &words).map(|s| (s, e))
            })
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.len().cmp(&b.1.label.len())).then_with(|| a.1.label.cmp(&b.1.label)));
        hits.truncate(limit);
        hits.into_iter().map(|h| h.1).collect()
    }
}

fn pretty_desc(d: &str) -> String {
    match d {
        "WorldAreas" => "Area",
        "Keywords" => "Keyword",
        "Skill Gems" => "Skill gem",
        "Support Gems" => "Support gem",
        "Meta Skill Gem" => "Meta gem",
        "Stackable Currency" => "Currency",
        "Gem Tags" => "Gem tag",
        "Item Classes" => "Item class",
        "Archnemesis" => "Monster modifier",
        "Stashtab" => "Stash tab",
        other => other,
    }
    .to_string()
}

fn rank_kind(e: &Entry) -> i32 {
    match e.kind {
        Kind::Unique | Kind::Gem | Kind::Currency => 30,
        Kind::Keyword => 20,
        Kind::Normal => 12,
        _ => 0,
    }
}

fn score(e: &Entry, q: &str, words: &[&str]) -> Option<i32> {
    let mut total = 0;
    let mut in_label = false;
    for w in words {
        let mut best = 0;
        for k in e.key.split(' ') {
            let s = if k == *w {
                100
            } else if k.starts_with(w) {
                70
            } else if w.len() >= 3 && k.contains(w) {
                35
            } else if w.len() >= 5 && near(w, k) {
                22
            } else {
                0
            };
            best = best.max(s);
        }
        in_label |= best > 0;
        if best == 0 && w.len() >= 3 && e.desc.to_ascii_lowercase().contains(w) {
            best = 8;
        }
        if best == 0 {
            // Initials such as `coc` for `Cast on Critical`.
            let initials = words.len() == 1 && w.len() >= 3 && e.key.split(' ').filter_map(|k| k.chars().next()).eq(w.chars());
            if !initials {
                return None;
            }
            in_label = true;
            best = 60;
        }
        total += best;
    }
    if !in_label {
        return None;
    }
    if e.key == q {
        total += 1000;
    } else if e.key.starts_with(q) {
        total += 300;
    } else if e.key.contains(q) {
        total += 120;
    }
    Some(total + rank_kind(e) - (e.key.len() as i32 / 4).min(20))
}

/// One typing mistake (wrong, missing, extra or swapped letter) against the start of a word.
fn near(w: &str, k: &str) -> bool {
    let (w, k) = (w.as_bytes(), k.as_bytes());
    let i = w.iter().zip(k).take_while(|(a, b)| a == b).count();
    if i == 0 || k.len() + 1 < w.len() {
        return false;
    }
    let (wr, kr) = (&w[i..], &k[i..]);
    let rest = |a: usize, b: usize| a <= wr.len() && b <= kr.len() && kr[b..].starts_with(&wr[a..]);
    rest(1, 1) || rest(0, 1) || rest(1, 0) || (wr.len() > 1 && kr.len() > 1 && wr[0] == kr[1] && wr[1] == kr[0] && rest(2, 2))
}

// ---------------------------------------------------------------- pages

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Span {
    pub text: String,
    pub kind: Kind,
    /// A poe2db page, or a full address for other sites.
    pub link: Option<Arc<str>>,
    /// Where the explanation that pops up comes from.
    pub hover: Option<Arc<str>>,
}

/// A piece of text with styles, and optionally a picture in front of it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Rich {
    pub spans: Vec<Span>,
    pub image: Option<Arc<str>>,
}

impl Rich {
    pub fn plain(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.iter().all(|s| s.text.trim().is_empty()) && self.image.is_none()
    }

    pub fn chars(&self) -> usize {
        self.spans.iter().map(|s| s.text.len()).sum()
    }
}

#[derive(Debug, PartialEq)]
pub enum Line {
    Text(Rich),
    /// A sub-heading inside an item card.
    Part(Rich),
    Rule,
}

#[derive(Debug, PartialEq)]
pub struct Card {
    pub kind: Kind,
    pub names: Vec<Rich>,
    pub lines: Vec<Line>,
    pub image: Option<Arc<str>>,
}

#[derive(Debug, PartialEq)]
pub struct ModFamily {
    /// The text with `#` for numbers.
    pub text: String,
    pub tags: String,
    /// Required item level, text and source, best first.
    pub tiers: Vec<(u32, Rich, Rich)>,
}

/// The lines of a table cell. Tiles (pictures with a name) stand side by side instead.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cell {
    pub lines: Vec<Rich>,
    pub tiles: bool,
}

impl Cell {
    pub fn plain(&self) -> String {
        self.lines.iter().map(Rich::plain).collect::<Vec<_>>().join("\n")
    }
}

#[derive(Debug, PartialEq)]
pub enum Block {
    Heading(Rich),
    Para(Rich),
    Rule,
    Card(Card),
    /// A picture with text beside it.
    Entry(Option<Arc<str>>, Vec<Line>),
    Fact(Rich, Rich),
    Row { widths: Arc<Vec<f32>>, cells: Vec<Cell>, head: bool, odd: bool },
    Mod(ModFamily),
}

#[derive(Debug)]
pub struct Tab {
    pub name: String,
    pub id: String,
    pub blocks: Vec<Block>,
}

#[derive(Debug)]
pub struct Page {
    pub title: String,
    pub tabs: Vec<Tab>,
}

/// Address of a page on the site.
pub fn url(slug: &str) -> String {
    let enc = net::encode(slug).replace("%2F", "/").replace("%27", "'").replace("%2C", ",");
    format!("{SITE}{enc}")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(h) => {
                out.push(h);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Turns a link on a page into a page name (or leaves it alone if it goes elsewhere).
pub fn normalize_link(href: &str) -> Option<Arc<str>> {
    let h = href.trim();
    let h = h.strip_prefix("https://poe2db.tw").unwrap_or(h);
    if h.is_empty() || h.starts_with("javascript:") {
        return None;
    }
    if h.starts_with("http") {
        return Some(h.into());
    }
    if let Some(id) = h.strip_prefix('#') {
        return Some(format!("#{id}").into());
    }
    let h = h.strip_prefix("/us/").or_else(|| h.strip_prefix("us/")).unwrap_or(h);
    if h.starts_with('/') || h.starts_with("marked") {
        return None;
    }
    Some(percent_decode(h).into())
}

fn hover_url(h: &str) -> Option<Arc<str>> {
    match h {
        h if h.starts_with('?') => Some(format!("{SITE}hover{h}").into()),
        h if h.starts_with("https://") => Some(h.into()),
        h if h.starts_with("/cache") => Some(format!("{CDN}{h}").into()),
        _ => None,
    }
}

pub fn fetch(slug: &str, max_age: Duration) -> Result<Page, String> {
    let html = net::get_text(&url(slug), max_age)?;
    parse_page(slug, &html)
}

/// The content of a pop-up explanation.
pub fn fetch_hover(url: &str) -> Result<Vec<Block>, String> {
    let html = net::get_text(url, 30 * net::DAY)?;
    // Some answers are JSON with the markup inside.
    let html = match serde_json::from_str::<serde_json::Value>(&html) {
        Ok(serde_json::Value::String(s)) => s,
        Ok(v) => v.as_object().and_then(|o| o.values().find_map(|x| x.as_str().map(str::to_string))).unwrap_or(html),
        Err(_) => html,
    };
    let doc = Html::parse_fragment(&html);
    let mut w = Walker::default();
    w.children(doc.root_element(), &Style::default());
    w.flush();
    if w.out.is_empty() { Err("nothing to show".into()) } else { Ok(w.out) }
}

fn sel(s: &str) -> Selector {
    Selector::parse(s).expect("selector")
}

pub fn parse_page(slug: &str, html: &str) -> Result<Page, String> {
    let doc = Html::parse_document(html);
    let root = doc.select(&sel(".page-content")).next().ok_or("this page has a form that is not supported; open it in the browser")?;
    let title = doc
        .select(&sel("meta[property=\"og:title\"]"))
        .next()
        .and_then(|m| m.attr("content"))
        .map(str::to_string)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| slug.replace('_', " "));
    // The page title of a unique also holds its base type; the card has the bare name.
    let name = sel(".newItemPopup:not(.keywordPopups) .itemHeader .itemName");
    let title = root
        .select(&name)
        .next()
        .map(|n| n.text().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| !n.is_empty() && title.starts_with(n.as_str()))
        .unwrap_or(title);
    let mut tabs = Vec::new();
    for pane in root.select(&sel(".tab-content > .tab-pane")) {
        let id = pane.attr("id").unwrap_or_default().to_string();
        let name = root
            .select(&sel("ul.nav-tabs a.nav-link"))
            .find(|a| a.attr("href").is_some_and(|h| h.strip_prefix('#') == Some(&id)))
            .map(|a| a.text().collect::<String>())
            .unwrap_or_else(|| id.clone());
        let blocks = if id == "ModifiersCalc" { mod_table(html) } else { read_blocks(pane) };
        if blocks.is_empty() {
            continue;
        }
        tabs.push(Tab { name: tab_name(&name, &title, &blocks), id, blocks });
    }
    // Crafting modifiers and base types are what item class pages are opened for.
    tabs.sort_by_key(|t| match t.name.split(' ').next().unwrap_or_default() {
        "Details" => 0,
        "Modifiers" => 1,
        "Base" => 2,
        "Unique" => 3,
        _ => 4,
    });
    if tabs.is_empty() {
        let blocks = read_blocks(root);
        if blocks.is_empty() {
            return Err("this page is empty; open it in the browser".into());
        }
        tabs.push(Tab { name: String::new(), id: String::new(), blocks });
    }
    Ok(Page { title, tabs })
}

fn read_blocks(e: ElementRef) -> Vec<Block> {
    let mut w = Walker::default();
    w.children(e, &Style::default());
    w.flush();
    w.out
}

/// `Daggers Unique /4` is more readable as `Unique 4`.
fn tab_name(raw: &str, title: &str, blocks: &[Block]) -> String {
    let raw = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let (name, count) = match raw.rsplit_once(" /") {
        Some((n, c)) if c.chars().all(|c| c.is_ascii_digit()) => (n.to_string(), Some(c.to_string())),
        _ => (raw, None),
    };
    if matches!(blocks.first(), Some(Block::Card(_))) && name.starts_with(title) {
        return "Details".into();
    }
    let short = name.strip_prefix(title).map(str::trim).filter(|s| !s.is_empty() && !title.is_empty()).unwrap_or(&name);
    let short = match short {
        "ModifiersCalc" | "Modifiers Calc" => "Modifiers",
        "Item" => "Base types",
        s => s,
    };
    match count {
        Some(c) => format!("{short} {c}"),
        None => short.to_string(),
    }
}

#[derive(Clone, Default)]
struct Style {
    kind: Kind,
    link: Option<Arc<str>>,
    hover: Option<Arc<str>>,
}

#[derive(Default)]
struct Walker {
    out: Vec<Block>,
    line: Rich,
    /// The last character was a space (or the line just began).
    space: bool,
    tiles: bool,
}

const SKIP_TAGS: &[&str] =
    &["script", "style", "noscript", "button", "form", "input", "select", "iframe", "svg", "footer", "video", "canvas", "template", "ins"];
const SKIP_CLASSES: &[&str] = &["modal", "collapse", "echarts", "nav-tabs", "d-none", "btn", "tags", "fa-info-circle", "fa-circle-info"];

fn skipped(e: &Element) -> bool {
    SKIP_TAGS.contains(&e.name())
        || e.classes().any(|c| SKIP_CLASSES.contains(&c))
        || e.attr("style").is_some_and(|s| s.replace(' ', "").contains("display:none"))
        || e.id() == Some("topbanner970")
}

fn kind_of(e: &Element) -> Option<Kind> {
    e.classes().find_map(|c| {
        Some(match c {
            "mod-value" | "colourDefault" | "white" => Kind::Value,
            "property" | "requirements" | "fst-italic" | "secondary" | "default" => Kind::Dim,
            "implicitMod" | "explicitMod" | "enchantMod" | "runeMod" | "craftedMod" | "item_magic" | "magicitem" | "qualityMod"
            | "secondaryQualityMod" | "fracturedMod" => Kind::Magic,
            "rareitem" | "item_rare" => Kind::Rare,
            "UniqueItem" | "UniqueItems" | "uniqueitem" | "item_unique" => Kind::Unique,
            "FlavourText" => Kind::Flavour,
            "gemitem" | "secDescrText" | "gem_red" | "gem_green" | "gem_blue" | "SkillGems" | "item_gem" => Kind::Gem,
            "item_currency" | "currencyitem" => Kind::Currency,
            "whiteitem" | "normalitem" => Kind::Normal,
            "questitem" => Kind::Quest,
            "corrupted" | "desecratedMod" => Kind::Corrupted,
            _ => return None,
        })
    })
}

impl Walker {
    fn children(&mut self, e: ElementRef, st: &Style) {
        for n in e.children() {
            match n.value() {
                Node::Text(t) => self.text(t, st),
                Node::Element(_) => {
                    if let Some(c) = ElementRef::wrap(n) {
                        self.element(c, st);
                    }
                }
                _ => {}
            }
        }
    }

    fn text(&mut self, t: &str, st: &Style) {
        let mut out = String::new();
        for c in t.chars() {
            if c.is_whitespace() && c != '\u{a0}' {
                if !self.space {
                    out.push(' ');
                    self.space = true;
                }
            } else {
                // The site writes ranges with an em dash.
                out.push(match c {
                    '—' => '–',
                    '\u{a0}' => ' ',
                    c => c,
                });
                self.space = false;
            }
        }
        if out.is_empty() {
            return;
        }
        match self.line.spans.last_mut() {
            Some(s) if s.kind == st.kind && s.link == st.link && s.hover == st.hover => s.text.push_str(&out),
            _ => self.line.spans.push(Span { text: out, kind: st.kind, link: st.link.clone(), hover: st.hover.clone() }),
        }
    }

    fn take_line(&mut self) -> Option<Rich> {
        self.space = true;
        let mut l = std::mem::take(&mut self.line);
        if let Some(s) = l.spans.last_mut() {
            s.text.truncate(s.text.trim_end().len());
        }
        l.spans.retain(|s| !s.text.is_empty());
        (!l.is_empty()).then_some(l)
    }

    fn flush(&mut self) {
        if let Some(l) = self.take_line() {
            self.out.push(Block::Para(l));
        }
    }

    fn element(&mut self, e: ElementRef, st: &Style) {
        let v = e.value();
        if skipped(v) {
            return;
        }
        let has = |c: &str| v.classes().any(|x| x == c);
        let mut st = st.clone();
        if let Some(k) = kind_of(v) {
            st.kind = k;
        }
        if let Some(h) = v.attr("data-hover").and_then(hover_url) {
            st.hover = Some(h);
            if has("KeywordPopups") && st.link.is_none() {
                st.kind = Kind::Keyword;
            }
        }
        match v.name() {
            "br" => return self.flush(),
            "hr" => return self.rule(),
            "img" => {
                if self.line.image.is_none() {
                    self.line.image = image_url(v);
                }
                return;
            }
            "a" => {
                st.link = v.attr("href").and_then(normalize_link);
                return self.children(e, &st);
            }
            "table" => {
                self.flush();
                return self.table(e, &st);
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush();
                let mut w = Walker { space: true, ..Default::default() };
                w.children(e, &st);
                if let Some(l) = w.take_line() {
                    self.out.push(Block::Heading(trim_count(l)));
                }
                return;
            }
            "li" => {
                self.flush();
                self.text("• ", &Style { kind: Kind::Dim, ..Default::default() });
                self.space = true;
                self.children(e, &st);
                return self.flush();
            }
            "span" | "b" | "strong" | "em" | "i" | "small" | "sup" | "sub" | "u" | "font" | "abbr" | "code" => {
                if has("badge") {
                    self.text(" ", &st);
                    self.children(e, &Style { kind: Kind::Dim, ..st });
                    return self.text(" ", &Style { kind: Kind::Dim, ..Default::default() });
                }
                return self.children(e, &st);
            }
            _ => {}
        }
        if has("separator") || has("ItemRareSeparator") {
            return self.rule();
        }
        if has("newItemPopup") && !has("keywordPopups") {
            self.flush();
            return self.card(e);
        }
        if has("hybridHeader") {
            self.flush();
            let mut w = Walker { space: true, ..Default::default() };
            w.children(e, &Style { kind: Kind::Text, ..Default::default() });
            let l = join_lines(w);
            if !l.is_empty() {
                self.out.push(Block::Heading(l));
            }
            return;
        }
        if has("itemboximage") {
            // Belongs to the card that comes right before it.
            let img = e.select(&sel("img")).next().and_then(|i| image_url(i.value()));
            match self.out.last_mut() {
                Some(Block::Card(c)) if c.image.is_none() => c.image = img,
                _ => {}
            }
            return;
        }
        if has("name-value") {
            self.flush();
            let part = |c: &str| {
                let mut w = Walker { space: true, ..Default::default() };
                if let Some(x) = e.select(&sel(c)).next() {
                    w.children(x, &Style::default());
                }
                join_lines(w)
            };
            let (n, v) = (part(".name"), part(".value"));
            if !n.is_empty() && !v.is_empty() {
                self.out.push(Block::Fact(n, v));
            }
            return;
        }
        if has("mod-title") {
            self.flush();
            let mut w = Walker { space: true, ..Default::default() };
            for n in e.children().filter_map(ElementRef::wrap) {
                // The badges hold tier count, level and weight; only the level is of use.
                if n.value().classes().any(|c| c == "bg-secondary") {
                    let lvl: String = n.text().collect();
                    w.text(&format!("{}  ", lvl.trim()), &Style { kind: Kind::Dim, ..Default::default() });
                    w.space = true;
                }
            }
            for n in e.children() {
                match n.value() {
                    Node::Text(t) => w.text(t, &Style { kind: Kind::Magic, ..Default::default() }),
                    Node::Element(x) if !x.classes().any(|c| c == "badge") && x.attr("style").is_none() => {
                        if let Some(c) = ElementRef::wrap(n) {
                            w.element(c, &Style { kind: Kind::Magic, ..Default::default() });
                        }
                    }
                    _ => {}
                }
            }
            self.out.push(Block::Para(join_lines(w)));
            return;
        }
        if has("d-flex") && has("rounded") && e.children().filter_map(ElementRef::wrap).any(|c| c.value().classes().any(|x| x == "flex-grow-1")) {
            self.flush();
            let img = e.select(&sel(".flex-shrink-0 img")).next().and_then(|i| image_url(i.value()));
            let mut w = Walker { space: true, ..Default::default() };
            for c in e.children().filter_map(ElementRef::wrap).filter(|c| !c.value().classes().any(|x| x == "flex-shrink-0")) {
                w.children(c, &st);
            }
            w.flush();
            let lines = to_lines(w.out);
            if !lines.is_empty() {
                self.out.push(Block::Entry(img, lines));
            }
            return;
        }
        if has("d-inline-block") {
            // Small tiles that stand in a row: a picture with a name.
            self.flush();
            let mut w = Walker { space: true, ..Default::default() };
            w.children(e, &st);
            let mut tile = join_lines(w);
            tile.spans.iter_mut().for_each(|s| s.text = s.text.replace('\n', " "));
            if !tile.is_empty() {
                self.out.push(Block::Para(tile));
                self.tiles = true;
            }
            return;
        }
        // Everything else is a container that starts on its own line.
        self.flush();
        self.children(e, &st);
        self.flush();
    }

    fn rule(&mut self) {
        self.flush();
        if !matches!(self.out.last(), None | Some(Block::Rule | Block::Heading(_))) {
            self.out.push(Block::Rule);
        }
    }

    fn card(&mut self, e: ElementRef) {
        let kind = e
            .value()
            .classes()
            .find_map(|c| {
                Some(match c {
                    "UniquePopup" => Kind::Unique,
                    "RarePopup" => Kind::Rare,
                    "MagicPopup" => Kind::Magic,
                    "GemPopup" => Kind::Gem,
                    "CurrencyPopup" => Kind::Currency,
                    "QuestPopup" => Kind::Quest,
                    _ => return None,
                })
            })
            .unwrap_or(Kind::Normal);
        let mut names = Vec::new();
        for n in e.select(&sel(".itemHeader .itemName")) {
            let mut w = Walker { space: true, ..Default::default() };
            w.children(n, &Style { kind, ..Default::default() });
            names.extend(w.take_line());
        }
        let mut w = Walker { space: true, ..Default::default() };
        if let Some(c) = e.select(&sel(".content")).next() {
            w.children(c, &Style { kind: Kind::Dim, ..Default::default() });
        }
        w.flush();
        let mut lines = to_lines(w.out);
        while matches!(lines.last(), Some(Line::Rule)) {
            lines.pop();
        }
        self.out.push(Block::Card(Card { kind, names, lines, image: None }));
    }

    fn table(&mut self, e: ElementRef, st: &Style) {
        let mut rows: Vec<(bool, Vec<Cell>)> = Vec::new();
        for tr in e.select(&sel("tr")) {
            let mut head = true;
            let mut cells = Vec::new();
            for c in tr.children().filter_map(ElementRef::wrap).filter(|c| matches!(c.value().name(), "td" | "th")) {
                let th = c.value().name() == "th";
                head &= th;
                let mut w = Walker { space: true, ..Default::default() };
                w.children(c, &Style { kind: if th { Kind::Dim } else { st.kind }, ..st.clone() });
                w.flush();
                let tiles = w.tiles;
                let lines = w.out.into_iter().filter_map(|b| match b {
                    Block::Para(l) | Block::Heading(l) => Some(l),
                    _ => None,
                });
                cells.push(Cell { lines: lines.collect(), tiles });
            }
            if cells.iter().any(|c| !c.lines.is_empty()) {
                rows.push((head, cells));
            }
        }
        let n = rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
        if n == 0 {
            return;
        }
        // Width by content: the longest line, with a cap so that one long column does not
        // squeeze the rest, and the longest word as the minimum.
        let mut widths = vec![3.0f32; n];
        for (_, cells) in &rows {
            for (w, c) in widths.iter_mut().zip(cells) {
                let text = c.plain();
                let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
                let word = text.split_whitespace().map(|x| x.chars().count()).max().unwrap_or(0);
                let image = if c.lines.iter().any(|l| l.image.is_some()) { 4 } else { 0 };
                let want = if c.tiles { 46 } else { longest.min(46).max(word.min(24)) + image };
                *w = w.max(want as f32);
            }
        }
        let widths = Arc::new(widths);
        let mut odd = false;
        for (head, mut cells) in rows {
            cells.resize_with(n, Cell::default);
            odd = !odd && !head;
            self.out.push(Block::Row { widths: widths.clone(), cells, head, odd });
        }
    }
}

fn image_url(e: &Element) -> Option<Arc<str>> {
    let s = e.attr("src").or_else(|| e.attr("data-src"))?;
    if s.starts_with("https://") { Some(s.into()) } else { s.strip_prefix('/').map(|r| format!("{CDN}/{r}").into()) }
}

/// `Unique /4` reads better as `Unique 4`.
fn trim_count(mut l: Rich) -> Rich {
    if let Some(s) = l.spans.last_mut()
        && let Some((a, b)) = s.text.rsplit_once('/')
        && !b.is_empty()
        && b.chars().all(|c| c.is_ascii_digit())
    {
        s.text = format!("{a}{b}");
    }
    l
}

fn join_lines(mut w: Walker) -> Rich {
    w.flush();
    let mut out = Rich::default();
    for b in w.out {
        let l = match b {
            Block::Para(l) | Block::Heading(l) => l,
            _ => continue,
        };
        if !out.spans.is_empty() {
            out.spans.push(Span { text: "\n".into(), ..Default::default() });
        }
        out.spans.extend(l.spans);
        out.image = out.image.or(l.image);
    }
    out
}

fn to_lines(blocks: Vec<Block>) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for b in blocks {
        match b {
            Block::Para(l) => out.push(Line::Text(l)),
            Block::Heading(l) => out.push(Line::Part(l)),
            Block::Rule if !matches!(out.last(), None | Some(Line::Rule)) => out.push(Line::Rule),
            Block::Fact(mut a, b) => {
                a.spans.push(Span { text: ": ".into(), kind: Kind::Dim, ..Default::default() });
                a.spans.extend(b.spans);
                out.push(Line::Text(a));
            }
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------- crafting modifiers

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct RawMod {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Level")]
    level: serde_json::Value,
    #[serde(rename = "ModGenerationTypeID")]
    gen_type: serde_json::Value,
    #[serde(rename = "ModFamilyList")]
    family: Vec<String>,
    #[serde(rename = "str")]
    text: String,
    mod_no: Vec<String>,
}

fn number(v: &serde_json::Value) -> u32 {
    v.as_u64().map(|n| n as u32).or_else(|| v.as_str()?.parse().ok()).unwrap_or(0)
}

/// One line of text from a bit of markup.
fn fragment(html: &str, kind: Kind) -> Rich {
    let doc = Html::parse_fragment(html);
    let mut w = Walker { space: true, ..Default::default() };
    w.children(doc.root_element(), &Style { kind, ..Default::default() });
    join_lines(w)
}

/// `+(5–8) to Strength` becomes `# to Strength`.
pub fn template(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let next_digit = |p: &mut std::iter::Peekable<std::str::Chars>| p.peek().is_some_and(|n| n.is_ascii_digit());
        if c == '(' && (next_digit(&mut chars) || chars.peek() == Some(&'-')) {
            for d in chars.by_ref() {
                if d == ')' {
                    break;
                }
            }
            out.push('#');
        } else if c.is_ascii_digit() {
            while chars.peek().is_some_and(|n| n.is_ascii_digit() || *n == '.') {
                chars.next();
            }
            out.push('#');
        } else if c == '+' && chars.peek().is_some_and(|n| n.is_ascii_digit() || *n == '(') {
            // A plus sign before a number is implied.
        } else {
            out.push(c);
        }
    }
    out
}

/// The modifier tables of an item class. The site embeds them as data for its own script.
fn mod_table(html: &str) -> Vec<Block> {
    let Some(i) = html.find("new ModsView(") else { return Vec::new() };
    let json = &html[i + "new ModsView(".len()..];
    let Some(Ok(v)) = serde_json::Deserializer::from_str(json).into_iter::<serde_json::Value>().next() else { return Vec::new() };
    let Some(all) = v.as_object() else { return Vec::new() };
    let mut out = Vec::new();
    let heading = |s: String| Block::Heading(Rich { spans: vec![Span { text: s, ..Default::default() }], image: None });
    // What an item can normally roll comes first, then the most used crafting sources.
    let order = ["normal", "desecrated", "essence", "perfect_essence", "corrupted", "corruption_upgrade", "socketable", "bonded"];
    let mut keys: Vec<&String> = all.keys().collect();
    keys.sort_by_key(|k| order.iter().position(|o| o == k).unwrap_or(order.len()));
    for key in keys {
        let Some(list) = all[key].as_array().filter(|l| !l.is_empty()) else { continue };
        let title = match key.as_str() {
            "normal" => String::new(),
            "socketable" => "Runes and cores".into(),
            "bonded" => "Bonded runes".into(),
            "corruption_upgrade" => "Upgraded corruption".into(),
            k => {
                let t = v["config"][k]["title"].as_str().map(|t| fragment(t, Kind::Text).plain()).unwrap_or_default();
                if t.trim().is_empty() { capitalize(&k.replace('_', " ")) } else { t }
            }
        };
        let mods: Vec<RawMod> = list.iter().filter_map(|m| serde_json::from_value(m.clone()).ok()).collect();
        for (gen_type, gen_name) in [(1, "Prefixes"), (2, "Suffixes"), (0, "")] {
            let mut families: Vec<(String, ModFamily)> = Vec::new();
            for m in mods.iter().filter(|m| {
                let g = number(&m.gen_type);
                if gen_type == 0 { g != 1 && g != 2 } else { g == gen_type }
            }) {
                let text = fragment(&m.text, Kind::Magic);
                let short = template(&text.plain().replace('\n', ", "));
                let id = format!("{}|{short}", m.family.join(","));
                let name = fragment(&m.name, Kind::Dim);
                let tier = (number(&m.level), text, name);
                match families.iter_mut().find(|f| f.0 == id) {
                    Some(f) => f.1.tiers.push(tier),
                    None => {
                        let tags: Vec<String> = m.mod_no.iter().map(|t| fragment(t, Kind::Dim).plain().trim().to_string()).collect();
                        families.push((id, ModFamily { text: short, tags: tags.join(", "), tiers: vec![tier] }));
                    }
                }
            }
            if families.is_empty() {
                continue;
            }
            out.push(heading(match (title.as_str(), gen_name) {
                ("", g) => g.to_string(),
                (t, "") => t.to_string(),
                (t, g) => format!("{t}: {}", g.to_lowercase()),
            }));
            for (_, mut f) in families {
                f.tiers.sort_by_key(|t| std::cmp::Reverse(t.0));
                out.push(Block::Mod(f));
            }
        }
    }
    out
}

pub fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn top(ix: &Index, q: &str) -> String {
        ix.search(q, 5).first().map(|e| e.label.clone()).unwrap_or_default()
    }

    #[test]
    fn search_finds_what_players_type() {
        let ix = Index::bundled();
        assert!(ix.entries.len() > 7000);
        for (q, want) in [
            ("headhunter", "Headhunter"),
            ("hh", "Headhunter"),
            ("headhuntr", "Headhunter"),
            ("div", "Divine Orb"),
            ("fireball", "Fireball"),
            ("chaos orb", "Chaos Orb"),
            ("lightning rod", "Lightning Rod"),
        ] {
            assert_eq!(top(&ix, q), want, "query {q}");
        }
        for (_, label) in ALIASES {
            assert!(ix.by_label(label).is_some(), "alias target {label} is not in the index");
        }
        assert_eq!(fold("Maelström's  Eye-Ring"), "maelstroms eye ring");
        assert!(ix.search("zzzzqq", 5).is_empty());
        assert!(ix.search("  ", 5).is_empty());
    }

    #[test]
    fn links() {
        assert_eq!(normalize_link("/us/Winters_Bite").as_deref(), Some("Winters_Bite"));
        assert_eq!(normalize_link("Uncut_Skill_Gem_%28Level_3%29").as_deref(), Some("Uncut_Skill_Gem_(Level_3)"));
        assert_eq!(url("Uncut_Skill_Gem_(Level_3)"), "https://poe2db.tw/us/Uncut_Skill_Gem_%28Level_3%29");
        assert_eq!(normalize_link("https://example.org/x").as_deref(), Some("https://example.org/x"));
        assert_eq!(normalize_link("javascript:void(0)"), None);
    }

    #[test]
    fn templates() {
        assert_eq!(template("+(5–8) to Strength"), "# to Strength");
        assert_eq!(template("Adds (1–2) to 14 Fire damage"), "Adds # to # Fire damage");
        assert_eq!(template("No (special) thing 1.5%"), "No (special) thing #%");
    }

    #[test]
    fn reads_an_item_page() {
        let html = r##"<html><head><meta property="og:title" content="Belt X"></head><body><div class="page-content">
            <ul class="nav nav-tabs"><li><a class="nav-link" href="#a">Belt X Unique</a></li><li><a class="nav-link" href="#b">Mods /2</a></li></ul>
            <div class="tab-content"><div class="tab-pane" id="a"><div class="d-flex"><div class="newItemPopup UniquePopup">
            <div class="itemHeader"><div class="itemName"><span class="lc">Belt X</span></div></div>
            <div class="content"><div class="Stats"><div class="requirements">Requires: <span class="colourDefault">Level 50</span></div>
            <div class="separator"></div><div class="explicitMod"><span class="mod-value">+(40<span class="ndash">—</span>60)</span> to
            <span class="KeywordPopups" data-hover="?s=abc">Life</span></div></div></div></div>
            <div class="itemboximage"><img src="https://cdn.poe2db.tw/x.webp"></div></div></div>
            <div class="tab-pane" id="b"><table><tr><th>Level</th><th>Text</th></tr><tr><td>1</td><td><a href="/us/A%27b">A'b</a></td></tr></table></div>
            </div></div></body></html>"##;
        let p = parse_page("Belt_X", html).unwrap();
        assert_eq!(p.tabs.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Details", "Mods 2"]);
        let Block::Card(c) = &p.tabs[0].blocks[0] else { panic!("{:?}", p.tabs[0].blocks) };
        assert_eq!(c.kind, Kind::Unique);
        assert_eq!(c.image.as_deref(), Some("https://cdn.poe2db.tw/x.webp"));
        let text: Vec<String> = c.lines.iter().map(|l| match l { Line::Text(t) | Line::Part(t) => t.plain(), Line::Rule => "-".into() }).collect();
        assert_eq!(text, ["Requires: Level 50", "-", "+(40–60) to Life"]);
        let Line::Text(t) = &c.lines[2] else { panic!() };
        assert_eq!(t.spans.last().unwrap().hover.as_deref(), Some("https://poe2db.tw/us/hover?s=abc"));
        let Block::Row { cells, head: false, .. } = &p.tabs[1].blocks[1] else { panic!("{:?}", p.tabs[1].blocks) };
        assert_eq!(cells[1].lines[0].spans[0].link.as_deref(), Some("A'b"));
    }
}
