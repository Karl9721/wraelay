//! Wayland client: one layer-shell surface backed by shared memory, plus input and clipboard.
//!
//! Everything here speaks the wire protocol directly (no libwayland), which is what allows the
//! program to be one static file. The surface lives on the `overlay` layer: that is the only
//! layer niri draws above a fullscreen game.

use crate::raster::Renderer;
use egui::{Pos2, Rect, Vec2, pos2, vec2};
use kbvm::{Components, GroupIndex, Keycode, Keysym, ModifierMask, lookup::LookupTable, syms, xkb};
use rustix::{fd::OwnedFd, fs, mm, pipe};
use std::{
    io::{Read, Write},
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
        wl_data_source, wl_keyboard, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool,
        wl_surface,
    },
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{self, Shape, WpCursorShapeDeviceV1},
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

/// Input for the user interface, in logical pixels.
#[derive(Debug)]
pub enum Event {
    /// The surface has a new size or scale.
    Configured,
    /// The compositor took the surface away (for example the monitor was unplugged).
    Closed,
    Pointer(Pos2),
    PointerGone,
    Button(egui::PointerButton, bool),
    Scroll { delta: Vec2, lines: bool },
    Key { key: egui::Key, pressed: bool, repeat: bool },
    Text(String),
    Mods(egui::Modifiers),
    Focus(bool),
    /// The clipboard changed; its content can be requested with `read_clipboard`.
    ClipboardChanged,
}

const TEXT_MIMES: [&str; 5] =
    ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "TEXT", "STRING"];

pub struct Shell {
    conn: Connection,
    qh: QueueHandle<Shell>,
    compositor: wl_compositor::WlCompositor,
    shm: wl_shm::WlShm,
    layer_shell: ZwlrLayerShellV1,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    cursor_shapes: Option<WpCursorShapeManagerV1>,
    clipboard: Option<wl_data_device_manager::WlDataDeviceManager>,

    _seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    cursor_device: Option<WpCursorShapeDeviceV1>,
    data_device: Option<wl_data_device::WlDataDevice>,

    keymap: Option<LookupTable>,
    compose: Option<(xkb::compose::ComposeTable, xkb::compose::State)>,
    mods: Components,
    repeat_rate: Option<(Duration, Duration)>,
    repeating: Option<(u32, Instant)>,
    /// Keys that went down while the overlay had the keyboard and are not up yet.
    held: Vec<u32>,
    serial: u32,
    enter_serial: u32,
    pointer_here: bool,
    cursor: Option<egui::CursorIcon>,
    scroll: Scroll,

    offer: Option<(wl_data_offer::WlDataOffer, Vec<String>)>,
    own_text: Option<(wl_data_source::WlDataSource, Arc<str>)>,

    pub surface: Option<Surface>,
    pub events: Vec<Event>,
}

#[derive(Default)]
struct Scroll {
    px: Vec2,
    v120: Vec2,
    continuous: bool,
}

pub struct Surface {
    wl: wl_surface::WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    /// Logical size given by the compositor.
    pub size: (u32, u32),
    /// Scale in 1/120 steps.
    scale120: u32,
    configured: bool,
    frame_pending: bool,
    buffers: Vec<Buffer>,
    /// Tile hashes of the frame that is on screen.
    shown: Vec<u64>,
    buffer_size: (i32, i32),
    keyboard: bool,
    input: Vec<(bool, Rect)>,
}

struct Buffer {
    wl: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    map: *mut u32,
    len: usize,
    busy: Arc<AtomicBool>,
    have: Vec<u64>,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.wl.destroy();
        self.pool.destroy();
        // SAFETY: `map` is a live mapping of `len` pixels that only this buffer uses.
        unsafe { mm::munmap(self.map.cast(), self.len * 4).ok() };
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        if let Some(v) = &self.viewport {
            v.destroy();
        }
        if let Some(f) = &self.fractional {
            f.destroy();
        }
        self.layer.destroy();
        self.wl.destroy();
    }
}

