//! Build: saved builds from codes, websites and files, and plans on the passive tree.

use crate::{
    config::SavedBuild,
    game::Passives,
    hub::{Action, Hub},
    net::Load,
    pob::{self, Build, Gear, Group},
    reader,
    share::{self, Found, Local, Source},
    theme::{self, ASH, BONE, CANDLE, EMBER, SLATE, game, icon},
    tree::{Plan, TREE},
    treeview::View,
};
use egui::{Align, Align2, Color32, ComboBox, Layout, Rect, RichText, ScrollArea, Sense, Ui, UiBuilder, pos2, vec2};
use std::{
    collections::HashSet,
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Tree,
    Gear,
    Skills,
    Stats,
    Notes,
}

#[derive(Default)]
pub struct BuildTool {
    tab: Tab,
    /// What was read from the code of a build, and that code.
    read: Option<(String, Result<Build, String>)>,
    /// Which tree of the build is shown. One more than there are: the changed one.
    tree: usize,
    /// Which set of gear and which set of skills is shown.
    worn: usize,
    cast: usize,
    view: View,
    shown: Option<usize>,
    input: String,
    /// A build that is being downloaded.
    load: Load<Found>,
    /// The page that it comes from, if a person could open it.
    page: String,
    problem: String,
    /// A build that was found in the clipboard.
    offer: Option<String>,
    /// Build files on this computer, and when the folders were last read.
    files: Vec<Local>,
    reading: Load<Vec<Local>>,
    read_at: Option<Instant>,
    /// Files that were added already.
    added: HashSet<PathBuf>,
    /// The build whose removal has to be confirmed.
    sure: Option<(usize, Instant)>,
    /// The log of the game, for the passives that the character has.
    log: Option<Passives>,
    looked: Option<Instant>,
}

/// What the player wants to do with the passives that the log has so far.
#[derive(Clone, Copy, PartialEq)]
pub enum Count {
    FromNow,
    Everything,
}

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// A file that was just downloaded shows up after this time at the latest.
const FILES_EVERY: Duration = Duration::from_secs(5);

impl BuildTool {
    /// How long it takes until the log should be read again.
    pub fn look_in(&self) -> Duration {
        if self.log.as_ref().is_some_and(Passives::behind) { Duration::from_millis(30) } else { LOOK_EVERY }
    }

    /// Follows the log of the game while the window is visible.
    pub fn follow(&mut self, game: impl FnOnce() -> Option<PathBuf>, after: &str) -> bool {
        if self.looked.is_some_and(|t| t.elapsed() < self.look_in()) {
            return false;
        }
        self.looked = Some(Instant::now());
        if self.log.is_none() {
            self.log = game().map(|g| Passives::open(&g));
        }
        let any = self.log.as_mut().is_some_and(Passives::read);
        if any {
            self.count(after);
        }
        any
    }

    fn count(&mut self, after: &str) {
        let Some(l) = &self.log else { return };
        self.view.have = l.last().map(|_| l.taken(after).into_iter().filter_map(|n| TREE.logged(n)).collect());
    }

    /// Looks for the game again, after its folder was changed in the settings.
    pub fn forget(&mut self) {
        (self.log, self.looked, self.view.have) = (None, None, None);
    }

    /// The clipboard has new text.
    pub fn seen(&mut self, text: &str) {
        self.offer = share::source(text).map(|_| text.trim().to_string());
    }

    /// Collects a finished download. Returns true if something changed.
    pub fn poll(&mut self, builds: &mut Vec<SavedBuild>, chosen: &mut usize) -> bool {
        let mut any = false;
        if self.reading.poll() {
            if let Load::Ready(files) = std::mem::take(&mut self.reading) {
                any = files != self.files;
                self.files = files;
            }
        }
        if !self.load.poll() {
            return any;
        }
        match std::mem::take(&mut self.load) {
            Load::Ready(found) => self.save(found, builds, chosen),
            Load::Failed(e) => self.problem = e,
            other => self.load = other,
        }
        true
    }

    /// Reads the folders with build files from time to time while somebody could want one.
    fn look_for_files(&mut self, ctx: &egui::Context) {
        if self.reading.is_empty() && self.read_at.is_none_or(|t| t.elapsed() >= FILES_EVERY) {
            self.read_at = Some(Instant::now());
            self.reading = Load::start(|| Ok(share::files()));
        }
        ctx.request_repaint_after(FILES_EVERY);
    }

