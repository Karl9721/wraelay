//! Web: the player's list of websites, opened in the browser window of the overlay.

use crate::{
    config::{Config, Link},
    hub::{Action, Hub},
    net,
    theme::{self, ASH, BONE, SLATE, icon},
};
use egui::{Rect, ScrollArea, Sense, Ui, pos2, vec2};

#[derive(Default)]
pub struct Web {
    address: String,
    name: String,
    url: String,
    edit: bool,
}

impl Web {
    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, cfg: &mut Config) {
        ui.horizontal(|ui| {
            let w = ui.available_width() - 68.0;
            let f = theme::field(ui, &mut self.address, "Address, or words to search for", w);
            let enter = f.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Open").clicked() || enter) && !self.address.trim().is_empty() {
                hub.act.push(Action::Web(address(&std::mem::take(&mut self.address), "")));
            }
        });
        ui.add_space(6.0);
        let mut change = None;
        let foot = if self.edit { 76.0 } else { 40.0 };
        ScrollArea::vertical().auto_shrink(false).max_height(ui.available_height() - foot).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, l) in cfg.links.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                theme::name(&resp, &l.name);
                if resp.hovered() {
                    theme::rect(ui.painter(), r, SLATE);
                }
                let end = r.max.x - if self.edit { 64.0 } else { 8.0 };
                let tone = if resp.hovered() { egui::Color32::WHITE } else { BONE };
                let x = theme::line(ui.painter(), pos2(r.min.x + 8.0, r.center().y), end, &l.name, theme::medium(16.0), tone);
                theme::line(ui.painter(), pos2(x + 12.0, r.center().y), end, net::host(&l.url), theme::body(14.5), ASH);
                if self.edit {
                    let tools = Rect::from_min_max(pos2(r.max.x - 60.0, r.min.y), r.max);
                    ui.scope_builder(egui::UiBuilder::new().max_rect(tools).layout(egui::Layout::right_to_left(egui::Align::Center)), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if theme::icon_button(ui, icon::TRASH, "Delete", false).clicked() {
                            change = Some((i, true));
                        }
                        if i > 0 && theme::icon_button(ui, icon::ARROW_UP, "Move up", false).clicked() {
                            change = Some((i, false));
                        }
                    });
                } else if resp.clicked() {
                    hub.act.push(Action::Web(l.url.clone()));
                }
            }
        });
        match change {
            Some((i, true)) => drop(cfg.links.remove(i)),
            Some((i, false)) => cfg.links.swap(i, i - 1),
            None => {}
        }
        ui.add_space(6.0);
        if self.edit {
            ui.horizontal(|ui| {
                theme::field(ui, &mut self.name, "Name", 110.0);
                let w = ui.available_width() - 58.0;
                theme::field(ui, &mut self.url, "https://", w);
                let ok = !self.name.trim().is_empty() && self.url.contains('.');
                if ui.add_enabled(ok, egui::Button::new("Add")).clicked() {
                    let url = address(&std::mem::take(&mut self.url), "");
                    cfg.links.push(Link { name: std::mem::take(&mut self.name).trim().into(), url });
                }
            });
        }
        if ui.button(if self.edit { "Done" } else { "Edit list" }).clicked() {
            self.edit = !self.edit;
        }
    }
}

/// Makes an address out of what was typed. Words are searched for, with `about` in front of them.
pub fn address(text: &str, about: &str) -> String {
    let t = text.trim();
    if t.starts_with("http://") || t.starts_with("https://") {
        t.to_string()
    } else if t.contains('.') && !t.contains(' ') {
        format!("https://{t}")
    } else {
        format!("https://duckduckgo.com/?q={}", net::encode(&format!("{about}{t}")))
    }
}

#[cfg(test)]
mod tests {
    use super::address;

    #[test]
    fn addresses() {
        assert_eq!(address(" poe2db.tw/us ", "poe2 "), "https://poe2db.tw/us");
        assert_eq!(address("http://a.b", ""), "http://a.b");
        assert_eq!(address("best bow", "poe2 "), "https://duckduckgo.com/?q=poe2%20best%20bow");
    }
}
