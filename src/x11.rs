//! The overlay as an X11 window: for X11 sessions, and for GNOME, whose compositor has no layer
//! shell but shows X11 programs too.
//!
//! In an X11 session the window manager is not asked (`override_redirect`): like a menu, the
//! window lies above everything, also a fullscreen game, and takes the keyboard by itself. GNOME
//! gives the keyboard only to windows that it manages, so there it is an ordinary window that
//! wants to be fullscreen and in front.

use crate::{
    raster::Renderer,
    screen::{self, Event, Keys, Pixels, Placement, Screen},
    sys,
};
use egui::{CursorIcon, Rect, Vec2, pos2, vec2};
use kbvm::{GroupIndex, Keycode, ModifierMask, xkb::x11::KbvmX11Ext};
use std::{
    collections::VecDeque,
    fmt::Display,
    os::fd::{AsFd, BorrowedFd},
    time::{Duration, Instant},
};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::{Connection, RequestConnection},
    cursor,
    properties::{WmHints, WmSizeHints, WmSizeHintsSpecification},
    protocol::{
        self,
        randr::{self, ConnectionExt as _},
        shape::SK,
        shm::ConnectionExt as _,
        xfixes::{self, ConnectionExt as _},
        xkb::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
            CreateWindowAux, EventMask, ImageFormat, InputFocus, KeyButMask, MapState, NotifyDetail, NotifyMode, PropMode, Property, Rectangle,
            SelectionNotifyEvent, SelectionRequestEvent, StackMode, VisualClass, WindowClass,
        },
    },
    resource_manager,
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// No frame callbacks here, so this is how fast the picture can change.
const FRAME: Duration = Duration::from_millis(16);

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        INCR,
        UTF8_STRING,
        TEXT,
        TEXT_PLAIN: b"text/plain",
        TEXT_UTF8: b"text/plain;charset=utf-8",
        WRAELAY_CLIPBOARD,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        _MOTIF_WM_HINTS,
        _NET_ACTIVE_WINDOW,
        _NET_WM_BYPASS_COMPOSITOR,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_UTILITY,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
    }
}

/// How the pixels of a window are stored.
#[derive(Clone, Copy)]
struct Look {
    depth: u8,
    visual: u32,
    colormap: u32,
}

pub struct Shell {
    conn: RustConnection,
    root: u32,
    atoms: Atoms,
    plain: Look,
    argb: Option<Look>,
    /// Who owns this selection combines the windows, so that transparency works.
    combiner: u32,
    /// GNOME: the open overlay is a window that the window manager takes care of.
    managed: bool,
    /// Read while something else waited for an answer.
    waiting: VecDeque<protocol::Event>,

    keys: Keys,
    /// The keyboard layout changed.
    new_keys: bool,
    device: xkb::DeviceSpec,
    /// Keys that went down while the overlay had the keyboard and are not up yet.
    held: Vec<u8>,
    cursors: Option<cursor::Handle>,
    loaded: Vec<(CursorIcon, u32)>,
    cursor: Option<CursorIcon>,

    /// Never visible. Owns the clipboard and receives its content.
    helper: u32,
    own_text: Option<String>,
    reading: Option<Reading>,

    win: Option<Win>,
    /// The one before, until the new one was drawn.
    previous: Option<Win>,
    /// The monitor with the overlay.
    area: [i32; 4],
    /// The window that had the keyboard before the overlay.
    before: u32,
    /// When to look whether the keyboard came back by itself.
    lost: Option<Instant>,
    /// Whether the overlay has had the keyboard since it was opened.
    focused: bool,
    /// When to look whether another program covers the overlay.
    moved: Option<Instant>,
    /// Windows that are always above, for example the output of the compositor.
    above: Vec<u32>,
    /// How often the overlay may still fight for its place.
    patience: u32,
    events: Vec<Event>,
}

struct Win {
    id: u32,
    gc: u32,
    look: Look,
    full: bool,
    managed: bool,
    size: (u32, u32),
    buffer: Option<Buffer>,
    /// Tile hashes of what the window shows.
    shown: Vec<u64>,
    drawn: Instant,
    /// Only if nobody combines the windows: what was on the screen, and what we draw on it.
    back: Vec<u32>,
    top: Vec<u32>,
}

struct Buffer {
    seg: u32,
    px: Pixels,
    size: (i32, i32),
    /// The server still reads from it.
    busy: bool,
    have: Vec<u64>,
}

struct Reading {
    done: Vec<Box<dyn FnOnce(String) + Send>>,
    target: u32,
    /// Long texts arrive in pieces.
    pieces: bool,
    data: Vec<u8>,
    until: Instant,
}

type Fail = Box<dyn std::error::Error>;

fn gone(e: &dyn Display) -> String {
    format!("the connection to the X server ended: {e}")
}

/// `managed`: the window manager decides who gets the keyboard, as in GNOME on Wayland.
pub fn connect(managed: bool) -> Result<Shell, String> {
    let (conn, number) = RustConnection::connect(None).map_err(|e| format!("cannot reach the X server: {e}"))?;
    Shell::new(conn, number, managed).map_err(|e| format!("the X server does not support what the overlay needs: {e}"))
}

/// Connects for a moment. Returns whether the game can be seen behind the overlay.
pub fn see_through() -> Result<bool, String> {
    Ok(connect(screen::has_wayland())?.combined())
}

