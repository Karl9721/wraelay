//! Colours, fonts and the few drawing helpers that give the overlay its look:
//! dark stone plates with cut corners, and light only on what is active.

use egui::{
    text::{LayoutJob, TextWrapping},
    Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId, Mesh,
    Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, TextStyle, Ui, Vec2, pos2, vec2,
};
pub use egui_phosphor::{fill as solid, regular as icon};

pub const BASALT: Color32 = Color32::from_rgb(0x1e, 0x21, 0x24);
pub const SLATE: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x33);
pub const SEAM: Color32 = Color32::from_rgb(0x41, 0x47, 0x4b);
pub const BONE: Color32 = Color32::from_rgb(0xdd, 0xd6, 0xc7);
pub const ASH: Color32 = Color32::from_rgb(0x9c, 0x9f, 0x98);
/// Only for what is active or the one main action.
pub const CANDLE: Color32 = Color32::from_rgb(0xf0, 0xd0, 0x8a);
/// Links and explained keywords.
pub const MOON: Color32 = Color32::from_rgb(0xa9, 0xc3, 0xd6);
pub const EMBER: Color32 = Color32::from_rgb(0xe0, 0x6b, 0x4f);
pub const MOSS: Color32 = Color32::from_rgb(0x8f, 0xb5, 0x73);

/// Colours that the game itself uses.
pub mod game {
    use egui::Color32;
    pub const NORMAL: Color32 = Color32::from_rgb(0xc8, 0xc8, 0xc8);
    pub const MAGIC: Color32 = Color32::from_rgb(0x88, 0x88, 0xff);
    pub const RARE: Color32 = Color32::from_rgb(0xff, 0xff, 0x77);
    pub const UNIQUE: Color32 = Color32::from_rgb(0xd0, 0x74, 0x33);
    pub const GEM: Color32 = Color32::from_rgb(0x2f, 0xb8, 0xae);
    pub const CURRENCY: Color32 = Color32::from_rgb(0xb9, 0xac, 0x88);
    pub const QUEST: Color32 = Color32::from_rgb(0x4a, 0xe6, 0x3a);
}

pub const TITLE: &str = "title";
pub const MEDIUM: &str = "medium";

pub fn title(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(TITLE.into()))
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Solid icons live in their own family because they share code points with the outlined ones.
pub fn solid_icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("solid".into()))
}