    fn add(&mut self, text: &str) {
        match share::typed(text) {
            Some(s) => self.get(s),
            None => {
                self.page.clear();
                self.problem = "That is no build code, no link and no build file.".into();
            }
        }
    }

    fn get(&mut self, s: Source) {
        self.problem.clear();
        self.page = if let Source::Page(url) = &s { url.clone() } else { String::new() };
        self.load = Load::start(move || share::fetch(s));
    }

    fn save(&mut self, found: Found, builds: &mut Vec<SavedBuild>, chosen: &mut usize) {
        if let Some(i) = builds.iter().position(|b| b.code == found.code) {
            *chosen = i;
        } else {
            match pob::parse(&found.code) {
                Ok(b) => {
                    let who = if b.ascendancy.is_empty() { &b.class } else { &b.ascendancy };
                    let name = if found.name.is_empty() { format!("{who} {}", b.level) } else { found.name };
                    builds.insert(0, SavedBuild { name: free_name(&name, builds), code: found.code, plan: None });
                    *chosen = 0;
                }
                Err(e) => return self.problem = e,
            }
        }
        self.shown = None;
        self.page.clear();
        self.input.clear();
        self.offer = None;
    }

    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, builds: &mut Vec<SavedBuild>, chosen: &mut usize, after: &mut String, pins: bool) {
        self.show(ui, hub, builds, chosen, pins);
        if let Some(c) = self.view.count.take() {
            *after = match c {
                Count::FromNow => self.log.as_ref().and_then(Passives::last).unwrap_or_default().to_string(),
                Count::Everything => String::new(),
            };
            self.count(after);
        }
    }

    fn show(&mut self, ui: &mut Ui, hub: &mut Hub, builds: &mut Vec<SavedBuild>, chosen: &mut usize, pins: bool) {
        *chosen = (*chosen).min(builds.len().saturating_sub(1));
        if !pins {
            self.look_for_files(ui.ctx());
        }
        if pins {
            if !builds.is_empty() {
                self.build(ui, hub, builds, *chosen, true);
            }
            return;
        }
        if builds.is_empty() {
            return self.first(ui, hub, builds, chosen);
        }
        let all = ui.available_rect_before_wrap();
        let left = Rect::from_min_max(all.min, pos2(all.min.x + 206.0, all.max.y));
        ui.scope_builder(UiBuilder::new().max_rect(left), |ui| self.list(ui, hub, builds, chosen));
        theme::rect(ui.painter(), Rect::from_min_max(pos2(left.max.x + 11.0, all.min.y), pos2(left.max.x + 12.0, all.max.y)), SLATE);
        let right = Rect::from_min_max(pos2(left.max.x + 24.0, all.min.y), all.max);
        ui.scope_builder(UiBuilder::new().max_rect(right), |ui| {
            if !builds.is_empty() {
                *chosen = (*chosen).min(builds.len() - 1);
                self.build(ui, hub, builds, *chosen, false);
            }
        });
        ui.advance_cursor_after_rect(all);
    }

    /// Nothing is saved yet.
    fn first(&mut self, ui: &mut Ui, hub: &mut Hub, builds: &mut Vec<SavedBuild>, chosen: &mut usize) {
        ui.add_space(6.0);
        ui.set_max_width(560.0);
        ui.label("Keep builds here and look at their tree, gear and gems while you play.");
        ui.add_space(10.0);
        theme::heading(ui, "Add a build");
        ui.label(theme::dim("Copy the link of a build on Mobalytics, Maxroll, pobb.in, poe.ninja, pob.codes, poe2db or another website, or a code from Path of Building. Build files for the game (.build) work too: download one and it shows up here."));
        ui.add_space(4.0);
        self.entry(ui, hub, builds);
        ui.add_space(18.0);
        theme::heading(ui, "Plan a passive tree");
        ui.label(theme::dim("Start with a class:"));
        ui.add_space(2.0);
        self.classes(ui, builds, chosen);
        ui.add_space(18.0);
        theme::heading(ui, "Path of Building");
        ui.label(theme::dim("The full program, with damage numbers. It opens inside the overlay."));
        ui.add_space(4.0);
        if ui.button("Open Path of Building").clicked() {
            hub.act.push(Action::Pob);
        }
    }

    fn classes(&mut self, ui: &mut Ui, builds: &mut Vec<SavedBuild>, chosen: &mut usize) -> bool {
        let mut done = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for c in &TREE.classes {
                if theme::chip(ui, false, c.name).clicked() {
                    let name = free_name(&format!("{} tree", c.name), builds);
                    builds.insert(0, SavedBuild { name, code: String::new(), plan: Some(Plan::new(c.number)) });
                    *chosen = 0;
                    self.shown = None;
                    done = true;
                }
            }
        });
        done
    }

    /// The field for a code or link, and what came of it.
    fn entry(&mut self, ui: &mut Ui, hub: &mut Hub, builds: &[SavedBuild]) {
        let busy = self.load.is_busy();
        if let Some(o) = self.offer.clone().filter(|o| !busy && !builds.iter().any(|b| b.code == *o)) {
            if theme::main_button(ui, "Add the copied build").clicked() {
                self.add(&o);
                self.offer = None;
            }
            ui.add_space(4.0);
        }
        if let Some(f) = self.files.iter().find(|f| !busy && f.is_new() && !self.added.contains(&f.path)).cloned() {
            if theme::main_button(ui, "Add the new build file").on_hover_text(f.path.display().to_string()).clicked() {
                self.add_file(&f);
            }
            ui.add(egui::Label::new(theme::small(&f.name)).truncate());
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| {
            let w = ui.available_width() - 56.0;
            let r = theme::field(ui, &mut self.input, "Code or link", w);
            theme::name(&r, "Code or link");
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Add").clicked() || enter) && !busy && !self.input.trim().is_empty() {
                let text = self.input.clone();
                self.add(&text);
            }
        });
        if !self.files.is_empty() {
            ui.menu_button(format!("Build files ({})", self.files.len()), |ui| {
                ui.set_max_width(380.0);
                ui.label(theme::small("Files for the Build Planner of the game, from your downloads and from the game."));
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for f in self.files.clone() {
                        if ui.add(egui::Button::new(&f.name).truncate()).on_hover_text(f.path.display().to_string()).clicked() {
                            self.add_file(&f);
                            ui.close();
                        }
                    }
                });
            });
        }
        if busy {
            theme::spinner(ui, "Loading the build");
        }
        if !self.problem.is_empty() {
            ui.label(RichText::new(&self.problem).color(EMBER).size(14.5));
            if !self.page.is_empty() && ui.button("Open the page").clicked() {
                hub.act.push(Action::Web(self.page.clone()));
            }
        }
    }

    fn add_file(&mut self, f: &Local) {
        self.added.insert(f.path.clone());
        self.get(Source::File(f.path.clone()));
    }

    /// The saved builds.
    fn list(&mut self, ui: &mut Ui, hub: &mut Hub, builds: &mut Vec<SavedBuild>, chosen: &mut usize) {
        ui.spacing_mut().item_spacing.y = 4.0;
        self.entry(ui, hub, builds);
        ui.menu_button("New passive tree", |ui| {
            ui.set_max_width(230.0);
            if self.classes(ui, builds, chosen) {
                ui.close();
            }
        });
        ui.add_space(6.0);
        let mut remove = None;
        ScrollArea::vertical().id_salt("builds").auto_shrink(false).max_height(ui.available_height() - 42.0).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, b) in builds.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                theme::name(&resp, &b.name);
                if i == *chosen || resp.hovered() {
                    theme::rect(ui.painter(), r, if i == *chosen { SLATE } else { Color32::from_rgb(0x24, 0x28, 0x2b) });
                }
                if i == *chosen {
                    theme::rect(ui.painter(), Rect::from_min_size(r.min, vec2(2.0, r.height())), CANDLE);
                }
                let bin = Rect::from_center_size(pos2(r.max.x - 17.0, r.center().y), vec2(28.0, 28.0));
                let asked = self.sure.is_some_and(|(k, t)| k == i && t.elapsed() < Duration::from_secs(4));
                let end = if asked { r.max.x - 62.0 } else { bin.min.x };
                let tone = if i == *chosen { BONE } else { ASH };
                theme::line(ui.painter(), pos2(r.min.x + 12.0, r.center().y), end, &b.name, theme::body(15.5), tone);
                let hit = if asked { Rect::from_min_max(pos2(end, r.min.y), r.max) } else { bin };
                let d = ui.interact(hit, ui.id().with(("bin", i)), Sense::click());
                theme::name(&d, "Remove");
                if asked {
                    ui.painter().text(hit.center(), Align2::CENTER_CENTER, "Remove", theme::body(14.5), EMBER);
                } else if resp.hovered() || d.hovered() {
                    ui.painter().text(bin.center(), Align2::CENTER_CENTER, icon::TRASH, theme::body(16.0), if d.hovered() { Color32::WHITE } else { ASH });
                }
                if d.clicked() {
                    if asked {
                        remove = Some(i);
                    } else {
                        self.sure = Some((i, Instant::now()));
                        ui.ctx().request_repaint_after(Duration::from_secs(4));
                    }
                } else if resp.clicked() {
                    *chosen = i;
                }
            }
        });
        if let Some(i) = remove {
            builds.remove(i);
            if *chosen > i || *chosen >= builds.len() {
                *chosen = chosen.saturating_sub(1);
            }
            (self.sure, self.shown) = (None, None);
        }
        ui.add_space(6.0);
        if ui.button("Open Path of Building").clicked() {
            hub.act.push(Action::Pob);
        }
    }

    /// One build.
    fn build(&mut self, ui: &mut Ui, hub: &mut Hub, builds: &mut [SavedBuild], i: usize, pins: bool) {
        let b = &mut builds[i];
        if self.read.as_ref().is_none_or(|(code, _)| *code != b.code) {
            self.read = Some((b.code.clone(), if b.code.is_empty() { Ok(Build::default()) } else { pob::parse(&b.code) }));
            self.shown = None;
        }
        let read = match &self.read {
            Some((_, Ok(r))) => r,
            Some((_, Err(e))) => {
                ui.label(RichText::new(e).color(EMBER));
                return;
            }
            None => return,
        };
        if self.shown != Some(i) {
            self.shown = Some(i);
            self.tree = if b.plan.is_some() { read.trees.len() } else { read.tree };
            (self.worn, self.cast) = (read.worn, read.cast);
            self.view.reset();
        }
        let only_tree = b.code.is_empty();
        if only_tree {
            self.tab = Tab::Tree;
        }
        if !pins {
            ui.horizontal(|ui| {
                let w = ui.available_width() - 268.0;
                let r = ui.add(
                    egui::TextEdit::singleline(&mut b.name).font(theme::title(20.0)).text_color(BONE).frame(egui::Frame::NONE).desired_width(w).margin(egui::Margin::ZERO),
                );
                theme::name(&r, "Name of the build");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let code = |tree: usize| match &b.plan {
                        Some(p) if tree == read.trees.len() => pob::write(&b.code, p, level(p, read.level)),
                        _ => Ok(b.code.clone()),
                    };
                    if ui.button("Path of Building").on_hover_text("Copies the code and opens Path of Building").clicked() {
                        match code(self.tree) {
                            Ok(c) => {
                                hub.act.push(Action::Copy(c, "The code is copied. In Path of Building, choose Import and paste it."));
                                hub.act.push(Action::Pob);
                            }
                            Err(e) => hub.act.push(Action::Say(e)),
                        }
                    }
                    if ui.button("Copy code").on_hover_text("For Path of Building, or to share the build").clicked() {
                        hub.act.push(code(self.tree).map_or_else(Action::Say, |c| Action::Copy(c, "The code is copied.")));
                    }
                });
            });
            if !only_tree {
                let top = ui.cursor().min.y;
                theme::tabs(ui, &mut self.tab, &[(Tab::Tree, "Tree"), (Tab::Gear, "Gear"), (Tab::Skills, "Skills"), (Tab::Stats, "Stats"), (Tab::Notes, "Notes")]);
                let room = Rect::from_min_max(pos2(ui.min_rect().min.x + 290.0, top), pos2(ui.max_rect().max.x, top + 28.0));
                ui.scope_builder(UiBuilder::new().max_rect(room).layout(Layout::right_to_left(Align::Center)), |ui| {
                    let trees = || read.trees.iter().map(|t| &t.0);
                    let before = (self.tree, self.worn, self.cast);
                    let title = match self.tab {
                        Tab::Tree if read.trees.len() + usize::from(b.plan.is_some()) > 1 => {
                            which_tree(ui, read, &mut self.tree, &mut b.plan);
                            trees().nth(self.tree)
                        }
                        Tab::Gear => which_set(ui, &read.gear, &mut self.worn),
                        Tab::Skills => which_set(ui, &read.skills, &mut self.cast),
                        _ => None,
                    };
                    // The other parts follow to the same stage of the build.
                    if let Some(t) = title.filter(|_| before != (self.tree, self.worn, self.cast)) {
                        let follow = |now: &mut usize, to: Option<usize>| *now = to.unwrap_or(*now);
                        if self.tab != Tab::Tree && b.plan.is_none() {
                            follow(&mut self.tree, pob::kin(trees(), t));
                        }
                        if self.tab != Tab::Gear {
                            follow(&mut self.worn, pob::kin(read.gear.iter().map(|g| &g.0), t));
                        }
                        if self.tab != Tab::Skills {
                            follow(&mut self.cast, pob::kin(read.skills.iter().map(|g| &g.0), t));
                        }
                    }
                });
                ui.add_space(5.0);
            } else {
                ui.add_space(2.0);
            }
        }
        match self.tab {
            Tab::Tree => {
                let n = read.trees.len();
                let mut plan = match &b.plan {
                    Some(p) if self.tree >= n => p.clone(),
                    _ => read.trees.get(self.tree).map_or_else(|| Plan::new(TREE.classes[0].number), |t| t.1.clone()),
                };
                let before = plan.class;
                if self.view.ui(ui, &mut plan, pins) {
                    // The name that a new tree got follows the class.
                    let name = |class| format!("{} tree", TREE.class(class).name);
                    if b.code.is_empty() && b.name == name(before) {
                        b.name = name(plan.class);
                    }
                    b.plan = Some(plan);
                    self.tree = n;
                }
            }
            Tab::Gear => gear(ui, hub, read.gear.get(self.worn).map_or(&[], |g| &g.1)),
            Tab::Skills => skills(ui, hub, read.skills.get(self.cast).map_or(&[], |g| &g.1)),
            Tab::Stats => stats(ui, read),
            Tab::Notes => {
                let text = if read.notes.is_empty() { theme::dim("This build has no notes.") } else { RichText::new(&read.notes) };
                ScrollArea::vertical().id_salt("build-notes").auto_shrink(false).show(ui, |ui| ui.label(text));
            }
        }
    }
}

