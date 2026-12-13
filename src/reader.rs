//! Draws the blocks of a page. Only what is visible gets laid out, so long pages stay fast.

use crate::{
    hub::Hub,
    poe2db::{Block, Card, Cell, Kind, Line, ModFamily, Rich},
    theme::{self, ASH, BASALT, BONE, MOON, SEAM, SLATE, game, icon},
};
use egui::{
    Align, Color32, CursorIcon, FontId, Rect, Response, ScrollArea, Sense, Ui, UiBuilder, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use std::collections::HashSet;

pub fn color(k: Kind) -> Color32 {
    match k {
        Kind::Text => BONE,
        Kind::Dim => ASH,
        Kind::Value => Color32::WHITE,
        Kind::Keyword => MOON,
        Kind::Normal => game::NORMAL,
        Kind::Magic => game::MAGIC,
        Kind::Rare => game::RARE,
        Kind::Unique | Kind::Flavour => game::UNIQUE,
        Kind::Gem => game::GEM,
        Kind::Currency => game::CURRENCY,
        Kind::Quest => game::QUEST,
        Kind::Corrupted => Color32::from_rgb(0xe0, 0x40, 0x40),
    }
}

/// Draws styled text with working links and explanations.
pub fn rich(ui: &mut Ui, hub: &mut Hub, r: &Rich, font: FontId, width: f32, align: Align) -> Response {
    let img = r.image.as_ref().map_or(0.0, |_| 30.0);
    let mut job = LayoutJob::default();
    job.wrap.max_width = (width - img).max(40.0);
    job.halign = align;
    for s in &r.spans {
        // Keywords inside coloured lines keep the colour of the line apart from their own.
        job.append(&s.text, 0.0, TextFormat { font_id: font.clone(), color: color(s.kind), italics: s.kind == Kind::Flavour, ..Default::default() });
    }
    let g = ui.painter().layout_job(job);
    let height = g.size().y.max(if img > 0.0 { 28.0 } else { 0.0 });
    let full = if align == Align::Min { (g.size().x + img).min(width) } else { width };
    let (rect, resp) = ui.allocate_exact_size(vec2(full, height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    if let Some(url) = &r.image {
        hub.icons.paint(ui.painter(), Rect::from_min_size(pos2(rect.min.x, rect.min.y), vec2(26.0, 26.0)), url);
    }
    let x = match align {
        Align::Center => rect.center().x,
        Align::Max => rect.max.x,
        Align::Min => rect.min.x + img,
    };
    let at = pos2(x, rect.min.y + (height - g.size().y) / 2.0);

    if let Some(p) = resp.hover_pos()
        && let Some((span, a, b)) = span_at(r, &g, p - at)
    {
        if span.link.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            let line = theme::stroke(1.0, color(span.kind));
            let mut n = 0;
            for row in &g.rows {
                let part: Vec<_> = row.glyphs.iter().enumerate().filter(|(i, _)| (a..b).contains(&(n + i))).map(|x| x.1).collect();
                if let (Some(f), Some(l)) = (part.first(), part.last()) {
                    let y = at.y + row.pos.y + row.size.y - 2.0;
                    ui.painter().hline((at.x + row.pos.x + f.pos.x)..=(at.x + row.pos.x + l.pos.x + l.advance_width), y, line);
                }
                n += row.char_count_including_newline();
            }
        }
        if let Some(u) = &span.hover {
            hub.explain(ui.ctx(), u, p);
        }
        if let Some(l) = &span.link {
            let extra = resp.middle_clicked() || (resp.clicked() && ui.input(|i| i.modifiers.ctrl));
            if resp.clicked() || resp.middle_clicked() {
                hub.follow(l, extra);
            }
        }
    }
    ui.painter().galley(at, g, BONE);
    resp
}

/// The span under a position, with its range in characters.
fn span_at<'a>(r: &'a Rich, g: &egui::Galley, p: egui::Vec2) -> Option<(&'a crate::poe2db::Span, usize, usize)> {
    let row_hit = g.rows.iter().any(|row| row.rect().contains(p.to_pos2()));
    if !row_hit {
        return None;
    }
    let c = g.cursor_from_pos(p);
    let caret = g.pos_from_cursor(c);
    // The cursor sits between characters; we want the one under the pointer.
    let i = if caret.min.x > p.x && c.index > 0 { c.index - 1 } else { c.index };
    let mut from = 0;
    for s in &r.spans {
        let to = from + s.text.chars().count();
        if i < to {
            return Some((s, from, to));
        }
        from = to;
    }
    None
}

/// Scroll position independent state of one list of blocks.
#[derive(Default)]
pub struct View {
    heights: Vec<f32>,
    width: f32,
    open: HashSet<usize>,
    pub filter: String,
    /// Lower-case text of every block, made when the filter is used for the first time.
    texts: Vec<String>,
}

fn block_text(b: &Block) -> String {
    let line = |l: &Line| match l {
        Line::Text(r) | Line::Part(r) => r.plain(),
        Line::Rule => String::new(),
    };
    let t = match b {
        Block::Heading(r) | Block::Para(r) => r.plain(),
        Block::Rule => String::new(),
        Block::Card(c) => c.names.iter().map(Rich::plain).chain(c.lines.iter().map(line)).collect::<Vec<_>>().join(" "),
        Block::Entry(_, l) => l.iter().map(line).collect::<Vec<_>>().join(" "),
        Block::Fact(a, b) => format!("{} {}", a.plain(), b.plain()),
        Block::Row { cells, .. } => cells.iter().map(Cell::plain).collect::<Vec<_>>().join(" "),
        Block::Mod(m) => format!("{} {}", m.text, m.tags),
    };
    t.to_lowercase()
}

/// What is left of a page: every block that contains all the words, below the heading that it
/// belongs to. A heading that contains them keeps everything that follows it.
fn matching(blocks: &[Block], texts: &[String], words: &[String]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut above = Vec::new();
    let mut whole = false;
    for (i, b) in blocks.iter().enumerate() {
        let hit = words.iter().all(|w| texts[i].contains(w.as_str()));
        match b {
            Block::Heading(_) => {
                above = vec![i];
                whole = hit;
            }
            Block::Row { head: true, .. } => {
                above.retain(|a| matches!(blocks[*a], Block::Heading(_)));
                above.push(i);
            }
            _ => {}
        }
        if hit || whole {
            if above.last() != Some(&i) {
                above.push(i);
            }
            out.append(&mut above);
        }
    }
    out
}

/// A rough height before a block was drawn for the first time.
fn guess(b: &Block, width: f32) -> f32 {
    let lines = |r: &Rich, w: f32| ((r.chars() as f32 * 7.0 / w.max(60.0)).ceil().max(1.0)) * 21.0;
    match b {
        Block::Heading(_) => 40.0,
        Block::Para(r) => lines(r, width),
        Block::Rule => 9.0,
        Block::Card(c) => 80.0 + c.lines.len() as f32 * 23.0,
        Block::Entry(_, l) => (l.len() as f32 * 23.0).max(56.0) + 12.0,
        Block::Fact(_, b) => lines(b, width * 0.6),
        Block::Row { cells, .. } => {
            let cell = |c: &Cell| c.lines.iter().map(|l| lines(l, width / cells.len() as f32)).sum::<f32>();
            cells.iter().map(cell).fold(28.0, f32::max)
        }
        Block::Mod(_) => 30.0,
    }
}

/// Draws all blocks in a scroll area that fills the rest of the window.
pub fn show(ui: &mut Ui, hub: &mut Hub, blocks: &[Block], view: &mut View, id: impl std::hash::Hash, shrink: bool) {
    const GAP: f32 = 4.0;
    if view.heights.len() != blocks.len() {
        *view = View { heights: vec![f32::NAN; blocks.len()], filter: std::mem::take(&mut view.filter), ..Default::default() };
    }
    let words: Vec<String> = view.filter.to_lowercase().split_whitespace().map(str::to_string).collect();
    if !words.is_empty() && view.texts.is_empty() {
        view.texts = blocks.iter().map(block_text).collect();
    }
    let shown = if words.is_empty() { (0..blocks.len()).collect() } else { matching(blocks, &view.texts, &words) };
    if shown.is_empty() {
        ui.add_space(8.0);
        ui.label(theme::dim("Nothing on this page contains that text."));
        return;
    }
    ScrollArea::vertical().id_salt(id).auto_shrink([false, shrink]).show_viewport(ui, |ui, seen| {
        let width = ui.available_width() - 2.0;
        if (view.width - width).abs() > 0.5 {
            view.width = width;
            view.heights.fill(f32::NAN);
        }
        let origin = ui.max_rect().min;
        let mut y = 0.0;
        let mut again = false;
        for i in shown {
            let known = view.heights[i];
            let h = if known.is_nan() { guess(&blocks[i], width) } else { known };
            if y + h >= seen.min.y - 40.0 && y <= seen.max.y + 40.0 {
                let room = Rect::from_min_size(origin + vec2(0.0, y), vec2(width, f32::INFINITY));
                let mut child = ui.new_child(UiBuilder::new().id_salt(i).max_rect(room));
                block(&mut child, hub, &blocks[i], i, view, width);
                let real = child.min_rect().height().max(1.0);
                again |= known.is_nan() || (real - h).abs() > 0.5;
                view.heights[i] = real;
                y += real + GAP;
            } else {
                y += h + GAP;
            }
        }
        ui.set_min_height(y);
        if again {
            ui.ctx().request_repaint();
        }
    });
}

fn body() -> FontId {
    theme::body(16.0)
}

fn block(ui: &mut Ui, hub: &mut Hub, b: &Block, i: usize, view: &mut View, width: f32) {
    match b {
        Block::Heading(r) => {
            ui.add_space(if i == 0 { 2.0 } else { 12.0 });
            rich(ui, hub, r, theme::title(18.0), width, Align::Min);
            let y = ui.min_rect().max.y + 2.0;
            theme::rect(ui.painter(), Rect::from_min_max(pos2(ui.max_rect().min.x, y), pos2(ui.max_rect().min.x + width, y + 1.0)), SEAM);
            ui.add_space(5.0);
        }
        Block::Para(r) => {
            rich(ui, hub, r, body(), width, Align::Min);
        }
        Block::Rule => rule(ui, width),
        Block::Card(c) => card(ui, hub, c, width),
        Block::Entry(img, lines) => {
            ui.add_space(4.0);
            let top = ui.cursor().min;
            let pad = if img.is_some() { 66.0 } else { 0.0 };
            let room = Rect::from_min_size(top + vec2(pad, 0.0), vec2(width - pad, f32::INFINITY));
            let mut c = ui.new_child(UiBuilder::new().max_rect(room));
            c.spacing_mut().item_spacing.y = 1.0;
            for (n, l) in lines.iter().enumerate() {
                match l {
                    Line::Text(r) | Line::Part(r) => {
                        let f = if n == 0 { theme::medium(16.5) } else { theme::body(15.5) };
                        rich(&mut c, hub, r, f, width - pad, Align::Min);
                    }
                    Line::Rule => c.add_space(4.0),
                }
            }
            let h = c.min_rect().height().max(if img.is_some() { 58.0 } else { 0.0 });
            if let Some(u) = img {
                hub.icons.paint(ui.painter(), Rect::from_min_size(top, vec2(58.0, 58.0)), u);
            }
            ui.allocate_rect(Rect::from_min_size(top, vec2(width, h)), Sense::hover());
            ui.add_space(6.0);
            rule(ui, width);
        }
        Block::Fact(a, b) => {
            let left = (width * 0.36).min(220.0);
            let top = ui.cursor().min;
            let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(top, vec2(left, f32::INFINITY))));
            let mut a = a.clone();
            a.spans.iter_mut().for_each(|s| s.kind = Kind::Dim);
            rich(&mut c, hub, &a, body(), left - 10.0, Align::Min);
            let mut d = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(top + vec2(left, 0.0), vec2(width - left, f32::INFINITY))));
            rich(&mut d, hub, b, body(), width - left, Align::Min);
            let h = c.min_rect().height().max(d.min_rect().height());
            ui.allocate_rect(Rect::from_min_size(top, vec2(width, h)), Sense::hover());
        }
        Block::Row { widths, cells, head, odd } => row(ui, hub, widths, cells, *head, *odd, width),
        Block::Mod(m) => family(ui, hub, m, i, view, width),
    }
}

