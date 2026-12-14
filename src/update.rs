//! Keeps the installed program up to date with the releases on GitHub. A new version replaces
//! the old one only after it arrived complete and has shown that it works on this computer.

use crate::{config::Store, install, ipc, net::{self, Load}, sys};
use serde::Deserialize;
use std::{
    io::Read,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const RELEASES: &str = "https://github.com/Karl9721/wraelay/releases";

/// What is new, for the message after an update.
pub const NEWS: &str = "New: the item check shows how high modifiers rolled, what similar items cost in the middle and the items you checked before, Maps goes on after a restart of the game, and Campaign says how much experience an area gives.";

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const EVERY: Duration = Duration::from_secs(3 * 3600);
const AGAIN: Duration = Duration::from_secs(30 * 60);
/// The overlay restarts only when it was closed for this long. Closed windows keep what they
/// show until then.
const QUIET: Duration = Duration::from_secs(10 * 60);
/// With a text in the clipboard that came from the overlay, because the restart loses it.
const QUIET_COPIED: Duration = Duration::from_secs(40 * 60);

/// `update.json` of a release. `tools/package.sh` writes it.
#[derive(Deserialize)]
struct Release {
    version: String,
    program: File,
    pob: File,
}

/// A program, with the sum and the size that it has after unpacking.
#[derive(Deserialize)]
struct File {
    sha256: String,
    size: u64,
}

/// For tests without GitHub.
fn site() -> Option<String> {
    std::env::var("WRAELAY_RELEASES").ok().filter(|s| !s.is_empty())
}

fn numbers(v: &str) -> Option<Vec<u32>> {
    let n: Option<Vec<u32>> = v.split('.').map(|p| p.parse().ok()).collect();
    n.filter(|n| n.len() == 3)
}

/// Whether version `a` is newer than `b`. Anything that is no version is not newer.
pub fn newer(a: &str, b: &str) -> bool {
    matches!((numbers(a), numbers(b)), (Some(a), Some(b)) if a > b)
}

fn sum(data: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// Unpacks a downloaded program and compares it with what the release promises.
fn unpack(packed: &[u8], want: &File) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let read = flate2::read::GzDecoder::new(packed).take(want.size.saturating_add(1)).read_to_end(&mut out);
    if read.is_err() || out.len() as u64 != want.size || !sum(&out).eq_ignore_ascii_case(&want.sha256) {
        return Err("the download was damaged; the installed version stays".into());
    }
    Ok(out)
}

/// The copy of the version before this one.
pub fn previous() -> PathBuf {
    sys::data_home().join("wraelay/wraelay-previous")
}

/// Whether this process is the installed program and not one that was only unpacked or built.
fn is_installed() -> bool {
    let real = |p: &Path| p.canonicalize().ok();
    std::env::current_exe().ok().and_then(|p| real(&p)).is_some_and(|p| Some(p) == real(&install::program()))
}

fn put(to: &Path, data: &[u8]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("{} cannot be written: {e}", to.display());
    sys::write_atomic(to, data).map_err(fail)?;
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o755)).map_err(fail)
}

