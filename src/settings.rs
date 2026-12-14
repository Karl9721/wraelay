//! Settings, and the check of this computer.

use crate::{
    app::Tool,
    config::Config,
    doctor::{self, Check, State},
    game, guest,
    hub::{Action, Hub},
    install,
    net::Load,
    theme::{self, ASH, BONE, EMBER, MOSS, icon},
    update::{self, Updater},
};
use egui::{Align, Align2, ComboBox, Layout, RichText, ScrollArea, Sense, Slider, Ui, vec2};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
enum View {
    General,
    Programs,
    Check,
}

pub struct Settings {
    view: View,
    checks: Load<Vec<Check>>,
    /// Looked up when the window opens, because it reads files.
    found: Option<Found>,
}

struct Found {
    key: Option<String>,
    browsers: Vec<PathBuf>,
    pob: Option<PathBuf>,
    game: Option<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { view: View::General, checks: Load::Empty, found: None }
    }
}

impl Settings {
    pub fn poll(&mut self) -> bool {
        self.checks.poll()
    }

    /// Looks for programs and files again the next time.
    pub fn forget(&mut self) {
        self.found = None;
    }

    /// Returns true if the overlay should start again.
    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, cfg: &mut Config, update: &mut Updater, embeds: bool) -> bool {
        let found = self.found.get_or_insert_with(|| Found {
            key: install::shortcut(),
            browsers: guest::browsers(),
            pob: install::pob_path(cfg),
            game: game::dir(&cfg.game_dir),
        });
        theme::tabs(ui, &mut self.view, &[(View::General, "General"), (View::Programs, "Programs"), (View::Check, "Check this computer")]);
        ui.add_space(8.0);
        let before = cfg.clone();
        let mut restart = false;
        ScrollArea::vertical().id_salt(self.view as u8).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            match self.view {
                View::General => restart = general(ui, hub, cfg, found, update),
                View::Programs => programs(ui, hub, cfg, found, embeds),
                View::Check => checks(ui, cfg, &mut self.checks),
            }
        });
        if (&before.game_dir, &before.pob, &before.browser) != (&cfg.game_dir, &cfg.pob, &cfg.browser) {
            self.found = None;
        }
        restart
    }
}

/// A row with a name on the left and a control on the right.
fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(170.0, 28.0), Sense::hover());
        ui.painter().text(r.left_center(), Align2::LEFT_CENTER, name, theme::body(16.0), BONE);
        add(ui);
    });
}

fn general(ui: &mut Ui, hub: &mut Hub, cfg: &mut Config, found: &Found, update: &mut Updater) -> bool {
    row(ui, "Key", |ui| {
        match &found.key {
            Some(k) => ui.label(theme::strong(k)),
            None => ui.label(theme::dim("no key was found")),
        };
    });
    row(ui, "League for prices", |ui| {
        let current = hub.leagues.ready().and_then(|l| l.first()).cloned();
        let auto = current.map_or("Current league".into(), |l| format!("Current league ({l})"));
        let shown = if cfg.league.is_empty() { auto.clone() } else { cfg.league.clone() };
        ComboBox::from_id_salt("league").width(300.0).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut cfg.league, String::new(), auto);
            for l in hub.leagues.ready().into_iter().flatten() {
                ui.selectable_value(&mut cfg.league, l.clone(), l);
            }
        });
    });
    row(ui, "Size", |ui| {
        let mut auto = cfg.ui_scale == 0.0;
        if ui.checkbox(&mut auto, "Follow the screen").changed() {
            cfg.ui_scale = if auto { 0.0 } else { 1.0 };
        }
        if !auto {
            // Applied when the mouse is released, otherwise the slider moves away under it.
            let id = ui.id().with("size");
            let mut v = ui.data(|d| d.get_temp(id)).unwrap_or(cfg.ui_scale);
            let s = ui.add(Slider::new(&mut v, 0.6..=2.5).step_by(0.05));
            ui.data_mut(|d| d.insert_temp(id, v));
            if s.drag_stopped() || (s.changed() && !s.dragged()) {
                cfg.ui_scale = v;
            }
        }
    });
    row(ui, "Darken the game", |ui| {
        ui.add(percent(&mut cfg.dim, 0.95));
    });
    row(ui, "Pinned windows", |ui| {
        ui.add(percent(&mut cfg.pin_opacity, 1.0));
        ui.label(theme::dim("opacity"));
    });
    if ui.checkbox(&mut cfg.animations, "Animations").changed() {
        theme::install(ui.ctx(), cfg.animations);
    }
    ui.checkbox(&mut cfg.item_on_open, "Open the item check when an item was copied in the game");
    ui.add_space(6.0);
    row(ui, "Folder of the game", |ui| {
        theme::field(ui, &mut cfg.game_dir, "Found through Steam", ui.available_width() - 8.0);
    });
    ui.label(match &found.game {
        Some(p) => theme::small(format!("In use: {}", p.display())),
        None => theme::small("Not found. Campaign, Maps and Trade then cannot follow your character."),
    });
    ui.add_space(6.0);
    let restart = updates(ui, hub, cfg, update);
    ui.add_space(10.0);
    ui.label(theme::small(format!(
        "Wraelay {}, free software under the GPL 3. Data from poe2db.tw, poe.ninja, pathofexile.com, Path of Building and RePoE. Not affiliated with or endorsed by Grinding Gear Games in any way.",
        update::VERSION
    )));
    restart
}

