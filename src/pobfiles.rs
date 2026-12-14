//! Gets the files of Path of Building. The program would do it itself, but it gives up after a
//! minute, starts over, and cannot go on while the overlay is closed.

use crate::{net, sys, theme};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{Receiver, RecvTimeoutError, sync_channel},
    },
    time::{Duration, Instant},
};

const TABLE: &str = "https://raw.githubusercontent.com/meehl/rusty-pob-manifest/main";
const SOURCE: &str = "https://github.com/PathOfBuildingCommunity/PathOfBuilding-PoE2/archive/refs/tags";
/// The program writes this file when everything is in place, and looks only for it.
const MARK: &str = "rpob.version";
/// GitHub does not say how large the download is, so it was measured for this version. Others
/// are about as large.
const MEASURED: (&str, u64) = ("0.24.0", 401_603_923);
/// The files need 430 MB, and this much more should stay free.
const NEEDED: u64 = 600 << 20;
/// Without any data for this long the connection is dead.
const SILENCE: Duration = Duration::from_secs(45);
/// So many broken downloads are enough. Times without a connection do not count.
const BROKEN: u32 = 6;
/// After this long without a connection it stops as well.
const OFFLINE: Duration = Duration::from_secs(6 * 3600);

pub fn folder() -> PathBuf {
    sys::data_home().join("RustyPathOfBuilding2")
}

pub fn complete() -> bool {
    folder().join(MARK).is_file()
}

/// Whether `program` is the one that this module knows how to prepare.
pub fn knows(program: &Path) -> bool {
    program.file_name().is_some_and(|n| n.to_string_lossy().starts_with("rusty-path-of-building"))
}

#[derive(Clone, Default, PartialEq, Debug)]
pub enum Phase {
    #[default]
    Asking,
    Loading,
    /// The connection failed for this reason, and at this time it tries again.
    Waiting(String, Option<Instant>),
    Finishing,
    Done,
    Failed(String),
}

#[derive(Clone, Default)]
struct Progress {
    phase: Phase,
    got: u64,
    total: u64,
    exact: bool,
    /// Bytes per second.
    speed: f64,
}

enum Problem {
    /// Cancelled by the user.
    Stopped,
    /// It may work later.
    Network(String),
    /// Trying again does not help.
    Final(String),
}

fn disk(path: &Path) -> impl Fn(io::Error) -> Problem {
    move |e| Problem::Final(format!("{} cannot be written: {e}.", path.display()))
}

/// The work goes on in a thread of its own, whether the overlay is open or not.
pub struct Install {
    now: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
    seen: Phase,
}

struct Job {
    now: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
    program: PathBuf,
    target: PathBuf,
    /// Everything goes here first, so that the folder of the program never has half of it.
    part: PathBuf,
    table: String,
    source: String,
    needed: u64,
    silence: Duration,
    pause: Duration,
}

const PART: &str = "RustyPathOfBuilding2.part-";

/// Removes what an overlay that was ended in the middle left behind.
fn clean() {
    let own = format!("{PART}{}-", std::process::id());
    for f in fs::read_dir(sys::data_home()).into_iter().flatten().flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.starts_with(PART) && !name.starts_with(&own) {
            fs::remove_dir_all(f.path()).ok();
        }
    }
}

