//! Shows other programs (a browser, Path of Building) inside the overlay.
//!
//! Wayland does not let a program embed the window of another one. Instead each program gets
//! its own Wayland socket from us. We pass everything through to the real compositor, except
//! that its main window becomes a layer surface on the overlay layer, placed where our window
//! frame has a hole. The program itself does not notice, and rendering stays on its own GPU
//! path.
//!
//! Derived from the `wl-paper` example of wl-proxy (GPL-3.0-or-later), by Julian Orth.

use crate::sys;
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    cell::{Cell, RefCell},
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
        mpsc::channel,
    },
    time::{Duration, Instant},
};
use wl_proxy::{
    acceptor::Acceptor,
    baseline::Baseline,
    client::ClientHandler,
    global_mapper::GlobalMapper,
    object::{ConcreteObject, Object, ObjectCoreApi, ObjectRcUtils, ObjectUtils},
    protocols::{
        ObjectInterface,
        org_kde_kwin_server_decoration_v1::{
            org_kde_kwin_server_decoration::{
                OrgKdeKwinServerDecoration, OrgKdeKwinServerDecorationHandler, OrgKdeKwinServerDecorationMode,
            },
            org_kde_kwin_server_decoration_manager::{OrgKdeKwinServerDecorationManager, OrgKdeKwinServerDecorationManagerHandler},
        },
        wayland::{
            wl_buffer::WlBuffer,
            wl_callback::{WlCallback, WlCallbackHandler},
            wl_compositor::{WlCompositor, WlCompositorHandler},
            wl_data_device::{WlDataDevice, WlDataDeviceHandler},
            wl_data_device_manager::{WlDataDeviceManager, WlDataDeviceManagerHandler},
            wl_data_source::{WlDataSource, WlDataSourceHandler},
            wl_display::{WlDisplay, WlDisplayHandler},
            wl_pointer::{WlPointer, WlPointerButtonState, WlPointerHandler},
            wl_registry::{WlRegistry, WlRegistryHandler},
            wl_seat::{WlSeat, WlSeatHandler},
            wl_surface::{WlSurface, WlSurfaceHandler},
        },
        wlr_layer_shell_unstable_v1::{
            zwlr_layer_shell_v1::{ZwlrLayerShellV1, ZwlrLayerShellV1Layer},
            zwlr_layer_surface_v1::{
                ZwlrLayerSurfaceV1, ZwlrLayerSurfaceV1Anchor, ZwlrLayerSurfaceV1Handler, ZwlrLayerSurfaceV1KeyboardInteractivity,
            },
        },
        xdg_decoration_unstable_v1::{
            zxdg_decoration_manager_v1::{ZxdgDecorationManagerV1, ZxdgDecorationManagerV1Handler},
            zxdg_toplevel_decoration_v1::{ZxdgToplevelDecorationV1, ZxdgToplevelDecorationV1Handler, ZxdgToplevelDecorationV1Mode},
        },
        xdg_shell::{
            xdg_popup::{XdgPopup, XdgPopupHandler},
            xdg_positioner::{XdgPositioner, XdgPositionerHandler},
            xdg_surface::{XdgSurface, XdgSurfaceHandler},
            xdg_toplevel::{XdgToplevel, XdgToplevelHandler, XdgToplevelState},
            xdg_wm_base::{XdgWmBase, XdgWmBaseHandler},
        },
    },
    state::State,
};

/// Where the program should be, in logical pixels of the output.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub shown: bool,
    pub keyboard: bool,
}

#[derive(Default)]
struct Report {
    title: String,
    /// Number of main windows that have content.
    windows: usize,
    /// There was a window with content at some time.
    seen: bool,
    news: News,
    popups: Vec<(u64, [i32; 4])>,
    error: Option<String>,
}

/// What happened since the last look.
#[derive(Default, Clone, Copy)]
pub struct News {
    /// Title, menus or windows are different.
    pub changed: bool,
    /// A window was mapped, so it lies in front of ours.
    pub mapped: bool,
    pub clicked: bool,
}

/// Shared between the interface and the threads that pass messages.
struct Link {
    place: Mutex<Place>,
    close: AtomicBool,
    ended: AtomicBool,
    /// The clipboard content comes from this program, so it has to be able to answer.
    clipboard: AtomicBool,
    report: Mutex<Report>,
    wakers: Mutex<Vec<Arc<OwnedFd>>>,
}