fn rule(ui: &mut Ui, width: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(width, 7.0), Sense::hover());
    theme::rect(ui.painter(), Rect::from_min_size(pos2(r.min.x, r.center().y.round()), vec2(width, 1.0)), SLATE);
}

/// An item as the game shows it: a coloured head and centred lines.
pub fn card(ui: &mut Ui, hub: &mut Hub, c: &Card, width: f32) {
    let w = width.min(500.0);
    let beside = c.image.is_some() && width >= 420.0;
    let w = if beside { w.min(width - 120.0) } else { w };
    let top = ui.cursor().min;
    let bg = ui.painter().add(egui::Shape::Noop);
    let accent = color(c.kind);
    let mut u = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(top, vec2(w, f32::INFINITY))));
    u.spacing_mut().item_spacing.y = 4.0;
    u.add_space(8.0);
    for (i, n) in c.names.iter().enumerate() {
        rich(&mut u, hub, n, if i == 0 { theme::title(21.0) } else { theme::title(17.0) }, w, Align::Center);
    }
    u.add_space(6.0);
    let head = u.min_rect().max.y;
    u.add_space(7.0);
    for l in &c.lines {
        match l {
            Line::Text(r) => {
                let room = Rect::from_min_size(pos2(top.x + 14.0, u.cursor().min.y), vec2(w - 28.0, f32::INFINITY));
                u.scope_builder(UiBuilder::new().max_rect(room), |u| rich(u, hub, r, body(), w - 28.0, Align::Center));
            }
            Line::Part(r) => {
                u.add_space(6.0);
                rich(&mut u, hub, r, theme::title(16.5), w, Align::Center);
            }
            Line::Rule => {
                let (r, _) = u.allocate_exact_size(vec2(w, 9.0), Sense::hover());
                let y = r.center().y.round();
                theme::rect(u.painter(), Rect::from_min_max(pos2(r.center().x - w * 0.3, y), pos2(r.center().x + w * 0.3, y + 1.0)), SEAM);
            }
        }
    }
    u.add_space(9.0);
    let mut r = Rect::from_min_size(top, vec2(w, u.min_rect().height()));
    if c.lines.is_empty() {
        r.max.y = head;
    }
    let p = ui.painter().with_clip_rect(ui.clip_rect());
    let mut back = Vec::new();
    collect_plate(&mut back, r, 8.0, Color32::from_rgb(0x15, 0x17, 0x19), accent.gamma_multiply(0.55), p.pixels_per_point());
    ui.painter().set(bg, egui::Shape::Vec(back));
    if beside && let Some(url) = &c.image {
        hub.icons.paint(ui.painter(), Rect::from_min_size(pos2(r.max.x + 10.0, r.min.y), vec2(104.0, 104.0)), url);
    }
    ui.allocate_rect(r, Sense::hover());
    ui.add_space(8.0);
}