impl Shell {
    fn new(conn: RustConnection, number: usize, managed: bool) -> Result<Shell, Fail> {
        let screen = conn.setup().roots[number].clone();
        let root = screen.root;
        let v = conn.shm_query_version()?.reply()?;
        if (v.major_version, v.minor_version) < (1, 2) {
            return Err("MIT-SHM 1.2 is missing".into());
        }
        conn.xfixes_query_version(5, 0)?.reply()?;
        conn.randr_query_version(1, 5)?.reply()?;
        conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE)?;
        conn.setup_xkb_extension()?;
        let device = conn.get_xkb_core_device_id()?;
        // A held key then repeats without a release in between.
        let repeat = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        conn.xkb_per_client_flags(device, repeat, repeat, 0u32.into(), 0u32.into(), 0u32.into())?.reply()?;
        let layout = xkb::EventType::MAP_NOTIFY | xkb::EventType::NEW_KEYBOARD_NOTIFY;
        let all = xkb::MapPart::from(0xffu16);
        conn.xkb_select_events(device, xkb::EventType::from(0u16), layout, all, all, &xkb::SelectEventsAux::new())?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let combiner = conn.intern_atom(false, format!("_NET_WM_CM_S{number}").as_bytes())?.reply()?.atom;

        let plain = Look { depth: screen.root_depth, visual: screen.root_visual, colormap: screen.default_colormap };
        let deep = screen.allowed_depths.iter().filter(|d| d.depth == 32).flat_map(|d| &d.visuals);
        let argb = match deep.into_iter().find(|v| v.class == VisualClass::TRUE_COLOR && v.red_mask == 0xff_0000) {
            Some(v) => {
                let colormap = conn.generate_id()?;
                conn.create_colormap(ColormapAlloc::NONE, colormap, root, v.visual_id)?;
                Some(Look { depth: 32, visual: v.visual_id, colormap })
            }
            None => None,
        };

        let helper = conn.generate_id()?;
        let aux = CreateWindowAux::new().override_redirect(1).event_mask(EventMask::PROPERTY_CHANGE);
        conn.create_window(0, helper, root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &aux)?;
        conn.xfixes_select_selection_input(helper, atoms.CLIPBOARD, xfixes::SelectionEventMask::SET_SELECTION_OWNER)?;

