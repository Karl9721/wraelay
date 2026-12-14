//! Notes and countdown timers.

use crate::{
    config::{Countdown, State},
    sys,
    theme::{self, ASH, BONE, CANDLE, SLATE, icon},
};
use egui::{Align, Align2, Layout, Rect, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use std::time::Duration;

#[derive(Default)]
pub struct Notes {
    name: String,
    time: String,
}

impl Notes {
    pub fn ui(&mut self, ui: &mut Ui, s: &mut State, pins: bool) {
        if pins {
            ui.label(&s.notes);
            for t in s.timers.iter().filter(|t| t.ends.is_some()) {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(clock(left(t))).font(theme::medium(17.0)).color(CANDLE));
                    ui.label(&t.name);
                });
            }
            return;
        }
        let rows = s.timers.len() as f32;
        let low = (rows * 34.0).min(ui.available_height() * 0.4) + 78.0;
        ScrollArea::vertical().id_salt("notes").auto_shrink(false).max_height(ui.available_height() - low).show(ui, |ui| {
            let edit = egui::TextEdit::multiline(&mut s.notes)
                .hint_text(RichText::new("Write anything: crafting plans, boss notes, what to buy. Pin the window to see it while you play.").color(ASH))
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(9, 8));
            ui.add_sized(ui.available_size(), edit);
        });
        ui.add_space(8.0);
        theme::heading(ui, "Timers");
        ScrollArea::vertical().id_salt("timers").auto_shrink([false, true]).max_height(ui.available_height() - 40.0).show(ui, |ui| {
            let mut remove = None;
            for (i, t) in s.timers.iter_mut().enumerate() {
                if row(ui, t) {
                    remove = Some(i);
                }
            }
            if let Some(i) = remove {
                s.timers.remove(i);
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                theme::field(ui, &mut self.name, "Name", ui.available_width() - 190.0);
                let enter = theme::field(ui, &mut self.time, "10 or 1:30", 86.0);
                let enter = enter.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let time = seconds(&self.time);
                let b = ui.add_enabled(time.is_some(), egui::Button::new("Start")).on_disabled_hover_text("Type minutes such as 10, or 1:30");
                if let Some(n) = time.filter(|_| b.clicked() || enter) {
                    let name = match self.name.trim() {
                        "" => format!("Timer {}", clock(n)),
                        n => n.to_string(),
                    };
                    s.timers.push(Countdown { name, seconds: n, ends: Some(sys::unix_now() + n) });
                    (self.name, self.time) = Default::default();
                }
            });
        });
    }
}

/// Returns true if the timer should be deleted.
fn row(ui: &mut Ui, t: &mut Countdown) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    if resp.contains_pointer() {
        theme::rect(ui.painter(), r, SLATE);
    }
    let runs = t.ends.is_some();
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    p.text(pos2(r.min.x + 64.0, r.center().y), Align2::RIGHT_CENTER, clock(if runs { left(t) } else { t.seconds }), theme::medium(17.0), if runs { CANDLE } else { ASH });
    p.text(pos2(r.min.x + 78.0, r.center().y), Align2::LEFT_CENTER, &t.name, theme::body(16.0), BONE);
    let tools = Rect::from_min_max(pos2(r.max.x - 64.0, r.min.y), r.max);
    let mut delete = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(tools).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        delete = theme::icon_button(ui, icon::TRASH, "Delete", false).clicked();
        let (glyph, hint) = if runs { (icon::STOP, "Stop") } else { (icon::PLAY, "Start") };
        if theme::icon_button(ui, glyph, hint, false).clicked() {
            t.ends = if runs { None } else { Some(sys::unix_now() + t.seconds) };
        }
    });
    delete
}

fn left(t: &Countdown) -> u64 {
    t.ends.map_or(0, |e| e.saturating_sub(sys::unix_now()))
}

/// Stops the timers that are over and returns their names.
pub fn ring(timers: &mut [Countdown]) -> Vec<String> {
    let now = sys::unix_now();
    let over = timers.iter_mut().filter(|t| t.ends.is_some_and(|e| e <= now));
    over.map(|t| {
        t.ends = None;
        t.name.clone()
    })
    .collect()
}

/// Time until something has to happen: every second while timers are visible, otherwise when
/// the next one is over.
pub fn next(timers: &[Countdown], visible: bool) -> Option<Duration> {
    let first = timers.iter().filter_map(|t| t.ends).min()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let until = Duration::from_secs(first).saturating_sub(now);
    let second = Duration::from_secs(1) - Duration::from_nanos(u64::from(now.subsec_nanos()));
    Some(if visible { until.min(second) } else { until })
}

/// `4:05`, or `1:04:05` from one hour on.
pub fn clock(s: u64) -> String {
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// Reads `10` as minutes, `1:30` as minutes and seconds and `1:00:00` with hours.
fn seconds(text: &str) -> Option<u64> {
    let parts: Vec<u64> = text.trim().split(':').map(|p| p.parse().ok().filter(|n| *n < 10_000)).collect::<Option<_>>()?;
    let n = match parts[..] {
        [m] => m * 60,
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    (n > 0).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_timers() {
        assert_eq!([seconds("10"), seconds(" 1:30 "), seconds("1:00:05"), seconds("0"), seconds("x"), seconds("1:")], [Some(600), Some(90), Some(3605), None, None, None]);
        assert_eq!([clock(5), clock(600), clock(3605)], ["0:05", "10:00", "1:00:05"]);
        let now = sys::unix_now();
        let mut t = [("a", Some(now - 1)), ("b", Some(now + 100)), ("c", None)].map(|(n, ends)| Countdown { name: n.into(), seconds: 5, ends });
        assert_eq!(ring(&mut t), ["a"]);
        assert!(t[0].ends.is_none() && t[1].ends.is_some());
        assert!(next(&t, false).is_some_and(|d| d.as_secs() >= 98));
        assert!(next(&t, true).is_some_and(|d| d.as_secs() <= 1));
    }
}
