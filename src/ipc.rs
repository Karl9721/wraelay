//! Commands from `wraelay toggle` and friends reach the running overlay over a Unix socket.

use crate::sys;
use std::{
    fs::File,
    io::{self, Read, Write},
    net::Shutdown,
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    time::{Duration, Instant},
};

/// One socket per compositor session, so nested or parallel sessions do not mix.
fn path(ext: &str) -> Result<PathBuf, String> {
    let dir = sys::runtime_dir().ok_or("XDG_RUNTIME_DIR is not set; run this inside your desktop session")?;
    let set = |v| std::env::var(v).ok().filter(|d| !d.is_empty());
    // An X11 session has names such as ":0".
    let display = set("WAYLAND_DISPLAY").or_else(|| set("DISPLAY").map(|d| d.replace(':', "x"))).unwrap_or_default();
    let display = display.rsplit('/').next().unwrap_or_default();
    Ok(dir.join(format!("wraelay-{display}.{ext}")))
}

/// Sends one command. `Ok(None)` means that no overlay is running.
pub fn send(cmd: &str) -> Result<Option<String>, String> {
    let Ok(mut s) = UnixStream::connect(path("sock")?) else { return Ok(None) };
    s.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut talk = || -> io::Result<String> {
        s.write_all(cmd.as_bytes())?;
        s.shutdown(Shutdown::Write)?;
        let mut out = String::new();
        s.read_to_string(&mut out)?;
        Ok(out)
    };
    talk().map(Some).map_err(|e| format!("the running overlay does not answer: {e}"))
}

/// Ends the running overlay and waits until it has saved everything. Returns whether there was one.
pub fn quit() -> Result<bool, String> {
    if send("quit")?.is_none() {
        return Ok(false);
    }
    let lock = File::open(path("lock")?).map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs(8);
    while !take(&lock) {
        if Instant::now() > end {
            return Err("the running overlay does not end".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}

/// Only one overlay at a time can have the lock, and it keeps it until it has ended.
fn take(lock: &File) -> bool {
    rustix::fs::flock(lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_ok()
}

pub struct Server {
    pub socket: UnixListener,
    _lock: File,
}

impl Server {
    /// `Ok(None)` means that another instance is already running.
    pub fn start() -> Result<Option<Server>, String> {
        let lock = File::create(path("lock")?).map_err(|e| e.to_string())?;
        if !take(&lock) {
            return Ok(None);
        }
        // We hold the lock, so a socket that still exists is left over from a crash.
        let p = path("sock")?;
        std::fs::remove_file(&p).ok();
        let socket = UnixListener::bind(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok(Some(Server { socket, _lock: lock }))
    }

    /// Answers everybody who is waiting.
    pub fn serve(&self, mut answer: impl FnMut(&str) -> String) {
        while let Ok((mut s, _)) = self.socket.accept() {
            s.set_read_timeout(Some(Duration::from_millis(200))).ok();
            s.set_write_timeout(Some(Duration::from_millis(200))).ok();
            let mut cmd = String::new();
            if (&mut s).take(256 * 1024).read_to_string(&mut cmd).is_ok() {
                s.write_all(answer(cmd.trim()).as_bytes()).ok();
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(p) = path("sock") {
            std::fs::remove_file(p).ok();
        }
    }
}
