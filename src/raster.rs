//! Software renderer for egui output.
//!
//! The overlay never touches the GPU: frames are drawn on the CPU into shared memory.
//! The screen is split into tiles. Each tile gets a hash of everything that is drawn in it,
//! and only tiles whose hash changed since that buffer was last used are drawn again.
//! An idle overlay therefore costs nothing, and hovering a button redraws a few tiles.

use egui::{Color32, TextureId, epaint};
use std::collections::HashMap;

pub const TILE: i32 = 64;

/// Pixels are premultiplied `0xAARRGGBB`, which is `wl_shm` ARGB8888 in memory on little endian.
type Px = u32;

#[inline(always)]
fn pack(c: Color32) -> Px {
    let [r, g, b, a] = c.to_array();
    (a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Multiplies all four channels of `c` by `a / 255`.
#[inline(always)]
fn scale(c: Px, a: u32) -> Px {
    let rb = (c & 0x00ff_00ff) * a + 0x0080_0080;
    let ag = ((c >> 8) & 0x00ff_00ff) * a + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00ff_00ff)) >> 8) & 0x00ff_00ff;
    let ag = (ag + ((ag >> 8) & 0x00ff_00ff)) & 0xff00_ff00;
    rb | ag
}

/// Channel-wise multiplication of two premultiplied pixels.
#[inline(always)]
fn modulate(a: Px, b: Px) -> Px {
    let m = |s: u32| {
        let v = ((a >> s) & 255) * ((b >> s) & 255) + 128;
        ((v + (v >> 8)) >> 8) << s
    };
    m(24) | m(16) | m(8) | m(0)
}

/// Source-over for premultiplied pixels.
#[inline(always)]
fn over(dst: Px, src: Px) -> Px {
    // Adding saturates per channel: epaint may emit additive colours (alpha 0, rgb > 0).
    let d = scale(dst, 255 - (src >> 24));
    let rb = (d & 0x00ff_00ff) + (src & 0x00ff_00ff);
    let ag = ((d >> 8) & 0x00ff_00ff) + ((src >> 8) & 0x00ff_00ff);
    let sat = |v: u32| (v | (0x0100_0100 - ((v >> 8) & 0x0001_0001))) & 0x00ff_00ff;
    sat(rb) | sat(ag) << 8
}

struct Texture {
    w: i32,
    h: i32,
    px: Vec<Px>,
    /// Mixed into tile hashes so that changed texture content redraws the tiles that show it.
    version: u64,
}

#[derive(Clone, Copy)]
struct Vtx {
    /// Position in 24.8 fixed point pixels.
    x: i32,
    y: i32,
    u: f32,
    v: f32,
    c: Px,
}

enum Shape {
    /// Makes the area fully transparent, so that what lies behind the overlay is visible.
    Erase,
    /// Axis-aligned rectangle with one colour.
    Fill { c: Px },
    /// Axis-aligned textured rectangle (all text is this).
    Blit { tex: u32, c: Px, x: f32, y: f32, w: f32, h: f32, uv: [f32; 4] },
    /// One-colour triangle.
    Flat { p: [(i32, i32); 3], c: Px },
    /// Triangle with per-vertex colour, and texture when `tex` is set.
    Tri { p: [Vtx; 3], tex: Option<u32> },
}

struct Item {
    /// Pixel bounds, already cut to the clip rectangle.
    bb: [i32; 4],
    shape: Shape,
}

#[derive(Default)]
pub struct Renderer {
    textures: HashMap<TextureId, Texture>,
    next_version: u64,
    items: Vec<Item>,
    tex_ids: Vec<TextureId>,
    bins: Vec<Vec<u32>>,
    hashes: Vec<u64>,
    cols: i32,
    rows: i32,
    size: (i32, i32),
}

/// What changed on screen, in buffer pixels.
pub struct Damage {
    pub rects: Vec<[i32; 4]>,
}

