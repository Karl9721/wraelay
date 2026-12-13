//! Exchange: prices of currency and unique items, with a small converter.

use crate::{
    hub::Hub,
    net::Load,
    prices::{Price, Prices, amount},
    sys,
    theme::{self, ASH, BONE, EMBER, MOSS, SLATE, game, icon},
};
use egui::{Align2, ComboBox, Rect, RichText, Sense, Ui, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Default)]
enum Sort {
    #[default]
    Value,
    Change,
    Name,
}

pub struct Market {
    filter: String,
    category: Option<&'static str>,
    sort: Sort,
    down: bool,
    count: String,
    chosen: String,
}

impl Default for Market {
    fn default() -> Self {
        Market { filter: String::new(), category: None, sort: Sort::Value, down: true, count: "1".into(), chosen: "Divine Orb".into() }
    }
}

impl Market {
    pub fn ui(&mut self, ui: &mut Ui, hub: &mut Hub, pins: bool) {
        if !pins {
            self.tools(ui, hub);
        }
        let Some(all) = &hub.prices else {
            ui.add_space(8.0);
            let retry = match &hub.new_prices {
                Load::Failed(e) => {
                    ui.label(e);
                    ui.button("Try again").clicked()
                }
                _ if hub.league.is_empty() && matches!(hub.leagues, Load::Failed(_)) => {
                    ui.label("The list of leagues cannot be loaded. Check the internet connection.");
                    false
                }
                _ => {
                    theme::spinner(ui, "Loading prices from poe.ninja");
                    false
                }
            };
            if retry {
                hub.load_prices();
            }
            return;
        };
        let mut open = None;
        let words: Vec<String> = self.filter.to_lowercase().split_whitespace().map(String::from).collect();
        let mut list: Vec<&Price> = all
            .list
            .iter()
            .filter(|p| self.category.is_none_or(|c| p.category == c))
            .filter(|p| {
                let name = format!("{} {} {}", p.name, p.base, p.category).to_lowercase();
                words.iter().all(|w| name.contains(w))
            })
            .collect();
        match self.sort {
            Sort::Value => list.sort_by(|a, b| a.divine.total_cmp(&b.divine)),
            Sort::Change => list.sort_by(|a, b| a.change.total_cmp(&b.change)),
            Sort::Name => list.sort_by(|a, b| b.name.cmp(&a.name)),
        }
        if self.down {
            list.reverse();
        }
        self.head(ui);
        let foot = if pins { 0.0 } else { 78.0 };
        let icons = &mut hub.icons;
        if list.is_empty() {
            ui.label(theme::dim("Nothing matches this filter."));
        }
        theme::rows(ui, ui.available_height() - foot, pins, 34.0, list.len(), |ui, i| {
            let p = list[i];
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
            theme::name(&resp, &p.name);
            if resp.hovered() || self.chosen == p.name {
                theme::rect(ui.painter(), r, SLATE);
            }
            icons.paint(ui.painter(), Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(26.0, 26.0)), &p.icon);
            row(ui, r, p, all);
            if resp.clicked() {
                self.chosen = p.name.clone();
            }
            if resp.double_clicked() || resp.middle_clicked() {
                open = Some(p.name.clone());
            }
        });
        if !pins {
            self.converter(ui, all, &mut open);
        }
        if let Some(name) = open {
            let slug = hub.index.by_label(&name).map(|e| e.slug.clone());
            hub.page(slug.unwrap_or_else(|| name.replace(' ', "_")), false);
        }
    }

    fn tools(&mut self, ui: &mut Ui, hub: &mut Hub) {
        ui.horizontal(|ui| {
            let w = ui.available_width();
            theme::field(ui, &mut self.filter, "Filter by name", w - 218.0);
            ComboBox::from_id_salt("category").width(150.0).selected_text(self.category.unwrap_or("Everything")).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.category, None, "Everything");
                for c in Prices::categories() {
                    ui.selectable_value(&mut self.category, Some(c), c);
                }
            });
            let hint = match hub.prices_age() {
                Some(a) => format!("{}, {} old. Load again", hub.league, sys::span(a)),
                None => "Load again".into(),
            };
            if theme::icon_button(ui, icon::ARROWS_CLOCKWISE, &hint, false).clicked() {
                hub.load_prices();
            }
        });
        ui.add_space(4.0);
    }

    /// Column titles that sort the list.
    fn head(&mut self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let right = r.max.x - 12.0;
        for (what, text, x, left) in [(Sort::Name, "Name", r.min.x + 36.0, true), (Sort::Change, "7 days", right - 88.0, false), (Sort::Value, "Value", right - 8.0, false)] {
            let on = self.sort == what;
            let arrow = if !on { "" } else if self.down == (what != Sort::Name) { icon::CARET_DOWN } else { icon::CARET_UP };
            let text = if arrow.is_empty() { text.to_string() } else { format!("{text} {arrow}") };
            let g = ui.painter().layout_no_wrap(text.clone(), theme::medium(14.5), ASH);
            let at = if left { pos2(x, r.min.y + 2.0) } else { pos2(x - g.size().x, r.min.y + 2.0) };
            let hit = Rect::from_min_size(at, g.size()).expand2(vec2(6.0, 4.0));
            let resp = ui.interact(hit, ui.id().with(what as u8), Sense::click());
            theme::name(&resp, &text);
            ui.painter().galley_with_override_text_color(at, g, if on || resp.hovered() { BONE } else { ASH });
            if resp.clicked() {
                self.down = if on { !self.down } else { true };
                self.sort = what;
            }
        }
    }

    fn converter(&mut self, ui: &mut Ui, all: &Prices, open: &mut Option<String>) {
        ui.add_space(4.0);
        theme::rect(ui.painter(), Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), 1.0)), SLATE);
        ui.add_space(8.0);
        let Some(p) = all.by_name(&self.chosen) else { return };
        ui.horizontal(|ui| {
            theme::field(ui, &mut self.count, "1", 56.0);
            ui.label(theme::strong(&p.name));
            if theme::icon_button(ui, icon::BOOK_OPEN, "Open on poe2db", false).clicked() {
                *open = Some(p.name.clone());
            }
        });
        match sum(&self.count) {
            Some(n) => {
                let d = p.divine * n;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.0;
                    for (v, unit) in [(d, "div"), (d * all.exalted, "ex"), (d * all.chaos, "chaos")] {
                        ui.label(RichText::new(format!("{} {unit}", amount(v))).font(theme::medium(17.0)).color(BONE));
                    }
                });
            }
            None => {
                ui.label(theme::dim("Type a number, or a sum such as 12*35+4"));
            }
        }
    }
}