pub fn install(ctx: &Context, animations: bool) {
    let mut f = FontDefinitions::empty();
    let mut add = |name: &str, data: &'static [u8]| {
        f.font_data.insert(name.into(), FontData::from_static(data).into());
    };
    add("fira", include_bytes!("../assets/fonts/FiraSansCondensed-Regular.ttf"));
    add("fira-medium", include_bytes!("../assets/fonts/FiraSansCondensed-Medium.ttf"));
    add("grenze", include_bytes!("../assets/fonts/Grenze-SemiBold.ttf"));
    f.font_data.insert("icons".into(), egui_phosphor::Variant::Regular.font_data().into());
    f.font_data.insert("icons-solid".into(), egui_phosphor::Variant::Fill.font_data().into());
    let mut family = |fam: FontFamily, names: &[&str]| {
        f.families.insert(fam, names.iter().map(|s| s.to_string()).collect());
    };
    family(FontFamily::Proportional, &["fira", "icons"]);
    family(FontFamily::Monospace, &["fira", "icons"]);
    family(FontFamily::Name(MEDIUM.into()), &["fira-medium", "icons"]);
    family(FontFamily::Name(TITLE.into()), &["grenze", "fira-medium", "icons"]);
    family(FontFamily::Name("solid".into()), &["icons-solid", "fira"]);
    ctx.set_fonts(f);

    ctx.options_mut(|o| {
        o.theme_preference = egui::ThemePreference::Dark;
        o.zoom_with_keyboard = false;
        o.reduce_texture_memory = true;
        o.input_options.line_scroll_speed = 52.0;
    });
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, body(14.0)),
            (TextStyle::Body, body(16.0)),
            (TextStyle::Button, medium(15.5)),
            (TextStyle::Heading, title(21.0)),
            (TextStyle::Monospace, body(15.0)),
        ]
        .into();
        s.animation_time = if animations { 0.16 } else { 0.0 };
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.25;
        s.interaction.show_tooltips_only_when_still = false;

        let sp = &mut s.spacing;
        sp.item_spacing = vec2(8.0, 6.0);
        sp.button_padding = vec2(11.0, 5.0);
        sp.interact_size = vec2(32.0, 28.0);
        sp.menu_margin = 6.into();
        sp.combo_height = 340.0;
        sp.tooltip_width = 460.0;
        sp.icon_width = 18.0;
        sp.icon_width_inner = 10.0;
        sp.scroll = egui::style::ScrollStyle {
            bar_width: 7.0,
            floating: false,
            bar_inner_margin: 5.0,
            bar_outer_margin: 0.0,
            handle_min_length: 28.0,
            fade: egui::style::ScrollFadeStyle { strength: 0.0, ..Default::default() },
            ..egui::style::ScrollStyle::solid()
        };

        let v = &mut s.visuals;
        v.override_text_color = None;
        v.weak_text_color = Some(ASH);
        v.hyperlink_color = MOON;
        v.faint_bg_color = Color32::from_rgb(0x24, 0x28, 0x2b);
        v.extreme_bg_color = Color32::from_rgb(0x15, 0x17, 0x19);
        v.text_edit_bg_color = Some(Color32::from_rgb(0x15, 0x17, 0x19));
        v.error_fg_color = EMBER;
        v.warn_fg_color = CANDLE;
        v.window_fill = BASALT;
        v.panel_fill = BASALT;
        v.window_stroke = stroke(1.0, SEAM);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.selection.bg_fill = Color32::from_rgb(0x4a, 0x43, 0x30);
        v.selection.stroke = stroke(1.0, CANDLE);
        v.text_cursor.stroke = stroke(2.0, CANDLE);
        // A blinking cursor would be the only thing that draws frames while nothing happens.
        v.text_cursor.blink = false;
        v.interact_cursor = Some(CursorIcon::PointingHand);
        v.slider_trailing_fill = true;
        v.clip_rect_margin = 0.0;
        let r = CornerRadius::same(2);
        let w = &mut v.widgets;
        let set = |w: &mut egui::style::WidgetVisuals, bg: Color32, line: Color32, fg: Color32| {
            w.bg_fill = bg;
            w.weak_bg_fill = bg;
            w.bg_stroke = stroke(1.0, line);
            w.fg_stroke = stroke(1.0, fg);
            w.corner_radius = r;
            w.expansion = 0.0;
        };
        set(&mut w.noninteractive, BASALT, Color32::from_rgb(0x33, 0x38, 0x3c), BONE);
        set(&mut w.inactive, SLATE, SEAM, BONE);
        set(&mut w.hovered, Color32::from_rgb(0x35, 0x3b, 0x40), Color32::from_rgb(0x6b, 0x72, 0x76), Color32::WHITE);
        set(&mut w.active, Color32::from_rgb(0x41, 0x47, 0x4b), CANDLE, Color32::WHITE);
        set(&mut w.open, Color32::from_rgb(0x35, 0x3b, 0x40), Color32::from_rgb(0x6b, 0x72, 0x76), Color32::WHITE);
    });
}

/// The corners of a rectangle with its four corners cut off.
pub fn cut_corners(r: Rect, cut: f32) -> Vec<Pos2> {
    let (a, b) = (r.min, r.max);
    vec![
        pos2(a.x + cut, a.y),
        pos2(b.x - cut, a.y),
        pos2(b.x, a.y + cut),
        pos2(b.x, b.y - cut),
        pos2(b.x - cut, b.y),
        pos2(a.x + cut, b.y),
        pos2(a.x, b.y - cut),
        pos2(a.x, a.y + cut),
    ]
}

/// A filled plate with cut corners. The middle is made of plain rectangles because the
/// renderer can skip everything that lies under an opaque rectangle.
pub fn plate(p: &Painter, r: Rect, cut: f32, fill: Color32, line: Color32) {
    p.add(plate_shape(p.pixels_per_point(), r, cut, fill, line));
}