/// Returns true if the player does not want to wait for the new version.
fn updates(ui: &mut Ui, hub: &mut Hub, cfg: &mut Config, update: &mut Updater) -> bool {
    ui.checkbox(&mut cfg.auto_update, "Install new versions of Wraelay by itself");
    let mut restart = false;
    ui.horizontal(|ui| {
        if update.waiting.is_some() {
            restart = ui.button("Restart the overlay now").clicked();
        } else if update.installed() && ui.add_enabled(!update.busy(), egui::Button::new("Update now")).clicked() {
            update.start();
        }
        if ui.button("What is new").clicked() {
            hub.act.push(Action::Web(update::RELEASES.into()));
        }
    });
    if update.busy() {
        ui.label(theme::small("Looking for a new version"));
    } else if !update.installed() {
        ui.label(theme::small("This copy was not installed, so it does not update itself."));
    } else if !update.status.is_empty() {
        ui.label(theme::small(update.status.as_str()));
    }
    restart
}

fn percent(v: &mut f32, max: f32) -> Slider<'_> {
    Slider::new(v, 0.0..=max).custom_formatter(|n, _| format!("{:.0}%", n * 100.0)).custom_parser(|t| Some(t.trim_end_matches('%').trim().parse::<f64>().ok()? / 100.0))
}

fn programs(ui: &mut Ui, hub: &mut Hub, cfg: &mut Config, found: &Found, embeds: bool) {
    if embeds {
        ui.checkbox(&mut cfg.embed, "Show websites and Path of Building inside the overlay");
        ui.checkbox(&mut cfg.pause_programs, "Pause them while the overlay is closed, so the game has the processor for itself");
    } else {
        ui.label(theme::dim("On this desktop websites and Path of Building open in windows of their own, and the overlay closes."));
    }
    ui.add_space(6.0);
    row(ui, "Browser", |ui| {
        let name = |p: &PathBuf| p.display().to_string();
        let first = found.browsers.first().map_or("none found".into(), name);
        let shown = if cfg.browser.is_empty() { format!("Automatic ({first})") } else { cfg.browser.clone() };
        ComboBox::from_id_salt("browser").width(300.0).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut cfg.browser, String::new(), format!("Automatic ({first})"));
            for b in &found.browsers {
                ui.selectable_value(&mut cfg.browser, name(b), name(b));
            }
        });
    });
    ui.label(theme::small("It has its own profile here, apart from your normal browser. Firefox and Chromium and their relatives work."));
    ui.add_space(6.0);
    row(ui, "Path of Building", |ui| {
        theme::field(ui, &mut cfg.pob, "The one that came with Wraelay", ui.available_width() - 8.0);
    });
    ui.label(match &found.pob {
        Some(p) => theme::small(format!("In use: {}", p.display())),
        None => theme::small("Not found, so its web version opens instead."),
    });
    ui.horizontal(|ui| {
        if ui.button("Open Path of Building").clicked() {
            hub.act.push(Action::Pob);
        }
        if ui.button("Open a website").clicked() {
            hub.act.push(Action::Tool(Tool::Web));
        }
    });
}

fn checks(ui: &mut Ui, cfg: &Config, checks: &mut Load<Vec<Check>>) {
    if checks.is_empty() {
        let cfg = cfg.clone();
        *checks = Load::start(move || Ok(doctor::run(&cfg)));
    }
    let Some(all) = checks.ready() else {
        theme::spinner(ui, "Checking");
        return;
    };
    for c in all {
        let (glyph, color) = match c.state {
            State::Pass => (icon::CHECK, MOSS),
            State::Warn => (icon::WARNING, theme::CANDLE),
            State::Fail => (icon::X, EMBER),
        };
        ui.horizontal_top(|ui| {
            ui.label(RichText::new(glyph).size(17.0).color(color));
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal_wrapped(|ui| {
                    ui.label(theme::strong(c.name));
                    ui.label(RichText::new(&c.detail).color(ASH));
                });
                if !c.fix.is_empty() {
                    ui.label(RichText::new(&c.fix).color(BONE));
                }
            });
        });
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui.button("Check again").clicked() {
            *checks = Load::Empty;
        }
        if let Some(all) = checks.ready()
            && ui.button("Copy as text").clicked()
        {
            ui.ctx().copy_text(doctor::report(all));
        }
    });
}
