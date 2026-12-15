//! Item check: shows a copied item and looks up what similar items cost.

use crate::{
    config::Verdict,
    hub::{Action, Hub},
    item::{self, Item, Origin},
    net::Load,
    poe2db::Kind,
    prices::{Prices, amount},
    reader, sys,
    theme::{self, ASH, BONE, CANDLE, EMBER, MOSS, SLATE},
    trade::{self, Found, Line, Offer, Options, Stats},
};
use egui::{Align, Align2, Color32, Layout, Rect, RichText, ScrollArea, Sense, Ui, UiBuilder, pos2, vec2};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// So many items stay in the list of those that were checked before.
const KEPT: usize = 8;
/// From so many sellers on, the middle of their prices says something.
const SELLERS: usize = 4;

/// One copied item with everything that was chosen and found for it.
struct Check {
    raw: String,
    item: Item,
    /// Base type, which the name of a magic item contains.
    base: Option<String>,
    lines: Vec<Line>,
    needed: usize,
    only_base: bool,
    at_level: bool,
    /// Search as soon as everything is loaded.
    wanted: bool,
    found: Load<Found>,
}

#[derive(Default)]
pub struct ItemTool {
    /// The item text that was in the clipboard last.
    last: String,
    /// Newest first.
    checks: VecDeque<Check>,
    /// Which one is shown.
    at: usize,
    stats: Load<Stats>,
    in_person: bool,
}

impl Check {
    fn new(raw: &str, item: Item, base: Option<String>) -> Check {
        let normal = item.rarity == "Normal";
        Check {
            raw: raw.into(),
            base,
            lines: Vec::new(),
            needed: 0,
            only_base: normal,
            at_level: normal && item.level.is_some_and(|l| l >= 75),
            wanted: true,
            found: Load::Empty,
            item,
        }
    }

    /// Sets up the conditions once the list of modifiers is there.
    fn prepare(&mut self, stats: &Load<Stats>) {
        if let Load::Ready(s) = stats
            && self.lines.is_empty()
        {
            self.lines = trade::lines(&self.item, s);
            self.needed = match self.chosen() {
                n @ 0..=2 => n,
                n @ 3..=4 => n - 1,
                n => n - 2,
            };
        }
    }

    /// Number of chosen modifiers.
    fn chosen(&self) -> usize {
        self.lines.iter().filter(|l| l.on && matches!(l.what, Some(trade::What::Stat(_)))).count()
    }

    fn query(&self, in_person: bool) -> serde_json::Value {
        let o = Options {
            needed: self.needed,
            base: if self.only_base { self.base.clone() } else { None },
            level: if self.at_level { self.item.level } else { None },
            in_person,
        };
        trade::query(&self.item, &self.lines, &o)
    }

    fn search(&mut self, league: &str, in_person: bool) {
        let (q, l) = (self.query(in_person), league.to_string());
        self.found = Load::start(move || trade::search(&l, &q));
    }

    /// What it is worth in a few characters, for the list.
    fn worth(&self, hub: &Hub) -> String {
        if let (Some(p), Some(all)) = (hub.price(&self.item.name), &hub.prices) {
            return all.show(p.divine);
        }
        match &self.found {
            Load::Busy(_) => "searching".into(),
            Load::Ready(f) => match (hub.prices.as_ref().and_then(|all| Some((all, middle(&f.offers, all)?.0))), f.offers.first()) {
                (Some((all, d)), _) => format!("about {}", all.show(d)),
                (None, Some(o)) => format!("from {} {}", amount(o.amount), short(&o.currency)),
                (None, None) => "no offers".into(),
            },
            _ => String::new(),
        }
    }
}