pub fn plate_shape(px: f32, r: Rect, cut: f32, fill: Color32, line: Color32) -> Shape {
    let snap = |v: f32| (v * px).round() / px;
    let r = Rect::from_min_max(pos2(snap(r.min.x), snap(r.min.y)), pos2(snap(r.max.x), snap(r.max.y)));
    let cut = snap(cut);
    let mut m = Mesh::default();
    m.add_colored_rect(Rect::from_min_max(r.min + vec2(cut, 0.0), pos2(r.max.x - cut, r.min.y + cut)), fill);
    m.add_colored_rect(Rect::from_min_max(r.min + vec2(0.0, cut), r.max - vec2(0.0, cut)), fill);
    m.add_colored_rect(Rect::from_min_max(pos2(r.min.x + cut, r.max.y - cut), r.max - vec2(cut, 0.0)), fill);
    let c = cut_corners(r, cut);
    let inner = [
        pos2(r.max.x - cut, r.min.y + cut),
        pos2(r.max.x - cut, r.max.y - cut),
        pos2(r.min.x + cut, r.max.y - cut),
        pos2(r.min.x + cut, r.min.y + cut),
    ];
    for (k, i) in inner.into_iter().enumerate() {
        let at = m.vertices.len() as u32;
        for q in [c[2 * k + 1], c[(2 * k + 2) % 8], i] {
            m.colored_vertex(q, fill);
        }
        m.add_triangle(at, at + 1, at + 2);
    }
    let mut all = vec![Shape::mesh(m)];
    if line != Color32::TRANSPARENT {
        let half = 0.5 / px;
        all.push(Shape::closed_line(cut_corners(r.shrink(half), cut - half * 0.6), stroke(1.0 / px.min(1.0), line)));
    }
    Shape::Vec(all)
}

/// A crisp filled rectangle.
/// One line that starts at `at` (the middle of its left edge) and ends in "…" if it would pass `end`.
/// Returns where it stopped.
pub fn line(p: &Painter, at: Pos2, end: f32, text: impl Into<String>, font: FontId, color: Color32) -> f32 {
    let mut job = LayoutJob::simple_singleline(text.into(), font, color);
    job.wrap = TextWrapping::truncate_at_width((end - at.x).max(0.0));
    let galley = p.layout_job(job);
    let size = galley.size();
    p.galley(pos2(at.x, at.y - size.y / 2.0), galley, color);
    at.x + size.x
}

pub fn rect(p: &Painter, r: Rect, fill: Color32) {
    let mut m = Mesh::default();
    m.add_colored_rect(r, fill);
    p.add(Shape::mesh(m));
}

/// Cuts a hole into everything that was drawn so far. What is behind the overlay shows there.
pub fn erase(p: &Painter, r: Rect) {
    p.add(egui::PaintCallback { rect: r, callback: std::sync::Arc::new(()) });
}

/// A vertical colour gradient.
pub fn fade(p: &Painter, r: Rect, top: Color32, bottom: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(r.left_top(), top);
    m.colored_vertex(r.right_top(), top);
    m.colored_vertex(r.left_bottom(), bottom);
    m.colored_vertex(r.right_bottom(), bottom);
    m.add_triangle(0, 1, 2);
    m.add_triangle(2, 1, 3);
    p.add(Shape::mesh(m));
}

pub fn stroke(width: f32, color: Color32) -> Stroke {
    Stroke::new(width, color)
}

pub fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(ASH)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).color(ASH).size(14.0)
}

pub fn strong(text: impl Into<String>) -> RichText {
    RichText::new(text).font(medium(16.0))
}

/// The heading of a part of a window.
pub fn heading(ui: &mut Ui, text: &str) -> Response {
    ui.label(RichText::new(text).font(title(18.0)).color(BONE))
}

/// A square button that only shows an icon until it is hovered.
pub fn icon_button(ui: &mut Ui, icon: &str, hint: &str, on: bool) -> Response {
    let size = Vec2::splat(28.0);
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let hot = resp.hovered() || resp.has_focus();
    if hot {
        ui.painter().rect_filled(r, 2.0, SLATE);
    }
    let color = if on { CANDLE } else if hot { Color32::WHITE } else { ASH };
    let font = if on { solid_icon(18.0) } else { body(18.0) };
    ui.painter().text(r.center(), Align2::CENTER_CENTER, icon, font, color);
    name(&resp, hint);
    resp.on_hover_text(hint)
}