fn lock(p: &Mutex<Progress>) -> MutexGuard<'_, Progress> {
    p.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Install {
    pub fn start(program: &Path) -> Install {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        // One that was cancelled just now may still be busy with its folder.
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        // For tests without GitHub.
        let site = std::env::var("WRAELAY_POB_SITE").ok().filter(|s| !s.is_empty());
        let job = Job {
            now: Arc::default(),
            stop: Arc::default(),
            program: program.into(),
            target: folder(),
            part: folder().with_file_name(format!("{PART}{}-{n}", std::process::id())),
            table: site.clone().unwrap_or_else(|| TABLE.into()),
            source: site.unwrap_or_else(|| SOURCE.into()),
            needed: NEEDED,
            silence: SILENCE,
            pause: Duration::from_secs(5),
        };
        let i = Install { now: job.now.clone(), stop: job.stop.clone(), seen: Phase::Asking };
        std::thread::spawn(move || {
            let now = job.now.clone();
            clean();
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run()));
            lock(&now).phase = match end {
                Ok(Ok(())) => Phase::Done,
                Ok(Err(Problem::Stopped)) => Phase::Failed("Stopped.".into()),
                Ok(Err(Problem::Final(e) | Problem::Network(e))) => Phase::Failed(e),
                Err(_) => Phase::Failed("The files could not be read; please report it.".into()),
            };
            sys::wake();
        });
        i
    }

    pub fn phase(&self) -> Phase {
        lock(&self.now).phase.clone()
    }

    pub fn busy(&self) -> bool {
        !matches!(self.phase(), Phase::Done | Phase::Failed(_))
    }

    /// Returns true if it came to another phase.
    pub fn poll(&mut self) -> bool {
        let now = self.phase();
        let new = now != self.seen;
        self.seen = now;
        new
    }

    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// A few words for the corner of the overlay.
    pub fn brief(&self) -> String {
        let p = lock(&self.now).clone();
        match p.phase {
            Phase::Asking => "Path of Building: starting".into(),
            Phase::Loading => format!("Path of Building: {} %", percent(p.got, p.total)),
            Phase::Waiting(..) => "Path of Building: waiting for the internet".into(),
            Phase::Finishing => "Path of Building: almost ready".into(),
            Phase::Done => "Path of Building: ready".into(),
            Phase::Failed(_) => "Path of Building: download failed".into(),
        }
    }

    /// The content of the window. Returns what the user wants.
    pub fn ui(&self, ui: &mut egui::Ui) -> Option<Wish> {
        let p = lock(&self.now).clone();
        let mut wish = None;
        let w = ui.available_width().min(520.0);
        ui.add_space((ui.available_height() * 0.25).min(120.0));
        ui.vertical_centered(|ui| {
            ui.set_max_width(w);
            let mut note = "You can close the overlay and play. The download goes on.";
            match &p.phase {
                Phase::Failed(e) => {
                    theme::heading(ui, "Path of Building is not ready");
                    ui.label(egui::RichText::new(e).color(theme::EMBER));
                    ui.add_space(10.0);
                    if theme::main_button(ui, "Try again").clicked() {
                        wish = Some(Wish::Again);
                    }
                    if ui.button("Open the web version").clicked() {
                        wish = Some(Wish::Web);
                    }
                    return;
                }
                Phase::Waiting(e, at) => {
                    theme::heading(ui, "Waiting for the internet");
                    ui.label(theme::dim(e));
                    if let Some(at) = at {
                        ui.label(theme::dim(format!("Next try in {} s.", at.saturating_duration_since(Instant::now()).as_secs() + 1)));
                    }
                    note = "It tries again by itself, also while the overlay is closed.";
                }
                _ => {
                    theme::heading(ui, "Getting Path of Building ready");
                    ui.label(theme::dim("Its files are downloaded once. After that it opens at once."));
                }
            }
            ui.add_space(12.0);
            let (r, _) = ui.allocate_exact_size(egui::vec2(w, 12.0), egui::Sense::hover());
            let share = match p.phase {
                Phase::Finishing | Phase::Done => 1.0,
                _ => part(p.got, p.total),
            };
            ui.painter().rect_filled(r, 6.0, theme::SLATE);
            let lit = egui::Rect::from_min_size(r.min, egui::vec2((w * share).max(if share > 0.0 { 12.0 } else { 0.0 }), r.height()));
            ui.painter().rect_filled(lit, 6.0, theme::CANDLE);
            ui.add_space(6.0);
            ui.label(match p.phase {
                Phase::Finishing | Phase::Done => "Everything is here. Putting the files in place.".into(),
                Phase::Loading => p.line(),
                _ => String::new(),
            });
            ui.add_space(10.0);
            ui.label(theme::small(note));
            ui.add_space(10.0);
            if p.phase != Phase::Finishing && ui.button("Cancel the download").clicked() {
                wish = Some(Wish::Cancel);
            }
        });
        ui.ctx().request_repaint_after(Duration::from_millis(400));
        wish
    }
}