/// The price in the middle of the cheapest offers in Divine Orbs, and from how many sellers.
/// Everybody counts once, so that one seller with many cheap offers does not decide it.
fn middle(offers: &[Offer], prices: &Prices) -> Option<(f64, usize)> {
    let mut sellers = BTreeSet::new();
    let own = offers.iter().filter_map(|o| Some((&o.seller, prices.divines(o.amount, &o.currency)?)));
    let mut all: Vec<f64> = own.filter(|(s, _)| sellers.insert(*s)).map(|x| x.1).collect();
    all.sort_by(f64::total_cmp);
    let n = all.len();
    (n >= SELLERS).then(|| ((all[(n - 1) / 2] + all[n / 2]) / 2.0, n))
}

/// Offers of the same seller for the same price are one, with their number.
fn grouped(offers: &[Offer]) -> Vec<(&Offer, usize)> {
    let mut out: Vec<(&Offer, usize)> = Vec::new();
    for o in offers {
        match out.iter_mut().find(|(x, _)| !o.seller.is_empty() && x.seller == o.seller && x.amount == o.amount && x.currency == o.currency) {
            Some((_, n)) => *n += 1,
            None => out.push((o, 1)),
        }
    }
    out
}

impl ItemTool {
    /// Takes over clipboard text if it is an item that was not copied just before.
    pub fn take(&mut self, text: &str, hub: &Hub) -> bool {
        if text == self.last || !item::is_item(text) {
            return false;
        }
        let Some(it) = item::parse(text) else { return false };
        self.last = text.to_string();
        if !matches!(self.stats, Load::Ready(_) | Load::Busy(_)) {
            self.stats = Load::start(Stats::fetch);
        }
        // What was found for it before is still there.
        if let Some(i) = self.checks.iter().position(|c| c.raw == text) {
            self.at = i;
            let c = &mut self.checks[i];
            c.wanted |= matches!(c.found, Load::Empty | Load::Failed(_));
            return true;
        }
        let base = match it.rarity.as_str() {
            "Rare" | "Unique" => Some(it.base.clone()),
            _ => base_in(&it.name, hub),
        };
        self.add(Check::new(text, it, base));
        true
    }

    fn add(&mut self, mut c: Check) {
        c.prepare(&self.stats);
        self.checks.push_front(c);
        self.checks.truncate(KEPT);
        self.at = 0;
    }