fn row(ui: &Ui, r: Rect, p: &Price, all: &Prices) {
    let y = r.center().y;
    let right = r.max.x - 8.0;
    let paint = ui.painter();
    paint.text(pos2(right, y), Align2::RIGHT_CENTER, all.of(p), theme::medium(16.0), BONE);
    let tone = if p.change > 0.5 { MOSS } else if p.change < -0.5 { EMBER } else { ASH };
    let known = p.trend.iter().flatten().count();
    if known > 1 {
        paint.text(pos2(right - 82.0, y), Align2::RIGHT_CENTER, format!("{:+.0}%", p.change), theme::body(15.0), tone);
        let room = Rect::from_min_max(pos2(right - 196.0, r.min.y + 8.0), pos2(right - 136.0, r.max.y - 8.0));
        let (lo, hi) = p.trend.iter().flatten().fold((0f32, 0f32), |(a, b), v| (a.min(*v), b.max(*v)));
        let line = p.trend.iter().enumerate().filter_map(|(i, v)| {
            let f = (v.as_ref()? - lo) / (hi - lo).max(1.0);
            Some(pos2(room.min.x + room.width() * i as f32 / 6.0, room.max.y - f * room.height()))
        });
        paint.line(line.collect(), theme::stroke(1.5, tone));
    }
    let color = if p.base.is_empty() { BONE } else { game::UNIQUE };
    let x = theme::line(paint, pos2(r.min.x + 36.0, y), right - 204.0, &p.name, theme::body(16.0), color);
    if !p.base.is_empty() {
        theme::line(paint, pos2(x + 8.0, y), right - 204.0, &p.base, theme::body(14.0), ASH);
    }
}

/// Works out `12*35+4`.
pub fn sum(text: &str) -> Option<f64> {
    let text: String = text.replace(',', ".").chars().filter(|c| !c.is_whitespace()).collect();
    let mut total = 0.0;
    for part in text.split('+') {
        let mut v = 1.0;
        for (i, piece) in part.split(['*', 'x']).enumerate() {
            let mut q = piece.split('/');
            let mut n: f64 = q.next()?.parse().ok()?;
            for d in q {
                n /= d.parse::<f64>().ok().filter(|d| *d != 0.0)?;
            }
            v = if i == 0 { n } else { v * n };
        }
        total += v;
    }
    f64::is_finite(total).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::sum;

    #[test]
    fn sums() {
        assert_eq!([sum("35"), sum(" 12*35+4 "), sum("1,5 x 2"), sum("10/4")], [Some(35.0), Some(424.0), Some(3.0), Some(2.5)]);
        assert_eq!([sum(""), sum("abc"), sum("1/0"), sum("2**3")], [None; 4]);
    }
}
