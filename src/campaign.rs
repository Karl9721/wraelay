//! Campaign: what comes next in the story, the permanent rewards that are easy to miss, and
//! where the character is now.

use crate::{
    game::{AREAS, Journey, Log},
    hub::Hub,
    route::{self, Marks, STEPS},
    theme::{self, ASH, BONE, CANDLE, MOSS, SLATE, icon},
};
use egui::{Align2, Color32, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Reward {
    id: &'static str,
    /// 1 to 6, or 7 for the endgame.
    act: u8,
    zone: &'static str,
    how: &'static str,
    what: &'static str,
    points: u32,
    spirit: u32,
}

const fn r(id: &'static str, act: u8, zone: &'static str, how: &'static str, what: &'static str) -> Reward {
    Reward { id, act, zone, how, what, points: 0, spirit: 0 }
}

const fn p(id: &'static str, act: u8, zone: &'static str, how: &'static str) -> Reward {
    Reward { id, act, zone, how, what: "2 weapon set passive points", points: 2, spirit: 0 }
}

const fn s(id: &'static str, act: u8, zone: &'static str, how: &'static str, what: &'static str, spirit: u32) -> Reward {
    Reward { id, act, zone, how, what, points: 0, spirit }
}

/// Checked against several guides for version 1.0.
const REWARDS: &[Reward] = &[
    r("beira", 1, "Clearfell", "Kill Beira of the Rotten Pack", "+10% to Cold Resistance"),
    p("crowbell", 1, "Hunting Grounds", "Kill the Crowbell"),
    s("mists", 1, "Freythorn", "Kill the King in the Mists and use the Gembloom Skull", "+30 Spirit", 30),
    p("lute", 1, "Ogham Farmlands", "Find Una's Lute and bring it to Una in town"),
    r("smith", 1, "Ogham Village", "Find the smithing tools and bring them to Renly", "Salvaging Bench"),
    r("candlemass", 1, "Ogham Manor", "Kill Candlemass, the Living Rite", "+20 to maximum Life"),
    p("kabala", 2, "Keth", "Kill Kabala, Constrictor Queen"),
    r("relics", 2, "Valley of the Titans", "Place the relics from Keth and the Bone Pits on the altar", "Charm slot, and a choice of charm bonus"),
    p("letter", 2, "Deshar", "Find the Final Letter and bring it to Shambrin"),
    r("garukhan", 2, "The Spires of Deshar", "Use the shrine of the Sisters of Garukhan", "+10% to Lightning Resistance"),
    p("silverfist", 3, "Jungle Ruins", "Kill Mighty Silverfist"),
    r("venom", 3, "The Venom Crypts", "Bring the Corpse-snake Venom to Servi", "Choice: 25% Stun Threshold, 30% Ailment Threshold or 25% Mana Regeneration"),
    r("blackjaw", 3, "Jiquani's Machinarium", "Kill Blackjaw and use the Flame Core", "+10% to Fire Resistance"),
    s("ignagduk", 3, "The Azak Bog", "Kill Ignagduk and use the Gemrot Skull", "+30 Spirit", 30),
    r("mektul", 3, "The Molten Vault", "Kill Mektul, then talk to Oswald", "Reforging Bench"),
    p("sacrifice", 3, "Aggorat", "Take the Sacrificial Heart to the altar of Blood Sacrifice"),
    r("blindbeast", 4, "Isle of Kin", "Kill the Blind Beast and drink the Sulphite Potion", "+10% to Lightning Resistance"),
    p("omniphobia", 4, "Journey's End", "Kill Omniphobia in the dark mists, then talk to Tujen"),
    r("whiteone", 4, "Whakapanu Island", "Kill the Great White One and bring the Shark Fin to Kaimana", "Choice: Kaom's or Rakiata's defence lesson"),
    r("navali", 4, "Eye of Hinekora", "Visit Navali's Rest", "5% increased maximum Mana"),
    p("yama", 4, "Halls of the Dead", "Finish the trials, bring the Silver Coin to Navali and meet Hinekora"),
    r("tests", 4, "Trial of the Ancestors", "Pass the tests of Tawhoa, Tasalio and Ngamahu", "Three choices: +5 to an attribute or +5% to a resistance"),
    r("justice", 4, "Abandoned Prison", "Use the statue of the Goddess of Justice", "Choice: 30% Life or Mana recovery from flasks"),
    r("vial", 5, "The Cisterns", "Destroy the Roach Nests on the waterwheel for the Mysterious Vial", "5% increased maximum Life"),
    p("thrax", 5, "The Grand Arena", "Defeat Thrax and take Veronica's news to Cedrus"),
    s("blight", 5, "Blighted Crypt", "Kill the Heart of the Blight and use the Gemcrust Skull", "+40 Spirit", 40),
    p("armando", 5, "Den of Pleasure", "Kill Armando, the Showman"),
    p("oriana", 6, "Oriana's Dream", "Kill Oriana, the Fractured. The book can take half a minute to drop"),
    p("beast", 6, "Nexus of Nightmare", "Kill the Beast, then talk to Doryani in the Ziggurat Refuge"),
    r("vorana", 7, "Expedition", "Find Vorana's Boon in a Remnant encounter", "+5% to all Elemental Resistances"),
    s("uhtred", 7, "Expedition", "Find Uhtred's Boon in a Remnant encounter", "+10 Spirit", 10),
    r("medved", 7, "Expedition", "Find Medved's Boon in a Remnant encounter", "5% increased maximum Life and Mana"),
];

pub struct Campaign {
    log: Option<Log>,
    journey: Option<Journey>,
    looked: Option<Instant>,
    act: u8,
    /// The last area for which the act was changed automatically.
    seen: String,
    /// The list is cleared only after a second click.
    clear: Option<Instant>,
}

impl Default for Campaign {
    fn default() -> Self {
        Campaign { log: None, journey: None, looked: None, act: 1, seen: String::new(), clear: None }
    }
}

const LOOK_EVERY: Duration = Duration::from_secs(1);

impl Campaign {
    /// How long it takes until the log should be read again.
    pub fn look_in(&self) -> Duration {
        if self.journey.as_ref().is_some_and(Journey::behind) { Duration::from_millis(30) } else { LOOK_EVERY }
    }

    /// Follows the log file while the window is visible.
    pub fn follow(&mut self, game: impl FnOnce() -> Option<PathBuf>, marks: &mut Marks) -> bool {
        if self.looked.is_some_and(|t| t.elapsed() < self.look_in()) {
            return false;
        }
        self.looked = Some(Instant::now());
        if self.log.is_none() {
            let dir = game();
            self.log = dir.as_deref().map(Log::open);
            self.journey = dir.as_deref().map(Journey::open);
        }
        let moved = self.journey.as_mut().is_some_and(|j| j.read() | marks.follow(j));
        let Some(l) = &mut self.log else { return false };
        let any = l.read();
        if any && l.area != self.seen {
            self.seen = l.area.clone();
            if let Some(a) = AREAS.get(l.area.as_str()).filter(|a| (1..=6).contains(&a.act) && l.area.starts_with('G')) {
                self.act = a.act;
            }
        }
        any || moved
    }

    /// Looks for the game again, after its folder was changed in the settings.
    pub fn forget(&mut self) {
        *self = Campaign { act: self.act, ..Default::default() };
    }

    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, done: &mut BTreeSet<String>, marks: &mut Marks, pins: bool) {
        self.here(ui);
        if !pins {
            let names = ["Act 1", "Act 2", "Act 3", "Act 4", "Act 5", "Act 6", "Endgame"];
            let all: Vec<(u8, &str)> = names.iter().enumerate().map(|(i, n)| (i as u8 + 1, *n)).collect();
            theme::tabs(ui, &mut self.act, &all);
            ui.add_space(6.0);
        }
        let zone = self.log.as_ref().and_then(|l| AREAS.get(l.area.as_str())).map(|a| a.name);
        let foot = if pins { 0.0 } else { 40.0 };
        ScrollArea::vertical().auto_shrink([false, pins]).max_height(ui.available_height() - foot).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            self.next(ui, hub, marks, pins);
            if !pins {
                theme::heading(ui, if self.act == 7 { "Permanent bonuses" } else { "Permanent bonuses in this act" });
                ui.add_space(2.0);
            }
            for x in REWARDS.iter().filter(|x| x.act == self.act) {
                let on = done.contains(x.id);
                if pins && on {
                    continue;
                }
                if row(ui, hub, &Row { id: x.id, title: x.zone, page: x.zone, how: x.how, what: x.what }, on, zone == Some(x.zone)) {
                    if on {
                        done.remove(x.id);
                    } else {
                        done.insert(x.id.into());
                    }
                }
            }
            if !pins {
                self.story(ui, hub, marks);
                self.zones(ui, hub, zone);
            }
        });
        if !pins {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let have = |f: fn(&Reward) -> u32| -> (u32, u32) {
                    let sum = |all: bool| REWARDS.iter().filter(|x| all || done.contains(x.id)).map(f).sum();
                    (sum(false), sum(true))
                };
                let (a, b) = have(|x| x.points);
                ui.label(format!("{a} of {b} points"));
                let (a, b) = have(|x| x.spirit);
                ui.label(format!("{a} of {b} Spirit"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let sure = self.clear.is_some_and(|t| t.elapsed() < Duration::from_secs(4));
                    let text = if sure { "Click again to clear" } else { "New character" };
                    if ui.button(text).clicked() {
                        if sure {
                            done.clear();
                            marks.clear(self.journey.as_ref());
                            self.clear = None;
                        } else {
                            self.clear = Some(Instant::now());
                            ui.ctx().request_repaint_after(Duration::from_secs(4));
                        }
                    }
                });
            });
        }
    }

    /// What comes next in the story, whichever act is shown.
    fn next(&self, ui: &mut Ui, hub: &mut Hub, marks: &mut Marks, pins: bool) {
        if self.journey.as_ref().is_some_and(Journey::behind) {
            ui.label(theme::dim("Reading the log of the game"));
            ui.add_space(6.0);
            return;
        }
        let now = route::progress(self.journey.as_ref(), marks).now(self.log.as_ref().map_or("", |l| l.area.as_str()));
        if now.is_empty() {
            return;
        }
        if !pins {
            theme::heading(ui, if now.len() > 1 { "Next, in any order" } else { "Next" });
            ui.add_space(2.0);
        }
        let several = now.len() > 1;
        for i in now {
            self.step(ui, hub, marks, i, true, several);
        }
        ui.add_space(if pins { 4.0 } else { 14.0 });
    }

    /// The whole story of this act.
    fn story(&self, ui: &mut Ui, hub: &mut Hub, marks: &mut Marks) {
        if self.act > 6 || self.journey.as_ref().is_some_and(Journey::behind) {
            return;
        }
        ui.add_space(14.0);
        theme::heading(ui, "Story");
        ui.label(theme::small("Follows the areas that you enter. The game does not write down when a boss dies, so a step is ticked when you get to the next area, or when you click it."));
        ui.add_space(2.0);
        let done = route::progress(self.journey.as_ref(), marks).done;
        for (i, x) in STEPS.iter().enumerate().filter(|(_, x)| x.act == self.act) {
            if !done[i] {
                self.step(ui, hub, marks, i, false, false);
            } else if done_row(ui, x.id, x.goal) {
                marks.set(x.id, false);
            }
        }
    }

    /// One step that is still open.
    fn step(&self, ui: &mut Ui, hub: &mut Hub, marks: &mut Marks, i: usize, next: bool, several: bool) {
        let x = &STEPS[i];
        let (page, place) = match x.place() {
            Some((name, level)) => {
                let been = several && x.been(self.journey.as_ref(), marks);
                (name, format!("{name}, level {level}{}", if been { ", you have been there" } else { "" }))
            }
            None => ("The Horn of the Vastiri", String::new()),
        };
        // The same step can be in both lists.
        ui.push_id(next, |ui| {
            if row(ui, hub, &Row { id: x.id, title: x.goal, page, how: x.how, what: &place }, false, next) {
                marks.set(x.id, true);
            }
        });
    }

    /// One or two lines about the character and the area.
    fn here(&self, ui: &mut Ui) {
        let Some(l) = self.log.as_ref().filter(|l| !l.area.is_empty()) else {
            let text = match &self.log {
                Some(l) if l.exists() => "The log of the game says nothing about an area yet.",
                Some(_) => "The game has not written a log yet.",
                None => "The game was not found, so tick off what you have. Its folder can be set in Settings.",
            };
            ui.label(theme::dim(text));
            ui.add_space(4.0);
            return;
        };
        let name = AREAS.get(l.area.as_str()).map_or_else(|| l.area.trim_start_matches("Map").to_string(), |a| a.name.to_string());
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(name).font(theme::medium(17.0)).color(BONE));
            if !AREAS.get(l.area.as_str()).is_some_and(|a| a.town) {
                ui.label(theme::dim(format!("level {}", l.area_level)));
            }
            if l.level > 0 {
                // Monsters further away than this give less experience.
                let safe = 3 + l.level / 16;
                ui.label(theme::dim(format!("{}, level {}", l.name, l.level)));
                if l.area_level + safe < l.level && !AREAS.get(l.area.as_str()).is_some_and(|a| a.town) {
                    ui.label(RichText::new("too low for full experience").color(CANDLE));
                }
            }
        });
        ui.add_space(4.0);
    }

    fn zones(&self, ui: &mut Ui, hub: &mut Hub, here: Option<&str>) {
        let mut all: Vec<_> = AREAS.iter().filter(|(c, a)| a.act == self.act && c.starts_with('G') && !a.town && a.level > 0 && !c.ends_with("WorldMap") && !c.starts_with("Guild") && !a.name.contains("Login")).map(|x| x.1).collect();
        if self.act > 6 || all.is_empty() {
            return;
        }
        all.sort_by_key(|a| (a.level, a.name));
        all.dedup_by_key(|a| a.name);
        ui.add_space(12.0);
        theme::heading(ui, "Areas and their levels");
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for a in all {
                if theme::chip(ui, here == Some(a.name), &format!("{}  {}", a.name, a.level)).clicked() {
                    open(hub, a.name);
                }
            }
        });
    }
}