    pub fn poll(&mut self, league: &str) -> bool {
        let mut any = false;
        for c in &mut self.checks {
            any |= c.found.poll();
        }
        if self.stats.poll() {
            any = true;
            for c in &mut self.checks {
                c.prepare(&self.stats);
            }
        }
        if let Some(c) = self.checks.get_mut(self.at).filter(|c| c.wanted)
            && !league.is_empty()
            && !self.stats.is_busy()
        {
            c.wanted = false;
            // Stacks are traded on the exchange, whose prices are known already.
            if c.item.rarity != "Currency" {
                c.search(league, self.in_person);
            }
            any = true;
        }
        any
    }

    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, marks: &mut BTreeMap<String, Verdict>) {
        let Some(it) = self.checks.get(self.at).map(|c| c.item.clone()) else {
            ui.add_space(8.0);
            ui.label("Point at an item in the game and press Ctrl+C, then open the overlay.");
            ui.add_space(4.0);
            ui.label(theme::dim("With Ctrl+Alt+C the game also copies the tiers of the modifiers."));
            return;
        };
        ui.spacing_mut().item_spacing.y = 4.0;
        let all = ui.max_rect();
        if all.width() < 640.0 {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                card(ui, &it);
                judge(ui, &it, marks);
                self.conditions(ui, hub, &it);
                self.prices(ui, hub, &it);
                self.before(ui, hub);
            });
            return;
        }
        // Conditions on the left, what they lead to on the right.
        let x = all.min.x + (all.width() * 0.56).round();
        let mut column = |side: &str, r: Rect, add: &mut dyn FnMut(&mut Ui)| {
            let mut ui = ui.new_child(UiBuilder::new().id_salt(side).max_rect(r).layout(Layout::top_down(Align::Min)));
            ScrollArea::vertical().auto_shrink(false).show(&mut ui, |ui| add(ui));
        };
        column("left", Rect::from_min_max(all.min, pos2(x - 10.0, all.max.y)), &mut |ui| {
            card(ui, &it);
            judge(ui, &it, marks);
            self.conditions(ui, hub, &it);
        });
        column("right", Rect::from_min_max(pos2(x + 8.0, all.min.y), all.max), &mut |ui| {
            self.prices(ui, hub, &it);
            self.before(ui, hub);
        });
    }

    fn prices(&mut self, ui: &mut Ui, hub: &mut Hub, it: &Item) {
        self.known_price(ui, hub, it);
        if it.rarity == "Currency" {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if theme::main_button(ui, "Find prices").clicked() {
                self.start(hub);
            }
            if ui.button("Open on trade site").on_hover_text("To buy something, sign in there").clicked() {
                let c = &self.checks[self.at];
                let url = match &c.found {
                    Load::Ready(f) => f.link.clone(),
                    _ => trade::link(&hub.league, &format!("?q={}", crate::net::encode(&c.query(self.in_person).to_string()))),
                };
                hub.act.push(Action::Web(url));
            }
        });
        self.offers(ui, hub);
    }

    /// The user wants to see prices for the conditions as they are now.
    fn start(&mut self, hub: &mut Hub) {
        if hub.league.is_empty() {
            hub.act.push(Action::Say("The league is not known yet. Choose one in Settings.".into()));
        } else {
            self.checks[self.at].search(&hub.league, self.in_person);
        }
    }

    /// The items that were checked before. A click brings one back with what was found for it.
    fn before(&mut self, ui: &mut Ui, hub: &Hub) {
        if self.checks.len() < 2 {
            return;
        }
        ui.add_space(14.0);
        theme::heading(ui, "Checked before");
        for (i, c) in self.checks.iter().enumerate().filter(|(i, _)| *i != self.at) {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
            theme::name(&resp, &format!("{} {i}", c.item.name));
            if resp.hovered() {
                theme::rect(ui.painter(), r, SLATE);
            }
            let (p, y) = (ui.painter(), r.center().y);
            let x = p.text(pos2(r.max.x - 8.0, y), Align2::RIGHT_CENTER, c.worth(hub), theme::body(15.0), ASH).min.x;
            let end = theme::line(p, pos2(r.min.x + 8.0, y), x - 10.0, &c.item.name, theme::medium(16.0), reader::color(c.item.kind()));
            if c.item.base != c.item.name && end + 40.0 < x {
                theme::line(p, pos2(end + 8.0, y), x - 10.0, &c.item.base, theme::body(15.0), ASH);
            }
            if resp.clicked() {
                self.at = i;
                return;
            }
        }
    }

    /// The price on poe.ninja, for currency and unique items.
    fn known_price(&self, ui: &mut Ui, hub: &mut Hub, it: &Item) {
        if let (Some(p), Some(all)) = (hub.price(&it.name), &hub.prices) {
            ui.label(RichText::new(all.show(p.divine)).font(theme::title(24.0)).color(BONE));
            ui.label(theme::dim(format!("Average on poe.ninja, {:+.0}% in a week", p.change)));
            if let Some(n) = it.prop("Stack Size").and_then(|s| item::numbers(s).first().copied()).filter(|n| *n > 1.0) {
                ui.label(format!("{} for all {n}", all.show(p.divine * n)));
            }
            ui.add_space(6.0);
        }
        let target = [Some(&it.name), self.checks[self.at].base.as_ref(), Some(&it.class)]
            .into_iter()
            .flatten()
            .find_map(|n| hub.index.by_label(n).map(|e| (e.label.clone(), e.slug.clone())));
        if let Some((label, slug)) = target {
            if ui.button(format!("{label} on poe2db")).clicked() {
                hub.page(slug, false);
            }
            ui.add_space(6.0);
        }
    }

    fn conditions(&mut self, ui: &mut Ui, hub: &mut Hub, it: &Item) {
        ui.add_space(4.0);
        if it.rarity == "Currency" {
            return;
        }
        match &self.stats {
            Load::Failed(e) => {
                let e = e.clone();
                ui.colored_label(theme::EMBER, e);
                if ui.button("Try again").clicked() {
                    self.stats = Load::start(Stats::fetch);
                    self.checks[self.at].wanted = true;
                }
            }
            Load::Busy(_) => theme::spinner(ui, "Loading the modifier list of the trade site"),
            _ => {}
        }
        let mut go = false;
        let c = &mut self.checks[self.at];
        let before = c.chosen();
        for (i, l) in c.lines.iter_mut().enumerate() {
            go |= condition(ui, i, l);
        }
        let n = c.chosen();
        if n != before {
            // Keep the same distance from "all of them".
            c.needed = (n + c.needed).saturating_sub(before).clamp(n.min(1), n);
        }
        ui.add_space(4.0);
        if n > 1 {
            ui.horizontal(|ui| {
                ui.label("At least");
                for (icon, hint, d) in [(theme::icon::MINUS, "Fewer", -1isize), (theme::icon::PLUS, "More", 1)] {
                    if d > 0 {
                        ui.label(theme::strong(c.needed.to_string()));
                    }
                    if theme::icon_button(ui, icon, hint, false).clicked() {
                        c.needed = c.needed.saturating_add_signed(d).clamp(1, n);
                    }
                }
                ui.label(format!("of the {n} chosen modifiers"));
            });
        }
        let gear = it.level.is_some() && it.rarity != "Unique";
        if gear && let Some(b) = &c.base {
            ui.checkbox(&mut c.only_base, format!("Only {b}"));
        }
        if let Some(l) = it.level.filter(|_| gear) {
            ui.checkbox(&mut c.at_level, format!("Item level {l} or higher"));
        }
        ui.checkbox(&mut self.in_person, "Also offers without instant buyout");
        if go {
            self.start(hub);
        }
    }

    fn offers(&self, ui: &mut Ui, hub: &Hub) {
        ui.add_space(6.0);
        let f = match &self.checks[self.at].found {
            Load::Empty => return,
            Load::Busy(_) => return theme::spinner(ui, "Asking the trade site"),
            Load::Failed(e) => {
                ui.colored_label(theme::EMBER, e);
                return;
            }
            Load::Ready(f) => f,
        };
        if f.offers.is_empty() {
            ui.label("Nobody sells anything like this now. Choose fewer modifiers or lower values.");
            return;
        }
        theme::heading(ui, &format!("{} offers, cheapest first", f.total));
        if let Some(all) = &hub.prices
            && let Some((d, n)) = middle(&f.offers, all)
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("About {}", all.show(d))).font(theme::medium(17.0)).color(BONE));
                ui.label(theme::small(format!("middle of the {n} cheapest")));
            });
        }
        let now = sys::unix_now();
        for (o, n) in grouped(&f.offers) {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            if resp.hovered() {
                theme::rect(ui.painter(), r, SLATE);
            }
            let p = ui.painter();
            let y = r.center().y;
            let times = if n > 1 { format!("  ×{n}") } else { String::new() };
            let text = format!("{} {}{times}", amount(o.amount), short(&o.currency));
            let g = p.text(pos2(r.min.x + 8.0, y), Align2::LEFT_CENTER, text, theme::medium(16.0), BONE);
            // The same in another unit, if the seller asks for an unusual currency.
            if let Some(all) = &hub.prices
                && !matches!(o.currency.as_str(), "divine" | "exalted")
                && let Some(d) = all.divines(o.amount, &o.currency)
            {
                p.text(pos2(g.max.x + 8.0, y), Align2::LEFT_CENTER, format!("about {}", all.show(d)), theme::body(15.0), ASH);
            }
            let x = p.text(pos2(r.max.x - 8.0, y), Align2::RIGHT_CENTER, sys::span(now.saturating_sub(o.listed)), theme::body(15.0), ASH).min.x;
            p.text(pos2(x.min(r.max.x - 56.0) - 10.0, y), Align2::RIGHT_CENTER, format!("level {}", o.level), theme::body(15.0), ASH);
            resp.on_hover_ui(|ui| {
                ui.set_max_width(420.0);
                for m in &o.mods {
                    ui.colored_label(reader::color(Kind::Magic), m);
                }
                let more = if n > 1 { format!(", who has {n} for this price") } else { String::new() };
                ui.label(theme::small(format!("Sold by {}{more}", o.seller)));
            });
        }
    }
}