        let cursors = resource_manager::new_from_default(&conn).ok().and_then(|db| cursor::Handle::new(&conn, number, &db).ok()?.reply().ok());
        let shell = Shell {
            root,
            atoms,
            plain,
            argb,
            combiner,
            managed,
            waiting: VecDeque::new(),
            keys: Keys::new(),
            new_keys: true,
            device,
            held: Vec::new(),
            cursors,
            loaded: Vec::new(),
            cursor: None,
            helper,
            own_text: None,
            reading: None,
            win: None,
            previous: None,
            area: [0, 0, screen.width_in_pixels as i32, screen.height_in_pixels as i32],
            before: NONE,
            lost: None,
            focused: false,
            moved: None,
            above: Vec::new(),
            patience: 0,
            events: vec![Event::ClipboardChanged],
            conn,
        };
        shell.conn.sync()?;
        Ok(shell)
    }

    fn load_keys(&mut self) {
        self.new_keys = false;
        match self.conn.get_xkb_keymap(self.device) {
            Ok(k) => self.keys.map = Some(k.to_builder().build_lookup_table()),
            Err(e) => eprintln!("wraelay: the keyboard layout could not be read, typing will not work: {e}"),
        }
    }

    /// While nothing is shown, nothing on the screen needs to wake us.
    fn watch(&self, keys: bool, windows: bool) -> Result<(), Fail> {
        let (none, state) = (xkb::EventType::from(0u16), xkb::EventType::STATE_NOTIFY);
        let (clear, select) = if keys { (none, state) } else { (state, none) };
        let map = xkb::MapPart::from(0u16);
        self.conn.xkb_select_events(self.device, clear, select, map, map, &xkb::SelectEventsAux::new())?;
        let mask = if windows && !self.managed { EventMask::SUBSTRUCTURE_NOTIFY } else { EventMask::NO_EVENT };
        self.conn.change_window_attributes(self.root, &ChangeWindowAttributesAux::new().event_mask(mask))?;
        Ok(())
    }

    /// Whether something combines the windows, so that they can be see-through.
    fn combined(&self) -> bool {
        let owner = || self.conn.get_selection_owner(self.combiner).ok()?.reply().ok().map(|r| r.owner);
        self.argb.is_some() && (self.managed || owner().is_some_and(|o| o != NONE))
    }

    /// The window that has the keyboard, if it is a real one and not ours.
    fn focus(&self) -> Option<u32> {
        let f = self.conn.get_input_focus().ok()?.reply().ok()?.focus;
        let ours = [&self.win, &self.previous].into_iter().flatten().any(|w| w.id == f);
        (f > 1 && f != self.root && !ours).then_some(f)
    }

    /// The monitor with the game: the one with the active window, else the one with the pointer.
    fn monitor(&self, focus: Option<u32>) -> [i32; 4] {
        let middle = |w: u32| {
            let g = self.conn.get_geometry(w).ok()?.reply().ok()?;
            let t = self.conn.translate_coordinates(w, self.root, (g.width / 2) as i16, (g.height / 2) as i16).ok()?.reply().ok()?;
            Some((t.dst_x as i32, t.dst_y as i32))
        };
        let pointer = || self.conn.query_pointer(self.root).ok()?.reply().ok().map(|p| (p.root_x as i32, p.root_y as i32));
        let mut all = self.conn.randr_get_monitors(self.root, true).ok().and_then(|c| c.reply().ok()).map(|r| r.monitors).unwrap_or_default();
        all.sort_by_key(|m| !m.primary);
        let all: Vec<_> = all.iter().map(|m| [m.x as i32, m.y as i32, m.width as i32, m.height as i32]).collect();
        let with = |(x, y): (i32, i32)| all.iter().find(|a| (a[0]..a[0] + a[2]).contains(&x) && (a[1]..a[1] + a[3]).contains(&y));
        let found = focus.and_then(middle).and_then(with).or_else(|| pointer().and_then(with)).or(all.first());
        found.copied().unwrap_or(self.area)
    }

    fn show(&mut self, place: &Placement) -> Result<(), Fail> {
        let combined = self.combined();
        let look = self.argb.filter(|_| combined).unwrap_or(self.plain);
        let full = matches!(place, Placement::Full);
        let managed = self.managed && full;
        let focus = self.focus();
        // Pinned windows stay on the monitor where the overlay was.
        let [mx, my, mw, mh] = if full || self.win.is_none() { self.monitor(focus) } else { self.area };
        self.area = [mx, my, mw, mh];
        let [x, y, w, h] = match place {
            Placement::Full => self.area,
            Placement::Pinned(r) => [mx + r.min.x as i32, my + r.min.y as i32, r.width() as i32, r.height() as i32],
        };
        let (w, h) = (w.clamp(1, 16_000) as u16, h.clamp(1, 16_000) as u16);
        let back = if !combined && full { self.picture([x, y, w as i32, h as i32]).unwrap_or_default() } else { Vec::new() };
        if full && self.win.as_ref().is_none_or(|w| !w.full) {
            self.before = focus.unwrap_or(NONE);
        }
        if full && self.new_keys {
            self.load_keys();
        }

        self.watch(full, true)?;
        let (c, a) = (&self.conn, &self.atoms);
        let mut mask = EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY;
        if full {
            mask |= EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
            mask |= EventMask::POINTER_MOTION | EventMask::ENTER_WINDOW | EventMask::LEAVE_WINDOW | EventMask::FOCUS_CHANGE;
        }
        let id = c.generate_id()?;
        let mut aux = CreateWindowAux::new().border_pixel(0).colormap(look.colormap).event_mask(mask).override_redirect(u32::from(!managed));
        if combined {
            aux = aux.background_pixel(0);
        }
        c.create_window(look.depth, id, self.root, x as i16, y as i16, w, h, 0, WindowClass::INPUT_OUTPUT, look.visual, &aux)?;
        let gc = c.generate_id()?;
        c.create_gc(gc, id, &CreateGCAux::new().graphics_exposures(0))?;

        c.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, b"Wraelay")?;
        c.change_property8(PropMode::REPLACE, id, a._NET_WM_NAME, a.UTF8_STRING, b"Wraelay")?;
        c.change_property8(PropMode::REPLACE, id, AtomEnum::WM_CLASS, AtomEnum::STRING, b"wraelay\0wraelay\0")?;
        c.change_property32(PropMode::REPLACE, id, a._NET_WM_PID, AtomEnum::CARDINAL, &[std::process::id()])?;
        let kind = if managed { a._NET_WM_WINDOW_TYPE_UTILITY } else { a._NET_WM_WINDOW_TYPE_NOTIFICATION };
        c.change_property32(PropMode::REPLACE, id, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, &[kind])?;
        let state = [a._NET_WM_STATE_FULLSCREEN, a._NET_WM_STATE_ABOVE, a._NET_WM_STATE_SKIP_TASKBAR, a._NET_WM_STATE_SKIP_PAGER];
        c.change_property32(PropMode::REPLACE, id, a._NET_WM_STATE, AtomEnum::ATOM, &state[usize::from(!managed)..])?;
        // No frame, and the game below has to stay visible.
        c.change_property32(PropMode::REPLACE, id, a._MOTIF_WM_HINTS, a._MOTIF_WM_HINTS, &[2, 0, 0, 0, 0])?;
        c.change_property32(PropMode::REPLACE, id, a._NET_WM_BYPASS_COMPOSITOR, AtomEnum::CARDINAL, &[2])?;
        c.change_property32(PropMode::REPLACE, id, a.WM_PROTOCOLS, AtomEnum::ATOM, &[a.WM_DELETE_WINDOW])?;
        WmHints { input: Some(full), ..WmHints::new() }.set(c, id)?;
        WmSizeHints { position: Some((WmSizeHintsSpecification::UserSpecified, x, y)), ..WmSizeHints::new() }.set_normal_hints(c, id)?;
        if !full {
            self.let_through(id)?;
        }
        c.map_window(id)?;
        c.configure_window(id, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        if managed {
            self.ask_focus(id)?;
        } else if full {
            c.set_input_focus(InputFocus::PARENT, id, CURRENT_TIME)?;
        }
        c.flush()?;

        let win = Win {
            id,
            gc,
            look,
            full,
            managed,
            size: (w as u32, h as u32),
            buffer: None,
            shown: Vec::new(),
            drawn: Instant::now() - FRAME,
            back,
            top: Vec::new(),
        };
        self.cursor = None;
        // Now and then the window manager leaves the keyboard where it was.
        self.lost = managed.then(|| Instant::now() + Duration::from_millis(300));
        self.focused = false;
        self.moved = None;
        self.patience = 20;
        if let Some(old) = self.win.replace(win) {
            if old.full && !full {
                self.give_back(&old);
            }
            // Keep the older one if two changes follow each other before anything was drawn.
            if self.previous.is_none() {
                self.previous = Some(old);
            } else {
                self.destroy(old);
            }
        }
        self.above = self.covering().unwrap_or_default();
        self.events.push(Event::Configured);
        Ok(())
    }

    /// Asks the window manager for the keyboard, as the user, who has just pressed the key.
    fn ask_focus(&self, id: u32) -> Result<(), Fail> {
        let ask = ClientMessageEvent::new(32, id, self.atoms._NET_ACTIVE_WINDOW, [2, 0, 0, 0, 0]);
        self.conn.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, ask)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Large windows of other programs above ours. Menus, notifications and the like may be there.
    fn covering(&self) -> Option<Vec<u32>> {
        let c = &self.conn;
        let id = self.win.as_ref()?.id;
        let all = c.query_tree(self.root).ok()?.reply().ok()?.children;
        let mine = c.get_geometry(id).ok()?.reply().ok()?;
        let meet = |a: i16, la: u16, b: i16, lb: u16| (a as i32) < b as i32 + lb as i32 && (b as i32) < a as i32 + la as i32;
        let monitor = self.area[2] * self.area[3];
        let covers = |w: &u32| {
            let a = c.get_window_attributes(*w).ok()?.reply().ok()?;
            let g = c.get_geometry(*w).ok()?.reply().ok()?;
            let large = g.width as i32 * g.height as i32 * 4 >= monitor;
            let here = meet(g.x, g.width, mine.x, mine.width) && meet(g.y, g.height, mine.y, mine.height);
            let seen = a.map_state == MapState::VIEWABLE && a.class == WindowClass::INPUT_OUTPUT;
            // A screen lock is alone in its window, a program is in the frame that the window
            // manager has made, or is managed itself.
            let program = || !a.override_redirect || c.query_tree(*w).ok().and_then(|t| t.reply().ok()).is_some_and(|t| !t.children.is_empty());
            Some(large && here && seen && program())
        };
        let at = all.iter().position(|w| *w == id)?;
        Some(all[at + 1..].iter().copied().filter(|w| covers(w) == Some(true)).collect())
    }

    /// Clicks go to what lies below the window.
    fn let_through(&self, id: u32) -> Result<(), Fail> {
        let nothing = self.conn.generate_id()?;
        self.conn.xfixes_create_region(nothing, &[])?;
        self.conn.xfixes_set_window_shape_region(id, SK::INPUT, 0, 0, nothing)?;
        self.conn.xfixes_destroy_region(nothing)?;
        Ok(())
    }

    /// Returns the keyboard to the window that had it. A window manager does that by itself.
    fn give_back(&mut self, w: &Win) {
        let before = std::mem::replace(&mut self.before, NONE);
        self.held.clear();
        self.lost = None;
        let has = || self.conn.get_input_focus().ok()?.reply().ok().map(|f| f.focus == w.id);
        if !w.managed && has() == Some(true) {
            let to = if before == NONE { InputFocus::POINTER_ROOT.into() } else { before };
            // The window may be gone by now; the server then only reports an error.
            self.conn.set_input_focus(InputFocus::PARENT, to, CURRENT_TIME).ok();
        }
    }

    fn destroy(&self, w: Win) {
        if let Some(b) = &w.buffer {
            self.conn.shm_detach(b.seg).ok();
        }
        self.conn.free_gc(w.gc).ok();
        self.conn.destroy_window(w.id).ok();
    }

    /// What is on the screen now.
    fn picture(&self, [x, y, w, h]: [i32; 4]) -> Option<Vec<u32>> {
        let i = self.conn.get_image(ImageFormat::Z_PIXMAP, self.root, x as i16, y as i16, w as u16, h as u16, !0).ok()?.reply().ok()?;
        let px: Vec<u32> = i.data.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0xff])).collect();
        (matches!(i.depth, 24 | 32) && px.len() == (w * h) as usize).then_some(px)
    }

    fn ours(&self, w: u32) -> bool {
        self.win.as_ref().is_some_and(|x| x.id == w)
    }

    /// What has to be done at a certain time.
    fn tick(&mut self) -> Result<(), Fail> {
        let now = Instant::now();
        if self.reading.as_ref().is_some_and(|r| r.until <= now) {
            self.reading = None;
        }
        if self.lost.take_if(|t| *t <= now).is_some()
            && let Some(w) = self.win.as_ref().filter(|w| w.full)
            && self.conn.get_input_focus()?.reply()?.focus != w.id
        {
            if w.managed && !self.focused {
                if self.patience > 15 {
                    self.patience -= 1;
                    self.ask_focus(w.id)?;
                    self.lost = Some(now + Duration::from_millis(300));
                }
            } else if w.managed {
                // The user went to another window.
                self.events.push(Event::Closed);
            } else if self.patience > 0 {
                self.patience -= 1;
                self.conn.set_input_focus(InputFocus::PARENT, w.id, CURRENT_TIME)?;
            }
        }
        if self.moved.take_if(|t| *t <= now).is_some()
            && self.patience > 0
            && let Some(w) = &self.win
            && self.covering().is_some_and(|all| all.iter().any(|w| !self.above.contains(w)))
        {
            self.patience -= 1;
            self.conn.configure_window(w.id, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        }
        Ok(())
    }

    fn set_mods(&mut self, mods: u8, group: u32) {
        let m = &mut self.keys.mods;
        (m.mods_pressed, m.group_locked) = (ModifierMask(mods as u32), GroupIndex(group));
        let before = m.mods;
        m.update_effective();
        if before != m.mods {
            self.events.push(Event::Mods(self.keys.modifiers()));
        }
    }

    /// Modifiers and layout as they were before a key or button changed.
    fn mods_of(&mut self, state: KeyButMask) {
        let s = u16::from(state);
        self.set_mods(s as u8, (s >> 13) as u32 & 3);
    }

    fn event(&mut self, e: protocol::Event) -> Result<(), Fail> {
        use protocol::Event as E;
        match e {
            E::ShmCompletion(c) => {
                for b in [&mut self.win, &mut self.previous].into_iter().flatten().filter_map(|w| w.buffer.as_mut()) {
                    b.busy &= b.seg != c.shmseg;
                }
            }
            E::ConfigureNotify(c) if self.ours(c.window) => {
                let size = (c.width as u32, c.height as u32);
                if self.managed && self.win.as_ref().is_some_and(|w| w.full) {
                    // The window manager may have chosen another monitor.
                    self.area = [c.x as i32, c.y as i32, size.0 as i32, size.1 as i32];
                }
                if let Some(w) = self.win.as_mut().filter(|w| w.size != size) {
                    w.size = size;
                    (w.back, w.top) = Default::default();
                    self.events.push(Event::Configured);
                }
            }
            E::Expose(x) if self.ours(x.window) => {
                if let Some(w) = &mut self.win {
                    w.shown.clear();
                }
                self.events.push(Event::Configured);
            }
            E::UnmapNotify(u) if self.ours(u.window) => self.events.push(Event::Closed),
            E::MapNotify(protocol::xproto::MapNotifyEvent { window, .. }) | E::ConfigureNotify(protocol::xproto::ConfigureNotifyEvent { window, .. })
                if !self.managed && !self.ours(window) && self.win.is_some() =>
            {
                self.moved.get_or_insert(Instant::now() + Duration::from_millis(60));
            }
            E::RandrScreenChangeNotify(_) if self.win.is_some() => self.events.push(Event::Closed),
            E::ClientMessage(m) if self.ours(m.window) && m.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW => self.events.push(Event::Closed),
            E::FocusIn(f) if self.ours(f.event) && !matches!(f.mode, NotifyMode::GRAB | NotifyMode::UNGRAB) && f.detail != NotifyDetail::POINTER => {
                self.lost = None;
                self.focused = true;
                self.events.push(Event::Focus(true));
            }
            E::FocusOut(f) if self.ours(f.event) => {
                // While somebody else has grabbed the keyboard, releases do not arrive here.
                self.held.clear();
                if !matches!(f.mode, NotifyMode::GRAB | NotifyMode::UNGRAB) && f.detail != NotifyDetail::POINTER {
                    self.events.push(Event::Focus(false));
                    self.lost = Some(Instant::now() + Duration::from_millis(if self.managed { 200 } else { 30 }));
                }
            }
            E::KeyPress(k) if self.ours(k.event) => {
                let repeat = self.held.contains(&k.detail);
                if !repeat {
                    self.held.push(k.detail);
                }
                self.mods_of(k.state);
                self.keys.key(Keycode::from_x11(k.detail as u32), true, repeat, &mut self.events);
            }
            E::KeyRelease(k) if self.ours(k.event) => {
                self.held.retain(|h| *h != k.detail);
                self.mods_of(k.state);
                self.keys.key(Keycode::from_x11(k.detail as u32), false, false, &mut self.events);
            }
            E::ButtonPress(b) | E::ButtonRelease(b) if self.ours(b.event) => {
                use egui::PointerButton as B;
                let pressed = b.response_type & 0x7f == protocol::xproto::BUTTON_PRESS_EVENT;
                self.mods_of(b.state);
                if pressed && !self.managed {
                    self.conn.set_input_focus(InputFocus::PARENT, b.event, CURRENT_TIME)?;
                }
                self.events.push(Event::Pointer(pos2(b.event_x as f32, b.event_y as f32)));
                let turn: Option<Vec2> = match b.detail {
                    4 => Some(vec2(0.0, 1.0)),
                    5 => Some(vec2(0.0, -1.0)),
                    6 => Some(vec2(1.0, 0.0)),
                    7 => Some(vec2(-1.0, 0.0)),
                    _ => None,
                };
                let button = match b.detail {
                    1 => Some(B::Primary),
                    2 => Some(B::Middle),
                    3 => Some(B::Secondary),
                    8 => Some(B::Extra1),
                    9 => Some(B::Extra2),
                    _ => None,
                };
                if let Some(delta) = turn.filter(|_| pressed) {
                    self.events.push(Event::Scroll { delta, lines: true });
                }
                self.events.extend(button.map(|b| Event::Button(b, pressed)));
            }
            E::MotionNotify(m) if self.ours(m.event) => self.events.push(Event::Pointer(pos2(m.event_x as f32, m.event_y as f32))),
            E::EnterNotify(m) if self.ours(m.event) => self.events.push(Event::Pointer(pos2(m.event_x as f32, m.event_y as f32))),
            E::LeaveNotify(m) if self.ours(m.event) && m.mode == NotifyMode::NORMAL => self.events.push(Event::PointerGone),
            E::XkbStateNotify(s) => self.set_mods(u16::from(s.mods) as u8, u8::from(s.group) as u32),
            E::XkbMapNotify(_) | E::XkbNewKeyboardNotify(_) => self.new_keys = true,
            E::XfixesSelectionNotify(s) if s.selection == self.atoms.CLIPBOARD && s.owner != self.helper => {
                self.own_text = None;
                self.events.push(Event::ClipboardChanged);
            }
            E::SelectionRequest(r) => self.answer(&r)?,
            E::SelectionNotify(n) if n.requestor == self.helper => self.receive(n.property)?,
            E::PropertyNotify(p) if p.window == self.helper && p.atom == self.atoms.WRAELAY_CLIPBOARD && p.state == Property::NEW_VALUE => self.receive_piece()?,
            _ => {}
        }
        Ok(())
    }

    // ------------------------------------------------------------ clipboard

    /// Somebody pastes what we copied.
    fn answer(&self, r: &SelectionRequestEvent) -> Result<(), Fail> {
        let a = &self.atoms;
        let text = [a.UTF8_STRING, a.TEXT_UTF8, a.TEXT_PLAIN, a.TEXT, AtomEnum::STRING.into()];
        let mut property = if r.property == NONE { r.target } else { r.property };
        match &self.own_text {
            Some(_) if r.target == a.TARGETS => {
                let mut all = vec![a.TARGETS];
                all.extend(text);
                self.conn.change_property32(PropMode::REPLACE, r.requestor, property, AtomEnum::ATOM, &all)?;
            }
            Some(t) if text.contains(&r.target) && t.len() + 64 < self.conn.maximum_request_bytes() => {
                let kind = if r.target == a.TEXT { a.UTF8_STRING } else { r.target };
                // This old kind of text has only western letters.
                let plain = || t.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
                let data = if kind == u32::from(AtomEnum::STRING) { plain() } else { t.clone().into_bytes() };
                self.conn.change_property8(PropMode::REPLACE, r.requestor, property, kind, &data)?;
            }
            _ => property = NONE,
        }
        let told = SelectionNotifyEvent {
            response_type: protocol::xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: r.time,
            requestor: r.requestor,
            selection: r.selection,
            target: r.target,
            property,
        };
        self.conn.send_event(false, r.requestor, EventMask::NO_EVENT, told)?;
        Ok(())
    }

    fn ask(&self, target: u32) -> Result<(), Fail> {
        self.conn.delete_property(self.helper, self.atoms.WRAELAY_CLIPBOARD)?;
        self.conn.convert_selection(self.helper, self.atoms.CLIPBOARD, target, self.atoms.WRAELAY_CLIPBOARD, CURRENT_TIME)?;
        self.conn.flush()?;
        Ok(())
    }

    fn take_property(&self) -> Result<(u32, Vec<u8>), Fail> {
        let r = self.conn.get_property(true, self.helper, self.atoms.WRAELAY_CLIPBOARD, AtomEnum::ANY, 0, u32::MAX / 4)?.reply()?;
        Ok((r.type_, r.value))
    }

    /// The owner of the clipboard has answered.
    fn receive(&mut self, property: u32) -> Result<(), Fail> {
        let Some(r) = &mut self.reading else { return Ok(()) };
        if property == NONE {
            // Old programs know only this kind of text.
            let old = u32::from(AtomEnum::STRING);
            if r.target == old {
                self.reading = None;
                return Ok(());
            }
            r.target = old;
            return self.ask(old);
        }
        let (kind, data) = self.take_property()?;
        match &mut self.reading {
            Some(r) if kind == self.atoms.INCR => r.pieces = true,
            _ => self.finish(data),
        }
        Ok(())
    }

    fn receive_piece(&mut self) -> Result<(), Fail> {
        if !self.reading.as_ref().is_some_and(|r| r.pieces) {
            return Ok(());
        }
        let (_, piece) = self.take_property()?;
        if let Some(r) = &mut self.reading {
            r.data.extend_from_slice(&piece);
            // Nobody copies a megabyte of text on purpose into a game overlay.
            if piece.is_empty() || r.data.len() > 1 << 20 {
                let data = std::mem::take(&mut r.data);
                self.finish(data);
            }
        }
        Ok(())
    }

    fn finish(&mut self, data: Vec<u8>) {
        if let Some(r) = self.reading.take() {
            let text = String::from_utf8(data).unwrap_or_else(|e| e.as_bytes().iter().map(|b| *b as char).collect());
            r.done.into_iter().for_each(|d| d(text.clone()));
        }
    }

    // ------------------------------------------------------------ drawing

    fn draw(&mut self, r: &Renderer) -> Result<(), Fail> {
        let size = self.buffer_size();
        let (c, Some(w)) = (&self.conn, &mut self.win) else { return Ok(()) };
        let len = (size.0 * size.1) as usize;
        if w.buffer.as_ref().is_none_or(|b| b.size != size) {
            if let Some(b) = w.buffer.take() {
                c.shm_detach(b.seg)?;
            }
            let (px, fd) = Pixels::new(len)?;
            let seg = c.generate_id()?;
            c.shm_attach_fd(seg, fd, true)?;
            w.buffer = Some(Buffer { seg, px, size, busy: false, have: Vec::new() });
            w.shown.clear();
            w.top = if w.look.depth == 32 { Vec::new() } else { vec![0; len] };
        }
        let damage = r.damage(&w.shown).rects;
        if let (Some(b), Some(last)) = (&mut w.buffer, damage.len().checked_sub(1)) {
            if w.top.is_empty() {
                r.paint(b.px.get(), &mut b.have);
            } else {
                r.paint(&mut w.top, &mut b.have);
                if w.full {
                    lay_over(b.px.get(), &w.top, &w.back, size.0 as usize, &damage);
                } else {
                    let shape = solid(b.px.get(), &w.top, size.0 as usize);
                    let region = c.generate_id()?;
                    c.xfixes_create_region(region, &shape)?;
                    c.xfixes_set_window_shape_region(w.id, SK::BOUNDING, 0, 0, region)?;
                    c.xfixes_destroy_region(region)?;
                }
            }
            let format = u8::from(ImageFormat::Z_PIXMAP);
            for (i, [x, y, dw, dh]) in damage.iter().enumerate() {
                let (from, to, part) = ((*x as u16, *y as u16), (*x as i16, *y as i16), (*dw as u16, *dh as u16));
                c.shm_put_image(w.id, w.gc, size.0 as u16, size.1 as u16, from.0, from.1, part.0, part.1, to.0, to.1, w.look.depth, format, i == last, b.seg, 0)?;
            }
            b.busy = true;
            w.shown.clear();
            w.shown.extend_from_slice(r.hashes());
            w.drawn = Instant::now();
        }
        if let Some(old) = self.previous.take() {
            self.destroy(old);
        }
        self.conn.flush()?;
        Ok(())
    }
}