/// Tells accessibility tools (and tests) what a hand-drawn control is.
pub fn name(resp: &Response, text: &str) {
    let (enabled, text) = (resp.enabled(), text.to_string());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &text));
}

/// The one main action of a view.
pub fn main_button(ui: &mut Ui, text: impl Into<String>) -> Response {
    let text = RichText::new(text).color(Color32::from_rgb(0x1a, 0x16, 0x0c));
    let b = egui::Button::new(text).fill(CANDLE).stroke(Stroke::NONE);
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        w.hovered.bg_stroke = stroke(1.0, Color32::WHITE);
        ui.add(b)
    })
    .inner
}

/// A switch between views: underlined when chosen.
pub fn tab(ui: &mut Ui, chosen: bool, text: &str) -> Response {
    let font = medium(15.5);
    let g = ui.painter().layout_no_wrap(text.to_string(), font, BONE);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 18.0, 30.0), Sense::click());
    let color = if chosen { CANDLE } else if resp.hovered() || resp.has_focus() { Color32::WHITE } else { ASH };
    ui.painter().galley_with_override_text_color(r.center() - g.size() / 2.0, g, color);
    if chosen {
        rect(ui.painter(), Rect::from_min_max(pos2(r.min.x + 5.0, r.max.y - 2.0), pos2(r.max.x - 5.0, r.max.y)), CANDLE);
    }
    name(&resp, text);
    resp
}

/// A row of tabs with a line under it.
pub fn tabs<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, all: &[(T, &str)]) {
    let r = ui
        .horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for (v, text) in all {
                if tab(ui, *value == *v, text).clicked() {
                    *value = *v;
                }
            }
        })
        .response
        .rect;
    let y = r.max.y;
    rect(ui.painter(), Rect::from_min_max(pos2(ui.min_rect().min.x, y - 1.0), pos2(ui.max_rect().max.x, y)), SLATE);
}

/// A small toggle that can be on or off.
pub fn chip(ui: &mut Ui, on: bool, text: &str) -> Response {
    let g = ui.painter().layout_no_wrap(text.to_string(), body(15.0), BONE);
    let (r, resp) = ui.allocate_exact_size(g.size() + vec2(18.0, 9.0), Sense::click());
    let hot = resp.hovered() || resp.has_focus();
    let (fill, line, fg) = match (on, hot) {
        (true, _) => (Color32::from_rgb(0x3d, 0x38, 0x2a), CANDLE, CANDLE),
        (false, true) => (SLATE, ASH, Color32::WHITE),
        (false, false) => (BASALT, SEAM, BONE),
    };
    plate(ui.painter(), r, 5.0, fill, line);
    ui.painter().galley_with_override_text_color(r.center() - g.size() / 2.0, g, fg);
    name(&resp, text);
    resp
}

/// The box of a hand-drawn row that can be ticked.
pub fn tick(p: &Painter, at: Pos2, on: bool, hot: bool) {
    let r = Rect::from_center_size(at, vec2(16.0, 16.0));
    let line = if on { CANDLE } else if hot { ASH } else { SEAM };
    p.rect(r, 2.0, Color32::from_rgb(0x15, 0x17, 0x19), stroke(1.0, line), egui::StrokeKind::Inside);
    if on {
        p.text(at, Align2::CENTER_CENTER, icon::CHECK, body(14.0), CANDLE);
    }
}

/// A one-line text field in the style of the overlay.
pub fn field(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(Color32::from_rgb(0x7d, 0x81, 0x7c)))
            .desired_width(width)
            .margin(egui::Margin::symmetric(9, 5)),
    )
}

/// A scrolling list of rows of the same height. Only the rows in view are drawn. With `shrink`
/// a short list takes less than `height`.
pub fn rows(ui: &mut Ui, height: f32, shrink: bool, row: f32, count: usize, mut add: impl FnMut(&mut Ui, usize)) {
    let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.y);
    egui::ScrollArea::vertical().auto_shrink([false, shrink]).max_height(height).show_rows(ui, row, count, |ui, range| {
        range.for_each(|i| add(ui, i));
    });
    ui.spacing_mut().item_spacing.y = gap;
}

pub fn spinner(ui: &mut Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(16.0).color(ASH));
        ui.label(dim(text));
    });
}