fn collect_plate(out: &mut Vec<egui::Shape>, r: Rect, cut: f32, fill: Color32, line: Color32, px: f32) {
    let pts = theme::cut_corners(Rect::from_min_max(r.min.round(), r.max.round()).shrink(0.5 / px), cut);
    out.push(egui::Shape::convex_polygon(pts, fill, theme::stroke(1.0, line)));
}

fn row(ui: &mut Ui, hub: &mut Hub, widths: &[f32], cells: &[Cell], head: bool, odd: bool, width: f32) {
    const PAD: f32 = 7.0;
    let sum: f32 = widths.iter().sum();
    let top = ui.cursor().min;
    let bg = ui.painter().add(egui::Shape::Noop);
    let mut x = 0.0;
    let mut h: f32 = 0.0;
    for (w, c) in widths.iter().zip(cells) {
        let w = width * w / sum;
        let room = Rect::from_min_size(top + vec2(x + PAD, 4.0), vec2(w - 2.0 * PAD, f32::INFINITY));
        let mut u = ui.new_child(UiBuilder::new().id_salt(x as i32).max_rect(room));
        let font = if head { theme::medium(14.5) } else { theme::body(15.0) };
        u.spacing_mut().item_spacing = vec2(14.0, 3.0);
        let mut lines = |u: &mut Ui| {
            for l in &c.lines {
                rich(u, hub, l, font.clone(), w - 2.0 * PAD, Align::Min);
            }
        };
        if c.tiles {
            u.horizontal_wrapped(lines);
        } else {
            lines(&mut u);
        }
        h = h.max(u.min_rect().height());
        x += w;
    }
    let r = Rect::from_min_size(top, vec2(width, h + 8.0));
    if head || odd {
        let mut m = egui::Mesh::default();
        m.add_colored_rect(r, if head { SLATE } else { Color32::from_rgb(0x24, 0x28, 0x2b) });
        ui.painter().set(bg, egui::Shape::mesh(m));
    }
    ui.allocate_rect(r, Sense::hover());
}