/// `top` over a picture of the game. Both have premultiplied colours.
fn lay_over(out: &mut [u32], top: &[u32], back: &[u32], width: usize, rects: &[[i32; 4]]) {
    for r in rects {
        let [x, y, w, h] = r.map(|v| v as usize);
        for row in y..y + h {
            let line = row * width + x..row * width + x + w;
            let below = back.get(line.clone()).unwrap_or(&[]);
            for (i, (o, t)) in out[line.clone()].iter_mut().zip(&top[line]).enumerate() {
                let (b, left) = (below.get(i).copied().unwrap_or(0), 255 - (t >> 24));
                // Two colours at a time; they have room for the product because of the gap.
                let part = |v: u32| {
                    let x = v * left + 0x80_0080;
                    ((x + ((x >> 8) & 0xff_00ff)) >> 8) & 0xff_00ff
                };
                *o = 0xff00_0000 | (t + part(b & 0xff_00ff) + (part((b >> 8) & 0xff) << 8));
            }
        }
    }
}

/// Nothing can be see-through, so pinned windows get their full colours and the room around them
/// is cut away. Returns what is left.
fn solid(out: &mut [u32], top: &[u32], width: usize) -> Vec<Rectangle> {
    /// Less than the lowest opacity that can be set, more than a shadow.
    const SEEN: u32 = 40;
    let mut all: Vec<Rectangle> = Vec::new();
    let mut above = 0..0;
    for (y, (o, t)) in out.chunks_mut(width).zip(top.chunks(width)).enumerate() {
        let from = all.len();
        let mut x = 0;
        while x < width {
            let start = x;
            while x < width && t[x] >> 24 > SEEN {
                let a = t[x] >> 24;
                let full = |shift: u32| (((t[x] >> shift) & 0xff) * 255 / a).min(255) << shift;
                o[x] = 0xff00_0000 | full(16) | full(8) | full(0);
                x += 1;
            }
            if x > start {
                all.push(Rectangle { x: start as i16, y: y as i16, width: (x - start) as u16, height: 1 });
            }
            x += 1;
        }
        let same = |(a, b): (&Rectangle, &Rectangle)| a.x == b.x && a.width == b.width;
        if from > 0 && above.len() == all.len() - from && all[above.clone()].iter().zip(&all[from..]).all(same) {
            all.truncate(from);
            all[above.clone()].iter_mut().for_each(|r| r.height += 1);
        } else {
            above = from..all.len();
        }
    }
    all
}

