//! HTTP with a disk cache. Nothing here runs on the main thread.

use crate::sys;
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::PathBuf,
    sync::{
        Arc, LazyLock, Mutex,
        mpsc::{Receiver, Sender, TryRecvError, channel},
    },
    time::{Duration, SystemTime},
};

pub const HOUR: Duration = Duration::from_secs(3600);
pub const DAY: Duration = Duration::from_secs(24 * 3600);

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .user_agent(concat!("wraelay/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into()
});

pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    headers: ureq::http::HeaderMap,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// The body of a successful reply, or a message that says what went wrong.
    pub fn ok(self, url: &str) -> Result<Vec<u8>, String> {
        match self.status {
            200..=299 => Ok(self.body),
            404 => Err(format!("{} has no such page", host(url))),
            429 => Err(format!("{} asks to slow down; try again in a minute", host(url))),
            403 => Err(format!("{} refused the request", host(url))),
            s => Err(format!("{} answered with error {s}", host(url))),
        }
    }
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    rest.split('/').next().unwrap_or(rest).trim_start_matches("www.")
}

/// One request without cache. `json` turns it into a POST.
pub fn request(url: &str, json: Option<&str>) -> Result<Reply, String> {
    exchange(url, json, Duration::from_secs(30))
}

/// A large file, which may take its time.
pub fn download(url: &str) -> Result<Vec<u8>, String> {
    exchange(url, None, Duration::from_secs(15 * 60))?.ok(url)
}

/// The content of a very large file, as it arrives. Who reads it has to notice when nothing
/// comes any more.
pub fn stream(url: &str) -> Result<impl Read + Send + 'static, String> {
    let limit = Some(Duration::from_secs(30));
    let r = AGENT.get(url).config().timeout_recv_response(limit).timeout_global(Some(DAY)).build().call();
    let r = r.map_err(|e| explain(url, e))?;
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        Reply { status, headers: r.headers().clone(), body: Vec::new() }.ok(url)?;
    }
    Ok(r.into_body().into_reader())
}

fn explain(url: &str, e: ureq::Error) -> String {
    match e {
        ureq::Error::Timeout(_) => format!("{} did not answer in time", host(url)),
        ureq::Error::HostNotFound | ureq::Error::Io(_) | ureq::Error::ConnectionFailed => {
            format!("cannot reach {}; check the internet connection", host(url))
        }
        e => format!("{}: {e}", host(url)),
    }
}

fn exchange(url: &str, json: Option<&str>, limit: Duration) -> Result<Reply, String> {
    let r = match json {
        Some(body) => AGENT.post(url).config().timeout_global(Some(limit)).build().header("Content-Type", "application/json").send(body),
        None => AGENT.get(url).config().timeout_global(Some(limit)).build().call(),
    };
    let mut r = r.map_err(|e| explain(url, e))?;
    let mut body = Vec::new();
    r.body_mut()
        .as_reader()
        .take(64 << 20)
        .read_to_end(&mut body)
        .map_err(|_| format!("the connection to {} broke off", host(url)))?;
    Ok(Reply { status: r.status().as_u16(), headers: r.headers().clone(), body })
}

fn cache_file(url: &str) -> PathBuf {
    // FNV-1a, twice with different seeds: stable between versions, no collisions in practice.
    let hash = |mut h: u64| {
        for b in url.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
        h
    };
    let name: String = url
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' })
        .take(60)
        .collect();
    sys::cache_dir().join("http").join(format!("{:016x}{:016x}-{name}", hash(0xcbf2_9ce4_8422_2325), hash(0x9e37_79b9_7f4a_7c15)))
}

/// Gets a resource, from disk if the copy there is younger than `max_age`.
/// When the network fails an older copy is better than nothing.
pub fn get(url: &str, max_age: Duration) -> Result<Vec<u8>, String> {
    let file = cache_file(url);
    let age = fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .map(|t| SystemTime::now().duration_since(t).unwrap_or_default());
    if age.is_some_and(|a| a < max_age)
        && let Ok(data) = fs::read(&file)
    {
        return Ok(data);
    }
    match request(url, None).and_then(|r| r.ok(url)) {
        Ok(data) => {
            sys::write_cache(&file, &data).ok();
            Ok(data)
        }
        Err(e) => match age {
            Some(_) => fs::read(&file).map_err(|_| e),
            None => Err(e),
        },
    }
}