#[derive(PartialEq, Debug)]
pub enum Wish {
    Again,
    Web,
    Cancel,
}

/// How much is done. Never all of it, because the total can be a guess.
fn part(got: u64, total: u64) -> f32 {
    (got as f32 / total.max(1) as f32).min(0.99)
}

fn percent(got: u64, total: u64) -> u32 {
    (part(got, total) * 100.0) as u32
}

impl Progress {
    /// `120 of 402 MB (29 %), 8.1 MB/s, about 1 min left`
    fn line(&self) -> String {
        let mb = |b: u64| (b + 500_000) / 1_000_000;
        let about = if self.exact { "" } else { "about " };
        let mut s = format!("{} of {about}{} MB ({} %)", mb(self.got), mb(self.total.max(self.got)), percent(self.got, self.total));
        if self.speed > 1000.0 && self.got < self.total {
            let left = (self.total - self.got) as f64 / self.speed;
            let left = match left as u64 {
                0..=59 => "less than a minute".to_string(),
                s @ 60..=5399 => format!("about {} min", (s + 30) / 60),
                s => format!("about {} h", (s + 1800) / 3600),
            };
            s += &format!(", {:.1} MB/s, {left} left", self.speed / 1e6);
        }
        s
    }
}

impl Job {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn set(&self, phase: Phase) {
        lock(&self.now).phase = phase;
        sys::wake();
    }

    fn run(&self) -> Result<(), Problem> {
        // The game is more important.
        // SAFETY: changes only the priority of this thread.
        unsafe {
            libc::setpriority(libc::PRIO_PROCESS, libc::syscall(libc::SYS_gettid) as _, 10);
        }
        let own = sys::capture(&self.program.to_string_lossy(), &["--version"], Duration::from_secs(10));
        let own = own.as_deref().and_then(|v| v.split_whitespace().last()).filter(|v| numbers(v).is_some());
        let own = own.ok_or_else(|| Problem::Final(format!("{} does not start on this computer.", self.program.display())))?;
        let mut broken = 0;
        let mut offline: Option<Instant> = None;
        let mut pause = self.pause;
        loop {
            let e = match self.attempt(own) {
                Err(Problem::Network(e)) => e,
                end => {
                    fs::remove_dir_all(&self.part).ok();
                    return end;
                }
            };
            let some = std::mem::take(&mut lock(&self.now).got) > 0;
            if some {
                broken += 1;
                offline = None;
                pause = self.pause;
            }
            if broken >= BROKEN || offline.get_or_insert_with(Instant::now).elapsed() > OFFLINE {
                fs::remove_dir_all(&self.part).ok();
                return Err(Problem::Final(format!("The download did not work: {e}.")));
            }
            let until = Instant::now() + pause;
            self.set(Phase::Waiting(format!("{e}."), Some(until)));
            while Instant::now() < until {
                if self.stopped() {
                    fs::remove_dir_all(&self.part).ok();
                    return Err(Problem::Stopped);
                }
                std::thread::sleep(Duration::from_millis(200).min(self.pause));
            }
            pause = (pause * 2).min(self.pause * 24);
        }
    }

    fn small(&self, name: &str) -> Result<String, Problem> {
        let url = format!("{}/{name}", self.table);
        let body = net::request(&url, None).and_then(|r| r.ok(&url)).map_err(Problem::Network)?;
        String::from_utf8(body).map_err(|_| Problem::Final(format!("{name} could not be read.")))
    }

    fn attempt(&self, own: &str) -> Result<(), Problem> {
        if self.stopped() {
            return Err(Problem::Stopped);
        }
        self.set(Phase::Asking);
        let version = newest(&self.small("Compatibility_pob2.lua")?, own)
            .ok_or_else(|| Problem::Final("There is no version of Path of Building for this program. Look for an update of Wraelay in Settings.".into()))?;
        let check = self.small("UpdateCheck.lua")?;
        let sums = self.small("UpdateCheck.lua.sha1")?;
        let sum = sums.split_whitespace().next().filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        let sum = sum.ok_or_else(|| Problem::Final("UpdateCheck.lua.sha1 could not be read.".into()))?;

        let part = self.part.as_path();
        if let Err(e) = fs::remove_dir_all(part)
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(disk(part)(e));
        }
        fs::create_dir_all(part).map_err(disk(part))?;
        if let Ok(s) = rustix::fs::statvfs(part)
            && s.f_bavail.saturating_mul(s.f_frsize) < self.needed
        {
            return Err(Problem::Final(format!("The disk is too full. Path of Building needs {} MB of free space.", self.needed >> 20)));
        }
        {
            let mut p = lock(&self.now);
            (p.got, p.speed, p.total, p.exact) = (0, 0.0, MEASURED.1, version == MEASURED.0);
        }
        self.set(Phase::Loading);
        self.unpack(&format!("{}/v{version}.tar.gz", self.source), part)?;
        self.set(Phase::Finishing);