impl Link {
    fn wake(&self) {
        for w in self.wakers.lock().unwrap().iter() {
            rustix::io::write(w, &1u64.to_ne_bytes()).ok();
        }
    }

    fn report(&self, f: impl FnOnce(&mut Report)) {
        let mut r = self.report.lock().unwrap();
        f(&mut r);
        r.news.changed = true;
        drop(r);
        sys::wake();
    }

    fn add_waker(&self) -> Arc<OwnedFd> {
        use rustix::event::{EventfdFlags, eventfd};
        let fd = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("eventfd"));
        self.wakers.lock().unwrap().push(fd.clone());
        fd
    }
}

/// A program that runs inside the overlay.
pub struct Embedded {
    link: Arc<Link>,
    group: Pid,
    stopped: bool,
    closing: Option<Instant>,
    /// Name of our Wayland socket, and who answers it.
    display: String,
    door: Option<std::thread::JoinHandle<()>>,
    /// Where the messages of the program go.
    pub log: PathBuf,
}

impl Embedded {
    /// Starts a program with its own Wayland socket.
    pub fn start(program: &Path, args: &[String], env: &[(String, String)], place: Place, log: &Path) -> Result<Embedded, String> {
        let link = Arc::new(Link {
            place: Mutex::new(place),
            close: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            clipboard: AtomicBool::new(false),
            report: Mutex::default(),
            wakers: Mutex::default(),
        });
        let (tx, rx) = channel();
        let l = link.clone();
        let door = std::thread::spawn(move || {
            let acceptor = match Acceptor::new(1000, true) {
                Ok(a) => a,
                Err(e) => return drop(tx.send(Err(format!("cannot create a Wayland socket: {e}")))),
            };
            let waker = l.add_waker();
            tx.send(Ok(acceptor.display().to_string())).ok();
            while !l.ended.load(SeqCst) {
                sys::wait_any([acceptor.socket(), waker.as_fd()], None);
                rustix::io::read(&*waker, &mut [0u8; 8]).ok();
                while let Ok(Some(socket)) = acceptor.accept() {
                    let l = l.clone();
                    std::thread::spawn(move || {
                        if let Err(e) = serve(socket, &l) {
                            l.report(|r| r.error = Some(e));
                        }
                    });
                }
            }
            // The library leaves its files behind.
            let name = acceptor.display();
            for file in [name.to_string(), format!("{name}.lock")] {
                sys::runtime_dir().map(|d| std::fs::remove_file(d.join(file)));
            }
        });
        let display = rx.recv().map_err(|_| "the window helper did not start")??;
        // Its own process group, so that helpers can be paused together with it.
        let mut child = spawn(program, args, env, &display, 0, log, true).inspect_err(|_| {
            link.ended.store(true, SeqCst);
            link.wake();
        })?;
        let group = Pid::from_child(&child);
        let l = link.clone();
        std::thread::spawn(move || {
            child.wait().ok();
            l.ended.store(true, SeqCst);
            l.wake();
            sys::wake();
        });
        Ok(Embedded { link, group, stopped: false, closing: None, display, door: Some(door), log: log.to_path_buf() })
    }

    /// Starts another process with the same socket, such as a browser that only passes an
    /// address on to the one that is running.
    pub fn run(&self, program: &Path, args: &[String], env: &[(String, String)]) -> Result<(), String> {
        let mut child = spawn(program, args, env, &self.display, self.group.as_raw_nonzero().get(), &self.log, false)?;
        std::thread::spawn(move || child.wait());
        Ok(())
    }

    /// Moves, resizes, shows or hides the program.
    pub fn place(&mut self, p: Place) {
        let mut now = self.link.place.lock().unwrap();
        if *now == p {
            return;
        }
        let show = p.shown && !now.shown;
        *now = p;
        drop(now);
        if show {
            self.resume();
        }
        self.link.wake();
    }

    pub fn current(&self) -> Place {
        *self.link.place.lock().unwrap()
    }

    /// Stops the program from using the processor while nobody sees it. A program that owns
    /// the clipboard keeps running: whoever pastes would wait for it forever.
    pub fn pause(&mut self) {
        if !self.stopped && !self.link.clipboard.load(SeqCst) {
            self.stopped = true;
            kill_process_group(self.group, Signal::STOP).ok();
        }
    }