/// Finds the base type inside a name such as `Tyrannical Heavy Belt of the Whelpling`.
fn base_in(name: &str, hub: &Hub) -> Option<String> {
    let words: Vec<&str> = name.split(' ').collect();
    (1..=words.len()).rev().find_map(|n| words.windows(n).map(|w| w.join(" ")).find(|s| hub.index.by_label(s).is_some_and(|e| e.kind == Kind::Normal)))
}

/// The unit as players write it.
fn short(currency: &str) -> &str {
    match currency {
        "divine" => "div",
        "exalted" => "ex",
        "alch" => "alch",
        c => c,
    }
}

/// What could still be added to the item.
fn room(it: &Item) -> Option<String> {
    let (p, s) = it.free()?;
    let part = |n: usize, what| (n > 0).then(|| format!("{n} {what}{}", if n == 1 { "" } else { "es" }));
    Some(match (part(p, "prefix"), part(s, "suffix")) {
        (None, None) => "No prefix or suffix free".into(),
        (Some(a), Some(b)) => format!("{a} and {b} free"),
        (a, b) => format!("{} free", a.or(b)?),
    })
}

fn card(ui: &mut Ui, it: &Item) {
    let color = reader::color(it.kind());
    let w = ui.available_width();
    let top = ui.cursor().min;
    let back = ui.painter().add(egui::Shape::Noop);
    let r = ui
        .allocate_ui(vec2(w, 0.0), |ui| {
            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(9.0);
                ui.label(RichText::new(&it.name).font(theme::title(20.0)).color(color));
                if it.base != it.name {
                    ui.label(RichText::new(&it.base).font(theme::title(16.0)).color(color));
                }
                let mut about = vec![it.class.clone()];
                about.extend(it.level.map(|l| format!("item level {l}")));
                about.extend((it.sockets > 0).then(|| format!("{} sockets", it.sockets)));
                ui.label(theme::small(about.join(", ")));
                let facts: Vec<String> = it.props.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k} {v}")).collect();
                if !facts.is_empty() {
                    ui.label(facts.join(",  "));
                }
                if !it.requires.is_empty() {
                    ui.label(theme::small(format!("Requires {}", it.requires)));
                }
                if let Some(text) = room(it) {
                    ui.label(theme::small(text));
                }
                if !it.marks.is_empty() || it.unidentified {
                    let m = it.marks.iter().map(String::as_str).chain(it.unidentified.then_some("Unidentified")).collect::<Vec<_>>().join(", ");
                    ui.colored_label(reader::color(Kind::Corrupted), m);
                }
                ui.add_space(9.0);
            });
        })
        .response
        .rect;
    let r = Rect::from_min_max(top, pos2(top.x + w, r.max.y));
    let p = ui.painter();
    let cut = theme::cut_corners(r, 8.0);
    p.set(back, egui::Shape::convex_polygon(cut, Color32::from_rgb(0x15, 0x17, 0x19), theme::stroke(1.0, color.gamma_multiply(0.7))));
}

