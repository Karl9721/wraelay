//! What shows the overlay: a layer surface on Wayland (`wl.rs`) or a window on X11 (`x11.rs`),
//! and what both of them need.

use crate::{raster::Renderer, wl, x11};
use egui::{Pos2, Rect, Vec2};
use kbvm::{Components, GroupIndex, Keycode, Keysym, ModifierMask, lookup::LookupTable, syms, xkb};
use rustix::{fd::OwnedFd, fs, mm};
use std::{os::fd::BorrowedFd, time::Duration};

/// Input for the user interface, in logical pixels.
#[derive(Debug)]
pub enum Event {
    /// The surface has a new size or scale, or lost its content.
    Configured,
    /// The surface was taken away (for example the monitor was unplugged).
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

/// Where the surface goes and how it behaves.
pub enum Placement {
    /// Covers the whole screen and takes the keyboard.
    Full,
    /// Shows only `rect` (logical pixels) and lets all input through to the game.
    Pinned(Rect),
}

pub trait Screen {
    /// What happened since the last call.
    fn events(&mut self) -> Vec<Event>;
    /// Handles everything that has arrived and what is due, and sends what is waiting.
    fn pump(&mut self) -> Result<(), String>;
    /// Waits until the display or one of `others` has something, at most for `limit`.
    fn wait(&mut self, others: [BorrowedFd; 2], limit: Option<Duration>) -> Result<[bool; 2], String>;
    /// Time until `pump` has something to do by itself.
    fn due(&self) -> Option<Duration>;

    /// Shows a surface. The one before it stays until this one was drawn, so nothing flickers.
    fn open(&mut self, place: &Placement);
    fn close(&mut self);
    /// Size of the surface in logical pixels.
    fn size(&self) -> Option<(u32, u32)>;
    /// Buffer pixels per logical pixel.
    fn scale(&self) -> f32;
    /// Size of the next frame in buffer pixels.
    fn buffer_size(&self) -> (i32, i32);
    /// Time until a new frame may be drawn. Nothing if an event will tell.
    fn ready_in(&self) -> Option<Duration>;
    /// Draws what changed and shows it. The renderer must have been prepared for `buffer_size`.
    fn present(&mut self, r: &Renderer) -> Result<(), String>;

    /// Keys that went down while the overlay had the keyboard are not all up yet.
    fn keys_held(&self) -> bool;
    fn stop_repeat(&mut self);
    /// Takes or gives up the keyboard (an embedded program gets it while it is in use).
    fn set_keyboard(&mut self, on: bool);
    /// Where the overlay takes input. Starts with everything; then, from back to front, `false`
    /// cuts a rectangle out (an embedded program is there) and `true` takes it back.
    fn set_input(&mut self, areas: &[(bool, Rect)]);
    fn set_cursor(&mut self, icon: egui::CursorIcon);

    fn copy(&mut self, text: String);
    /// The text in the clipboard came from the overlay and is gone when it ends.
    fn has_copied(&self) -> bool;
    /// Reads the clipboard and hands the text to `done`, now or later.
    fn read_clipboard(&mut self, done: Box<dyn FnOnce(String) + Send>);

    /// Whether other programs can be shown inside the overlay.
    fn embeds(&self) -> bool;
}

pub fn has_wayland() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|d| !d.is_empty()))
}

pub fn has_x11() -> bool {
    std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
}

/// Opens the display of this session. GNOME on Wayland has no layer shell, but it shows X11
/// programs, so there the overlay is one of those.
pub fn connect() -> Result<Box<dyn Screen>, String> {
    match (has_wayland(), has_x11()) {
        (true, x) => match wl::connect() {
            Ok(s) => Ok(Box::new(s)),
            Err(wl::Problem::NoLayerShell) if x => Ok(Box::new(x11::connect(true)?)),
            Err(e) => Err(e.to_string()),
        },
        (false, true) => Ok(Box::new(x11::connect(false)?)),
        (false, false) => Err("there is no Wayland compositor and no X server; run this inside your desktop session".into()),
    }
}