#[inline(always)]
fn mix(h: u64, v: u64) -> u64 {
    (h.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95)
}

impl Renderer {
    pub fn update_textures(&mut self, delta: &egui::TexturesDelta) {
        for (id, d) in &delta.set {
            self.next_version += 1;
            let egui::ImageData::Color(img) = &d.image;
            let [w, h] = img.size;
            if let Some([ox, oy]) = d.pos {
                let Some(t) = self.textures.get_mut(id) else { continue };
                for row in 0..h {
                    let at = (oy + row) * t.w as usize + ox;
                    for (o, c) in t.px[at..at + w].iter_mut().zip(&img.pixels[row * w..]) {
                        *o = pack(*c);
                    }
                }
                // Glyphs are only ever added to free space of the font atlas, so tiles that are
                // already on screen stay valid and the version must not change.
                if *id != TextureId::default() {
                    t.version = self.next_version;
                }
            } else {
                let px = img.pixels.iter().map(|c| pack(*c)).collect();
                let t = Texture { w: w as i32, h: h as i32, px, version: self.next_version };
                self.textures.insert(*id, t);
            }
        }
    }

    pub fn free_textures(&mut self, delta: &egui::TexturesDelta) {
        for id in &delta.free {
            self.textures.remove(id);
        }
    }