pub fn get_text(url: &str, max_age: Duration) -> Result<String, String> {
    get(url, max_age).map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn get_json<T: serde::de::DeserializeOwned>(url: &str, max_age: Duration) -> Result<T, String> {
    let data = get(url, max_age)?;
    serde_json::from_slice(&data).map_err(|e| {
        fs::remove_file(cache_file(url)).ok();
        format!("{} sent data in an unexpected form: {e}", host(url))
    })
}

/// Removes old cache files, oldest first, until the rest fits.
pub fn tidy_cache() {
    const LIMIT: u64 = 200 << 20;
    let Ok(dir) = fs::read_dir(sys::cache_dir().join("http")) else { return };
    let mut files: Vec<(Duration, u64, PathBuf)> = dir
        .flatten()
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            let age = SystemTime::now().duration_since(m.modified().ok()?).unwrap_or_default();
            Some((age, m.len(), f.path()))
        })
        .collect();
    files.sort();
    let mut sum = 0;
    for (age, size, path) in files {
        sum += size;
        if sum > LIMIT || age > 60 * DAY {
            fs::remove_file(path).ok();
        }
    }
}

/// A value that is being worked out on another thread.
#[derive(Default)]
pub enum Load<T> {
    #[default]
    Empty,
    Busy(Receiver<Result<T, String>>),
    Ready(T),
    Failed(String),
}

impl<T: Send + 'static> Load<T> {
    pub fn start(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            // A panic drops the sender, which `poll` reports.
            tx.send(work()).ok();
            drop(tx);
            sys::wake();
        });
        Load::Busy(rx)
    }

    /// Picks up the result. Returns true when the state changed.
    pub fn poll(&mut self) -> bool {
        let Load::Busy(rx) = self else { return false };
        *self = match rx.try_recv() {
            Ok(Ok(v)) => Load::Ready(v),
            Ok(Err(e)) => Load::Failed(e),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Load::Failed("this data could not be read; please report it".into()),
        };
        true
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(v) => Some(v),
            _ => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self, Load::Empty)
    }

    pub fn is_busy(&self) -> bool {
        matches!(self, Load::Busy(_))
    }
}

/// Pictures from the web, scaled once to the exact size at which they are shown.
pub struct Icons {
    known: HashMap<(Arc<str>, u16), Option<egui::TextureHandle>>,
    ask: Sender<(Arc<str>, u16)>,
    done: Receiver<((Arc<str>, u16), Option<egui::ColorImage>)>,
}

impl Icons {
    pub fn new() -> Icons {
        let (ask, jobs) = channel::<(Arc<str>, u16)>();
        let (out, done) = channel();
        let jobs = Arc::new(Mutex::new(jobs));
        for _ in 0..3 {
            let (jobs, out) = (jobs.clone(), out.clone());
            std::thread::spawn(move || loop {
                let job = jobs.lock().unwrap().recv();
                let Ok((url, px)) = job else { return };
                let img = std::panic::catch_unwind(|| load_image(&url, px)).ok().flatten();
                if out.send(((url, px), img)).is_err() {
                    return;
                }
                sys::wake();
            });
        }
        Icons { known: HashMap::new(), ask, done }
    }

    /// Turns finished pictures into textures. Returns true if there were any.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let mut any = false;
        while let Ok((key, img)) = self.done.try_recv() {
            let tex = img.map(|i| ctx.load_texture(key.0.to_string(), i, egui::TextureOptions::LINEAR));
            self.known.insert(key, tex);
            any = true;
        }
        any
    }

    /// Draws the picture centred in `rect`, or nothing while it loads.
    pub fn paint(&mut self, p: &egui::Painter, rect: egui::Rect, url: &Arc<str>) {
        let ppp = p.pixels_per_point();
        let px = (rect.width().max(rect.height()) * ppp).round().clamp(1.0, 1024.0) as u16;
        let key = (url.clone(), px);
        match self.known.get(&key) {
            Some(Some(t)) => {
                let size = t.size_vec2() / ppp;
                let min = rect.center() - size / 2.0;
                let min = egui::pos2((min.x * ppp).round() / ppp, (min.y * ppp).round() / ppp);
                let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
                p.image(t.id(), egui::Rect::from_min_size(min, size), uv, egui::Color32::WHITE);
            }
            Some(None) => {}
            None => {
                self.known.insert(key.clone(), None);
                self.ask.send(key).ok();
            }
        }
    }

    /// Frees the textures; they come back from the disk cache when needed.
    pub fn forget(&mut self) {
        self.known.clear();
    }
}

fn load_image(url: &str, px: u16) -> Option<egui::ColorImage> {
    let data = get(url, 60 * DAY).ok()?;
    let img = image::load_from_memory(&data).ok()?;
    let px = px as u32;
    let img = if img.width() > px || img.height() > px { img.resize(px, px, image::imageops::FilterType::CatmullRom) } else { img };
    let img = img.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw()))
}

/// Percent-encodes a value for use in a URL.
pub fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(host("https://www.pathofexile.com/api/x"), "pathofexile.com");
        assert_eq!(encode("Conquerors of Wraeclast"), "Conquerors%20of%20Wraeclast");
        assert_ne!(cache_file("https://a/b?x=1"), cache_file("https://a/b?x=2"));
    }
}
