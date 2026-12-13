//! A window with a poe2db page and its history.

use crate::{
    hub::{Action, Hub},
    net::{self, Load},
    poe2db::{self, Page},
    reader::{self, View},
    theme::{self, icon},
};
use egui::{Layout, Ui, vec2};

pub struct PageWin {
    /// Window name, also used to remember its position.
    pub key: String,
    history: Vec<String>,
    at: usize,
    load: Load<Page>,
    tab: usize,
    views: Vec<View>,
}

impl PageWin {
    pub fn new(key: String, slug: &str) -> PageWin {
        let mut w = PageWin { key, history: Vec::new(), at: 0, load: Load::Empty, tab: 0, views: Vec::new() };
        w.go(slug);
        w
    }

    pub fn slug(&self) -> &str {
        self.history.get(self.at).map_or("", |s| s.as_str())
    }

    pub fn title(&self) -> String {
        match &self.load {
            Load::Ready(p) => p.title.clone(),
            _ => self.slug().split('#').next().unwrap_or_default().replace('_', " "),
        }
    }

    /// Opens a page (or jumps to a tab of the current one).
    pub fn go(&mut self, slug: &str) {
        if let Some(id) = slug.strip_prefix('#') {
            if let Load::Ready(p) = &self.load
                && let Some(i) = p.tabs.iter().position(|t| t.id == id)
            {
                self.tab = i;
            }
            return;
        }
        self.history.truncate(self.at + 1);
        if self.history.last().is_none_or(|s| s != slug) {
            self.history.push(slug.to_string());
        }
        self.at = self.history.len() - 1;
        self.fetch(false);
    }

    fn step(&mut self, by: isize) {
        self.at = self.at.saturating_add_signed(by).min(self.history.len() - 1);
        self.fetch(false);
    }

    fn fetch(&mut self, fresh: bool) {
        let slug = self.slug().to_string();
        let age = if fresh { std::time::Duration::ZERO } else { 3 * net::DAY };
        self.tab = 0;
        self.views.clear();
        self.load = Load::start(move || poe2db::fetch(slug.split('#').next().unwrap_or_default(), age));
    }

    pub fn poll(&mut self) -> bool {
        if !self.load.poll() {
            return false;
        }
        if let Load::Ready(p) = &self.load {
            self.views = p.tabs.iter().map(|_| View::default()).collect();
            if let Some((_, id)) = self.slug().split_once('#') {
                self.tab = p.tabs.iter().position(|t| t.id == id).unwrap_or(0);
            }
        }
        true
    }

    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, starred: &mut Vec<String>, pins: bool) {
        if !pins {
            self.tools(ui, hub, starred);
        }
        match &self.load {
            Load::Ready(p) => {
                let Some(tab) = p.tabs.get(self.tab) else { return };
                let Some(view) = self.views.get_mut(self.tab) else { return };
                reader::show(ui, hub, &tab.blocks, view, (self.tab, self.at), pins);
            }
            Load::Failed(e) => {
                let e = e.clone();
                ui.add_space(10.0);
                ui.label(&e);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Try again").clicked() {
                        self.fetch(true);
                    }
                    if ui.button("Open in browser").clicked() {
                        hub.act.push(Action::Web(poe2db::url(self.slug())));
                    }
                });
            }
            _ => {
                ui.add_space(10.0);
                theme::spinner(ui, "Loading from poe2db");
            }
        }
    }

    fn tools(&mut self, ui: &mut Ui, hub: &mut Hub, starred: &mut Vec<String>) {
        let slug = self.slug().to_string();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.add_enabled_ui(self.at > 0, |ui| {
                if theme::icon_button(ui, icon::ARROW_LEFT, "Back", false).clicked() {
                    self.step(-1);
                }
            });
            ui.add_enabled_ui(self.at + 1 < self.history.len(), |ui| {
                if theme::icon_button(ui, icon::ARROW_RIGHT, "Forward", false).clicked() {
                    self.step(1);
                }
            });
            if theme::icon_button(ui, icon::ARROWS_CLOCKWISE, "Load again", false).clicked() {
                self.fetch(true);
            }
            let on = starred.contains(&slug);
            let glyph = if on { theme::solid::STAR } else { icon::STAR };
            if theme::icon_button(ui, glyph, if on { "Remove star" } else { "Star this page" }, on).clicked() {
                if on {
                    starred.retain(|s| *s != slug);
                } else {
                    starred.insert(0, slug.clone());
                }
            }
            if theme::icon_button(ui, icon::ARROW_SQUARE_OUT, "Open on poe2db.tw", false).clicked() {
                hub.act.push(Action::Web(poe2db::url(&slug)));
            }
            let title = self.title();
            if let Some((p, all)) = hub.price(&title).zip(hub.prices.as_ref()) {
                ui.add_space(8.0);
                ui.label(theme::strong(all.of(p))).on_hover_text("Price on poe.ninja");
            }
            if let Some(v) = self.views.get_mut(self.tab) {
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(4.0);
                    let w = ui.available_width().min(230.0);
                    theme::field(ui, &mut v.filter, "Find on this page", w);
                });
            }
        });
        if let Load::Ready(p) = &self.load
            && p.tabs.len() > 1
        {
            let names: Vec<(usize, &str)> = p.tabs.iter().enumerate().map(|(i, t)| (i, t.name.as_str())).collect();
            ui.add_space(2.0);
            theme::tabs(ui, &mut self.tab, &names);
        }
        ui.add_space(6.0);
        ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
    }
}
