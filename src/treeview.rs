//! The picture of the passive tree: it can be moved and zoomed, shows what is under the
//! pointer and the way there, and takes passives by clicking.

use crate::{
    build::Count,
    theme::{self, ASH, BASALT, BONE, CANDLE, EMBER, MOON, MOSS, SEAM, SLATE, game, icon},
    tree::{Edge, Kind, Node, Plan, TREE},
};
use egui::{
    Area, Color32, ComboBox, CursorIcon, Id, Order, Painter, Pos2, Rect, RichText, ScrollArea, Sense, Shape, Ui,
    Vec2, pos2, vec2,
};
use std::{
    collections::HashSet,
    f32::consts::{PI, TAU},
};

/// Pixels per unit of the tree.
const FAR: f32 = 0.017;
const NEAR: f32 = 0.6;
const LINE: Color32 = Color32::from_rgb(0x4a, 0x51, 0x56);
const RIM: Color32 = Color32::from_rgb(0x75, 0x7d, 0x82);

pub struct View {
    /// The point of the tree in the middle of the picture.
    centre: Pos2,
    scale: f32,
    /// Show everything that is taken when the picture is drawn next.
    fit: bool,
    find: String,
    found: Vec<u16>,
    /// What `found` was made for.
    searched: String,
    reached: usize,
    /// The weapon set that new passives are for: 0 for both.
    set: u8,
    totals: bool,
    /// What attribute passives give when they are taken.
    attribute: Option<u32>,
    /// The way or the loss for the passive under the pointer, and what it was made for.
    preview: (Option<u16>, Plan, u8, Vec<u16>),
    /// The sum of the plan, and what it was made for.
    sum: Option<(Plan, u8, Vec<u16>, Vec<String>)>,
    /// The passive whose choices are listed, where, and since when.
    menu: Option<(u16, Pos2, f64)>,
    /// The passives of the character in the game. None if the log has none.
    pub have: Option<HashSet<u16>>,
    /// What was chosen about them.
    pub count: Option<Count>,
}

/// Passives that the character has already.
const HAVE: Color32 = game::GEM;

impl Default for View {
    fn default() -> Self {
        View {
            centre: Pos2::ZERO,
            scale: 0.05,
            fit: true,
            find: String::new(),
            found: Vec::new(),
            searched: String::new(),
            reached: 0,
            set: 0,
            totals: false,
            attribute: None,
            preview: Default::default(),
            sum: None,
            menu: None,
            have: None,
            count: None,
        }
    }
}

/// The colour of a taken passive: one for both weapon sets and one for each of them.
fn set_color(set: u8) -> Color32 {
    match set {
        1 => MOON,
        2 => MOSS,
        _ => CANDLE,
    }
}

impl View {
    /// Another plan is shown.
    pub fn reset(&mut self) {
        *self = View { totals: self.totals, have: self.have.take(), ..View::default() };
    }

    /// Returns true if the plan was changed. `still`: only the picture, over the game.
    pub fn ui(&mut self, ui: &mut Ui, plan: &mut Plan, still: bool) -> bool {
        if still {
            let area = ui.available_rect_before_wrap();
            self.picture(ui, area, plan);
            return false;
        }
        let before = plan.clone();
        let sets = self.who(ui, plan);
        ui.add_space(4.0);
        self.tools(ui, plan, sets);
        ui.add_space(2.0);
        let mut area = ui.available_rect_before_wrap();
        if self.totals {
            let side = Rect::from_min_max(pos2(area.max.x - 250f32.min(area.width() * 0.45), area.min.y), area.max);
            area.max.x = side.min.x - 12.0;
            ui.scope_builder(egui::UiBuilder::new().max_rect(side), |ui| self.totals_ui(ui, plan));
        }
        self.picture(ui, area, plan);
        *plan != before
    }