/// Switches between the trees of a build and the changed one.
fn which_tree(ui: &mut Ui, read: &Build, tree: &mut usize, plan: &mut Option<Plan>) {
    let n = read.trees.len();
    if *tree == n && theme::icon_button(ui, icon::ARROW_COUNTER_CLOCKWISE, "Undo my changes", false).clicked() {
        *plan = None;
        *tree = read.tree;
    }
    let title = |k: usize| read.trees.get(k).map_or("With my changes", |t| t.0.as_str());
    ComboBox::from_id_salt("trees").selected_text(title(*tree)).width(180.0).truncate().show_ui(ui, |ui| {
        for k in 0..n + usize::from(plan.is_some()) {
            ui.selectable_value(tree, k, title(k));
        }
    });
}

/// Switches between the sets of a build, if it has several. Returns the title of the shown one.
fn which_set<'a, T>(ui: &mut Ui, sets: &'a [(String, T)], now: &mut usize) -> Option<&'a String> {
    if sets.len() > 1 {
        ComboBox::from_id_salt("sets").selected_text(sets.get(*now).map_or("", |s| s.0.as_str())).width(180.0).truncate().show_ui(ui, |ui| {
            for (k, s) in sets.iter().enumerate() {
                ui.selectable_value(now, k, &s.0);
            }
        });
    }
    sets.get(*now).map(|s| &s.0)
}