/// A crafting modifier; a click shows its tiers.
fn family(ui: &mut Ui, hub: &mut Hub, m: &ModFamily, i: usize, view: &mut View, width: f32) {
    let open = view.open.contains(&i);
    let top = ui.cursor().min;
    let bg = ui.painter().add(egui::Shape::Noop);
    let tags = ui.painter().layout(m.tags.clone(), theme::body(14.0), ASH, width * 0.34);
    let best = m.tiers.first();
    let text = ui.painter().layout(m.text.clone(), body(), game::MAGIC, width - tags.size().x - 80.0);
    let h = text.size().y.max(tags.size().y) + 8.0;
    let r = Rect::from_min_size(top, vec2(width, h));
    let resp = ui.interact(r, ui.id().with(("family", i)), Sense::click());
    theme::name(&resp, &m.text);
    ui.painter().text(pos2(r.min.x + 10.0, r.center().y), egui::Align2::CENTER_CENTER, if open { icon::CARET_DOWN } else { icon::CARET_RIGHT }, theme::body(14.0), ASH);
    let count = m.tiers.len().to_string();
    ui.painter().text(pos2(r.min.x + 32.0, r.center().y), egui::Align2::CENTER_CENTER, count, theme::body(14.0), BONE);
    ui.painter().galley(pos2(r.min.x + 50.0, r.center().y - text.size().y / 2.0), text, BONE);
    ui.painter().galley(pos2(r.max.x - tags.size().x - 8.0, r.center().y - tags.size().y / 2.0), tags, ASH);
    ui.allocate_rect(r, Sense::hover());
    if resp.hovered() || open {
        let mut mesh = egui::Mesh::default();
        mesh.add_colored_rect(r, if resp.hovered() { SLATE } else { Color32::from_rgb(0x24, 0x28, 0x2b) });
        ui.painter().set(bg, egui::Shape::mesh(mesh));
    }
    if resp.clicked() && !view.open.remove(&i) {
        view.open.insert(i);
    }
    if !open {
        if let Some((lvl, text, _)) = best.filter(|_| resp.hovered()) {
            let tip = format!("Best: {} (item level {lvl})", text.plain().replace('\n', ", "));
            resp.on_hover_text(tip);
        }
        return;
    }
    for (n, (lvl, text, name)) in m.tiers.iter().enumerate() {
        let widths = [2.2, 4.0, 22.0, 14.0];
        let word = |t: String, k: Kind| Rich { spans: vec![crate::poe2db::Span { text: t, kind: k, ..Default::default() }], image: None };
        let cells = [word(format!("T{}", n + 1), Kind::Text), word(format!("level {lvl}"), Kind::Dim), text.clone(), name.clone()];
        let cells = cells.map(|l| Cell { lines: vec![l], tiles: false });
        row(ui, hub, &widths, &cells, false, n % 2 == 0, width);
    }
    ui.add_space(6.0);
}