/// A picture in memory that can be shared with another program.
pub struct Pixels {
    map: *mut u32,
    len: usize,
}

impl Pixels {
    /// New memory for `len` pixels, and the file to hand over.
    pub fn new(len: usize) -> Result<(Pixels, OwnedFd), String> {
        let fail = |e: rustix::io::Errno| format!("cannot allocate {} KiB of shared memory: {e}", len * 4 / 1024);
        let fd = fs::memfd_create("wraelay", fs::MemfdFlags::CLOEXEC).map_err(fail)?;
        fs::ftruncate(&fd, len as u64 * 4).map_err(fail)?;
        // SAFETY: a fresh mapping of a file that was just sized to exactly this length.
        let map = unsafe { mm::mmap(std::ptr::null_mut(), len * 4, mm::ProtFlags::READ | mm::ProtFlags::WRITE, mm::MapFlags::SHARED, &fd, 0) }
            .map_err(fail)?;
        Ok((Pixels { map: map.cast(), len }, fd))
    }

    /// The other side must not be reading at this time.
    pub fn get(&mut self) -> &mut [u32] {
        // SAFETY: the mapping is `len` pixels long and lives as long as `self`.
        unsafe { std::slice::from_raw_parts_mut(self.map, self.len) }
    }
}

impl Drop for Pixels {
    fn drop(&mut self) {
        // SAFETY: `map` is a live mapping of `len` pixels that only this value uses.
        unsafe { mm::munmap(self.map.cast(), self.len * 4).ok() };
    }
}

/// Turns key codes into keys and text.
pub struct Keys {
    pub map: Option<LookupTable>,
    pub mods: Components,
    compose: Option<(xkb::compose::ComposeTable, xkb::compose::State)>,
}

impl Keys {
    pub fn new() -> Keys {
        let table = xkb::Context::default().compose_table_builder().build(&mut Vec::new());
        Keys {
            map: None,
            mods: Components::default(),
            compose: table.map(|t| {
                let s = t.create_state();
                (t, s)
            }),
        }
    }

    pub fn modifiers(&self) -> egui::Modifiers {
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

    pub fn key(&mut self, code: Keycode, pressed: bool, repeat: bool, out: &mut Vec<Event>) {
        let Some(map) = &self.map else { return };
        let m = self.mods.mods;
        let mut syms: Vec<(Keysym, Option<char>)> =
            map.lookup(self.mods.group, m, code).into_iter().map(|p| (p.keysym(), p.char())).collect();
        // Shortcuts use the first layout when the active one has no Latin letters.
        let latin = |syms: &[(Keysym, Option<char>)]| syms.iter().find_map(|(s, _)| key_of(*s));
        let key = latin(&syms).or_else(|| {
            let first: Vec<_> = map.lookup(GroupIndex::ZERO, ModifierMask::NONE, code).into_iter().map(|p| (p.keysym(), None)).collect();
            latin(&first)
        });
        if let Some(key) = key {
            out.push(Event::Key { key, pressed, repeat });
        }
        let shortcut = m.contains(ModifierMask::CONTROL) || m.contains(ModifierMask::ALT) || m.contains(ModifierMask::SUPER);
        if !pressed || shortcut {
            return;
        }
        if let Some((table, state)) = &mut self.compose {
            use xkb::compose::FeedResult;
            let mut done = Vec::new();
            for (s, c) in syms.drain(..) {
                match table.feed(state, s) {
                    None => done.push((s, c)),
                    Some(FeedResult::Composed { string, keysym }) => match (string, keysym) {
                        (Some(t), _) => done.extend(t.chars().map(|c| (s, Some(c)))),
                        (None, Some(k)) => done.push((k, k.char())),
                        _ => {}
                    },
                    Some(_) => {}
                }
            }
            syms = done;
        }
        let text: String = syms.iter().filter_map(|(_, c)| *c).filter(|c| !c.is_control()).collect();
        if !text.is_empty() {
            out.push(Event::Text(text));
        }
    }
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