/// Where a surface goes and how it behaves.
pub enum Placement {
    /// Covers the whole output and takes the keyboard.
    Full,
    /// Shows only `rect` (logical pixels) and lets all input through to the game.
    Pinned(Rect),
}

/// Names of the protocols that the compositor supports.
pub fn protocols() -> Result<Vec<String>, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland compositor: {e}"))?;
    let (globals, _queue) = registry_queue_init::<Shell>(&conn).map_err(|e| e.to_string())?;
    Ok(globals.contents().with_list(|l| l.iter().map(|g| g.interface.clone()).collect()))
}

impl Shell {
    pub fn connect() -> Result<(Shell, EventQueue<Shell>), String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no Wayland compositor: {e}"))?;
        let (globals, mut queue) = registry_queue_init::<Shell>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let need = |what: &str| format!("the compositor does not support {what}");
        let seat: Option<wl_seat::WlSeat> = globals.bind(&qh, 1..=8, ()).ok();
        let mut shell = Shell {
            compositor: globals.bind(&qh, 4..=6, ()).map_err(|_| need("wl_compositor 4"))?,
            shm: globals.bind(&qh, 1..=1, ()).map_err(|_| need("wl_shm"))?,
            layer_shell: globals.bind(&qh, 1..=4, ()).map_err(|_| need("wlr-layer-shell"))?,
            viewporter: globals.bind(&qh, 1..=1, ()).ok(),
            fractional: globals.bind(&qh, 1..=1, ()).ok(),
            cursor_shapes: globals.bind(&qh, 1..=1, ()).ok(),
            clipboard: globals.bind(&qh, 1..=3, ()).ok(),
            data_device: None,
            _seat: seat.clone(),
            keyboard: None,
            pointer: None,
            cursor_device: None,
            keymap: None,
            compose: load_compose(),
            mods: Components::default(),
            repeat_rate: Some((Duration::from_millis(400), Duration::from_millis(33))),
            repeating: None,
            held: Vec::new(),
            serial: 0,
            enter_serial: 0,
            pointer_here: false,
            cursor: None,
            scroll: Scroll::default(),
            offer: None,
            own_text: None,
            surface: None,
            events: Vec::new(),
            conn,
            qh,
        };
        if let (Some(m), Some(s)) = (&shell.clipboard, &seat) {
            shell.data_device = Some(m.get_data_device(s, &shell.qh, ()));
        }
        queue.roundtrip(&mut shell).map_err(|e| e.to_string())?;
        Ok((shell, queue))
    }

    /// Creates the surface. A previous one disappears only after the new one is complete, so
    /// switching between placements does not flicker.
    pub fn open(&mut self, place: &Placement) -> Option<Surface> {
        let wl = self.compositor.create_surface(&self.qh, ());
        let layer = self.layer_shell.get_layer_surface(
            &wl,
            None, // the output that has the focus
            Layer::Overlay,
            "wraelay".into(),
            &self.qh,
            (),
        );
        match place {
            Placement::Full => {
                layer.set_size(0, 0);
                layer.set_anchor(Anchor::all());
                layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            }
            Placement::Pinned(r) => {
                layer.set_size(r.width() as u32, r.height() as u32);
                layer.set_anchor(Anchor::Top | Anchor::Left);
                layer.set_margin(r.min.y as i32, 0, 0, r.min.x as i32);
                layer.set_keyboard_interactivity(KeyboardInteractivity::None);
                let empty = self.compositor.create_region(&self.qh, ());
                wl.set_input_region(Some(&empty));
                empty.destroy();
            }
        }
        // Ignore the space that panels reserve: cover them too.
        layer.set_exclusive_zone(-1);
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&wl, &self.qh, ()));
        let fractional = match (&viewport, &self.fractional) {
            (Some(_), Some(f)) => Some(f.get_fractional_scale(&wl, &self.qh, ())),
            _ => None,
        };
        wl.commit();
        self.cursor = None;
        self.surface.replace(Surface {
            wl,
            layer,
            viewport,
            fractional,
            size: (0, 0),
            scale120: 120,
            configured: false,
            frame_pending: false,
            buffers: Vec::new(),
            shown: Vec::new(),
            buffer_size: (0, 0),
            keyboard: matches!(place, Placement::Full),
            input: Vec::new(),
        })
    }

    pub fn close(&mut self) {
        self.surface = None;
        self.repeating = None;
        self.held.clear();
        self.pointer_here = false;
    }

    /// Takes or gives up the keyboard (an embedded program gets it while it is in use).
    /// Takes effect with the next commit, which this does itself.
    pub fn set_keyboard(&mut self, on: bool) {
        if let Some(s) = self.surface.as_mut().filter(|s| s.keyboard != on) {
            s.keyboard = on;
            let k = if on { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None };
            s.layer.set_keyboard_interactivity(k);
            s.wl.commit();
        }
    }

    /// Where the overlay takes input. Starts with everything; then, from back to front, `false`
    /// cuts a rectangle out (an embedded program is there) and `true` takes it back.
    pub fn set_input(&mut self, areas: &[(bool, Rect)]) {
        let Some(s) = self.surface.as_mut().filter(|s| s.input != areas) else { return };
        s.input = areas.to_vec();
        let region = self.compositor.create_region(&self.qh, ());
        region.add(0, 0, i32::MAX, i32::MAX);
        for (ours, r) in areas {
            let (a, b) = (r.min.round(), r.max.round());
            let [x, y, w, h] = [a.x, a.y, b.x - a.x, b.y - a.y].map(|v| v as i32);
            if *ours {
                region.add(x, y, w, h);
            } else {
                region.subtract(x, y, w, h);
            }
        }
        s.wl.set_input_region(Some(&region));
        region.destroy();
        s.wl.commit();
    }

    pub fn flush(&self) {
        self.conn.flush().ok();
    }

    pub fn set_cursor(&mut self, icon: egui::CursorIcon) {
        use egui::CursorIcon as C;
        if self.cursor == Some(icon) || !self.pointer_here {
            return;
        }
        self.cursor = Some(icon);
        let shape = match icon {
            C::PointingHand => Shape::Pointer,
            C::Text => Shape::Text,
            C::Grab => Shape::Grab,
            C::Grabbing => Shape::Grabbing,
            C::Move | C::AllScroll => Shape::AllScroll,
            C::ResizeHorizontal | C::ResizeColumn => Shape::EwResize,
            C::ResizeVertical | C::ResizeRow => Shape::NsResize,
            C::ResizeEast => Shape::EResize,
            C::ResizeWest => Shape::WResize,
            C::ResizeNorth => Shape::NResize,
            C::ResizeSouth => Shape::SResize,
            C::ResizeNeSw | C::ResizeNorthEast | C::ResizeSouthWest => Shape::NeswResize,
            C::ResizeNwSe | C::ResizeNorthWest | C::ResizeSouthEast => Shape::NwseResize,
            C::NotAllowed | C::NoDrop => Shape::NotAllowed,
            C::Crosshair => Shape::Crosshair,
            C::Help => Shape::Help,
            C::Progress => Shape::Progress,
            C::Wait => Shape::Wait,
            _ => Shape::Default,
        };
        if let Some(d) = &self.cursor_device {
            d.set_shape(self.enter_serial, shape);
        }
    }

    /// The text in the clipboard came from the overlay and is gone when it ends.
    pub fn has_copied(&self) -> bool {
        self.own_text.is_some()
    }

    pub fn copy(&mut self, text: String) {
        let (Some(m), Some(d)) = (&self.clipboard, &self.data_device) else { return };
        let text: Arc<str> = text.into();
        let src = m.create_data_source(&self.qh, text.clone());
        for mime in TEXT_MIMES {
            src.offer(mime.into());
        }
        d.set_selection(Some(&src), self.serial);
        self.own_text = Some((src, text));
    }

    /// Reads the clipboard on another thread and hands the text to `done`.
    pub fn read_clipboard(&self, done: impl FnOnce(String) + Send + 'static) {
        if let Some((_, t)) = &self.own_text {
            return done(t.to_string());
        }
        let Some((offer, mimes)) = &self.offer else { return };
        let Some(mime) = TEXT_MIMES.iter().find(|m| mimes.iter().any(|x| x == *m)) else { return };
        let Ok((r, w)) = pipe::pipe_with(pipe::PipeFlags::CLOEXEC) else { return };
        offer.receive(mime.to_string(), w.as_fd());
        drop(w);
        self.conn.flush().ok();
        std::thread::spawn(move || {
            if let Some(text) = read_with_timeout(r, Duration::from_secs(2)) {
                done(text);
            }
        });
    }

    /// True when a new frame may be drawn now.
    pub fn ready(&self) -> bool {
        self.surface.as_ref().is_some_and(|s| s.configured && !s.frame_pending)
    }

    pub fn scale(&self) -> f32 {
        self.surface.as_ref().map_or(1.0, |s| s.scale120 as f32 / 120.0)
    }

    /// Size of the next frame in buffer pixels.
    pub fn buffer_size(&self) -> (i32, i32) {
        self.surface.as_ref().map_or((1, 1), |s| {
            let f = |v: u32| ((v as u64 * s.scale120 as u64 + 60) / 120).max(1) as i32;
            (f(s.size.0), f(s.size.1))
        })
    }

    /// Draws what changed and shows it. The renderer must have been prepared for `buffer_size`.
    pub fn present(&mut self, r: &Renderer) -> Result<(), String> {
        let size = self.buffer_size();
        let Some(s) = &mut self.surface else { return Ok(()) };
        if s.buffer_size != size {
            s.buffers.clear();
            s.shown.clear();
            s.buffer_size = size;
        }
        let damage = r.damage(&s.shown);
        if damage.rects.is_empty() {
            return Ok(());
        }
        let buf = match s.buffers.iter_mut().position(|b| !b.busy.load(Relaxed)) {
            Some(i) => &mut s.buffers[i],
            None => {
                s.buffers.push(new_buffer(&self.shm, &self.qh, size)?);
                s.buffers.last_mut().unwrap()
            }
        };
        // SAFETY: the mapping is `len` pixels long and the compositor has released it.
        let px = unsafe { std::slice::from_raw_parts_mut(buf.map, buf.len) };
        r.paint(px, &mut buf.have);
        buf.busy.store(true, Relaxed);
        s.wl.attach(Some(&buf.wl), 0, 0);
        for [x, y, w, h] in &damage.rects {
            s.wl.damage_buffer(*x, *y, *w, *h);
        }
        if let Some(v) = &s.viewport {
            v.set_destination(s.size.0 as i32, s.size.1 as i32);
        } else {
            s.wl.set_buffer_scale((s.scale120 / 120).max(1) as i32);
        }
        s.wl.frame(&self.qh, ());
        s.frame_pending = true;
        s.wl.commit();
        s.shown.clear();
        s.shown.extend_from_slice(r.hashes());
        // One buffer on screen and one to draw into is enough; drop extras after a busy moment.
        if s.buffers.len() > 2 {
            let mut idle = 0;
            s.buffers.retain(|b| {
                idle += usize::from(!b.busy.load(Relaxed));
                b.busy.load(Relaxed) || idle < 2
            });
        }
        Ok(())
    }

    pub fn keys_held(&self) -> bool {
        !self.held.is_empty()
    }

    pub fn stop_repeat(&mut self) {
        self.repeating = None;
    }

    /// Time until the held key should repeat.
    pub fn repeat_in(&self) -> Option<Duration> {
        self.repeating.map(|(_, t)| t.saturating_duration_since(Instant::now()))
    }

    pub fn tick_repeat(&mut self) {
        let Some((key, at)) = self.repeating else { return };
        let Some((_, every)) = self.repeat_rate else { return };
        if Instant::now() >= at {
            self.key(key, true, true);
            self.repeating = Some((key, Instant::now() + every));
        }
    }

    fn egui_mods(&self) -> egui::Modifiers {
        let m = self.mods.mods;
        let ctrl = m.contains(ModifierMask::CONTROL);
        egui::Modifiers {
            alt: m.contains(ModifierMask::ALT),
            ctrl,
            shift: m.contains(ModifierMask::SHIFT),
            mac_cmd: false,
            command: ctrl,
        }
    }

    fn key(&mut self, code: u32, pressed: bool, repeat: bool) {
        let Some(map) = &self.keymap else { return };
        let keycode = Keycode::from_evdev(code);
        let m = self.mods.mods;
        let mut syms: Vec<(Keysym, Option<char>)> = map
            .lookup(self.mods.group, m, keycode)
            .into_iter()
            .map(|p| (p.keysym(), p.char()))
            .collect();
        // Shortcuts use the first layout when the active one has no Latin letters.
        let latin = |syms: &[(Keysym, Option<char>)]| syms.iter().find_map(|(s, _)| key_of(*s));
        let key = latin(&syms).or_else(|| {
            let first: Vec<_> = map
                .lookup(GroupIndex::ZERO, ModifierMask::NONE, keycode)
                .into_iter()
                .map(|p| (p.keysym(), None))
                .collect();
            latin(&first)
        });
        if let Some(key) = key {
            self.events.push(Event::Key { key, pressed, repeat });
        }
        let shortcut = m.contains(ModifierMask::CONTROL)
            || m.contains(ModifierMask::ALT)
            || m.contains(ModifierMask::SUPER);
        if !pressed || shortcut {
            return;
        }
        if let Some((table, state)) = &mut self.compose {
            use xkb::compose::FeedResult;
            let mut out = Vec::new();
            for (s, c) in syms.drain(..) {
                match table.feed(state, s) {
                    None => out.push((s, c)),
                    Some(FeedResult::Composed { string, keysym }) => match (string, keysym) {
                        (Some(t), _) => out.extend(t.chars().map(|c| (s, Some(c)))),
                        (None, Some(k)) => out.push((k, k.char())),
                        _ => {}
                    },
                    Some(_) => {}
                }
            }
            syms = out;
        }
        let text: String = syms.iter().filter_map(|(_, c)| *c).filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            self.events.push(Event::Text(text));
        }
    }
}