/// The level that a character needs at least for a plan.
pub fn level(p: &Plan, known: u32) -> u32 {
    let used = p.points().used.saturating_sub(crate::tree::SET_POINTS) as u32 + 1;
    used.clamp(1, 100).max(known)
}

fn free_name(name: &str, builds: &[SavedBuild]) -> String {
    let taken = |n: &str| builds.iter().any(|b| b.name == n);
    std::iter::once(name.to_string()).chain((2..).map(|k| format!("{name} ({k})"))).find(|n| !taken(n)).unwrap_or_default()
}

/// Lays out parts of different height in as many columns as there is room for.
fn columns<T>(ui: &mut Ui, id: &str, all: &[T], least: f32, gap: f32, mut add: impl FnMut(&mut Ui, &T)) {
    ScrollArea::vertical().id_salt(id).auto_shrink(false).show(ui, |ui| {
        let n = ((ui.available_width() + gap) / (least + gap)).floor().clamp(1.0, 4.0) as usize;
        let w = (ui.available_width() - gap * (n - 1) as f32 - 6.0) / n as f32;
        let top = ui.cursor().min;
        let mut ends = vec![top.y; n];
        for t in all {
            let k = (0..n).min_by(|a, b| ends[*a].total_cmp(&ends[*b])).unwrap_or(0);
            let at = Rect::from_min_size(pos2(top.x + k as f32 * (w + gap), ends[k]), vec2(w, 4000.0));
            let r = ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
                ui.set_width(w);
                add(ui, t);
            });
            ends[k] = r.response.rect.max.y + 14.0;
        }
        let end = ends.into_iter().fold(top.y, f32::max);
        ui.allocate_space(vec2(1.0, (end - ui.cursor().min.y).max(0.0)));
    });
}