/// Explanation near the pointer.
pub fn popup(ctx: &egui::Context, hub: &mut Hub, blocks: &[Block], at: egui::Pos2) {
    let screen = ctx.viewport_rect().shrink(8.0);
    let width = 400f32.min(screen.width() - 24.0);
    let id = egui::Id::new("explanation");
    // The height is known after the first pass; until then the popup stays invisible.
    let last: Option<f32> = ctx.data(|d| d.get_temp(id));
    let h = last.unwrap_or(0.0);
    let x = (at.x + 18.0).min(screen.max.x - width);
    let y = if at.y + 24.0 + h > screen.max.y { (at.y - 16.0 - h).max(screen.min.y) } else { at.y + 24.0 };
    let r = egui::Area::new(id).order(egui::Order::Tooltip).fixed_pos(pos2(x, y)).interactable(false).constrain(false).show(ctx, |ui| {
        if last.is_none() {
            ui.set_invisible();
        }
        let bg = ui.painter().add(egui::Shape::Noop);
        let origin = pos2(x, y);
        let room = Rect::from_min_size(origin + vec2(14.0, 11.0), vec2(width - 28.0, f32::INFINITY));
        let mut u = ui.new_child(UiBuilder::new().max_rect(room));
        u.spacing_mut().item_spacing.y = 4.0;
        let mut view = View::default();
        for (i, b) in blocks.iter().enumerate().take(40) {
            block(&mut u, hub, b, i, &mut view, width - 28.0);
        }
        let h = u.min_rect().height() + 24.0;
        let mut back = Vec::new();
        collect_plate(&mut back, Rect::from_min_size(origin, vec2(width, h)), 8.0, BASALT, Color32::from_rgb(0x66, 0x6d, 0x72), ui.pixels_per_point());
        ui.painter().set(bg, egui::Shape::Vec(back));
        ui.allocate_rect(Rect::from_min_size(origin, vec2(width, h)), Sense::hover());
        h
    });
    if last != Some(r.inner) {
        ctx.data_mut(|d| d.insert_temp(id, r.inner));
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poe2db::Span;

    #[test]
    fn finds_on_a_page() {
        let rich = |t: &str| Rich { spans: vec![Span { text: t.into(), ..Default::default() }], image: None };
        let row = |t: &str, head: bool| Block::Row { widths: Default::default(), cells: vec![Cell { lines: vec![rich(t)], tiles: false }], head, odd: false };
        let page = [
            Block::Para(rich("Cold open")),
            Block::Heading(rich("Prefixes")),
            Block::Para(rich("Adds Fire Damage")),
            Block::Rule,
            Block::Para(rich("Adds Cold Damage")),
            Block::Heading(rich("Essence")),
            row("Name", true),
            row("Fire", false),
            row("Cold", false),
        ];
        let texts: Vec<String> = page.iter().map(block_text).collect();
        let find = |t: &str| matching(&page, &texts, &t.split(' ').map(String::from).collect::<Vec<_>>());
        assert_eq!(find("cold"), [0, 1, 4, 5, 6, 8]);
        assert_eq!(find("damage adds"), [1, 2, 4]);
        assert_eq!(find("essence"), [5, 6, 7, 8]);
        assert_eq!(find("name"), [5, 6]);
        assert!(find("chaos").is_empty());
    }
}
