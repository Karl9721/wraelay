//! The long-running part: waits for commands, shows and hides the surface, and drives egui.

use crate::{
    app::App,
    ipc,
    raster::Renderer,
    sys, update,
    wl::{self, Placement, Shell, Surface},
};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, pos2, vec2};
use std::{
    os::fd::AsFd,
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};
use wayland_client::backend::WaylandError;

static QUIT: AtomicBool = AtomicBool::new(false);

extern "C" fn on_signal(_: libc::c_int) {
    QUIT.store(true, Relaxed);
    sys::wake();
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum View {
    Hidden,
    Open,
    /// Already gone for the user, but it keeps the keyboard until the key that closed it is up.
    /// Otherwise the game would see that key too, and Escape opens its menu. Ends at this time
    /// at the latest.
    Leaving(Instant),
    /// Only pinned windows, inside this rectangle (logical pixels).
    Pins(Rect),
}

enum Clip {
    Paste(String),
    Seen(String),
}

struct Daemon {
    shell: Shell,
    ctx: egui::Context,
    app: App,
    renderer: Renderer,
    start: Instant,
    view: View,
    /// Stays on screen until the surface that replaces it has been drawn.
    previous: Option<Surface>,
    events: Vec<Event>,
    mods: Modifiers,
    pointer: Pos2,
    focused: bool,
    repaint_at: Option<Instant>,
    /// Size of the whole output in logical pixels, known after the overlay was open once.
    output: Vec2,
    clip: (Sender<Clip>, Receiver<Clip>),
    /// The clipboard changed and was not read yet.
    copied: bool,
    /// The compositor took the surface away, perhaps with the screen. Pinned windows return then.
    pins_after: Option<Instant>,
}

/// Runs the overlay until it is told to quit. `first` is the command that started it.
pub fn run(first: &str) -> Result<(), String> {
    let Some(server) = ipc::Server::start()? else {
        ipc::send(first)?;
        return Ok(());
    };
    sys::waker();
    // SAFETY: the handler only stores an atomic and writes to an eventfd.
    unsafe {
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(sig, on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t);
        }
    }
    let (shell, mut queue) = Shell::connect()?;
    let ctx = egui::Context::default();
    let mut d = Daemon {
        app: App::new(&ctx),
        shell,
        ctx,
        renderer: Renderer::default(),
        start: Instant::now(),
        view: View::Hidden,
        previous: None,
        events: Vec::new(),
        mods: Modifiers::default(),
        pointer: Pos2::ZERO,
        focused: false,
        repaint_at: None,
        output: vec2(1920.0, 1080.0),
        clip: channel(),
        copied: false,
        pins_after: None,
    };
    if let Some([w, h]) = d.app.store.state.screen.filter(|s| s.iter().all(|v| (200.0..20_000.0).contains(v))) {
        d.output = vec2(w, h);
        d.app.screen = Rect::from_min_size(Pos2::ZERO, d.output / d.scale_ui());
    }
    std::thread::spawn(crate::net::tidy_cache);
    d.app.command(first);
    let result = d.run_loop(&server, &mut queue);
    d.app.shut_down();
    let again = d.app.restart.take();
    drop((d, queue, server));
    match again {
        Some(cmd) if result.is_ok() => Err(update::restart(cmd)),
        _ => result,
    }
}

/// Does everything up to the first picture without showing or saving anything.
pub fn selftest() -> Result<(), String> {
    let (_shell, _queue) = Shell::connect()?;
    let ctx = egui::Context::default();
    let mut app = App::new(&ctx);
    let size = vec2(1920.0, 1080.0);
    let input = || egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
    let mut renderer = Renderer::default();
    for _ in 0..2 {
        let out = ctx.run_ui(input(), |ui| app.ui(ui));
        renderer.update_textures(&out.textures_delta);
        let prims = ctx.tessellate(out.shapes, out.pixels_per_point);
        renderer.prepare(&prims, (1920, 1080), 1.0, Vec2::ZERO);
    }
    Ok(())
}