impl Screen for Shell {
    fn events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn pump(&mut self) -> Result<(), String> {
        loop {
            let e = match self.waiting.pop_front() {
                Some(e) => e,
                None => match self.conn.poll_for_event().map_err(|e| gone(&e))? {
                    Some(e) => e,
                    None => break,
                },
            };
            // A window that was asked about may be gone. If the server is, the next turn tells.
            self.event(e).ok();
        }
        self.tick().ok();
        if self.new_keys && self.win.as_ref().is_some_and(|w| w.full) {
            self.load_keys();
        }
        Ok(())
    }

    fn wait(&mut self, [a, b]: [BorrowedFd; 2], limit: Option<Duration>) -> Result<[bool; 2], String> {
        self.conn.flush().map_err(|e| gone(&e))?;
        // Events that came together with an answer are no longer in the socket.
        if let Some(e) = self.conn.poll_for_event().map_err(|e| gone(&e))? {
            self.waiting.push_back(e);
            return Ok([false; 2]);
        }
        let [_, a, b] = sys::wait_any([self.conn.stream().as_fd(), a, b], limit);
        Ok([a, b])
    }

    fn due(&self) -> Option<Duration> {
        let reading = self.reading.as_ref().map(|r| r.until);
        let first = [self.lost, self.moved, reading].into_iter().flatten().min()?;
        Some(first.saturating_duration_since(Instant::now()))
    }