    pub fn resume(&mut self) {
        if std::mem::take(&mut self.stopped) {
            kill_process_group(self.group, Signal::CONT).ok();
        }
    }

    pub fn ended(&self) -> bool {
        self.link.ended.load(SeqCst)
    }

    /// True once a window has content.
    pub fn visible(&self) -> bool {
        self.link.report.lock().unwrap().windows > 0
    }

    pub fn was_visible(&self) -> bool {
        self.link.report.lock().unwrap().seen
    }

    pub fn title(&self) -> String {
        self.link.report.lock().unwrap().title.clone()
    }

    pub fn error(&self) -> Option<String> {
        self.link.report.lock().unwrap().error.clone()
    }

    /// Menus of the program, relative to its window.
    pub fn popups(&self) -> Vec<[i32; 4]> {
        self.link.report.lock().unwrap().popups.iter().map(|p| p.1).collect()
    }

    pub fn news(&self) -> News {
        std::mem::take(&mut self.link.report.lock().unwrap().news)
    }

    /// Asks the program to close, and ends it if it does not within a few seconds.
    pub fn close(&mut self) {
        self.resume();
        match self.closing {
            None => {
                self.closing = Some(Instant::now());
                self.link.close.store(true, SeqCst);
                self.link.wake();
            }
            // Asked again although there was enough time.
            Some(t) if t.elapsed() > Duration::from_secs(3) => {
                kill_process_group(self.group, if t.elapsed() > Duration::from_secs(8) { Signal::KILL } else { Signal::TERM }).ok();
            }
            _ => {}
        }
    }
}

fn spawn(program: &Path, args: &[String], env: &[(String, String)], display: &str, group: i32, log: &Path, fresh: bool) -> Result<Child, String> {
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let file = std::fs::OpenOptions::new().create(true).write(true).truncate(fresh).append(!fresh).open(log);
    let out = || file.as_ref().ok().and_then(|f| f.try_clone().ok()).map_or_else(Stdio::null, Stdio::from);
    let mut c = Command::new(program);
    c.args(args).env("WAYLAND_DISPLAY", display).env_remove("WAYLAND_SOCKET").envs(env.iter().cloned());
    c.stdin(Stdio::null()).stdout(out()).stderr(out());
    std::os::unix::process::CommandExt::process_group(&mut c, group);
    c.spawn().map_err(|e| format!("{} cannot be started: {e}", program.display()))
}

impl Drop for Embedded {
    fn drop(&mut self) {
        if !self.ended() {
            self.resume();
            kill_process_group(self.group, Signal::TERM).ok();
            self.link.ended.store(true, SeqCst);
            self.link.wake();
        }
        self.door.take().map(|d| d.join());
    }
}

// ---------------------------------------------------------------- one connection

/// Main windows of one connection.
struct Top {
    layer: Rc<ZwlrLayerSurfaceV1>,
    surface: Rc<WlSurface>,
    toplevel: Rc<XdgToplevel>,
    mapped: bool,
    /// Width of the shadow that the program draws left of and above its window.
    inset: [i32; 2],
}

struct Conn {
    link: Arc<Link>,
    tops: RefCell<Vec<Top>>,
    /// Surfaces with a new buffer that was not committed yet. We must not commit for them.
    busy: RefCell<Vec<u64>>,
    shell: RefCell<Option<Rc<ZwlrLayerShellV1>>>,
    applied: RefCell<Option<Place>>,
    /// The data source that is the clipboard now.
    copied: Cell<Option<u64>>,
}

type Shared = Rc<Conn>;

impl Conn {
    /// Sends position, size and keyboard mode of the window to the compositor.
    fn configure(&self, layer: &ZwlrLayerSurfaceV1, inset: [i32; 2], p: Place, top: bool) {
        // Hidden means: next to the screen. The program keeps its size and does not redraw.
        let x = if p.shown { p.x } else { -p.w - 4000 };
        layer.send_set_size(p.w.max(1) as u32, p.h.max(1) as u32);
        layer.send_set_margin(p.y - inset[1], 0, 0, x - inset[0]);
        layer.send_set_keyboard_interactivity(if p.shown && p.keyboard && top {
            ZwlrLayerSurfaceV1KeyboardInteractivity::EXCLUSIVE
        } else {
            ZwlrLayerSurfaceV1KeyboardInteractivity::NONE
        });
    }