fn rarity(g: &Gear) -> Color32 {
    match g.rarity.as_str() {
        "MAGIC" => game::MAGIC,
        "RARE" => game::RARE,
        "UNIQUE" | "RELIC" => game::UNIQUE,
        _ => game::NORMAL,
    }
}

fn gear(ui: &mut Ui, hub: &mut Hub, all: &[Gear]) {
    if all.is_empty() {
        ui.label(theme::dim("This build has no gear."));
        return;
    }
    columns(ui, "gear", all, 270.0, 18.0, |ui, g| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.label(theme::small(&g.slot));
            if let Some(p) = (g.rarity == "UNIQUE").then_some(&g.name).and_then(|n| hub.price(n)).map(|p| p.divine)
                && let Some(all) = &hub.prices
            {
                let text = all.show(p);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(RichText::new(text).size(14.0).color(BONE)));
            }
        });
        let page = [&g.name, &g.base].into_iter().find_map(|n| hub.index.by_label(n)).map(|e| e.slug.clone());
        let name = RichText::new(&g.name).font(theme::medium(16.5)).color(rarity(g));
        let r = ui.add(egui::Label::new(name).sense(if page.is_some() { Sense::click() } else { Sense::hover() }));
        if let Some(slug) = page {
            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
            if r.clicked() || r.middle_clicked() {
                hub.page(slug, r.middle_clicked());
            }
        }
        if !g.base.is_empty() && g.base != g.name {
            ui.label(theme::dim(&g.base).size(14.5));
        }
        if !g.props.is_empty() {
            let text: Vec<String> = g.props.iter().map(|(k, v)| format!("{k} {v}")).collect();
            ui.label(theme::dim(text.join(", ")).size(14.5));
        }
        for m in &g.implicits {
            ui.label(RichText::new(m).size(14.5).color(BONE));
        }
        for m in &g.mods {
            ui.label(RichText::new(m).size(14.5).color(game::MAGIC));
        }
    });
}