    fn open(&mut self, place: &Placement) {
        if let Err(e) = self.show(place) {
            eprintln!("wraelay: the window could not be opened: {e}");
            self.events.push(Event::Closed);
        }
    }

    fn close(&mut self) {
        if let Some(w) = self.win.take() {
            if w.full {
                self.give_back(&w);
            }
            self.destroy(w);
        }
        if let Some(w) = self.previous.take() {
            self.destroy(w);
        }
        self.watch(false, false).ok();
        self.conn.flush().ok();
    }

    fn size(&self) -> Option<(u32, u32)> {
        self.win.as_ref().map(|w| w.size)
    }

    /// X11 has only one kind of pixel. The size of the text follows the height of the screen.
    fn scale(&self) -> f32 {
        1.0
    }

    fn buffer_size(&self) -> (i32, i32) {
        self.size().map_or((1, 1), |s| (s.0 as i32, s.1 as i32))
    }

    fn ready_in(&self) -> Option<Duration> {
        let w = self.win.as_ref()?;
        (!w.buffer.as_ref().is_some_and(|b| b.busy)).then(|| FRAME.saturating_sub(w.drawn.elapsed()))
    }

    fn present(&mut self, r: &Renderer) -> Result<(), String> {
        self.draw(r).map_err(|e| format!("the overlay cannot be drawn: {e}"))
    }