/// Waystones and tablets: what the player has marked as good or dangerous before. A click on a
/// modifier changes its mark, and the mark stays for all others that have it.
fn judge(ui: &mut Ui, it: &Item, marks: &mut BTreeMap<String, Verdict>) {
    if !is_for_maps(it) || it.mods.is_empty() {
        return;
    }
    let of = |marks: &BTreeMap<String, Verdict>, v| it.mods.iter().filter(|m| marks.get(&m.key()) == Some(&v)).count();
    let (deadly, careful) = (of(marks, Verdict::Deadly), of(marks, Verdict::Careful));
    ui.add_space(6.0);
    let (text, color) = match (deadly, careful) {
        (0, 0) if it.mods.iter().all(|m| !marks.contains_key(&m.key())) => ("Click a modifier to mark it as good, careful or deadly".to_string(), ASH),
        (0, 0) => ("Nothing dangerous that you marked".to_string(), MOSS),
        (0, n) => (format!("Careful: {n} of {} modifiers", it.mods.len()), CANDLE),
        (n, _) => (format!("Deadly: {n} of {} modifiers", it.mods.len()), EMBER),
    };
    ui.label(RichText::new(text).font(theme::medium(17.0)).color(color));
    for (i, m) in it.mods.iter().enumerate() {
        let key = m.key();
        let now = marks.get(&key).copied();
        let (word, color) = match now {
            None => ("", BONE),
            Some(Verdict::Good) => ("good", MOSS),
            Some(Verdict::Careful) => ("careful", CANDLE),
            Some(Verdict::Deadly) => ("deadly", EMBER),
        };
        let w = ui.available_width();
        let g = ui.painter().layout(m.short(), theme::body(16.0), color, w - 90.0);
        let (r, resp) = ui.allocate_exact_size(vec2(w, g.size().y + 8.0), Sense::click());
        let resp = resp.on_hover_text("Click to change the mark");
        theme::name(&resp, &format!("{} {i}", m.short()));
        if resp.hovered() {
            theme::rect(ui.painter(), r, SLATE);
        }
        if now.is_some() {
            theme::rect(ui.painter(), Rect::from_min_size(r.min, vec2(3.0, r.height())), color);
        }
        ui.painter().galley(pos2(r.min.x + 12.0, r.center().y - g.size().y / 2.0), g, color);
        ui.painter().text(pos2(r.max.x - 8.0, r.center().y), Align2::RIGHT_CENTER, word, theme::body(15.0), color);
        if resp.clicked() {
            match now {
                None => marks.insert(key, Verdict::Deadly),
                Some(Verdict::Deadly) => marks.insert(key, Verdict::Careful),
                Some(Verdict::Careful) => marks.insert(key, Verdict::Good),
                Some(Verdict::Good) => marks.remove(&key),
            };
        }
    }
    ui.add_space(6.0);
}