fn skills(ui: &mut Ui, hub: &mut Hub, all: &[Group]) {
    if all.is_empty() {
        ui.label(theme::dim("This build has no skills."));
        return;
    }
    columns(ui, "skills", all, 300.0, 18.0, |ui, g| {
        ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
        if !g.on {
            ui.set_opacity(0.55);
        }
        // Skills first: their supports follow as chips.
        for m in g.gems.iter().filter(|m| !m.support) {
            ui.horizontal(|ui| {
                let r = ui.add(egui::Label::new(RichText::new(&m.name).font(theme::medium(16.5)).color(reader::color(crate::poe2db::Kind::Gem))).sense(Sense::click()));
                let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
                if r.clicked() || r.middle_clicked() {
                    open(hub, &m.name, r.middle_clicked());
                }
                let mut about = Vec::new();
                if m.level > 0 {
                    about.push(format!("level {}", m.level));
                }
                if m.quality > 0 {
                    about.push(format!("quality {}", m.quality));
                }
                if !m.on || !g.on {
                    about.push("off".into());
                }
                ui.label(theme::small(about.join(", ")));
            });
            if !m.note.is_empty() && !m.note.starts_with("Level ") {
                ui.label(theme::small(&m.note));
            }
        }
        if g.gems.iter().any(|m| m.support) {
            ui.horizontal_wrapped(|ui| {
                for m in g.gems.iter().filter(|m| m.support) {
                    let mut r = theme::chip(ui, false, &m.name);
                    if !m.note.is_empty() {
                        r = r.on_hover_text(&m.note);
                    }
                    if r.clicked() || r.middle_clicked() {
                        open(hub, &m.name, r.middle_clicked());
                    }
                }
            });
        }
        if !g.label.is_empty() {
            ui.label(theme::small(&g.label));
        }
    });
}