    fn apply(&self) {
        let p = *self.link.place.lock().unwrap();
        let tops = self.tops.borrow();
        if self.link.close.swap(false, SeqCst) && !tops.is_empty() {
            for t in tops.iter() {
                t.toplevel.send_close();
            }
        }
        if *self.applied.borrow() == Some(p) {
            return;
        }
        let busy = self.busy.borrow();
        if tops.iter().any(|t| busy.contains(&t.surface.unique_id())) {
            // The program is in the middle of a frame; its own commit calls us again.
            return;
        }
        *self.applied.borrow_mut() = Some(p);
        let last = tops.len().saturating_sub(1);
        for (i, t) in tops.iter().enumerate() {
            self.configure(&t.layer, t.inset, p, i == last);
            t.surface.send_commit();
        }
    }

    fn refocus(&self) {
        *self.applied.borrow_mut() = None;
    }

    fn report_windows(&self, fresh: bool) {
        let n = self.tops.borrow().iter().filter(|t| t.mapped).count();
        self.link.report(|r| {
            r.windows = n;
            r.seen |= n > 0;
            r.news.mapped |= fresh;
        });
    }
}

fn serve(socket: OwnedFd, link: &Arc<Link>) -> Result<(), String> {
    let waker = link.add_waker();
    let fail = |e: &dyn std::fmt::Display| format!("the window connection failed: {e}");
    let state = State::builder(Baseline::V6).build().map_err(|e| fail(&e))?;
    let conn: Shared = Rc::new(Conn {
        link: link.clone(),
        tops: RefCell::default(),
        busy: RefCell::default(),
        shell: RefCell::default(),
        applied: RefCell::default(),
        copied: Cell::default(),
    });
    let client = state.add_client(&Rc::new(socket)).map_err(|e| fail(&e))?;
    client.set_handler(Gone { state: state.clone() });
    client.display().set_handler(Display { conn: conn.clone(), ready: false, waiting: Vec::new() });
    let result = loop {
        if state.is_destroyed() {
            break Ok(());
        }
        if let Err(e) = state.before_poll() {
            break if e.is_destroyed() { Ok(()) } else { Err(fail(&e)) };
        }
        sys::wait_any([state.poll_fd().as_fd(), waker.as_fd()], None);
        rustix::io::read(&*waker, &mut [0u8; 8]).ok();
        if let Err(e) = state.dispatch_available() {
            break if e.is_destroyed() { Ok(()) } else { Err(fail(&e)) };
        }
        conn.apply();
    };
    link.wakers.lock().unwrap().retain(|w| !Arc::ptr_eq(w, &waker));
    conn.tops.borrow_mut().clear();
    conn.report_windows(false);
    result
}

struct Gone {
    state: Rc<State>,
}

impl ClientHandler for Gone {
    fn disconnected(self: Box<Self>) {
        self.state.destroy();
    }
}

/// The program's wl_display. Its registries have to wait until we know the layer shell.
struct Display {
    conn: Shared,
    ready: bool,
    waiting: Vec<Rc<WlRegistry>>,
}

impl WlDisplayHandler for Display {
    fn handle_get_registry(&mut self, slf: &Rc<WlDisplay>, registry: &Rc<WlRegistry>) {
        if !self.ready && self.waiting.is_empty() {
            let own = slf.create_child::<WlRegistry>();
            own.set_handler(OwnRegistry { conn: self.conn.clone() });
            slf.send_get_registry(&own);
            let done = slf.create_child::<WlCallback>();
            done.set_handler(FirstRoundtrip { display: slf.clone() });
            slf.send_sync(&done);
        }
        slf.send_get_registry(registry);
        if self.ready {
            registry.set_handler(Registry { conn: self.conn.clone(), filter: GlobalMapper::default(), init: false });
        } else {
            self.waiting.push(registry.clone());
        }
    }
}

struct OwnRegistry {
    conn: Shared,
}

impl WlRegistryHandler for OwnRegistry {
    fn handle_global(&mut self, slf: &Rc<WlRegistry>, name: u32, interface: ObjectInterface, version: u32) {
        if interface == ZwlrLayerShellV1::INTERFACE {
            let shell = slf.state().create_object::<ZwlrLayerShellV1>(version.min(4));
            slf.send_bind(name, shell.clone());
            *self.conn.shell.borrow_mut() = Some(shell);
        }
    }
}

struct FirstRoundtrip {
    display: Rc<WlDisplay>,
}