        let path = part.join("manifest.xml");
        let manifest = fs::read_to_string(&path).map_err(|_| Problem::Final("The download has no manifest.xml.".into()))?;
        if !part.join("Launch.lua").is_file() || !part.join("lua").is_dir() {
            return Err(Problem::Final("The download has no program in it.".into()));
        }
        fs::write(&path, prepared(&manifest, sum)).map_err(disk(&path))?;
        let path = part.join("UpdateCheck.lua");
        fs::write(&path, check).map_err(disk(&path))?;
        if self.stopped() {
            return Err(Problem::Stopped);
        }
        merge(part, &self.target).map_err(disk(&self.target))?;
        let mark = self.target.join(MARK);
        sys::write_atomic(&mark, own.as_bytes()).map_err(disk(&mark))
    }

    fn unpack(&self, url: &str, to: &Path) -> Result<(), Problem> {
        let trouble = Arc::new(Mutex::new(None));
        let stream = Stream { job: self, rx: pump(url), chunk: Vec::new(), at: 0, trouble: trouble.clone(), mark: (Instant::now(), 0) };
        let done = extract(flate2::read::GzDecoder::new(stream), to);
        // What happened to the connection explains the rest.
        let cause = trouble.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        match (done, cause) {
            (_, Some(p)) => Err(p),
            (Ok(()), None) => Ok(()),
            (Err(Broken::Disk(p, e)), None) => Err(disk(&p)(e)),
            (Err(Broken::Data), None) => Err(Problem::Network("the download was damaged".into())),
        }
    }
}

/// Reads the answer in another thread, because a silent connection would block this one.
fn pump(url: &str) -> Receiver<Result<Vec<u8>, String>> {
    let (tx, rx) = sync_channel(16);
    let url = url.to_string();
    std::thread::spawn(move || {
        let mut body = match net::stream(&url) {
            Ok(b) => b,
            Err(e) => {
                tx.send(Err(e)).ok();
                return;
            }
        };
        loop {
            let mut chunk = vec![0; 128 * 1024];
            match body.read(&mut chunk) {
                Ok(n) => {
                    chunk.truncate(n);
                    // An empty piece is the end.
                    if tx.send(Ok(chunk)).is_err() || n == 0 {
                        return;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => {
                    tx.send(Err(format!("the connection to {} broke off", net::host(&url)))).ok();
                    return;
                }
            }
        }
    });
    rx
}

struct Stream<'a> {
    job: &'a Job,
    rx: Receiver<Result<Vec<u8>, String>>,
    chunk: Vec<u8>,
    at: usize,
    trouble: Arc<Mutex<Option<Problem>>>,
    /// When the speed was measured, and the bytes since then.
    mark: (Instant, u64),
}

impl Stream<'_> {
    fn fail<T>(&self, p: Problem) -> io::Result<T> {
        *self.trouble.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(p);
        Err(io::Error::other("download"))
    }

    fn count(&mut self, n: usize) {
        let mut p = lock(&self.job.now);
        p.got += n as u64;
        self.mark.1 += n as u64;
        let t = self.mark.0.elapsed().as_secs_f64();
        if t >= 1.0 {
            let now = self.mark.1 as f64 / t;
            p.speed = if p.speed == 0.0 { now } else { p.speed * 0.85 + now * 0.15 };
            self.mark = (Instant::now(), 0);
        }
    }
}