fn open(hub: &mut Hub, name: &str) {
    let slug = hub.index.by_label(name).map_or_else(|| name.replace(' ', "_"), |e| e.slug.clone());
    hub.page(slug, false);
}

struct Row<'a> {
    id: &'a str,
    title: &'a str,
    /// The page on poe2db.
    page: &'a str,
    how: &'a str,
    what: &'a str,
}

/// A step that is finished takes only one line.
fn done_row(ui: &mut Ui, id: &str, goal: &str) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    let resp = ui.interact(r, ui.id().with(id), Sense::click());
    theme::name(&resp, goal);
    if resp.hovered() {
        theme::rect(ui.painter(), r, SLATE);
    }
    theme::tick(ui.painter(), pos2(r.min.x + 18.0, r.center().y), true, resp.hovered());
    ui.painter().text(pos2(r.min.x + 36.0, r.center().y), Align2::LEFT_CENTER, goal, theme::body(15.5), ASH.gamma_multiply(0.8));
    resp.clicked()
}

/// One step or reward. Returns true if it was clicked.
fn row(ui: &mut Ui, hub: &mut Hub, x: &Row, on: bool, here: bool) -> bool {
    let w = ui.available_width();
    let text_w = w - 74.0;
    let p = ui.painter();
    let how = p.layout(x.how.to_string(), theme::body(15.0), ASH, text_w);
    let what = p.layout(x.what.to_string(), theme::body(15.5), BONE, text_w);
    let h = 22.0 + how.size().y + what.size().y + 12.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    theme::name(&resp, x.title);
    if here || resp.hovered() {
        theme::rect(ui.painter(), r, if resp.hovered() { SLATE } else { Color32::from_rgb(0x24, 0x28, 0x2b) });
    }
    if here {
        theme::rect(ui.painter(), Rect::from_min_size(r.min, vec2(2.0, h)), CANDLE);
    }
    let left = r.min.x + 36.0;
    theme::tick(ui.painter(), pos2(r.min.x + 18.0, r.min.y + 17.0), on, resp.hovered());
    let fade = |c: Color32| if on { c.gamma_multiply(0.5) } else { c };
    ui.painter().text(pos2(left, r.min.y + 16.0), Align2::LEFT_CENTER, x.title, theme::medium(16.0), fade(if here { CANDLE } else { BONE }));
    let y = r.min.y + 27.0;
    let next = y + how.size().y;
    ui.painter().galley_with_override_text_color(pos2(left, y), how, fade(ASH));
    ui.painter().galley_with_override_text_color(pos2(left, next), what, fade(MOSS));
    let book = Rect::from_center_size(pos2(r.max.x - 18.0, r.min.y + 18.0), vec2(28.0, 28.0));
    let b = ui.interact(book, ui.id().with(x.id), Sense::click());
    theme::name(&b, "Open on poe2db");
    if resp.hovered() || b.hovered() {
        ui.painter().text(book.center(), Align2::CENTER_CENTER, icon::BOOK_OPEN, theme::body(18.0), if b.hovered() { Color32::WHITE } else { ASH });
    }
    if b.clicked() {
        open(hub, x.page);
        return false;
    }
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewards_are_consistent() {
        assert_eq!(REWARDS.iter().map(|x| x.points).sum::<u32>(), 24);
        assert_eq!(REWARDS.iter().filter(|x| x.act < 7).map(|x| x.spirit).sum::<u32>(), 100);
        let ids: BTreeSet<_> = REWARDS.iter().map(|x| x.id).collect();
        assert_eq!(ids.len(), REWARDS.len());
        // Every place exists in the game's own list, in the same act.
        for x in REWARDS.iter().filter(|x| x.act < 7) {
            assert!(AREAS.values().any(|a| a.name == x.zone && a.act == x.act), "{} in act {}", x.zone, x.act);
        }
    }
}