impl WlCallbackHandler for FirstRoundtrip {
    fn handle_done(&mut self, _: &Rc<WlCallback>, _: u32) {
        let d = &mut *self.display.get_handler_mut::<Display>();
        d.ready = true;
        for r in std::mem::take(&mut d.waiting) {
            r.set_handler(Registry { conn: d.conn.clone(), filter: GlobalMapper::default(), init: false });
        }
    }
}

struct Registry {
    conn: Shared,
    filter: GlobalMapper,
    init: bool,
}

impl WlRegistryHandler for Registry {
    fn handle_bind(&mut self, slf: &Rc<WlRegistry>, name: u32, id: Rc<dyn Object>) {
        match id.interface() {
            XdgWmBase::INTERFACE => id.downcast::<XdgWmBase>().set_handler(WmBase { conn: self.conn.clone() }),
            WlCompositor::INTERFACE => id.downcast::<WlCompositor>().set_handler(Compositor { conn: self.conn.clone() }),
            WlDataDeviceManager::INTERFACE => id.downcast::<WlDataDeviceManager>().set_handler(Clipboard { conn: self.conn.clone() }),
            WlSeat::INTERFACE => id.downcast::<WlSeat>().set_handler(Seat { conn: self.conn.clone() }),
            ZxdgDecorationManagerV1::INTERFACE => return id.downcast::<ZxdgDecorationManagerV1>().set_handler(Decorations),
            OrgKdeKwinServerDecorationManager::INTERFACE => {
                return id.downcast::<OrgKdeKwinServerDecorationManager>().set_handler(Decorations);
            }
            _ => {}
        }
        self.filter.forward_bind(slf, name, &id);
    }

    fn handle_global(&mut self, slf: &Rc<WlRegistry>, name: u32, interface: ObjectInterface, version: u32) {
        use ObjectInterface as I;
        if !self.init {
            self.init = true;
            self.filter.add_synthetic_global(slf, I::ZxdgDecorationManagerV1, 1);
            self.filter.add_synthetic_global(slf, I::OrgKdeKwinServerDecorationManager, 1);
        }
        match interface {
            // We answer these ourselves.
            I::ZxdgDecorationManagerV1 | I::OrgKdeKwinServerDecorationManager => self.filter.ignore_global(name),
            // These need a real xdg_toplevel, which the compositor never gets to see.
            I::XdgWmDialogV1
            | I::XdgToplevelDragManagerV1
            | I::XdgToplevelIconManagerV1
            | I::ZxdgExporterV2 => self.filter.ignore_global(name),
            _ => self.filter.forward_global(slf, name, interface, version),
        }
    }

    fn handle_global_remove(&mut self, slf: &Rc<WlRegistry>, name: u32) {
        self.filter.forward_global_remove(slf, name);
    }
}

struct Compositor {
    conn: Shared,
}

impl WlCompositorHandler for Compositor {
    fn handle_create_surface(&mut self, slf: &Rc<WlCompositor>, id: &Rc<WlSurface>) {
        id.set_handler(Surface { conn: self.conn.clone(), attached: None });
        slf.send_create_surface(id);
    }
}

struct Surface {
    conn: Shared,
    /// A buffer (or the removal of one) that waits for the next commit.
    attached: Option<bool>,
}

impl WlSurfaceHandler for Surface {
    fn handle_attach(&mut self, slf: &Rc<WlSurface>, buffer: Option<&Rc<WlBuffer>>, x: i32, y: i32) {
        if self.attached.is_none() {
            self.conn.busy.borrow_mut().push(slf.unique_id());
        }
        self.attached = Some(buffer.is_some());
        slf.send_attach(buffer, x, y);
    }

    fn handle_commit(&mut self, slf: &Rc<WlSurface>) {
        slf.send_commit();
        let Some(on) = self.attached.take() else { return };
        self.conn.busy.borrow_mut().retain(|s| *s != slf.unique_id());
        let mut changed = false;
        for t in self.conn.tops.borrow_mut().iter_mut().filter(|t| Rc::ptr_eq(&t.surface, slf)) {
            changed = t.mapped != on;
            t.mapped = on;
        }
        if changed {
            self.conn.report_windows(on);
        }
    }

    fn handle_destroy(&mut self, slf: &Rc<WlSurface>) {
        self.conn.busy.borrow_mut().retain(|s| *s != slf.unique_id());
        slf.send_destroy();
    }
}

