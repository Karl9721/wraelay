//! Small operating-system helpers: paths, wake-ups, polling, child processes.

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    fs, io,
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match std::env::var_os(var) {
        Some(v) if Path::new(&v).is_absolute() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config")
}

pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share")
}

pub fn config_dir() -> PathBuf {
    config_home().join("wraelay")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("wraelay")
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("wraelay")
}

pub fn runtime_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_dir())
}

/// Replaces a file in one step and waits for the disk, so that neither a crash nor a power
/// cut leaves half a file or an empty one behind. The file keeps its permissions.
pub fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    replace(path, data, true)
}

/// The same without waiting, for what can be fetched again.
pub fn write_cache(path: &Path, data: &[u8]) -> io::Result<()> {
    replace(path, data, false)
}

fn replace(path: &Path, data: &[u8], lasting: bool) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let put = || {
        let mut file = fs::File::create(&tmp)?;
        if let Ok(old) = fs::metadata(path) {
            file.set_permissions(old.permissions())?;
        }
        io::Write::write_all(&mut file, data)?;
        if lasting {
            file.sync_all()?;
        }
        fs::rename(&tmp, path)
    };
    put().inspect_err(|_| {
        fs::remove_file(&tmp).ok();
    })
}

static WAKER: OnceLock<OwnedFd> = OnceLock::new();

/// The descriptor that becomes readable after `wake`.
pub fn waker() -> &'static OwnedFd {
    WAKER.get_or_init(|| {
        rustix::event::eventfd(0, rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK)
            .expect("eventfd")
    })
}

/// Makes the main loop run once. Safe to call from any thread and from a signal handler.
pub fn wake() {
    if let Some(fd) = WAKER.get() {
        rustix::io::write(fd, &1u64.to_ne_bytes()).ok();
    }
}

pub fn clear_wake() {
    rustix::io::read(waker(), &mut [0u8; 8]).ok();
}

fn timespec(d: Duration) -> Timespec {
    Timespec { tv_sec: d.as_secs() as i64, tv_nsec: d.subsec_nanos() as _ }
}

/// Waits until one of the descriptors is readable (or has failed) and says which ones are.
pub fn wait_any<const N: usize>(fds: [BorrowedFd; N], timeout: Option<Duration>) -> [bool; N] {
    let mut p = fds.map(|f| PollFd::from_borrowed_fd(f, PollFlags::IN));
    match poll(&mut p, timeout.map(timespec).as_ref()) {
        Ok(n) if n > 0 => p.map(|f| !f.revents().is_empty()),
        _ => [false; N],
    }
}

pub fn wait_readable(fd: BorrowedFd, timeout: Duration) -> bool {
    wait_any([fd], Some(timeout))[0]
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Reads `2026-12-13T13:19:28Z` as Unix time.
pub fn parse_time(s: &str) -> Option<u64> {
    let mut n = s.split(|c: char| !c.is_ascii_digit()).map(|p| p.parse::<i64>().ok());
    let mut next = || n.next().flatten();
    let (y, m, d, h, min, sec) = (next()?, next()?, next()?, next()?, next()?, next()?);
    // Days since 1970 in the Gregorian calendar, with years that begin in March.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + d - 1 - 719_468;
    u64::try_from(days * 86_400 + h * 3600 + min * 60 + sec).ok()
}

/// `5 min`, `3 h` or `2 d` for a number of seconds.
pub fn span(seconds: u64) -> String {
    match seconds {
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86_400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86_400),
    }
}

/// The local time, counted like Unix time. The log of the game has local times too.
pub fn local_now() -> u64 {
    let now = unix_now();
    now.saturating_add_signed(i64::from(local(now).tm_gmtoff))
}

/// Local wall-clock time as `14:05`.
pub fn clock() -> String {
    let tm = local(unix_now());
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

fn local(now: u64) -> libc::tm {
    let t = now as _;
    // SAFETY: `tm` is plain data and `localtime_r` fills it in.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// Finds a program in `PATH`, or checks an absolute path.
pub fn which(name: &str) -> Option<PathBuf> {
    let ok = |p: &Path| {
        p.is_file() && rustix::fs::access(p, rustix::fs::Access::EXEC_OK).is_ok()
    };
    if name.contains('/') {
        let p = match name.strip_prefix("~/") {
            Some(rest) => home().join(rest),
            None => PathBuf::from(name),
        };
        return ok(&p).then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
    // niri may have been started without the user's shell profile.
    dirs.extend([home().join(".local/bin"), "/usr/local/bin".into(), "/usr/bin".into(), "/opt/bin".into()]);
    dirs.into_iter().map(|d| d.join(name)).find(|p| ok(p))
}

/// Prepares a command that outlives us and the terminal.
pub fn detached(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: `setsid` may be called between fork and exec.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    c
}

/// Starts a command and reaps it when it ends.
pub fn launch(mut c: Command) -> io::Result<u32> {
    let mut child = c.spawn()?;
    let id = child.id();
    std::thread::Builder::new().stack_size(64 * 1024).spawn(move || child.wait())?;
    Ok(id)
}

/// Runs a short command and returns its standard output, or nothing if it fails or hangs.
pub fn capture(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    let mut child = Command::new(which(program)?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let end = std::time::Instant::now() + limit;
    let mut text = Vec::new();
    let mut out = fs::File::from(OwnedFd::from(out));
    let mut buf = [0u8; 4096];
    let complete = loop {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() || !wait_readable(out.as_fd(), left) {
            break false;
        }
        match io::Read::read(&mut out, &mut buf) {
            Ok(0) => break true,
            Ok(n) => text.extend_from_slice(&buf[..n]),
            Err(_) => break false,
        }
    };
    if !complete {
        child.kill().ok();
    }
    let status = child.wait().ok()?;
    (complete && status.success()).then(|| String::from_utf8_lossy(&text).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("wraelay-sys-{}", std::process::id()));
        let file = dir.join("a/b.json");
        write_atomic(&file, b"one").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&file, b"two").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two");
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        // A folder is in the way: nothing is left behind.
        assert!(write_cache(&dir.join("a"), b"x").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn times() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-12-13T13:19:28Z"), Some(1_797_167_968));
        assert_eq!(parse_time("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(parse_time("soon"), None);
        assert_eq!([span(59), span(7200), span(200_000)], ["0 min", "2 h", "2 d"]);
    }
}