    /// Sorts the primitives into tiles. `origin` is subtracted from all positions (in points).
    pub fn prepare(
        &mut self,
        prims: &[egui::ClippedPrimitive],
        size: (i32, i32),
        ppp: f32,
        origin: egui::Vec2,
    ) {
        self.size = size;
        self.cols = (size.0 + TILE - 1) / TILE;
        self.rows = (size.1 + TILE - 1) / TILE;
        let n = (self.cols * self.rows) as usize;
        self.bins.resize_with(n, Vec::new);
        self.bins.iter_mut().for_each(Vec::clear);
        self.hashes.clear();
        self.hashes.resize(n, 0x9e37_79b9_7f4a_7c15);
        self.items.clear();
        self.tex_ids.clear();

        for prim in prims {
            let r = prim.clip_rect.translate(-origin);
            let clip = [
                ((r.min.x * ppp).round() as i32).clamp(0, size.0),
                ((r.min.y * ppp).round() as i32).clamp(0, size.1),
                ((r.max.x * ppp).round() as i32).clamp(0, size.0),
                ((r.max.y * ppp).round() as i32).clamp(0, size.1),
            ];
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                continue;
            }
            let mesh = match &prim.primitive {
                epaint::Primitive::Mesh(m) => m,
                epaint::Primitive::Callback(c) => {
                    let r = c.rect.translate(-origin);
                    let bb = [r.min.x, r.min.y, r.max.x, r.max.y].map(|v| (v * ppp).round() as i32);
                    self.push(bb, clip, 4, Shape::Erase);
                    continue;
                }
            };
            let Some(tex) = self.textures.get(&mesh.texture_id) else { continue };
            let version = tex.version;
            let tex_idx = self.tex_ids.len() as u32;
            self.tex_ids.push(mesh.texture_id);
            self.add_mesh(mesh, clip, ppp, origin, tex_idx, version);
        }
    }

    fn add_mesh(
        &mut self,
        mesh: &epaint::Mesh,
        clip: [i32; 4],
        ppp: f32,
        origin: egui::Vec2,
        tex: u32,
        version: u64,
    ) {
        let white = epaint::WHITE_UV;
        let vs = &mesh.vertices;
        let idx = &mesh.indices;
        let px = |v: &epaint::Vertex| ((v.pos.x - origin.x) * ppp, (v.pos.y - origin.y) * ppp);
        let fx = |f: f32| (f.clamp(-30000.0, 30000.0) * 256.0).round() as i32;
        let mut i = 0;
        while i + 3 <= idx.len() {
            let (a, b, c) = (idx[i] as usize, idx[i + 1] as usize, idx[i + 2] as usize);
            // Two triangles that form an axis-aligned rectangle, as written by `add_rect_with_uv`.
            if i + 6 <= idx.len()
                && idx[i + 3] as usize == c
                && idx[i + 4] as usize == b
                && vs[a].color == vs[b].color
                && vs[a].color == vs[c].color
            {
                let d = &vs[idx[i + 5] as usize];
                let (va, vb, vc) = (&vs[a], &vs[b], &vs[c]);
                if d.color == va.color
                    && va.pos.y == vb.pos.y
                    && va.pos.x == vc.pos.x
                    && d.pos.x == vb.pos.x
                    && d.pos.y == vc.pos.y
                    && va.pos.x <= vb.pos.x
                    && va.pos.y <= vc.pos.y
                {
                    i += 6;
                    let (x0, y0) = px(va);
                    let (x1, y1) = px(d);
                    let col = pack(va.color);
                    if va.uv == white && d.uv == white {
                        let (rx0, ry0) = (x0.round() as i32, y0.round() as i32);
                        let (rx1, ry1) = (x1.round() as i32, y1.round() as i32);
                        let h = mix(mix(1, (rx0 as u64) << 32 ^ ry0 as u32 as u64), col as u64);
                        let h = mix(h, (rx1 as u64) << 32 ^ ry1 as u32 as u64);
                        self.push([rx0, ry0, rx1, ry1], clip, h, Shape::Fill { c: col });
                    } else {
                        let (w, h) = (x1 - x0, y1 - y0);
                        let uv = [va.uv.x, va.uv.y, d.uv.x, d.uv.y];
                        let mut hh = mix(2, (x0.to_bits() as u64) << 32 | y0.to_bits() as u64);
                        hh = mix(hh, (w.to_bits() as u64) << 32 | h.to_bits() as u64);
                        hh = mix(hh, (uv[0].to_bits() as u64) << 32 | uv[1].to_bits() as u64);
                        hh = mix(hh, (uv[2].to_bits() as u64) << 32 | uv[3].to_bits() as u64);
                        hh = mix(mix(hh, col as u64), version);
                        let bb = [x0.round() as i32, y0.round() as i32, x1.round() as i32, y1.round() as i32];
                        self.push(bb, clip, hh, Shape::Blit { tex, c: col, x: x0, y: y0, w, h, uv });
                    }
                    continue;
                }
            }
            i += 3;
            let mut p = [a, b, c].map(|k| {
                let v = &vs[k];
                let (x, y) = px(v);
                Vtx { x: fx(x), y: fx(y), u: v.uv.x, v: v.uv.y, c: pack(v.color) }
            });
            let area = (p[1].x - p[0].x) as i64 * (p[2].y - p[0].y) as i64
                - (p[1].y - p[0].y) as i64 * (p[2].x - p[0].x) as i64;
            if area == 0 || (p[0].c | p[1].c | p[2].c) == 0 {
                continue;
            }
            if area < 0 {
                p.swap(1, 2);
            }
            let (minx, maxx) = (p.iter().map(|v| v.x).min().unwrap(), p.iter().map(|v| v.x).max().unwrap());
            let (miny, maxy) = (p.iter().map(|v| v.y).min().unwrap(), p.iter().map(|v| v.y).max().unwrap());
            let bb = [minx >> 8, miny >> 8, (maxx + 255) >> 8, (maxy + 255) >> 8];
            let untextured = [a, b, c].iter().all(|k| vs[*k].uv == white);
            let mut h = 3;
            for v in &p {
                h = mix(mix(h, (v.x as u64) << 32 ^ v.y as u32 as u64), v.c as u64);
            }
            let shape = if untextured && p[0].c == p[1].c && p[1].c == p[2].c {
                Shape::Flat { p: p.map(|v| (v.x, v.y)), c: p[0].c }
            } else {
                if !untextured {
                    for v in &p {
                        h = mix(h, (v.u.to_bits() as u64) << 32 | v.v.to_bits() as u64);
                    }
                    h = mix(h, version);
                }
                Shape::Tri { p, tex: (!untextured).then_some(tex) }
            };
            self.push(bb, clip, h, shape);
        }
    }

    fn push(&mut self, bb: [i32; 4], clip: [i32; 4], hash: u64, shape: Shape) {
        let bb = [bb[0].max(clip[0]), bb[1].max(clip[1]), bb[2].min(clip[2]), bb[3].min(clip[3])];
        if bb[0] >= bb[2] || bb[1] >= bb[3] {
            return;
        }
        // The clipped bounds are part of what ends up on screen.
        let hash = mix(hash, (bb[0] as u64) << 48 ^ (bb[1] as u64) << 32 ^ (bb[2] as u64) << 16 ^ bb[3] as u64);
        let id = self.items.len() as u32;
        let erase = matches!(shape, Shape::Erase);
        let opaque = erase || matches!(shape, Shape::Fill { c } if c >> 24 == 255);
        for ty in bb[1] / TILE..=(bb[3] - 1) / TILE {
            for tx in bb[0] / TILE..=(bb[2] - 1) / TILE {
                let t = (ty * self.cols + tx) as usize;
                let covers = opaque
                    && bb[0] <= tx * TILE
                    && bb[1] <= ty * TILE
                    && bb[2] >= ((tx + 1) * TILE).min(self.size.0)
                    && bb[3] >= ((ty + 1) * TILE).min(self.size.1);
                if covers {
                    // Nothing below an opaque rectangle is visible.
                    self.bins[t].clear();
                    self.hashes[t] = 0x9e37_79b9_7f4a_7c15;
                    if erase {
                        continue; // tiles start empty
                    }
                }
                self.bins[t].push(id);
                self.hashes[t] = mix(self.hashes[t], hash);
            }
        }
        self.items.push(Item { bb, shape });
    }

    /// Draws every tile that differs from what `have` says is in `buf`, and updates `have`.
    pub fn paint(&self, buf: &mut [u32], have: &mut Vec<u64>) -> usize {
        let n = self.hashes.len();
        if have.len() != n {
            have.clear();
            have.resize(n, 0);
        }
        let dirty: Vec<bool> = (0..n).map(|i| have[i] != self.hashes[i]).collect();
        let count = dirty.iter().filter(|d| **d).count();
        if count == 0 {
            return 0;
        }
        have.copy_from_slice(&self.hashes);
        let (w, cols) = (self.size.0 as usize, self.cols as usize);
        let threads = if count < 40 { 1 } else { std::thread::available_parallelism().map_or(2, |p| p.get()).clamp(1, 4) };
        let rows: Vec<(usize, &mut [u32])> = buf[..w * self.size.1 as usize]
            .chunks_mut(w * TILE as usize)
            .enumerate()
            .filter(|(r, _)| dirty[r * cols..(r + 1) * cols].iter().any(|d| *d))
            .collect();
        if threads == 1 {
            for (r, band) in rows {
                self.paint_row(r, band, &dirty[r * cols..(r + 1) * cols]);
            }
        } else {
            let queue = std::sync::Mutex::new(rows.into_iter());
            std::thread::scope(|s| {
                let work = || loop {
                    let Some((r, band)) = queue.lock().unwrap().next() else { break };
                    self.paint_row(r, band, &dirty[r * cols..(r + 1) * cols]);
                };
                for _ in 1..threads {
                    s.spawn(work);
                }
                work();
            });
        }
        count
    }

    /// Tiles that differ between two states, merged into horizontal runs.
    pub fn damage(&self, shown: &[u64]) -> Damage {
        let mut rects = Vec::new();
        for r in 0..self.rows {
            let mut start = None;
            for c in 0..=self.cols {
                let i = (r * self.cols + c) as usize;
                let dirty = c < self.cols && shown.get(i).is_none_or(|h| *h != self.hashes[i]);
                match (dirty, start) {
                    (true, None) => start = Some(c),
                    (false, Some(s)) => {
                        let x1 = (c * TILE).min(self.size.0);
                        let y1 = ((r + 1) * TILE).min(self.size.1);
                        rects.push([s * TILE, r * TILE, x1 - s * TILE, y1 - r * TILE]);
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        Damage { rects }
    }

    pub fn hashes(&self) -> &[u64] {
        &self.hashes
    }

    fn paint_row(&self, r: usize, band: &mut [u32], dirty: &[bool]) {
        let w = self.size.0;
        let y0 = r as i32 * TILE;
        let y1 = (y0 + TILE).min(self.size.1);
        for (c, _) in dirty.iter().enumerate().filter(|(_, d)| **d) {
            let x0 = c as i32 * TILE;
            let x1 = (x0 + TILE).min(w);
            for y in 0..(y1 - y0) {
                band[(y * w + x0) as usize..(y * w + x1) as usize].fill(0);
            }
            let tile = [x0, y0, x1, y1];
            for id in &self.bins[r * self.cols as usize + c] {
                self.paint_item(&self.items[*id as usize], band, w, y0, tile);
            }
        }
    }

    fn paint_item(&self, it: &Item, band: &mut [u32], stride: i32, band_y: i32, tile: [i32; 4]) {
        let x0 = it.bb[0].max(tile[0]);
        let y0 = it.bb[1].max(tile[1]);
        let x1 = it.bb[2].min(tile[2]);
        let y1 = it.bb[3].min(tile[3]);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let row = |y: i32| ((y - band_y) * stride) as usize;
        match &it.shape {
            Shape::Erase => {
                for y in y0..y1 {
                    band[row(y) + x0 as usize..row(y) + x1 as usize].fill(0);
                }
            }
            Shape::Fill { c } => {
                for y in y0..y1 {
                    span(&mut band[row(y) + x0 as usize..row(y) + x1 as usize], *c);
                }
            }
            Shape::Blit { tex, c, x, y, w, h, uv } => {
                let Some(t) = self.textures.get(&self.tex_ids[*tex as usize]) else { return };
                let (tw, th) = (t.w as f32, t.h as f32);
                let sx = (uv[2] - uv[0]) * tw / w;
                let sy = (uv[3] - uv[1]) * th / h;
                // Text and images that were prepared at their final size map one texel to one pixel.
                if (sx - 1.0).abs() < 0.01 && (sy - 1.0).abs() < 0.01 {
                    let ox = (uv[0] * tw).round() as i32 - x.round() as i32;
                    let oy = (uv[1] * th).round() as i32 - y.round() as i32;
                    let (x0, x1) = (x0.max(-ox), x1.min(t.w - ox));
                    if x0 >= x1 {
                        return;
                    }
                    for yy in y0.max(-oy)..y1.min(t.h - oy) {
                        let src = ((yy + oy) * t.w + ox) as isize;
                        let s = &t.px[(src + x0 as isize) as usize..(src + x1 as isize) as usize];
                        let d = &mut band[row(yy) + x0 as usize..row(yy) + x1 as usize];
                        blit(d, s, *c);
                    }
                } else {
                    for yy in y0..y1 {
                        let v = uv[1] * th + (yy as f32 + 0.5 - y) * sy;
                        let d = &mut band[row(yy) + x0 as usize..row(yy) + x1 as usize];
                        for (k, o) in d.iter_mut().enumerate() {
                            let u = uv[0] * tw + ((x0 + k as i32) as f32 + 0.5 - x) * sx;
                            let p = modulate(sample(t, u, v), *c);
                            if p != 0 {
                                *o = over(*o, p);
                            }
                        }
                    }
                }
            }
            Shape::Flat { p, c } => {
                let e = Edges::new(*p);
                for y in y0..y1 {
                    if let Some((a, b)) = e.span(y, x0, x1) {
                        span(&mut band[row(y) + a as usize..row(y) + b as usize], *c);
                    }
                }
            }
            Shape::Tri { p, tex } => {
                let e = Edges::new([(p[0].x, p[0].y), (p[1].x, p[1].y), (p[2].x, p[2].y)]);
                let t = tex.and_then(|t| self.textures.get(&self.tex_ids[t as usize]));
                let g = Gradient::new(p);
                for y in y0..y1 {
                    let Some((a, b)) = e.span(y, x0, x1) else { continue };
                    let d = &mut band[row(y) + a as usize..row(y) + b as usize];
                    g.row(d, a, y, t);
                }
            }
        }
    }
}

#[inline]
fn span(d: &mut [u32], c: Px) {
    match c >> 24 {
        255 => d.fill(c),
        _ => d.iter_mut().for_each(|o| *o = over(*o, c)),
    }
}

#[inline]
fn blit(d: &mut [u32], s: &[u32], c: Px) {
    if c == 0xffff_ffff {
        for (o, p) in d.iter_mut().zip(s) {
            match p >> 24 {
                255 => *o = *p,
                0 if *p == 0 => {}
                _ => *o = over(*o, *p),
            }
        }
    } else {
        for (o, p) in d.iter_mut().zip(s) {
            if *p == 0 {
                continue;
            }
            // Glyph texels are white with coverage in every channel.
            let q = if *p == (*p >> 24) * 0x0101_0101 { scale(c, *p >> 24) } else { modulate(*p, c) };
            *o = over(*o, q);
        }
    }
}

/// Bilinear sample at texel coordinates.
fn sample(t: &Texture, u: f32, v: f32) -> Px {
    let (u, v) = (u - 0.5, v - 0.5);
    let (fu, fv) = (u.floor(), v.floor());
    let (au, av) = (((u - fu) * 256.0) as u32, ((v - fv) * 256.0) as u32);
    let at = |x: i32, y: i32| t.px[(y.clamp(0, t.h - 1) * t.w + x.clamp(0, t.w - 1)) as usize];
    let (x, y) = (fu as i32, fv as i32);
    let lerp = |a: Px, b: Px, f: u32| {
        let rb = ((a & 0x00ff_00ff) * (256 - f) + (b & 0x00ff_00ff) * f) >> 8 & 0x00ff_00ff;
        let ag = (((a >> 8) & 0x00ff_00ff) * (256 - f) + ((b >> 8) & 0x00ff_00ff) * f) & 0xff00_ff00;
        rb | ag
    };
    lerp(lerp(at(x, y), at(x + 1, y), au), lerp(at(x, y + 1), at(x + 1, y + 1), au), av)
}

/// Edge functions with the top-left rule, so triangles that share an edge never overlap.
struct Edges {
    /// For each edge: `a * x + b * y + c >= 0` is inside, at pixel centres.
    e: [(i64, i64, i64); 3],
}

impl Edges {
    fn new(p: [(i32, i32); 3]) -> Self {
        let edge = |(x0, y0): (i32, i32), (x1, y1): (i32, i32)| {
            let (dx, dy) = ((x1 - x0) as i64, (y1 - y0) as i64);
            // E(x, y) = dx * (y - y0) - dy * (x - x0)
            let top_left = dy < 0 || (dy == 0 && dx > 0);
            let c = -dx * y0 as i64 + dy * x0 as i64 - i64::from(!top_left);
            // Pixel centres are at 256 * n + 128.
            (-dy * 256, dx * 256, c + 128 * (dx - dy))
        };
        Edges { e: [edge(p[0], p[1]), edge(p[1], p[2]), edge(p[2], p[0])] }
    }

    /// First and one-past-last covered pixel in row `y`, inside `[x0, x1)`.
    #[inline]
    fn span(&self, y: i32, x0: i32, x1: i32) -> Option<(i32, i32)> {
        let (mut lo, mut hi) = (x0 as i64, x1 as i64);
        for (a, b, c) in self.e {
            let k = b * y as i64 + c;
            if a > 0 {
                lo = lo.max((-k).div_euclid(a) + i64::from((-k).rem_euclid(a) != 0));
            } else if a < 0 {
                hi = hi.min(k.div_euclid(-a) + 1);
            } else if k < 0 {
                return None;
            }
        }
        (lo < hi).then_some((lo as i32, hi as i32))
    }
}

/// Linear interpolation of colour and texture coordinates over a triangle.
struct Gradient {
    /// Value at pixel centre (0, 0), step in x, step in y; order b, g, r, a, u, v.
    v: [(f32, f32, f32); 6],
}

impl Gradient {
    fn new(p: &[Vtx; 3]) -> Self {
        let f = |q: &Vtx| (q.x as f64 / 256.0, q.y as f64 / 256.0);
        let ((x0, y0), (x1, y1), (x2, y2)) = (f(&p[0]), f(&p[1]), f(&p[2]));
        let det = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
        let plane = |a: f64, b: f64, c: f64| {
            let dx = ((b - a) * (y2 - y0) - (c - a) * (y1 - y0)) / det;
            let dy = ((c - a) * (x1 - x0) - (b - a) * (x2 - x0)) / det;
            let at0 = a + (0.5 - x0) * dx + (0.5 - y0) * dy;
            (at0 as f32, dx as f32, dy as f32)
        };
        let ch = |s: u32| {
            let g = |q: &Vtx| ((q.c >> s) & 255) as f64;
            plane(g(&p[0]), g(&p[1]), g(&p[2]))
        };
        let u = plane(p[0].u as f64, p[1].u as f64, p[2].u as f64);
        let v = plane(p[0].v as f64, p[1].v as f64, p[2].v as f64);
        Gradient { v: [ch(0), ch(8), ch(16), ch(24), u, v] }
    }

    fn row(&self, d: &mut [u32], x: i32, y: i32, t: Option<&Texture>) {
        let at = |k: usize| {
            let (o, dx, dy) = self.v[k];
            (o + x as f32 * dx + y as f32 * dy, dx)
        };
        let ((mut b, db), (mut g, dg), (mut r, dr), (mut a, da)) = (at(0), at(1), at(2), at(3));
        let ((mut u, du), (mut v, dv)) = (at(4), at(5));
        for o in d {
            // `as u8` saturates, which also absorbs rounding just outside the triangle.
            let mut c = ((a + 0.5) as u8 as u32) << 24
                | ((r + 0.5) as u8 as u32) << 16
                | ((g + 0.5) as u8 as u32) << 8
                | (b + 0.5) as u8 as u32;
            if let Some(t) = t {
                c = modulate(sample(t, u * t.w as f32, v * t.h as f32), c);
            }
            if c != 0 {
                *o = over(*o, c);
            }
            (b, g, r, a, u, v) = (b + db, g + dg, r + dr, a + da, u + du, v + dv);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, Rect, pos2, vec2};

    fn reference_over(dst: Px, src: Px) -> Px {
        let sa = src >> 24;
        let mut out = 0;
        for s in [0, 8, 16, 24] {
            let d = (dst >> s) & 255;
            let v = ((d * (255 - sa)) as f32 / 255.0).round() as u32 + ((src >> s) & 255);
            out |= v.min(255) << s;
        }
        out
    }

    #[test]
    fn blend_matches_reference() {
        let mut x = 0x1234_5678u32;
        let mut next = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        for _ in 0..200_000 {
            let (d, s) = (next(), next());
            assert_eq!(over(d, s), reference_over(d, s), "{d:08x} {s:08x}");
        }
        assert_eq!(over(0xff10_2030, 0xff00_00ff), 0xff00_00ff);
        assert_eq!(over(0xff10_2030, 0), 0xff10_2030);
    }

    fn render(prims: &[egui::ClippedPrimitive], w: i32, h: i32) -> Vec<u32> {
        let mut r = Renderer::default();
        let mut d = egui::TexturesDelta::default();
        let img = egui::ColorImage::filled([4, 4], Color32::WHITE);
        d.set.push((TextureId::default(), epaint::ImageDelta::full(img, Default::default())));
        r.update_textures(&d);
        r.prepare(prims, (w, h), 1.0, vec2(0.0, 0.0));
        let mut buf = vec![0xdead_beef; (w * h) as usize];
        r.paint(&mut buf, &mut Vec::new());
        buf
    }

    fn prim(mesh: epaint::Mesh, w: f32, h: f32) -> egui::ClippedPrimitive {
        egui::ClippedPrimitive {
            clip_rect: Rect::from_min_max(Pos2::ZERO, pos2(w, h)),
            primitive: epaint::Primitive::Mesh(mesh),
        }
    }

    /// A translucent polygon fan must cover each pixel exactly once: no seams, no double blending.
    #[test]
    fn fan_has_no_seams() {
        let mut m = epaint::Mesh::default();
        let c = Color32::from_rgba_premultiplied(60, 60, 60, 128);
        let n = 23;
        m.colored_vertex(pos2(80.3, 70.7), c);
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            m.colored_vertex(pos2(80.0 + 61.3 * a.cos(), 70.0 + 57.9 * a.sin()), c);
        }
        for k in 0..n {
            m.add_triangle(0, 1 + k, 1 + (k + 1) % n);
        }
        let buf = render(&[prim(m, 160.0, 140.0)], 160, 140);
        let want = pack(c);
        for (i, p) in buf.iter().enumerate() {
            assert!(*p == 0 || *p == want, "pixel {} {} is {p:08x}", i % 160, i / 160);
        }
        let covered = buf.iter().filter(|p| **p == want).count() as f32;
        let area = n as f32 / 2.0 * (std::f32::consts::TAU / n as f32).sin() * 61.3 * 57.9;
        assert!((covered - area).abs() < area * 0.02, "{covered} vs {area}");
    }

    #[test]
    fn only_changed_tiles_are_drawn() {
        let mut r = Renderer::default();
        let mut d = egui::TexturesDelta::default();
        let img = egui::ColorImage::filled([4, 4], Color32::WHITE);
        d.set.push((TextureId::default(), epaint::ImageDelta::full(img, Default::default())));
        r.update_textures(&d);
        let scene = |x: f32| {
            let mut m = epaint::Mesh::default();
            m.add_colored_rect(Rect::from_min_max(pos2(0.0, 0.0), pos2(640.0, 640.0)), Color32::from_black_alpha(100));
            m.add_colored_rect(Rect::from_min_size(pos2(x, 10.0), vec2(20.0, 20.0)), Color32::WHITE);
            [prim(m, 640.0, 640.0)]
        };
        let mut buf = vec![0; 640 * 640];
        let mut have = Vec::new();
        r.prepare(&scene(10.0), (640, 640), 1.0, vec2(0.0, 0.0));
        assert_eq!(r.paint(&mut buf, &mut have), 100);
        assert_eq!(r.paint(&mut buf, &mut have), 0);
        let shown = r.hashes().to_vec();
        r.prepare(&scene(100.0), (640, 640), 1.0, vec2(0.0, 0.0));
        assert_eq!(r.damage(&shown).rects, vec![[0, 0, 128, 64]]);
        assert_eq!(r.paint(&mut buf, &mut have), 2);
        assert_eq!(buf[15 * 640 + 15], pack(Color32::from_black_alpha(100)));
        assert_eq!(buf[15 * 640 + 105], 0xffff_ffff);
    }
}