fn open(hub: &mut Hub, name: &str, extra: bool) {
    let slug = hub.index.by_label(name).map_or_else(|| name.replace(' ', "_"), |e| e.slug.clone());
    hub.page(slug, extra);
}

/// `12345.6` as `12,346`.
fn grouped(v: f64) -> String {
    let s = format!("{:.0}", v.abs());
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v <= -0.5 { format!("-{out}") } else { out }
}

fn stats(ui: &mut Ui, b: &Build) {
    if b.stats.is_empty() {
        ui.label(theme::dim("This code has no results. Open it in Path of Building to see them."));
        return;
    }
    let get = |k: &str| b.stats.get(k).copied().unwrap_or(0.0);
    let whole = |v: f64| grouped(v);
    let percent = |v: f64| format!("{}%", grouped(v));
    let with_cap = |k: &str| {
        let over = get(&format!("{k}OverCap"));
        if over > 0.5 { format!("{} (+{})", percent(get(k)), grouped(over)) } else { percent(get(k)) }
    };
    let dps = [get("FullDPS"), get("CombinedDPS"), get("TotalDPS")].into_iter().find(|v| *v > 0.0).unwrap_or(0.0);
    type Part<'a> = (&'a str, Vec<(&'a str, String)>);
    let parts: Vec<Part> = vec![
        (
            "Damage",
            vec![
                ("Damage per second", whole(dps)),
                ("Average hit", whole(get("AverageHit").max(get("AverageDamage")))),
                ("Uses per second", format!("{:.2}", get("Speed"))),
                ("Critical hit chance", format!("{:.1}%", get("CritChance"))),
                ("Critical damage", percent(get("CritMultiplier") * 100.0)),
            ],
        ),
        (
            "Life and defence",
            vec![
                ("Life", whole(get("Life"))),
                ("Energy shield", whole(get("EnergyShield"))),
                ("Runic ward", whole(get("Ward"))),
                ("Mana", whole(get("Mana"))),
                ("Spirit", whole(get("Spirit"))),
                ("Armour", whole(get("Armour"))),
                ("Evasion", whole(get("Evasion"))),
                ("Chance to evade", percent(get("EvadeChance"))),
                ("Chance to block", percent(get("EffectiveBlockChance"))),
            ],
        ),
        (
            "Resistances",
            vec![("Fire", with_cap("FireResist")), ("Cold", with_cap("ColdResist")), ("Lightning", with_cap("LightningResist")), ("Chaos", with_cap("ChaosResist"))],
        ),
        (
            "Largest hit you survive",
            vec![
                ("Physical", whole(get("PhysicalMaximumHitTaken"))),
                ("Fire", whole(get("FireMaximumHitTaken"))),
                ("Cold", whole(get("ColdMaximumHitTaken"))),
                ("Lightning", whole(get("LightningMaximumHitTaken"))),
                ("Chaos", if b.stats.contains_key("ChaosMaximumHitTaken") { whole(get("ChaosMaximumHitTaken")) } else { "any".into() }),
            ],
        ),
        ("Attributes", vec![("Strength", whole(get("Str"))), ("Dexterity", whole(get("Dex"))), ("Intelligence", whole(get("Int")))]),
    ];
    ui.label(theme::small("Results that Path of Building had when the code was made."));
    ui.add_space(6.0);
    columns(ui, "stats", &parts, 220.0, 44.0, |ui, (title, rows)| {
        theme::heading(ui, title);
        ui.spacing_mut().item_spacing.y = 3.0;
        for (name, value) in rows.iter().filter(|(_, v)| !matches!(v.as_str(), "0" | "0.00" | "0.0%" | "0%") || *title == "Resistances") {
            ui.horizontal(|ui| {
                ui.label(theme::dim(*name));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(value));
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_names() {
        assert_eq!(grouped(1234567.4), "1,234,567");
        assert_eq!(grouped(-91.0), "-91");
        assert_eq!(grouped(999.0), "999");
        let b = |n: &str| SavedBuild { name: n.into(), ..Default::default() };
        assert_eq!(free_name("Lich 71", &[b("Lich 71"), b("Lich 71 (2)")]), "Lich 71 (3)");
        assert_eq!(level(&Plan::new(1), 0), 1);
    }
}