fn load_compose() -> Option<(xkb::compose::ComposeTable, xkb::compose::State)> {
    let ctx = xkb::Context::default();
    let table = ctx.compose_table_builder().build(&mut Vec::new())?;
    let state = table.create_state();
    Some((table, state))
}

fn read_with_timeout(fd: OwnedFd, limit: Duration) -> Option<String> {
    let end = Instant::now() + limit;
    let mut file = std::fs::File::from(fd);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let left = end.checked_duration_since(Instant::now())?;
        if !crate::sys::wait_readable(file.as_fd(), left) {
            return None;
        }
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(_) => return None,
        }
        // Nobody copies a megabyte of text on purpose into a game overlay.
        if out.len() > 1 << 20 {
            break;
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn new_buffer(shm: &wl_shm::WlShm, qh: &QueueHandle<Shell>, (w, h): (i32, i32)) -> Result<Buffer, String> {
    let len = (w * h) as usize;
    let fail = |e: rustix::io::Errno| format!("cannot allocate {} KiB of shared memory: {e}", len * 4 / 1024);
    let fd = fs::memfd_create("wraelay", fs::MemfdFlags::CLOEXEC).map_err(fail)?;
    fs::ftruncate(&fd, len as u64 * 4).map_err(fail)?;
    // SAFETY: a fresh mapping of a file that was just sized to exactly this length.
    let map = unsafe {
        mm::mmap(
            std::ptr::null_mut(),
            len * 4,
            mm::ProtFlags::READ | mm::ProtFlags::WRITE,
            mm::MapFlags::SHARED,
            &fd,
            0,
        )
    }
    .map_err(fail)?;
    let pool = shm.create_pool(fd.as_fd(), len as i32 * 4, qh, ());
    let busy = Arc::new(AtomicBool::new(false));
    let wl = pool.create_buffer(0, w, h, w * 4, wl_shm::Format::Argb8888, qh, busy.clone());
    Ok(Buffer { wl, pool, map: map.cast(), len, busy, have: Vec::new() })
}

fn key_of(s: Keysym) -> Option<egui::Key> {
    use egui::Key as K;
    Some(match s {
        syms::Return | syms::KP_Enter => K::Enter,
        syms::BackSpace => K::Backspace,
        syms::Tab | syms::ISO_Left_Tab => K::Tab,
        syms::Escape => K::Escape,
        syms::space => K::Space,
        syms::Delete | syms::KP_Delete => K::Delete,
        syms::Insert | syms::KP_Insert => K::Insert,
        syms::Home | syms::KP_Home => K::Home,
        syms::End | syms::KP_End => K::End,
        syms::Page_Up | syms::KP_Page_Up => K::PageUp,
        syms::Page_Down | syms::KP_Page_Down => K::PageDown,
        syms::Left | syms::KP_Left => K::ArrowLeft,
        syms::Right | syms::KP_Right => K::ArrowRight,
        syms::Up | syms::KP_Up => K::ArrowUp,
        syms::Down | syms::KP_Down => K::ArrowDown,
        _ => {
            if let Some(n) = s.name().and_then(|n| n.strip_prefix('F'))
                && n.parse::<u8>().is_ok()
            {
                return K::from_name(&format!("F{n}"));
            }
            let c = s.char()?.to_ascii_uppercase();
            return if c.is_ascii_graphic() { K::from_name(&c.to_string()) } else { None };
        }
    })
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Shell {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Shell {
    fn event(
        st: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        ev: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(s) = st.surface.as_mut().filter(|s| s.layer == *layer) else { return };
        match ev {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer.ack_configure(serial);
                s.size = (width.max(1), height.max(1));
                s.configured = true;
                st.events.push(Event::Configured);
            }
            zwlr_layer_surface_v1::Event::Closed => st.events.push(Event::Closed),
            _ => {}
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for Shell {
    fn event(
        st: &mut Self,
        obj: &WpFractionalScaleV1,
        ev: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = ev
            && let Some(s) = st.surface.as_mut().filter(|s| s.fractional.as_ref() == Some(obj))
            && s.scale120 != scale
        {
            s.scale120 = scale.max(1);
            st.events.push(Event::Configured);
        }
    }
}

impl Dispatch<wl_surface::WlSurface, ()> for Shell {
    fn event(
        st: &mut Self,
        obj: &wl_surface::WlSurface,
        ev: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::PreferredBufferScale { factor } = ev
            && let Some(s) = st.surface.as_mut().filter(|s| s.wl == *obj && s.fractional.is_none())
            && s.scale120 != factor as u32 * 120
        {
            s.scale120 = factor.max(1) as u32 * 120;
            st.events.push(Event::Configured);
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Shell {
    fn event(
        st: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(s) = &mut st.surface {
            s.frame_pending = false;
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for Shell {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        ev: wl_buffer::Event,
        busy: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = ev {
            busy.store(false, Relaxed);
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Shell {
    fn event(
        st: &mut Self,
        seat: &wl_seat::WlSeat,
        ev: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(caps) } = ev else { return };
        if caps.contains(wl_seat::Capability::Keyboard) {
            st.keyboard.get_or_insert_with(|| seat.get_keyboard(qh, ()));
        } else {
            st.keyboard = None;
        }
        if caps.contains(wl_seat::Capability::Pointer) {
            let p = st.pointer.get_or_insert_with(|| seat.get_pointer(qh, ()));
            if let Some(c) = &st.cursor_shapes {
                st.cursor_device.get_or_insert_with(|| c.get_pointer(p, qh, ()));
            }
        } else {
            st.pointer = None;
            st.cursor_device = None;
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Shell {
    fn event(
        st: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        ev: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_keyboard::Event as E;
        match ev {
            E::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } => {
                st.keymap = load_keymap(fd, size as usize);
                if st.keymap.is_none() {
                    eprintln!("wraelay: the keyboard layout could not be read, typing will not work");
                }
            }
            E::Enter { surface, .. } => {
                st.held.clear();
                if st.surface.as_ref().is_some_and(|s| s.wl == surface) {
                    st.events.push(Event::Focus(true));
                }
            }
            E::Leave { .. } => {
                st.repeating = None;
                st.held.clear();
                st.events.push(Event::Focus(false));
            }
            E::Key { serial, key, state: WEnum::Value(state), .. } => {
                st.serial = serial;
                let pressed = state == wl_keyboard::KeyState::Pressed;
                st.held.retain(|k| *k != key);
                if pressed {
                    st.held.push(key);
                    let repeats = st.keymap.as_ref().is_some_and(|m| m.repeats(Keycode::from_evdev(key)));
                    st.repeating = match st.repeat_rate {
                        Some((delay, _)) if repeats => Some((key, Instant::now() + delay)),
                        _ => None,
                    };
                } else if st.repeating.is_some_and(|(k, _)| k == key) {
                    st.repeating = None;
                }
                st.key(key, pressed, false);
            }
            E::Modifiers { mods_depressed, mods_latched, mods_locked, group, .. } => {
                st.mods.mods_pressed = ModifierMask(mods_depressed);
                st.mods.mods_latched = ModifierMask(mods_latched);
                st.mods.mods_locked = ModifierMask(mods_locked);
                st.mods.group_locked = GroupIndex(group);
                st.mods.update_effective();
                let m = st.egui_mods();
                st.events.push(Event::Mods(m));
            }
            E::RepeatInfo { rate, delay } => {
                st.repeat_rate = (rate > 0).then(|| {
                    (Duration::from_millis(delay.max(0) as u64), Duration::from_micros(1_000_000 / rate as u64))
                });
            }
            _ => {}
        }
    }
}

fn load_keymap(fd: OwnedFd, size: usize) -> Option<LookupTable> {
    // SAFETY: private read-only mapping; the compositor guarantees `size` bytes.
    let map = unsafe {
        mm::mmap(std::ptr::null_mut(), size, mm::ProtFlags::READ, mm::MapFlags::PRIVATE, &fd, 0)
    }
    .ok()?;
    // SAFETY: `map` is valid for `size` bytes until `munmap` below.
    let bytes = unsafe { std::slice::from_raw_parts(map as *const u8, size) };
    let text = bytes.split(|b| *b == 0).next().unwrap_or_default().to_vec();
    unsafe { mm::munmap(map, size).ok() };
    let keymap = xkb::Context::default()
        .keymap_from_bytes(&mut Vec::new(), None, &text)
        .ok()?;
    Some(keymap.to_builder().build_lookup_table())
}

impl Dispatch<wl_pointer::WlPointer, ()> for Shell {
    fn event(
        st: &mut Self,
        p: &wl_pointer::WlPointer,
        ev: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wl_pointer::Event as E;
        match ev {
            E::Enter { serial, surface, surface_x, surface_y } => {
                if st.surface.as_ref().is_some_and(|s| s.wl == surface) {
                    st.enter_serial = serial;
                    st.pointer_here = true;
                    st.cursor = None;
                    st.set_cursor(egui::CursorIcon::Default);
                    st.events.push(Event::Pointer(pos2(surface_x as f32, surface_y as f32)));
                }
            }
            E::Leave { .. } => {
                st.pointer_here = false;
                st.events.push(Event::PointerGone);
            }
            E::Motion { surface_x, surface_y, .. } if st.pointer_here => {
                st.events.push(Event::Pointer(pos2(surface_x as f32, surface_y as f32)));
            }
            E::Button { serial, button, state: WEnum::Value(state), .. } if st.pointer_here => {
                st.serial = serial;
                let b = match button {
                    0x110 => egui::PointerButton::Primary,
                    0x111 => egui::PointerButton::Secondary,
                    0x112 => egui::PointerButton::Middle,
                    0x113 => egui::PointerButton::Extra1,
                    0x114 => egui::PointerButton::Extra2,
                    _ => return,
                };
                st.events.push(Event::Button(b, state == wl_pointer::ButtonState::Pressed));
            }
            E::Axis { axis: WEnum::Value(axis), value, .. } => {
                let v = value as f32;
                st.scroll.px += if axis == wl_pointer::Axis::VerticalScroll { vec2(0.0, v) } else { vec2(v, 0.0) };
                if p.version() < 5 {
                    st.flush_scroll();
                }
            }
            E::AxisSource { axis_source: WEnum::Value(src) } => {
                st.scroll.continuous =
                    matches!(src, wl_pointer::AxisSource::Finger | wl_pointer::AxisSource::Continuous);
            }
            E::AxisValue120 { axis: WEnum::Value(axis), value120 } => {
                let v = value120 as f32;
                st.scroll.v120 += if axis == wl_pointer::Axis::VerticalScroll { vec2(0.0, v) } else { vec2(v, 0.0) };
            }
            E::AxisDiscrete { axis: WEnum::Value(axis), discrete } => {
                let v = discrete as f32 * 120.0;
                st.scroll.v120 += if axis == wl_pointer::Axis::VerticalScroll { vec2(0.0, v) } else { vec2(v, 0.0) };
            }
            E::Frame => st.flush_scroll(),
            _ => {}
        }
    }
}

impl Shell {
    fn flush_scroll(&mut self) {
        let s = std::mem::take(&mut self.scroll);
        if s.px == Vec2::ZERO && s.v120 == Vec2::ZERO || !self.pointer_here {
            return;
        }
        let ev = if s.continuous || s.v120 == Vec2::ZERO {
            Event::Scroll { delta: -s.px, lines: false }
        } else {
            Event::Scroll { delta: -s.v120 / 120.0, lines: true }
        };
        self.events.push(ev);
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for Shell {
    fn event(
        st: &mut Self,
        _: &wl_data_device::WlDataDevice,
        ev: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_device::Event::Selection { id } = ev {
            if let Some((old, _)) = st.offer.take() {
                old.destroy();
            }
            if let Some(o) = id {
                let mimes = o.data::<std::sync::Mutex<Vec<String>>>().map(|m| m.lock().unwrap().clone());
                st.offer = Some((o, mimes.unwrap_or_default()));
            }
            st.events.push(Event::ClipboardChanged);
        }
    }

    event_created_child!(Shell, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, Default::default()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, std::sync::Mutex<Vec<String>>> for Shell {
    fn event(
        _: &mut Self,
        _: &wl_data_offer::WlDataOffer,
        ev: wl_data_offer::Event,
        mimes: &std::sync::Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = ev {
            mimes.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Arc<str>> for Shell {
    fn event(
        st: &mut Self,
        src: &wl_data_source::WlDataSource,
        ev: wl_data_source::Event,
        text: &Arc<str>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wl_data_source::Event::Send { fd, .. } => {
                let text = text.clone();
                // The reader may be slow or stuck, so never write from the main thread.
                std::thread::spawn(move || std::fs::File::from(fd).write_all(text.as_bytes()).ok());
            }
            wl_data_source::Event::Cancelled => {
                if st.own_text.as_ref().is_some_and(|(s, _)| s == src) {
                    st.own_text = None;
                }
                src.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_cursor_shape_device_v1::WpCursorShapeDeviceV1, ()> for Shell {
    fn event(
        _: &mut Self,
        _: &WpCursorShapeDeviceV1,
        _: wp_cursor_shape_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Shell: wl_compositor::WlCompositor);
delegate_noop!(Shell: wl_region::WlRegion);
delegate_noop!(Shell: ignore wl_shm::WlShm);
delegate_noop!(Shell: wl_shm_pool::WlShmPool);
delegate_noop!(Shell: wl_data_device_manager::WlDataDeviceManager);
delegate_noop!(Shell: ZwlrLayerShellV1);
delegate_noop!(Shell: WpViewporter);
delegate_noop!(Shell: WpViewport);
delegate_noop!(Shell: WpFractionalScaleManagerV1);
delegate_noop!(Shell: WpCursorShapeManagerV1);