    /// Class, ascendancy and points. Returns how many are only for one weapon set.
    fn who(&mut self, ui: &mut Ui, plan: &mut Plan) -> [usize; 2] {
        let points = plan.points();
        ui.horizontal_wrapped(|ui| {
            let class = TREE.class(plan.class);
            ComboBox::from_id_salt("class").selected_text(class.name).width(112.0).height(400.0).show_ui(ui, |ui| {
                for c in &TREE.classes {
                    if ui.selectable_label(c.number == plan.class, c.name).clicked() {
                        plan.set_class(c.number);
                        self.fit = true;
                    }
                }
            });
            let now = TREE.ascendancy(&plan.ascendancy).map_or("No ascendancy", |a| a.name);
            ComboBox::from_id_salt("ascendancy").selected_text(now).width(170.0).show_ui(ui, |ui| {
                if ui.selectable_label(plan.ascendancy.is_empty(), "No ascendancy").clicked() {
                    plan.set_ascendancy("");
                }
                let class = plan.class;
                for a in TREE.ascendancies.iter().filter(|a| a.class == class) {
                    if ui.selectable_label(a.id == plan.ascendancy, a.name).clicked() {
                        plan.set_ascendancy(a.id);
                    }
                }
            });
            let count = |n: usize, of: usize, what: &str| {
                let text = RichText::new(format!("{n} of {of} {what}"));
                if n > of { text.color(EMBER) } else { text }
            };
            ui.label(count(points.used, points.of, "points"));
            if !plan.ascendancy.is_empty() {
                ui.label(count(points.ascendancy, crate::tree::ASCENDANCY_POINTS, "ascendancy"));
            }
            if let Some(have) = &self.have {
                let text = format!("In the game: {} of {}", plan.progress(have).0, plan.taken.len());
                let r = ui.menu_button(RichText::new(text).color(HAVE), |ui| {
                    ui.set_max_width(290.0);
                    ui.label(theme::dim("From the log of the game. Rings mark what you can take next."));
                    let other = have.iter().filter(|i| !plan.has(**i)).count();
                    if other > 0 {
                        ui.label(theme::dim(format!("{other} of your passives are not in this plan.")));
                    }
                    if ui.button("New character, count from now on").clicked() {
                        self.count = Some(Count::FromNow);
                        ui.close();
                    }
                    if ui.button("Count everything in the log").clicked() {
                        self.count = Some(Count::Everything);
                        ui.close();
                    }
                });
                theme::name(&r.response, "Passives in the game");
            }
        });
        points.sets
    }