/// Watches whether the clipboard content comes from this program.
struct Clipboard {
    conn: Shared,
}

impl WlDataDeviceManagerHandler for Clipboard {
    fn handle_create_data_source(&mut self, slf: &Rc<WlDataDeviceManager>, id: &Rc<WlDataSource>) {
        id.set_handler(Clipboard { conn: self.conn.clone() });
        slf.send_create_data_source(id);
    }

    fn handle_get_data_device(&mut self, slf: &Rc<WlDataDeviceManager>, id: &Rc<WlDataDevice>, seat: &Rc<WlSeat>) {
        id.set_handler(Clipboard { conn: self.conn.clone() });
        slf.send_get_data_device(id, seat);
    }
}

impl WlDataDeviceHandler for Clipboard {
    fn handle_set_selection(&mut self, slf: &Rc<WlDataDevice>, source: Option<&Rc<WlDataSource>>, serial: u32) {
        self.conn.copied.set(source.map(|s| s.unique_id()));
        self.conn.link.clipboard.store(source.is_some(), SeqCst);
        slf.send_set_selection(source, serial);
    }
}

impl WlDataSourceHandler for Clipboard {
    fn handle_cancelled(&mut self, slf: &Rc<WlDataSource>) {
        if self.conn.copied.get() == Some(slf.unique_id()) {
            self.conn.copied.set(None);
            self.conn.link.clipboard.store(false, SeqCst);
        }
        slf.send_cancelled();
    }
}

struct Seat {
    conn: Shared,
}

impl WlSeatHandler for Seat {
    fn handle_get_pointer(&mut self, slf: &Rc<WlSeat>, id: &Rc<WlPointer>) {
        id.set_handler(Pointer { conn: self.conn.clone() });
        slf.send_get_pointer(id);
    }
}

struct Pointer {
    conn: Shared,
}

impl WlPointerHandler for Pointer {
    fn handle_button(&mut self, slf: &Rc<WlPointer>, serial: u32, time: u32, button: u32, state: WlPointerButtonState) {
        if state == WlPointerButtonState::PRESSED {
            self.conn.link.report(|r| r.news.clicked = true);
        }
        slf.send_button(serial, time, button, state);
    }
}

struct WmBase {
    conn: Shared,
}

impl XdgWmBaseHandler for WmBase {
    fn handle_create_positioner(&mut self, slf: &Rc<XdgWmBase>, id: &Rc<XdgPositioner>) {
        id.set_handler(Positioner::default());
        slf.send_create_positioner(id);
    }

    fn handle_get_xdg_surface(&mut self, slf: &Rc<XdgWmBase>, id: &Rc<XdgSurface>, surface: &Rc<WlSurface>) {
        // The compositor hears of it only if it becomes a popup.
        id.set_handler(XdgSurf {
            conn: self.conn.clone(),
            surface: surface.clone(),
            base: slf.clone(),
            layer: None,
            geometry: None,
            real: false,
        });
    }
}

struct XdgSurf {
    conn: Shared,
    surface: Rc<WlSurface>,
    base: Rc<XdgWmBase>,
    layer: Option<Rc<ZwlrLayerSurfaceV1>>,
    geometry: Option<[i32; 4]>,
    /// Whether the compositor knows this object.
    real: bool,
}

impl XdgSurfaceHandler for XdgSurf {
    fn handle_destroy(&mut self, slf: &Rc<XdgSurface>) {
        slf.unset_handler();
        if std::mem::take(&mut self.real) {
            slf.send_destroy();
        } else {
            slf.delete_id();
        }
    }

    fn handle_get_toplevel(&mut self, slf: &Rc<XdgSurface>, id: &Rc<XdgToplevel>) {
        let Some(shell) = self.conn.shell.borrow().clone() else {
            self.conn.link.report(|r| r.error = Some("the compositor does not support wlr-layer-shell".into()));
            return;
        };
        let layer = shell.create_child::<ZwlrLayerSurfaceV1>();
        shell.send_get_layer_surface(&layer, &self.surface, None, ZwlrLayerShellV1Layer::OVERLAY, "wraelay-app");
        layer.send_set_anchor(ZwlrLayerSurfaceV1Anchor::TOP | ZwlrLayerSurfaceV1Anchor::LEFT);
        layer.send_set_exclusive_zone(-1);
        let place = *self.conn.link.place.lock().unwrap();
        self.conn.configure(&layer, [0, 0], place, true);
        if id.version() >= XdgToplevel::MSG__WM_CAPABILITIES__SINCE {
            id.send_wm_capabilities(&[]);
        }
        id.set_forward_to_server(false);
        id.set_handler(Toplevel { conn: self.conn.clone(), layer: layer.clone() });
        layer.set_handler(Layer { xdg: slf.clone(), toplevel: id.clone() });
        self.conn.tops.borrow_mut().push(Top { layer: layer.clone(), surface: self.surface.clone(), toplevel: id.clone(), mapped: false, inset: [0, 0] });
        self.conn.refocus();
        self.layer = Some(layer);
    }