    fn keys_held(&self) -> bool {
        !self.held.is_empty()
    }

    /// The server repeats keys, and only for the window that has the keyboard.
    fn stop_repeat(&mut self) {}

    /// Nobody else gets the keyboard here, because nothing is embedded.
    fn set_keyboard(&mut self, _: bool) {}

    fn set_input(&mut self, areas: &[(bool, Rect)]) {
        if let (Some(w), false) = (&self.win, areas.is_empty()) {
            self.let_through(w.id).ok();
        }
    }

    fn set_cursor(&mut self, icon: CursorIcon) {
        let Some(w) = self.win.as_ref().filter(|w| w.full && self.cursor != Some(icon)) else { return };
        self.cursor = Some(icon);
        let load = || {
            let names = cursor_names(icon);
            names.iter().filter_map(|n| self.cursors.as_ref()?.load_cursor(&self.conn, n).ok()).find(|i| *i != NONE).unwrap_or(NONE)
        };
        let shape = match self.loaded.iter().find(|l| l.0 == icon) {
            Some(l) => l.1,
            None => {
                let shape = load();
                self.loaded.push((icon, shape));
                shape
            }
        };
        self.conn.change_window_attributes(w.id, &ChangeWindowAttributesAux::new().cursor(shape)).ok();
    }