    fn tools(&mut self, ui: &mut Ui, plan: &Plan, sets: [usize; 2]) {
        ui.horizontal(|ui| {
            let r = theme::field(ui, &mut self.find, "Find passives", 190.0);
            theme::name(&r, "Find passives");
            let key = format!("{}{}{}", self.find, plan.class, plan.ascendancy);
            if key != self.searched {
                self.found = plan.find(&self.find);
                // The nearest first.
                let far = |i: &u16| TREE.node(*i).at.distance_sq(self.centre);
                self.found.sort_by(|a, b| far(a).total_cmp(&far(b)));
                self.searched = key;
                self.reached = usize::MAX;
            }
            if !self.find.trim().is_empty() {
                let next = theme::icon_button(ui, icon::CARET_RIGHT, "Show the next one", false).clicked();
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (next || enter) && !self.found.is_empty() {
                    self.reached = self.reached.wrapping_add(1) % self.found.len();
                    self.centre = TREE.node(self.found[self.reached]).at;
                    self.scale = self.scale.max(0.12);
                    if enter {
                        r.request_focus();
                    }
                }
                let n = self.found.len();
                let text = if n == 0 { "no match".to_string() } else if self.reached < n { format!("{} of {n}", self.reached + 1) } else { format!("{n} found") };
                ui.label(theme::dim(text));
            }
            ui.add_space(6.0);
            for (set, text) in [(0, "Both sets"), (1, "Set I"), (2, "Set II")] {
                let n = if set > 0 { sets[set as usize - 1] } else { 0 };
                let text = if n > 0 { format!("{text}: {n}") } else { text.to_string() };
                let r = theme::chip(ui, self.set == set, &text);
                if set > 0 && n > 0 {
                    // The colour that these passives have in the picture.
                    let color = if n > crate::tree::SET_POINTS { EMBER } else { set_color(set) };
                    theme::rect(ui.painter(), Rect::from_min_max(pos2(r.rect.min.x + 7.0, r.rect.max.y - 2.0), pos2(r.rect.max.x - 7.0, r.rect.max.y)), color);
                }
                let hint = match set {
                    0 => "New passives are for both weapon sets".to_string(),
                    _ => format!("New passives are only for this weapon set, {} points at most", crate::tree::SET_POINTS),
                };
                if r.on_hover_text(hint).clicked() {
                    self.set = set;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if theme::icon_button(ui, icon::SIGMA, "What it adds up to", self.totals).clicked() {
                    self.totals = !self.totals;
                }
                if theme::icon_button(ui, icon::CORNERS_OUT, "Show all that is taken", false).clicked() {
                    self.fit = true;
                }
                if theme::icon_button(ui, icon::PLUS, "Closer", false).clicked() {
                    self.scale = (self.scale * 1.4).min(NEAR);
                }
                if theme::icon_button(ui, icon::MINUS, "Further away", false).clicked() {
                    self.scale = (self.scale / 1.4).max(FAR);
                }
            });
        });
    }