    fn handle_get_popup(&mut self, slf: &Rc<XdgSurface>, id: &Rc<XdgPopup>, parent: Option<&Rc<XdgSurface>>, positioner: &Rc<XdgPositioner>) {
        if !self.real {
            self.real = true;
            self.base.send_get_xdg_surface(slf, &self.surface);
        }
        if let Some([x, y, w, h]) = self.geometry {
            slf.send_set_window_geometry(x, y, w, h);
        }
        let mut real_parent = parent;
        let mut layer = None;
        let mut offset = [0, 0];
        if let Some(p) = parent
            && let Ok(p) = p.try_get_handler_ref::<XdgSurf>()
            && let Some(l) = &p.layer
        {
            layer = Some(l.clone());
            real_parent = None;
            offset = p.geometry.map_or([0, 0], |g| [g[0], g[1]]);
        }
        // Popups of a layer surface count from the surface, not from the window inside it.
        let anchor = positioner.get_handler_ref::<Positioner>().anchor.filter(|_| layer.is_some() && offset != [0, 0]);
        if let Some([x, y, w, h]) = anchor {
            positioner.send_set_anchor_rect(x + offset[0], y + offset[1], w, h);
        }
        slf.send_get_popup(id, real_parent, positioner);
        if let Some([x, y, w, h]) = anchor {
            positioner.send_set_anchor_rect(x, y, w, h);
        }
        let origin = match (&layer, parent) {
            (Some(_), _) => [0, 0],
            (None, Some(p)) => self
                .conn
                .link
                .report
                .lock()
                .unwrap()
                .popups
                .iter()
                .find(|x| x.0 == p.unique_id())
                .map_or([0, 0], |x| [x.1[0], x.1[1]]),
            _ => [0, 0],
        };
        if let Some(l) = layer {
            l.send_get_popup(id);
        }
        id.set_handler(Popup { conn: self.conn.clone(), key: slf.unique_id(), offset, origin });
    }

    fn handle_set_window_geometry(&mut self, slf: &Rc<XdgSurface>, x: i32, y: i32, w: i32, h: i32) {
        self.geometry = Some([x, y, w, h]);
        if self.real {
            slf.send_set_window_geometry(x, y, w, h);
        }
        if let Some(l) = &self.layer {
            for t in self.conn.tops.borrow_mut().iter_mut().filter(|t| Rc::ptr_eq(&t.layer, l) && t.inset != [x, y]) {
                t.inset = [x, y];
                self.conn.refocus();
            }
        }
    }

    fn handle_ack_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        if let Some(l) = &self.layer {
            l.send_ack_configure(serial);
        } else if self.real {
            slf.send_ack_configure(serial);
        }
    }
}

struct Toplevel {
    conn: Shared,
    layer: Rc<ZwlrLayerSurfaceV1>,
}

impl XdgToplevelHandler for Toplevel {
    fn handle_set_title(&mut self, _: &Rc<XdgToplevel>, title: &str) {
        self.conn.link.report(|r| r.title = title.to_string());
    }

    fn handle_destroy(&mut self, slf: &Rc<XdgToplevel>) {
        slf.unset_handler();
        self.conn.tops.borrow_mut().retain(|t| !Rc::ptr_eq(&t.layer, &self.layer));
        self.conn.refocus();
        self.conn.report_windows(false);
        self.layer.send_destroy();
    }
}

struct Layer {
    xdg: Rc<XdgSurface>,
    toplevel: Rc<XdgToplevel>,
}

impl ZwlrLayerSurfaceV1Handler for Layer {
    fn delete_id(&mut self, slf: &Rc<ZwlrLayerSurfaceV1>) {
        slf.unset_handler();
        self.toplevel.delete_id();
    }