/// "T4 suffix, roll 75%" becomes "T4 S 75%".
fn short_note(note: &str) -> String {
    note.replace("prefix", "P").replace("suffix", "S").replace(", roll ", " ").replace("roll ", "")
}

fn is_for_maps(it: &Item) -> bool {
    matches!(it.class.as_str(), "Waystones" | "Tablet" | "Tablets")
}

/// One condition. Returns true if Enter was pressed in its field.
fn condition(ui: &mut Ui, i: usize, l: &mut Line) -> bool {
    const FIELD: f32 = 66.0;
    let known = l.what.is_some();
    let w = ui.available_width();
    let color = match (known, l.origin) {
        (false, _) => ASH,
        (_, Some(Origin::Rune | Origin::Enchant | Origin::Crafted)) => MOSS,
        (_, Some(_)) => reader::color(Kind::Magic),
        _ => BONE,
    };
    let part = |c| egui::TextFormat { font_id: theme::body(16.0), color: c, ..Default::default() };
    let layout = |note: &str| {
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = w - FIELD - 44.0;
        job.append(&l.text, 0.0, part(color));
        if !note.is_empty() {
            job.append(note, 8.0, part(ASH));
        }
        ui.painter().layout_job(job)
    };
    let mut g = layout(&l.note);
    // In a narrow window the short form of the note often still fits on the line.
    if g.rows.len() > 1 {
        let short = layout(&short_note(&l.note));
        if short.rows.len() < g.rows.len() {
            g = short;
        }
    }
    let (r, resp) = ui.allocate_exact_size(vec2(w, (g.size().y + 11.0).max(30.0)), Sense::click());
    if resp.hovered() && known {
        theme::rect(ui.painter(), r, Color32::from_rgb(0x24, 0x28, 0x2b));
    }
    if known {
        theme::tick(ui.painter(), pos2(r.min.x + 13.0, r.center().y), l.on, resp.hovered());
    }
    ui.painter().galley(pos2(r.min.x + 30.0, r.center().y - g.size().y / 2.0), g, color);
    if !known {
        resp.on_hover_text("The trade site cannot search for this");
        return false;
    }
    if resp.clicked() {
        l.on = !l.on;
    }
    if l.min.is_empty() && !matches!(l.what, Some(trade::What::Filter(..))) {
        return false;
    }
    let field = Rect::from_min_size(pos2(r.max.x - FIELD - 4.0, r.center().y - 13.0), vec2(FIELD, 26.0));
    let edit = egui::TextEdit::singleline(&mut l.min).id_salt(("min", i)).horizontal_align(Align::Max).margin(egui::Margin::symmetric(6, 3));
    let resp = ui.put(field, edit);
    if resp.changed() {
        l.on = true;
    }
    resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_notes() {
        assert_eq!(short_note("T4 suffix, roll 75%"), "T4 S 75%");
        assert_eq!(short_note("T1 prefix"), "T1 P");
        assert_eq!(short_note("roll 3%"), "3%");
        assert_eq!(short_note("implicit"), "implicit");
    }

    fn offer(seller: &str, amount: f64, currency: &str) -> Offer {
        Offer { amount, currency: currency.into(), seller: seller.into(), listed: 0, level: 80, mods: Vec::new() }
    }

    #[test]
    fn one_seller_does_not_decide() {
        let prices = Prices::rates(100.0, 20.0);
        let mut all = vec![offer("a", 1.0, "exalted"), offer("a", 1.0, "exalted"), offer("a", 2.0, "exalted"), offer("b", 1.0, "divine"), offer("c", 40.0, "chaos")];
        assert_eq!(middle(&all, &prices), None);
        // Nobody knows what this is worth.
        all.push(offer("d", 1.0, "unknown"));
        assert_eq!(middle(&all, &prices), None);
        all.push(offer("e", 3.0, "divine"));
        assert_eq!(middle(&all, &prices), Some((1.5, 4)));
        all.push(offer("f", 9.0, "divine"));
        assert_eq!(middle(&all, &prices), Some((2.0, 5)));
        let g: Vec<_> = grouped(&all).into_iter().map(|(o, n)| (o.seller.as_str(), n)).collect();
        assert_eq!(g, [("a", 2), ("a", 1), ("b", 1), ("c", 1), ("d", 1), ("e", 1), ("f", 1)]);
    }

    #[test]
    fn results_reach_their_item() {
        let mut t = ItemTool::default();
        let check = |n: usize| {
            let raw = format!("Item Class: Rings\nRarity: Rare\nRing {n}\nGold Ring\n--------\nItem Level: 80\n");
            let mut c = Check::new(&raw, item::parse(&raw).unwrap(), None);
            c.wanted = false;
            c
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut first = check(0);
        first.found = Load::Busy(rx);
        t.add(first);
        t.add(check(1));
        tx.send(Ok(Found { total: 5, offers: Vec::new(), link: String::new() })).unwrap();
        assert!(t.poll("X") && t.at == 0 && t.checks[0].found.is_empty());
        assert_eq!(t.checks[1].found.ready().map(|f| f.total), Some(5));
        for n in 2..20 {
            t.add(check(n));
        }
        assert_eq!((t.checks.len(), t.checks[0].item.name.as_str()), (KEPT, "Ring 19"));
    }
}