/// Installs the newest release if it is newer than this program. Returns its version.
fn fetch() -> Result<Option<String>, String> {
    let base = site();
    let url = match &base {
        Some(s) => format!("{s}/update.json"),
        None => format!("{RELEASES}/latest/download/update.json"),
    };
    let reply = net::request(&url, None)?;
    if reply.status == 404 {
        // A release without this file wants to be installed by hand.
        return Ok(None);
    }
    let new: Release = serde_json::from_slice(&reply.ok(&url)?).map_err(|_| "the list of versions could not be read".to_string())?;
    if !newer(&new.version, VERSION) {
        return Ok(None);
    }
    let get = |name: &str, want: &File| {
        let url = match &base {
            Some(s) => format!("{s}/{name}.gz"),
            None => format!("{RELEASES}/download/v{}/{name}.gz", new.version),
        };
        unpack(&net::download(&url)?, want)
    };
    let program = get("wraelay", &new.program)?;
    // Try it before anything is replaced.
    let trial = previous().with_file_name(format!("wraelay-trial-{}", std::process::id()));
    let works = put(&trial, &program).map(|()| {
        let run = |arg: &str, limit: u64| sys::capture(&trial.to_string_lossy(), &[arg], Duration::from_secs(limit)).unwrap_or_default();
        run("version", 10).trim() == format!("wraelay {}", new.version) && run("selftest", 30).trim() == "ok"
    });
    std::fs::remove_file(&trial).ok();
    if !works? {
        return Err(format!("version {} does not run on this computer; the installed version stays", new.version));
    }
    let pob = install::pob();
    if pob.is_file() && std::fs::read(&pob).is_ok_and(|d| !sum(&d).eq_ignore_ascii_case(&new.pob.sha256)) {
        put(&pob, &get(install::POB_FILE, &new.pob)?)?;
    }
    let to = install::program();
    let old = std::fs::read(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    put(&previous(), &old)?;
    put(&to, &program)?;
    Ok(Some(new.version))
}

/// Looks for new versions from time to time.
pub struct Updater {
    installed: bool,
    next: Instant,
    job: Load<Option<String>>,
    /// This version is in place and runs after a restart.
    pub waiting: Option<String>,
    /// How the last look ended.
    pub status: String,
    /// The overlay was closed, or a command arrived, at this time.
    pub used: Instant,
}

impl Default for Updater {
    fn default() -> Self {
        let now = Instant::now();
        Updater { installed: is_installed(), next: now + Duration::from_secs(20), job: Load::Empty, waiting: None, status: String::new(), used: now }
    }
}

impl Updater {
    pub fn installed(&self) -> bool {
        self.installed
    }

    pub fn busy(&self) -> bool {
        self.job.is_busy()
    }

    pub fn start(&mut self) {
        if self.installed && !self.busy() && self.waiting.is_none() {
            self.job = Load::start(fetch);
        }
    }

    /// Returns true if something changed.
    pub fn poll(&mut self, auto: bool) -> bool {
        if auto && self.next <= Instant::now() {
            self.next = Instant::now() + EVERY;
            self.start();
        }
        if !self.job.poll() {
            return false;
        }
        match std::mem::replace(&mut self.job, Load::Empty) {
            Load::Ready(Some(v)) => {
                self.status = format!("Version {v} is installed and starts by itself when the overlay was not used for a while.");
                self.waiting = Some(v);
            }
            Load::Ready(None) => self.status = format!("This is the newest version. Checked at {}.", sys::clock()),
            Load::Failed(e) => {
                self.status = format!("No update: {e}.");
                self.next = Instant::now() + AGAIN;
            }
            _ => {}
        }
        true
    }

    pub fn next_wake(&self, auto: bool) -> Option<Duration> {
        (auto && self.installed && self.waiting.is_none()).then(|| self.next.saturating_duration_since(Instant::now()))
    }

    /// How long the closed overlay still has to wait before it may restart.
    pub fn restart_in(&self, copied: bool) -> Option<Duration> {
        self.waiting.as_ref()?;
        Some((self.used + if copied { QUIET_COPIED } else { QUIET }).saturating_duration_since(Instant::now()))
    }
}

/// Becomes the installed program. Comes back only if that fails.
pub fn restart(first: &str) -> String {
    let to = install::program();
    let e = std::process::Command::new(&to).arg("daemon").args(first.split_whitespace()).exec();
    format!("{}: {e}", to.display())
}

/// `wraelay update`, or with `--back` the version before this one.
pub fn command(args: &[String]) -> Result<(), String> {
    let to = install::program();
    match args {
        [] if !is_installed() => Err(format!("only the installed program updates itself, and this is not {}. Run: wraelay install", to.display())),
        [] => {
            println!("Looking for a version newer than {VERSION}");
            match fetch()? {
                Some(v) => {
                    ipc::quit()?;
                    println!("ok    Version {v} is installed. The next key press starts it");
                }
                None => println!("ok    {VERSION} is the newest version"),
            }
            Ok(())
        }
        [a] if a == "--back" => {
            let old = std::fs::read(previous()).map_err(|_| "there is no older version here")?;
            ipc::quit()?;
            let mut s = Store::load();
            s.cfg.auto_update = false;
            s.save();
            s.settle();
            if let Some(p) = s.take_problem() {
                return Err(p);
            }
            put(&to, &old)?;
            std::fs::remove_file(previous()).ok();
            let v = sys::capture(&to.to_string_lossy(), &["version"], Duration::from_secs(10)).unwrap_or_default();
            println!("ok    {} is back. Automatic updates are off now; Settings turns them on again", v.trim());
            Ok(())
        }
        _ => Err("the only option is --back".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn versions() {
        assert!(newer("1.0.2", "1.0.1") && newer("1.1.0", "1.0.10") && newer("1.0.10", "1.0.9"));
        assert!(!newer("1.0.1", "1.0.1") && !newer("1.0.1", "1.1.0"));
        assert!(!newer("../2.0.0", "1.0.0") && !newer("2.0", "1.0.0") && !newer("", "1.0.0"));
    }

    #[test]
    fn only_complete_downloads() {
        let text = b"a program";
        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(text).unwrap();
        let packed = z.finish().unwrap();
        let good = File { sha256: sum(text), size: 9 };
        assert_eq!(unpack(&packed, &good).unwrap(), text);
        assert!(unpack(&packed[..packed.len() - 12], &good).is_err());
        assert!(unpack(&packed, &File { sha256: sum(b"b program"), size: 9 }).is_err());
        assert!(unpack(&packed, &File { sha256: sum(text), size: 8 }).is_err());
        assert!(unpack(b"<html>", &good).is_err());
    }
}