    fn handle_configure(&mut self, _: &Rc<ZwlrLayerSurfaceV1>, serial: u32, width: u32, height: u32) {
        // Maximized windows have no shadows or rounded corners and accept any size.
        let states = [XdgToplevelState::ACTIVATED, XdgToplevelState::MAXIMIZED];
        let bytes: Vec<u8> = states.iter().flat_map(|s| s.0.to_ne_bytes()).collect();
        self.toplevel.send_configure(width as i32, height as i32, &bytes);
        self.xdg.send_configure(serial);
    }

    fn handle_closed(&mut self, _: &Rc<ZwlrLayerSurfaceV1>) {
        self.toplevel.send_close();
    }
}

#[derive(Default)]
struct Positioner {
    anchor: Option<[i32; 4]>,
}

impl XdgPositionerHandler for Positioner {
    fn handle_set_anchor_rect(&mut self, slf: &Rc<XdgPositioner>, x: i32, y: i32, w: i32, h: i32) {
        self.anchor = Some([x, y, w, h]);
        slf.send_set_anchor_rect(x, y, w, h);
    }
}

struct Popup {
    conn: Shared,
    key: u64,
    /// Where the window begins inside its surface.
    offset: [i32; 2],
    /// Position of the parent popup.
    origin: [i32; 2],
}

impl Popup {
    fn forget(&self) {
        self.conn.link.report(|r| r.popups.retain(|p| p.0 != self.key));
    }
}

impl XdgPopupHandler for Popup {
    fn handle_configure(&mut self, slf: &Rc<XdgPopup>, x: i32, y: i32, w: i32, h: i32) {
        self.forget();
        let r = [self.origin[0] + x, self.origin[1] + y, w, h];
        self.conn.link.report(|rep| rep.popups.push((self.key, r)));
        slf.send_configure(x - self.offset[0], y - self.offset[1], w, h);
    }

    fn handle_popup_done(&mut self, slf: &Rc<XdgPopup>) {
        self.forget();
        slf.send_popup_done();
    }

    fn handle_destroy(&mut self, slf: &Rc<XdgPopup>) {
        self.forget();
        slf.send_destroy();
    }
}

/// Programs are told that somebody else draws the frame, which is true: we do.
struct Decorations;

impl ZxdgDecorationManagerV1Handler for Decorations {
    fn handle_destroy(&mut self, slf: &Rc<ZxdgDecorationManagerV1>) {
        slf.delete_id();
    }

    fn handle_get_toplevel_decoration(&mut self, _: &Rc<ZxdgDecorationManagerV1>, id: &Rc<ZxdgToplevelDecorationV1>, _: &Rc<XdgToplevel>) {
        id.set_handler(Decorations);
        id.send_configure(ZxdgToplevelDecorationV1Mode::SERVER_SIDE);
    }
}

impl ZxdgToplevelDecorationV1Handler for Decorations {
    fn handle_destroy(&mut self, slf: &Rc<ZxdgToplevelDecorationV1>) {
        slf.delete_id();
    }

    fn handle_set_mode(&mut self, slf: &Rc<ZxdgToplevelDecorationV1>, _: ZxdgToplevelDecorationV1Mode) {
        slf.send_configure(ZxdgToplevelDecorationV1Mode::SERVER_SIDE);
    }

    fn handle_unset_mode(&mut self, slf: &Rc<ZxdgToplevelDecorationV1>) {
        slf.send_configure(ZxdgToplevelDecorationV1Mode::SERVER_SIDE);
    }
}

impl OrgKdeKwinServerDecorationManagerHandler for Decorations {
    fn handle_create(&mut self, _: &Rc<OrgKdeKwinServerDecorationManager>, id: &Rc<OrgKdeKwinServerDecoration>, _: &Rc<WlSurface>) {
        id.set_handler(Decorations);
        id.send_mode(OrgKdeKwinServerDecorationMode::SERVER.0);
    }
}

impl OrgKdeKwinServerDecorationHandler for Decorations {
    fn handle_release(&mut self, slf: &Rc<OrgKdeKwinServerDecoration>) {
        slf.delete_id();
    }

    fn handle_request_mode(&mut self, slf: &Rc<OrgKdeKwinServerDecoration>, mode: u32) {
        slf.send_mode(mode);
    }
}