    fn totals_ui(&mut self, ui: &mut Ui, plan: &Plan) {
        // With "both sets" chosen, this is what does not depend on the weapon.
        let set = self.set;
        if self.sum.as_ref().is_none_or(|(p, s, ..)| p != plan || *s != set) {
            let (keystones, lines) = plan.totals(set);
            self.sum = Some((plan.clone(), set, keystones, lines));
        }
        let Some((.., keystones, lines)) = &self.sum else { return };
        let [str, dex, int] = plan.attributes(set);
        ui.label(format!("{str} Str, {dex} Dex, {int} Int"));
        ui.add_space(4.0);
        ScrollArea::vertical().id_salt("totals").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            for k in keystones {
                let n = TREE.node(*k);
                let r = ui.add(egui::Label::new(RichText::new(plan.name(n)).font(theme::medium(16.0)).color(CANDLE)).sense(Sense::click()));
                if r.on_hover_text(plan.texts(n).join("\n")).clicked() {
                    self.centre = n.at;
                }
            }
            for l in lines {
                ui.label(RichText::new(l).size(14.5));
            }
            if lines.is_empty() && keystones.is_empty() {
                ui.label(theme::dim("Nothing is taken yet."));
            }
        });
    }

    fn picture(&mut self, ui: &mut Ui, area: Rect, plan: &mut Plan) {
        let resp = ui.interact(area, ui.id().with("tree"), Sense::click_and_drag());
        ui.advance_cursor_after_rect(area);
        let p = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        theme::rect(&p, area, Color32::from_rgb(0x15, 0x17, 0x19));
        if std::mem::take(&mut self.fit) {
            let b = plan.bounds();
            self.centre = b.center();
            self.scale = ((area.size() - Vec2::splat(60.0)) / b.size()).min_elem().clamp(FAR, 0.2);
        }
        if resp.dragged() {
            self.centre -= resp.drag_delta() / self.scale;
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
        let pointer = resp.hover_pos();
        if let Some(at) = pointer {
            let (scroll, pinch) = ui.input_mut(|i| (std::mem::take(&mut i.smooth_scroll_delta.y), i.zoom_delta()));
            let factor = (scroll * 0.006).exp() * pinch;
            if factor != 1.0 {
                // What is under the pointer stays there.
                let fixed = self.centre + (at - area.center()) / self.scale;
                self.scale = (self.scale * factor).clamp(FAR, NEAR);
                self.centre = fixed - (at - area.center()) / self.scale;
            }
        }
        // The picture stays filled with the tree.
        let half = area.size() / 2.0 / self.scale;
        let keep = |at: f32, half: f32| if half > 13_500.0 { 0.0 } else { at.clamp(half - 13_500.0, 13_500.0 - half) };
        self.centre = pos2(keep(self.centre.x, half.x), keep(self.centre.y, half.y));

        let (centre, scale) = (self.centre, self.scale);
        let to = |q: Pos2| area.center() + (q - centre) * scale;
        let view = area.expand(60.0 * scale + 4.0);
        // Sockets that only exist through an item have no place of their own.
        let seen = |(i, n): (usize, &Node)| plan.shows(n) && (n.kind != Kind::Jewel || !TREE.alone(i as u16) || plan.has(i as u16));
        let seen: Vec<bool> = TREE.nodes.iter().enumerate().map(seen).collect();
        let size = |n: &Node| (n.radius() * scale).max(match n.kind {
            Kind::Keystone | Kind::Start | Kind::AscendancyStart => 2.6,
            Kind::Notable | Kind::Jewel => 1.7,
            _ => 1.0,
        });

        // The passive under the pointer, with some tolerance when they are small.
        let hover = pointer.filter(|_| !resp.dragged()).and_then(|at| {
            let near = TREE.nodes.iter().enumerate().filter(|(i, n)| seen[*i] && !matches!(n.kind, Kind::Label));
            let near = near.map(|(i, n)| (i as u16, to(n.at).distance(at), size(n).max(7.0) + 2.0));
            near.filter(|(_, d, r)| d <= r).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, ..)| i)
        });
        if self.preview.0 != hover || self.preview.1 != *plan || self.preview.2 != self.set {
            let list = hover.map_or_else(Vec::new, |h| if plan.has(h) { plan.loss(h) } else { plan.way(h, self.set) });
            self.preview = (hover, plan.clone(), self.set, list);
        }
        let marked: HashSet<u16> = self.preview.3.iter().copied().collect();
        let losing = hover.is_some_and(|h| plan.has(h));
        let mark = if losing { EMBER } else { BONE };
        let (class, inner) = (TREE.class(plan.class), plan.inner());
        let taken = |i: u16| {
            let n = TREE.node(i);
            match n.kind {
                Kind::Start => (i == class.start).then_some(0),
                Kind::AscendancyStart => (n.ascendancy == inner).then_some(0),
                _ => plan.taken.get(&n.id).copied(),
            }
        };

        let none = HashSet::new();
        let have = self.have.as_ref().unwrap_or(&none);
        let next = if self.have.is_some() { plan.progress(have).1 } else { HashSet::new() };

        if inner.is_some() {
            p.circle_stroke(to(Pos2::ZERO), 1375.0 * scale, theme::stroke(1.0, SEAM));
        }
        let thin = (9.0 * scale).clamp(0.6, 3.0);
        let mut bright = Vec::new();
        for e in &TREE.edges {
            if !seen[e.a as usize] || !seen[e.b as usize] {
                continue;
            }
            let (a, b) = (to(TREE.node(e.a).at), to(TREE.node(e.b).at));
            if !view.intersects(Rect::from_two_pos(a, b).expand(1.0)) {
                continue;
            }
            let on = taken(e.a).zip(taken(e.b)).map(|(a, b)| a.max(b));
            let part = |i: u16| marked.contains(&i) || (!losing && taken(i).is_some());
            let path = !marked.is_empty() && (marked.contains(&e.a) || marked.contains(&e.b)) && part(e.a) && part(e.b) && (losing || on.is_none());
            if on.is_some() || path {
                bright.push((e, a, b, if path { mark } else if [e.a, e.b].iter().all(|i| have.contains(i) || matches!(TREE.node(*i).kind, Kind::Start | Kind::AscendancyStart)) { HAVE } else { set_color(on.unwrap_or(0)) }));
            } else {
                // A line to a starting node that is not ours leads nowhere.
                let foreign = [e.a, e.b].iter().any(|i| TREE.node(*i).kind == Kind::Start && *i != class.start);
                line(&p, e, a, b, &to, scale, theme::stroke(thin, if foreign { SLATE } else { LINE }));
            }
        }
        for (e, a, b, color) in bright {
            line(&p, e, a, b, &to, scale, theme::stroke((thin * 2.0).max(1.4), color));
        }

        // Marking most of the tree would show nothing.
        let hits: HashSet<u16> = self.found.iter().copied().filter(|_| self.found.len() < 500).collect();
        let mut labels: Vec<(u8, Pos2, &str, Color32)> = Vec::new();
        for (i, n) in TREE.nodes.iter().enumerate().filter(|(i, _)| seen[*i]) {
            let at = to(n.at);
            if !view.contains(at) {
                continue;
            }
            let i = i as u16;
            let r = size(n);
            if n.kind == Kind::Label {
                if (0.05..0.22).contains(&scale) && n.ascendancy.is_none() {
                    labels.push((3, at, plan.name(n), Color32::from_rgb(0x84, 0x88, 0x83)));
                }
                continue;
            }
            let on = taken(i);
            let own = have.contains(&i);
            let fill = match on {
                Some(_) if own => HAVE,
                Some(s) => set_color(s),
                None if matches!(n.kind, Kind::Start) => SLATE,
                None => BASALT,
            };
            let rim = if marked.contains(&i) { mark } else if on.is_some() { Color32::WHITE } else if own { HAVE } else if n.kind == Kind::Start { SEAM } else { RIM };
            if next.contains(&i) {
                p.circle_stroke(at, r + 4.0, theme::stroke(1.6, HAVE));
            }
            if r < 2.2 && on.is_none() && !own && !marked.contains(&i) {
                // Too small for a ring.
                p.rect_filled(Rect::from_center_size(at, Vec2::splat(r * 1.7)), 0.0, RIM);
            } else {
                let w = if marked.contains(&i) { 2.0 } else { (r * 0.14).clamp(0.8, 2.0) };
                shape(&p, n.kind, at, r, fill, theme::stroke(w, rim));
            }
            if hits.contains(&i) {
                p.circle_stroke(at, r + 5.0, theme::stroke(2.0, if self.found.get(self.reached) == Some(&i) { Color32::WHITE } else { CANDLE }));
            }
            let rank = match n.kind {
                Kind::Keystone if scale > 0.07 => 0,
                Kind::Start if i == class.start && scale > 0.03 => 0,
                Kind::Notable | Kind::Choice if scale > 0.15 || (n.ascendancy.is_some() && scale > 0.11) => 1,
                Kind::Attribute if on.is_some() && scale > 0.22 => 2,
                _ => continue,
            };
            labels.push((rank, at + vec2(0.0, r + 9.0), plan.name(n), if on.is_some() { BONE } else { ASH }));
        }
        write(&p, labels);

        if resp.hovered() && hover.is_none() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
        if let Some(h) = hover.filter(|_| self.menu.is_none()) {
            self.touch(ui, &resp, plan, h, to(TREE.node(h).at), size(TREE.node(h)));
        }
        self.options(ui, plan);
    }

    /// What happens to the passive under the pointer.
    fn touch(&mut self, ui: &Ui, resp: &egui::Response, plan: &mut Plan, h: u16, at: Pos2, r: f32) {
        let n = TREE.node(h);
        let fixed = matches!(n.kind, Kind::Start | Kind::AscendancyStart);
        if !fixed {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let now = ui.input(|i| i.time);
        if resp.clicked() && !fixed {
            let new: Vec<u16> = if plan.has(h) { Vec::new() } else { plan.way(h, self.set) };
            plan.click(h, self.set);
            for k in new.into_iter().map(|k| TREE.node(k)).filter(|n| n.kind == Kind::Attribute && !plan.choices.contains_key(&n.id)).collect::<Vec<_>>() {
                let own = TREE.class(plan.class).attributes;
                let most = (0..3).max_by_key(|i| own[*i]).unwrap_or(0) as u32 + 1;
                plan.choose(k.id, self.attribute.unwrap_or(most));
            }
            if plan.has(h) && n.kind != Kind::Attribute && !plan.options(n).is_empty() {
                self.menu = Some((h, at, now));
            }
        }
        if resp.secondary_clicked() && plan.has(h) && !plan.options(n).is_empty() {
            self.menu = Some((h, at, now));
        }
        if self.menu.is_none() {
            self.explain(ui, plan, h, at, r + 12.0);
        }
    }

    /// Name, texts and cost of the passive under the pointer.
    fn explain(&self, ui: &Ui, plan: &Plan, h: u16, at: Pos2, gap: f32) {
        let n = TREE.node(h);
        let width = 330.0;
        let p = ui.ctx().layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("passive")));
        let mut parts = vec![p.layout(plan.name(n).to_string(), theme::title(18.0), if n.kind == Kind::Keystone { CANDLE } else { BONE }, width)];
        let kind = match n.kind {
            Kind::Keystone => "Keystone",
            Kind::Notable => "Notable",
            _ => "",
        };
        let set = match plan.taken.get(&n.id) {
            Some(1) => "Weapon set I",
            Some(2) => "Weapon set II",
            _ => "",
        };
        let own = if self.have.as_ref().is_some_and(|s| s.contains(&h)) { "Taken in the game" } else { "" };
        let top = [kind, set, own].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
        if !top.is_empty() {
            parts.push(p.layout(top, theme::body(14.0), ASH, width));
        }
        for t in plan.texts(n) {
            parts.push(p.layout(t.to_string(), theme::body(15.0), game::MAGIC, width));
        }
        let options = plan.options(n);
        let cost = self.preview.3.len();
        let foot = match n.kind {
            Kind::Start | Kind::AscendancyStart => String::new(),
            _ if plan.has(h) && cost > 1 => format!("Click to give back {cost} passives"),
            _ if plan.has(h) && !options.is_empty() => "Right-click to choose, click to give back".into(),
            _ if plan.has(h) => "Click to give back".into(),
            _ if cost > 1 => format!("Click to take it with the way, {cost} points"),
            _ if cost == 1 => "Click to take it".into(),
            _ if TREE.alone(h) => "Only through an item, such as an anointed amulet".into(),
            _ => "Cannot be reached from here".into(),
        };
        if !foot.is_empty() {
            parts.push(p.layout(foot, theme::body(14.0), ASH, width));
        }
        let size = parts.iter().fold(Vec2::ZERO, |s, g| vec2(s.x.max(g.size().x), s.y + g.size().y + 3.0)) + vec2(28.0, 17.0);
        let screen = ui.ctx().viewport_rect().shrink(6.0);
        let mut min = at + vec2(gap, -size.y / 2.0);
        if min.x + size.x > screen.max.x {
            min.x = at.x - gap - size.x;
        }
        let r = Rect::from_min_size(pos2(min.x, min.y.clamp(screen.min.y, (screen.max.y - size.y).max(screen.min.y))), size);
        theme::plate(&p, r, 8.0, BASALT, RIM);
        let mut y = r.min.y + 10.0;
        for g in parts {
            let h = g.size().y;
            p.galley(pos2(r.min.x + 14.0, y), g, BONE);
            y += h + 3.0;
        }
    }

    /// The list of choices for a passive that has some.
    fn options(&mut self, ui: &Ui, plan: &mut Plan) {
        let Some((i, at, since)) = self.menu else { return };
        let n = TREE.node(i);
        let mut picked = None;
        let r = Area::new(Id::new("passive-options")).order(Order::Foreground).fixed_pos(at + vec2(16.0, 10.0)).constrain(true).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(240.0);
                for (c, text, now) in plan.options(n) {
                    if ui.selectable_label(now, text).clicked() {
                        picked = Some(c);
                    }
                }
            });
        });
        if let Some(c) = picked {
            plan.choose(n.id, c);
            if n.kind == Kind::Attribute {
                self.attribute = Some(c);
            }
        }
        // The click that opened the list does not close it.
        let elsewhere = r.response.clicked_elsewhere() && ui.input(|i| i.time) > since;
        if picked.is_some() || elsewhere || !plan.has(i) {
            self.menu = None;
        }
    }
}