impl Read for Stream<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at == self.chunk.len() {
            let since = Instant::now();
            self.chunk = loop {
                if self.job.stopped() {
                    return self.fail(Problem::Stopped);
                }
                match self.rx.recv_timeout(Duration::from_millis(250).min(self.job.silence)) {
                    Ok(Ok(c)) => break c,
                    Ok(Err(e)) => return self.fail(Problem::Network(e)),
                    Err(RecvTimeoutError::Timeout) if since.elapsed() < self.job.silence => {}
                    // After the end there is nothing more, and that is no error here.
                    Err(RecvTimeoutError::Disconnected) => return Ok(0),
                    Err(RecvTimeoutError::Timeout) => return self.fail(Problem::Network("the download stood still".into())),
                }
            };
            self.at = 0;
            self.count(self.chunk.len());
        }
        let n = out.len().min(self.chunk.len() - self.at);
        out[..n].copy_from_slice(&self.chunk[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

#[derive(Debug)]
enum Broken {
    Data,
    Disk(PathBuf, io::Error),
}

/// Where a file of the archive belongs in the folder of the program, if it is needed.
fn place(inside: &Path) -> Option<PathBuf> {
    let mut parts = inside.components().map(|c| match c {
        Component::Normal(n) => Some(n),
        _ => None,
    });
    // The archive has one folder around everything.
    parts.next()??;
    let rest: PathBuf = parts.collect::<Option<_>>()?;
    if ["manifest.xml", "help.txt", "changelog.txt", "LICENSE.md"].iter().any(|n| rest == Path::new(n)) {
        return Some(rest);
    }
    let to = match rest.strip_prefix("src") {
        Ok(r) => r.to_path_buf(),
        Err(_) => Path::new("lua").join(rest.strip_prefix("runtime/lua").ok()?),
    };
    to.file_name().is_some().then_some(to)
}

fn extract(packed: impl Read, to: &Path) -> Result<(), Broken> {
    let mut tar = tar::Archive::new(packed);
    let mut buf = vec![0; 64 * 1024];
    for e in tar.entries().map_err(|_| Broken::Data)? {
        let mut e = e.map_err(|_| Broken::Data)?;
        if !e.header().entry_type().is_file() {
            continue;
        }
        let Some(p) = e.path().map_err(|_| Broken::Data)?.as_ref().to_str().and_then(|p| place(Path::new(p))) else { continue };
        let path = to.join(p);
        let bad = |e| Broken::Disk(path.clone(), e);
        if let Some(d) = path.parent() {
            fs::create_dir_all(d).map_err(bad)?;
        }
        let mut f = fs::File::create(&path).map_err(bad)?;
        loop {
            match e.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => io::Write::write_all(&mut f, &buf[..n]).map_err(bad)?,
                Err(_) => return Err(Broken::Data),
            }
        }
    }
    // The sum of the whole download comes at its very end.
    io::copy(&mut tar.into_inner(), &mut io::sink()).map_err(|_| Broken::Data)?;
    Ok(())
}

/// Moves the files over. Others that are already there, like saved builds, stay.
fn merge(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for f in fs::read_dir(from)? {
        let f = f?;
        let (a, b) = (f.path(), to.join(f.file_name()));
        if f.file_type()?.is_dir() {
            merge(&a, &b)?;
        } else if fs::rename(&a, &b).is_err() {
            // The folder can be a link to another disk.
            fs::copy(&a, &b)?;
        }
    }
    Ok(())
}

fn numbers(v: &str) -> Option<[u32; 3]> {
    let n: Option<Vec<u32>> = v.split('.').map(|p| p.parse().ok()).collect();
    n?.try_into().ok()
}

/// The newest version that the program `own` can run, from lines like `compat["0.24.0"] = "0.3.5"`.
fn newest(table: &str, own: &str) -> Option<String> {
    let own = numbers(own)?;
    let line = |l: &str| {
        let l = l.trim().strip_prefix("compat[\"")?;
        let (version, rest) = l.split_once("\"]")?;
        let needs = rest.trim_start().strip_prefix('=')?.trim().trim_matches(|c| c == '"' || c == ';');
        (numbers(needs)? <= own).then_some((numbers(version)?, version.to_string()))
    };
    table.lines().filter_map(line).max().map(|v| v.1)
}

/// The list of files, changed as the program itself would do it: it names the branch and the
/// system, and has the sum of the other `UpdateCheck.lua`.
fn prepared(manifest: &str, sum: &str) -> String {
    let mut out = String::with_capacity(manifest.len() + 64);
    for l in manifest.split_inclusive('\n') {
        let start = l.find("sha1=\"").map(|a| a + 6).filter(|_| l.contains("name=\"UpdateCheck.lua\""));
        match start.and_then(|a| Some((a, a + l[a..].find('"')?))) {
            Some((a, b)) => out.extend([&l[..a], sum, &l[b..]]),
            None => out += l,
        }
    }
    out.replacen("<Version", "<Version branch=\"master\" platform=\"linux\"", 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, os::unix::fs::PermissionsExt};

    #[test]
    fn versions() {
        let table = "compat = {}\ncompat[\"0.9.0\"] = \"0.2.0\"\ncompat[\"0.24.0\"] = \"0.3.5\"\ncompat[\"0.23.1\"] = \"0.2.18\"\ncompat[\"0.25.0\"] = \"0.3.5-update\"\nreturn compat";
        assert_eq!(newest(table, "0.3.7").as_deref(), Some("0.24.0"));
        assert_eq!(newest(table, "0.3.4").as_deref(), Some("0.23.1"));
        assert_eq!(newest(table, "0.1.0"), None);
        assert_eq!(newest("<html>", "0.3.7"), None);
    }

    #[test]
    fn places() {
        let p = |s: &str| place(Path::new(s)).map(|p| p.display().to_string());
        assert_eq!(p("x-1/src/Data/a.lua").as_deref(), Some("Data/a.lua"));
        assert_eq!(p("x-1/runtime/lua/b.lua").as_deref(), Some("lua/b.lua"));
        assert_eq!(p("x-1/manifest.xml").as_deref(), Some("manifest.xml"));
        for s in ["x-1/README.md", "x-1/runtime/a.dll", "x-1/src/../../a", "../src/a", "/src/a", "x-1/src", "x-1"] {
            assert_eq!(p(s), None, "{s}");
        }
    }

    #[test]
    fn manifest() {
        let m = "<PoBVersion>\n<Version number=\"0.24.0\"/>\n<File name=\"A.lua\" sha1=\"1\"/>\n<File name=\"UpdateCheck.lua\" part=\"program\" sha1=\"2\"/>\n</PoBVersion>";
        let want = "<PoBVersion>\n<Version branch=\"master\" platform=\"linux\" number=\"0.24.0\"/>\n<File name=\"A.lua\" sha1=\"1\"/>\n<File name=\"UpdateCheck.lua\" part=\"program\" sha1=\"abc\"/>\n</PoBVersion>";
        assert_eq!(prepared(m, "abc"), want);
    }

    #[test]
    fn progress() {
        let p = |got, speed| Progress { phase: Phase::Loading, got, total: 401_603_923, exact: true, speed }.line();
        assert_eq!(p(120_400_000, 8e6), "120 of 402 MB (29 %), 8.0 MB/s, less than a minute left");
        assert_eq!(p(0, 0.0), "0 of 402 MB (0 %)");
        assert_eq!(p(1_600_000, 1e6), "2 of 402 MB (0 %), 1.0 MB/s, about 7 min left");
        // A new version can be larger than the guess.
        assert_eq!(p(410_000_000, 1e6), "410 of 410 MB (99 %)");
    }

    fn archive() -> Vec<u8> {
        let mut t = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        let mut noise = 1u32;
        let big: Vec<u8> = (0..900_000).map(|_| { noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (noise >> 24) as u8 }).collect();
        for (name, data) in [("p-1/manifest.xml", &b"<Version number=\"0.24.0\"/>\n"[..]), ("p-1/src/Launch.lua", b"new"), ("p-1/src/Tree/big.png", &big), ("p-1/README.md", b"no"), ("p-1/runtime/lua/x.lua", b"x")] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            t.append_data(&mut h, name, data).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }

    /// A website that breaks off, sends damaged data, falls silent, and then works.
    #[test]
    fn survives_bad_connections() {
        let dir = std::env::temp_dir().join(format!("wraelay-pob-{}", std::process::id()));
        fs::create_dir_all(dir.join("pob/userdata/Builds")).unwrap();
        fs::write(dir.join("pob/userdata/Builds/mine.xml"), "mine").unwrap();
        fs::write(dir.join("pob/Launch.lua"), "old").unwrap();
        let program = dir.join("rusty-path-of-building");
        fs::write(&program, "#!/bin/sh\necho rusty-path-of-building 0.3.7\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", server.local_addr().unwrap());
        let tries = Arc::new(AtomicU32::new(0));
        let count = tries.clone();
        std::thread::spawn(move || {
            let data = archive();
            for s in server.incoming() {
                let (mut s, data, count) = (s.unwrap(), data.clone(), count.clone());
                std::thread::spawn(move || {
                    let mut ask = [0; 2048];
                    let n = s.read(&mut ask).unwrap_or(0);
                    let ask = String::from_utf8_lossy(&ask[..n]).into_owned();
                    let body: Vec<u8> = if ask.contains("Compat") {
                        b"compat[\"0.24.0\"] = \"0.3.5\"".to_vec()
                    } else if ask.contains(".sha1") {
                        b"2b25ef0f86d016a546f45b8cf03f4f90c5709ce1  UpdateCheck.lua".to_vec()
                    } else if ask.contains("UpdateCheck") {
                        b"check".to_vec()
                    } else {
                        assert!(ask.contains("/v0.24.0.tar.gz"), "{ask}");
                        s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").ok();
                        let n = count.fetch_add(1, Ordering::Relaxed);
                        let mut data = data;
                        match n {
                            0 => data.truncate(500_000),
                            1 => data[300_000] ^= 255,
                            2 => data.truncate(200_000),
                            _ => {}
                        }
                        for c in data.chunks(70_000) {
                            s.write_all(format!("{:x}\r\n", c.len()).as_bytes()).ok();
                            s.write_all(c).ok();
                            s.write_all(b"\r\n").ok();
                        }
                        match n {
                            0 => {}
                            2 => std::thread::sleep(Duration::from_secs(3)),
                            _ => s.write_all(b"0\r\n\r\n").unwrap_or(()),
                        }
                        return;
                    };
                    s.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes()).ok();
                    s.write_all(&body).ok();
                });
            }
        });
        let job = |site: &str| Job { now: Arc::default(), stop: Arc::default(), program: program.clone(), target: dir.join("pob"), part: dir.join("pob.part"), table: site.into(), source: site.into(), needed: 1 << 20, silence: Duration::from_millis(600), pause: Duration::from_millis(20) };
        let j = job(&site);
        if let Err(Problem::Final(e) | Problem::Network(e)) = j.run() {
            panic!("{e}");
        }
        assert_eq!(tries.load(Ordering::Relaxed), 4);
        assert_eq!(lock(&j.now).got, archive().len() as u64);
        let read = |p: &str| fs::read_to_string(dir.join("pob").join(p)).unwrap_or_default();
        assert_eq!([read("Launch.lua"), read("UpdateCheck.lua"), read("lua/x.lua"), read(MARK), read("userdata/Builds/mine.xml")], ["new", "check", "x", "0.3.7", "mine"]);
        assert!(read("manifest.xml").contains("platform=\"linux\""));
        assert_eq!(fs::metadata(dir.join("pob/Tree/big.png")).unwrap().len(), 900_000);
        assert!(!dir.join("pob/README.md").exists() && !dir.join("pob.part").exists());

        // Cancelled while there is no connection.
        let j = Arc::new(job("http://127.0.0.1:1"));
        let k = j.clone();
        let t = std::thread::spawn(move || k.run());
        std::thread::sleep(Duration::from_millis(150));
        assert!(matches!(lock(&j.now).phase, Phase::Waiting(..) | Phase::Asking));
        j.stop.store(true, Ordering::Relaxed);
        assert!(matches!(t.join().unwrap(), Err(Problem::Stopped)));
        fs::remove_dir_all(&dir).unwrap();
    }
}