impl Daemon {
    fn run_loop(&mut self, server: &ipc::Server, queue: &mut wayland_client::EventQueue<Shell>) -> Result<(), String> {
        let gone = |e: &dyn std::fmt::Display| format!("the connection to the compositor ended: {e}");
        loop {
            queue.dispatch_pending(&mut self.shell).map_err(|e| gone(&e))?;
            if matches!(self.view, View::Hidden | View::Pins(_)) && self.app.may_restart(self.shell.has_copied()) {
                self.app.restart = Some("");
            }
            if QUIT.load(Relaxed) || self.app.quit || self.app.restart.is_some() {
                return Ok(());
            }
            self.shell.tick_repeat();
            self.take_input();
            self.app.tick();
            if self.app.take_changed() {
                self.repaint_at = Some(Instant::now());
            }
            self.update_view();
            if self.view != View::Hidden && self.shell.ready() && self.repaint_at.is_some_and(|t| t <= Instant::now()) {
                self.frame()?;
                // The frame may have asked to close the overlay or to open something.
                self.update_view();
            }
            match queue.flush() {
                // The compositor is busy; the rest goes out with the next turn.
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                r => r.map_err(|e| gone(&e))?,
            }
            let Some(guard) = queue.prepare_read() else { continue };
            let wait = self.next_wake();
            let [display, command, _] =
                sys::wait_any([guard.connection_fd(), server.socket.as_fd(), sys::waker().as_fd()], wait);
            sys::clear_wake();
            if display {
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(gone(&e)),
                }
            } else {
                drop(guard);
            }
            if command {
                server.serve(|cmd| match cmd {
                    "status" => self.status(),
                    _ => self.app.command(cmd),
                });
            }
        }
    }

    fn status(&self) -> String {
        let info = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let rss = info.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0);
        let shown = match self.view {
            View::Hidden | View::Leaving(_) => "closed",
            View::Open => "open",
            View::Pins(_) => "closed, with something pinned over the game",
        };
        format!("running (process {}, {} MB), {shown}", std::process::id(), rss / 1024)
    }

    /// How long nothing needs to happen unless somebody sends something.
    fn next_wake(&self) -> Option<Duration> {
        let now = Instant::now();
        let draw = match self.view {
            View::Hidden => None,
            // While a frame is on its way to the screen its callback wakes us.
            _ if !self.shell.ready() => None,
            _ => self.repaint_at.map(|t| t.saturating_duration_since(now)),
        };
        let late = if let View::Leaving(t) = self.view { Some(t.saturating_duration_since(now)) } else { None };
        let pins = self.pins_after.filter(|t| *t > now).map(|t| t - now);
        let restart = if self.app.open { None } else { self.app.restart_in(self.shell.has_copied()) };
        [draw, late, pins, restart, self.shell.repeat_in(), self.app.next_wake()].into_iter().flatten().min()
    }

    fn scale_ui(&self) -> f32 {
        self.app.ui_scale(self.output.y)
    }

    /// Creates, replaces or removes the surface so that it matches what should be visible.
    fn update_view(&mut self) {
        let zoom = self.scale_ui();
        let want = if self.app.open {
            View::Open
        } else {
            match self.app.pinned_area() {
                _ if self.pins_after.is_some_and(|t| t > Instant::now()) => View::Hidden,
                Some(r) => {
                    let screen = Rect::from_min_size(Pos2::ZERO, self.output);
                    let r = Rect::from_min_max((r.min.to_vec2() * zoom).to_pos2().floor(), (r.max.to_vec2() * zoom).to_pos2().ceil());
                    let r = r.intersect(screen);
                    if r.is_positive() { View::Pins(r) } else { View::Hidden }
                }
                None => View::Hidden,
            }
        };
        if want == self.view {
            if want == View::Open && self.app.take_behind() {
                let old = self.shell.open(&Placement::Full);
                self.previous = self.previous.take().or(old);
                self.repaint_at = Some(Instant::now());
            }
            return;
        }
        if want == View::Open {
            self.app.opened();
        } else if self.view == View::Open {
            self.app.closed();
            self.events.push(Event::PointerGone);
            self.events.push(Event::WindowFocused(false));
            self.focused = false;
            self.mods = Modifiers::default();
            if self.shell.keys_held() {
                self.shell.stop_repeat();
                self.view = View::Leaving(Instant::now() + Duration::from_secs(1));
                self.repaint_at = Some(Instant::now());
                return;
            }
        } else if let View::Leaving(t) = self.view
            && self.shell.keys_held()
            && Instant::now() < t
        {
            return;
        }
        let place = match want {
            View::Hidden | View::Leaving(_) => {
                self.shell.close();
                self.previous = None;
                self.view = want;
                return;
            }
            View::Open => Placement::Full,
            View::Pins(r) => Placement::Pinned(r),
        };
        let old = self.shell.open(&place);
        // Keep the older one if two changes follow each other before anything was drawn.
        self.previous = self.previous.take().or(old);
        self.view = want;
        self.repaint_at = Some(Instant::now());
    }

    fn take_input(&mut self) {
        let zoom = self.scale_ui();
        let leaving = matches!(self.view, View::Leaving(_));
        for ev in std::mem::take(&mut self.shell.events) {
            use wl::Event as E;
            if leaving && matches!(ev, E::Pointer(_) | E::PointerGone | E::Button(..) | E::Scroll { .. } | E::Mods(_) | E::Focus(_) | E::Text(_) | E::Key { .. }) {
                continue;
            }
            self.repaint_at = Some(Instant::now());
            match ev {
                wl::Event::Configured => {
                    if self.view == View::Open
                        && let Some(s) = &self.shell.surface
                    {
                        self.output = vec2(s.size.0 as f32, s.size.1 as f32);
                        self.app.store.state.screen = Some([self.output.x, self.output.y]);
                    }
                }
                wl::Event::Closed => {
                    self.app.open = false;
                    self.shell.close();
                    self.view = View::Hidden;
                    self.app.closed();
                    self.pins_after = Some(Instant::now() + Duration::from_secs(2));
                }
                wl::Event::Pointer(p) => {
                    self.pointer = pos2(p.x / zoom, p.y / zoom);
                    self.events.push(Event::PointerMoved(self.pointer));
                }
                wl::Event::PointerGone => self.events.push(Event::PointerGone),
                wl::Event::Button(button, pressed) => {
                    self.events.push(Event::PointerButton { pos: self.pointer, button, pressed, modifiers: self.mods });
                    if pressed {
                        self.app.clicked_overlay();
                    }
                }
                wl::Event::Scroll { delta, lines } => self.events.push(Event::MouseWheel {
                    unit: if lines { egui::MouseWheelUnit::Line } else { egui::MouseWheelUnit::Point },
                    delta: if lines { delta } else { delta / zoom },
                    phase: egui::TouchPhase::Move,
                    modifiers: self.mods,
                }),
                wl::Event::Mods(m) => self.mods = m,
                wl::Event::Focus(on) => {
                    self.focused = on;
                    self.events.push(Event::WindowFocused(on));
                    if !on {
                        self.mods = Modifiers::default();
                    }
                }
                wl::Event::Text(t) => self.events.push(Event::Text(t)),
                wl::Event::Key { key, pressed, repeat } => self.key(key, pressed, repeat),
                wl::Event::ClipboardChanged => self.copied = true,
            }
        }
        // The change may have come while the overlay was closed.
        if self.view == View::Open && std::mem::take(&mut self.copied) {
            let tx = self.clip.0.clone();
            self.shell.read_clipboard(move |t| {
                tx.send(Clip::Seen(t)).ok();
                sys::wake();
            });
        }
        while let Ok(c) = self.clip.1.try_recv() {
            self.repaint_at = Some(Instant::now());
            match c {
                Clip::Paste(t) => self.events.push(Event::Paste(t)),
                Clip::Seen(t) => self.app.clipboard_seen(&t),
            }
        }
    }

    fn key(&mut self, key: Key, pressed: bool, repeat: bool) {
        let m = self.mods;
        if pressed && m.ctrl && !m.alt && !m.shift {
            match key {
                Key::C | Key::Insert => self.events.push(Event::Copy),
                Key::X => self.events.push(Event::Cut),
                Key::V => {
                    let tx = self.clip.0.clone();
                    self.shell.read_clipboard(move |t| {
                        tx.send(Clip::Paste(t)).ok();
                        sys::wake();
                    });
                }
                _ => {}
            }
        }
        self.events.push(Event::Key { key, physical_key: None, pressed, repeat, modifiers: m });
    }

    fn frame(&mut self) -> Result<(), String> {
        let now = Instant::now();
        self.repaint_at = None;
        let zoom = self.scale_ui();
        let ppp = self.shell.scale() * zoom;
        let screen = Rect::from_min_size(Pos2::ZERO, self.output / zoom);
        let origin = match self.view {
            View::Pins(r) => r.min.to_vec2() / zoom,
            _ => Vec2::ZERO,
        };
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            max_texture_side: Some(4096),
            time: Some((now - self.start).as_secs_f64()),
            predicted_dt: 1.0 / 60.0,
            modifiers: self.mods,
            events: std::mem::take(&mut self.events),
            focused: self.focused,
            ..Default::default()
        };
        input.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(ppp);

        let open = self.view == View::Open;
        let app = &mut self.app;
        app.zoom = zoom;
        let mut out = self.ctx.run_ui(input, |ui| if open { app.ui(ui) } else { app.pins_ui(ui) });

        for c in out.platform_output.commands.drain(..) {
            match c {
                egui::OutputCommand::CopyText(t) => self.shell.copy(t),
                egui::OutputCommand::OpenUrl(u) => self.app.open_url(&u.url),
                egui::OutputCommand::CopyImage(_) => {}
            }
        }
        self.shell.set_cursor(out.platform_output.cursor_icon);
        self.renderer.update_textures(&out.textures_delta);
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        self.renderer.prepare(&prims, self.shell.buffer_size(), ppp, origin);
        self.shell.present(&self.renderer)?;
        self.renderer.free_textures(&out.textures_delta);
        self.previous = None;
        if open {
            let mut areas = self.app.input_areas();
            areas.iter_mut().for_each(|(_, r)| *r = Rect::from_min_max(r.min * zoom, r.max * zoom));
            self.shell.set_input(&areas);
            // Somebody in the overlay always has the keyboard, so it never falls back to the game.
            if self.app.guest_has_keyboard() {
                self.app.hand_over();
                self.shell.set_keyboard(false);
            } else {
                self.shell.set_keyboard(true);
                self.shell.flush();
                self.app.hand_over();
            }
        } else if matches!(self.view, View::Leaving(_)) {
            self.shell.set_input(&[(false, Rect::from_min_size(Pos2::ZERO, self.output))]);
        }

        let delay = out.viewport_output.get(&egui::ViewportId::ROOT).map_or(Duration::MAX, |v| v.repaint_delay);
        if delay < Duration::from_secs(3600) {
            // Without a visible change there is no frame callback that would slow us down.
            let pace = if self.shell.ready() { Duration::from_millis(12) } else { Duration::ZERO };
            self.repaint_at = Some(now + delay.max(pace));
        }
        Ok(())
    }
}