/// A connection: straight, or a part of a circle.
fn line(p: &Painter, e: &Edge, a: Pos2, b: Pos2, to: &impl Fn(Pos2) -> Pos2, scale: f32, stroke: egui::Stroke) {
    let Some(c) = e.arc.filter(|_| scale > 0.028) else {
        p.line_segment([a, b], stroke);
        return;
    };
    let c = to(c);
    let (from, r) = ((a - c).angle(), (a - c).length());
    let mut turn = (b - c).angle() - from;
    turn -= (turn / TAU).round() * TAU;
    debug_assert!(turn.abs() <= PI + 0.001);
    let n = ((turn.abs() * r / 9.0).ceil() as usize).clamp(2, 40);
    let points = (0..=n).map(|k| c + Vec2::angled(from + turn * k as f32 / n as f32) * r).collect();
    p.add(Shape::line(points, stroke));
}

/// Passives differ in their outline, so that they can be told apart without colour.
fn shape(p: &Painter, kind: Kind, at: Pos2, r: f32, fill: Color32, rim: egui::Stroke) {
    let polygon = |n: usize, turn: f32, r: f32| (0..n).map(|k| at + Vec2::angled(turn + TAU * k as f32 / n as f32) * r).collect::<Vec<_>>();
    match kind {
        Kind::Keystone => _ = p.add(Shape::convex_polygon(polygon(8, PI / 8.0, r), fill, rim)),
        Kind::Jewel => _ = p.add(Shape::convex_polygon(polygon(4, 0.0, r * 1.15), fill, rim)),
        _ => _ = p.circle(at, r, fill, rim),
    }
    if matches!(kind, Kind::Notable | Kind::AscendancyStart | Kind::Start) && r > 5.0 {
        p.circle_stroke(at, r * 0.72, theme::stroke(rim.width * 0.7, rim.color.gamma_multiply(0.7)));
    }
}

/// Writes the names, the important ones first, and leaves out what would cover others.
fn write(p: &Painter, mut labels: Vec<(u8, Pos2, &str, Color32)>) {
    labels.sort_by_key(|l| l.0);
    let mut used: Vec<Rect> = Vec::new();
    for (rank, at, text, color) in labels {
        let font = if rank == 0 { theme::medium(14.5) } else { theme::body(13.5) };
        let g = p.layout(text.to_string(), font, color, 130.0);
        let r = Rect::from_center_size(at + vec2(0.0, if rank == 3 { 0.0 } else { g.size().y / 2.0 - 6.0 }), g.size());
        if used.iter().any(|u| u.intersects(r)) {
            continue;
        }
        used.push(r.expand(2.0));
        // A dark edge keeps the text readable on top of lines.
        for d in [vec2(-1.0, 0.0), vec2(1.0, 0.0), vec2(0.0, -1.0), vec2(0.0, 1.0)] {
            p.galley_with_override_text_color(r.min + d, g.clone(), Color32::from_rgb(0x15, 0x17, 0x19));
        }
        p.galley(r.min, g, color);
    }
}