    fn copy(&mut self, text: String) {
        self.own_text = Some(text);
        self.conn.set_selection_owner(self.helper, self.atoms.CLIPBOARD, CURRENT_TIME).ok();
    }

    fn has_copied(&self) -> bool {
        self.own_text.is_some()
    }

    fn read_clipboard(&mut self, done: Box<dyn FnOnce(String) + Send>) {
        if let Some(t) = &self.own_text {
            return done(t.clone());
        }
        if let Some(r) = &mut self.reading {
            return r.done.push(done);
        }
        let target = self.atoms.UTF8_STRING;
        self.reading = Some(Reading { done: vec![done], target, pieces: false, data: Vec::new(), until: Instant::now() + Duration::from_secs(2) });
        self.ask(target).ok();
    }

    fn embeds(&self) -> bool {
        false
    }
}

/// Names in cursor themes, the old ones last.
fn cursor_names(icon: CursorIcon) -> [&'static str; 2] {
    use CursorIcon as C;
    match icon {
        C::PointingHand => ["pointer", "hand2"],
        C::Text => ["text", "xterm"],
        C::Grab => ["grab", "hand1"],
        C::Grabbing => ["grabbing", "fleur"],
        C::Move | C::AllScroll => ["all-scroll", "fleur"],
        C::ResizeHorizontal | C::ResizeColumn => ["ew-resize", "sb_h_double_arrow"],
        C::ResizeVertical | C::ResizeRow => ["ns-resize", "sb_v_double_arrow"],
        C::ResizeEast => ["e-resize", "right_side"],
        C::ResizeWest => ["w-resize", "left_side"],
        C::ResizeNorth => ["n-resize", "top_side"],
        C::ResizeSouth => ["s-resize", "bottom_side"],
        C::ResizeNeSw | C::ResizeNorthEast | C::ResizeSouthWest => ["nesw-resize", "top_right_corner"],
        C::ResizeNwSe | C::ResizeNorthWest | C::ResizeSouthEast => ["nwse-resize", "bottom_right_corner"],
        C::NotAllowed | C::NoDrop => ["not-allowed", "X_cursor"],
        C::Crosshair => ["crosshair", "cross"],
        C::Help => ["help", "question_arrow"],
        C::Progress => ["progress", "watch"],
        C::Wait => ["wait", "watch"],
        _ => ["default", "left_ptr"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lies_over_the_game() {
        // Nothing, half black and a full colour over a white and a coloured pixel.
        let top = [0, 0x8000_0000, 0xff12_3456, 0];
        let back = [0xffff_ffff, 0xffff_ffff, 0xffff_ffff, 0xff10_2030];
        let mut out = [0; 4];
        lay_over(&mut out, &top, &back, 2, &[[0, 0, 2, 2]]);
        assert_eq!((out[2], out[3]), (0xff12_3456, 0xff10_2030));
        assert_eq!(out[0], 0xffff_ffff);
        assert!((0x7e..=0x80).contains(&(out[1] & 0xff)), "{:x}", out[1]);
        // Without a picture of the game the room stays dark.
        lay_over(&mut out, &top, &[], 2, &[[0, 0, 2, 1]]);
        assert_eq!(out[0], 0xff00_0000);
    }

    #[test]
    fn cuts_the_room_away() {
        let (n, c) = (0, 0x8040_2010);
        #[rustfmt::skip]
        let top = [
            n, c, c, n,
            c, c, c, c,
            c, c, c, c,
            c, n, n, c,
        ];
        let mut out = [0; 16];
        let found: Vec<_> = solid(&mut out, &top, 4).iter().map(|r| (r.x, r.y, r.width, r.height)).collect();
        assert_eq!(found, [(1, 0, 2, 1), (0, 1, 4, 2), (0, 3, 1, 1), (3, 3, 1, 1)]);
        assert_eq!(out[1], 0xff7f_3f1f);
    }
}
