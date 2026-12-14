//! Checks whether this computer has what the overlay and the game need.

use crate::{config::Config, game, gnome, guest, install, ipc, net, niri, screen, sys, wl, x11};
use serde::Serialize;
use std::{
    fmt::Write as _,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Pass,
    Warn,
    Fail,
}

#[derive(Clone, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub state: State,
    pub detail: String,
    /// What to do about it. Empty if everything is fine.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fix: String,
}

use State::*;

fn check(name: &'static str, state: State, detail: impl Into<String>, fix: impl Into<String>) -> Check {
    let fix = if state == Pass { String::new() } else { fix.into() };
    Check { name, state, detail: detail.into(), fix }
}

/// Runs all checks. This takes a few seconds because of the network.
pub fn run(cfg: &Config) -> Vec<Check> {
    let mut out = vec![session()];
    out.extend(surface());
    out.extend([shortcut(), xwayland(), processor(), memory(), graphics(), game_files(cfg), path_of_building(cfg), browser(cfg), files(), overlay()]);
    out.extend(internet());
    out
}

fn session() -> Check {
    if sys::runtime_dir().is_none() {
        return check("Session", Fail, "XDG_RUNTIME_DIR is not set", "Log in through elogind or systemd-logind, or start niri with a tool that creates the folder (on OpenRC: emerge sys-auth/elogind, rc-update add elogind boot).");
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let on = if screen::has_wayland() { "Wayland" } else { "X11" };
    if gnome::here() {
        return check("Session", Pass, format!("GNOME on {on}"), "");
    }
    let (niri, here) = (niri::version(), std::env::var_os("NIRI_SOCKET").is_some());
    match niri {
        Some((y, m)) if here => check("Session", Pass, format!("niri {y}.{m:02}"), ""),
        Some(_) if !screen::has_wayland() && !screen::has_x11() => check("Session", Warn, "niri is installed, but this is not a niri session", "Run this in a terminal inside niri."),
        _ => check("Session", Pass, if desktop.is_empty() { on.into() } else { format!("{desktop} on {on}") }, ""),
    }
}

fn x_window(why: &str) -> Vec<Check> {
    match x11::see_through() {
        Err(e) => vec![check("Overlay surface", Fail, e, "Run this in a terminal inside your desktop session.")],
        Ok(clear) => {
            let window = check("Overlay surface", Pass, format!("{why}, so the overlay is an X11 window above the game"), "");
            let extra = check("Extras", if clear { Pass } else { Warn }, if clear { "the game can be seen behind the overlay" } else { "no compositor is running, so the game stands still behind the open overlay" }, "Only cosmetic. A compositor such as x11-misc/picom shows the moving game.");
            vec![window, extra]
        }
    }
}

fn surface() -> Vec<Check> {
    if !screen::has_wayland() && screen::has_x11() {
        return x_window("this is an X11 session");
    }
    let found = match wl::protocols() {
        Ok(p) => p,
        Err(e) => return vec![check("Overlay surface", Fail, e, "Run this in a terminal inside your Wayland session, not over SSH or from a text console.")],
    };
    let has = |n: &str| found.iter().any(|f| f == n);
    if !has("zwlr_layer_shell_v1") && screen::has_x11() {
        return x_window("this compositor has no wlr-layer-shell");
    }
    let layer = if has("zwlr_layer_shell_v1") {
        check("Overlay surface", Pass, "wlr-layer-shell is supported, so the overlay can be above fullscreen games", "")
    } else {
        check("Overlay surface", Fail, "this compositor has no wlr-layer-shell and runs no X11 programs", "Turn on XWayland, or use a compositor with this protocol, for example niri, sway, Hyprland, river or labwc.")
    };
    let nice = [
        ("wp_fractional_scale_manager_v1", "sharp text on scaled screens"),
        ("wp_viewporter", "less drawing"),
        ("wp_cursor_shape_manager_v1", "fitting mouse cursors"),
    ];
    let missing: Vec<&str> = nice.iter().filter(|(n, _)| !has(n)).map(|x| x.1).collect();
    let extra = if missing.is_empty() {
        check("Extras", Pass, "sharp scaling and mouse cursors are supported", "")
    } else {
        check("Extras", Warn, format!("not supported by the compositor: {}", missing.join(", ")), "Only cosmetic. A newer compositor version has them.")
    };
    vec![layer, extra]
}

fn shortcut() -> Check {
    match install::shortcut() {
        Some(k) => check("Key", Pass, format!("{k} opens the overlay"), ""),
        None if gnome::here() => check("Key", Warn, "no key in the GNOME settings opens the overlay", "Run: wraelay install"),
        None if niri::here() => check("Key", Warn, "no key in the niri configuration opens the overlay", "Run: wraelay install"),
        None => check("Key", Warn, "on this desktop the key cannot be checked", "If none opens the overlay yet: bind one to the command \"wraelay toggle\". The installer says how."),
    }
}

fn xwayland() -> Check {
    let satellite = sys::which("xwayland-satellite").is_some();
    let display = std::env::var("DISPLAY").unwrap_or_default();
    if satellite || (std::env::var_os("NIRI_SOCKET").is_none() && !display.is_empty()) {
        return check("X11 programs", Pass, if satellite { "xwayland-satellite is installed".to_string() } else { format!("DISPLAY is {display}") }, "");
    }
    check("X11 programs", Warn, "xwayland-satellite was not found", "Steam and Proton need it on niri: emerge gui-apps/xwayland-satellite. niri starts it by itself.")
}

fn processor() -> Check {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let name = info.lines().find_map(|l| l.strip_prefix("model name")).map_or("unknown", |n| n.trim_start_matches([' ', '\t', ':']));
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let detail = format!("{name}, {threads} threads");
    check("Processor", if threads >= 4 { Pass } else { Warn }, detail, "The game asks for a processor with 4 cores. The overlay itself needs almost nothing while it is closed.")
}

fn memory() -> Check {
    let info = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let get = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)?.trim().trim_end_matches(" kB").trim().parse::<f64>().ok()).unwrap_or(0.0) / 1_048_576.0;
    let (total, free, swap) = (get("MemTotal:"), get("MemAvailable:"), get("SwapTotal:"));
    let detail = format!("{total:.1} GB, {free:.1} GB of it free, {swap:.1} GB swap");
    // 8 GB computers report a little less.
    let enough = total > 7.0 && (total > 15.0 || swap > 1.0);
    check("Memory", if enough { Pass } else { Warn }, detail, "The game asks for 8 GB, better 16. Add swap or zram, and close the browser and Path of Building windows of the overlay while you play.")
}

fn graphics() -> Check {
    let mut drivers: Vec<String> = Vec::new();
    for e in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with("renderD") {
            let info = std::fs::read_to_string(e.path().join("device/uevent")).unwrap_or_default();
            drivers.extend(info.lines().find_map(|l| l.strip_prefix("DRIVER=")).map(String::from));
        }
    }
    let icds = ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d", "/usr/local/share/vulkan/icd.d"]
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.file_name().to_string_lossy().split('.').next().unwrap_or_default().to_string())
        .collect::<std::collections::BTreeSet<_>>();
    let name = sys::capture("vulkaninfo", &["--summary"], Duration::from_secs(8)).and_then(|t| {
        let hard = |l: &&str| !l.contains("llvmpipe");
        t.lines().filter(|l| l.contains("deviceName")).find(hard).and_then(|l| Some(l.split_once('=')?.1.trim().to_string()))
    });
    let kernel = if drivers.is_empty() { "no graphics driver in the kernel".into() } else { format!("kernel driver {}", drivers.join(", ")) };
    let vulkan = match (&name, icds.is_empty()) {
        (Some(n), _) => format!("Vulkan on {n}"),
        (None, false) => format!("Vulkan drivers: {}", icds.iter().cloned().collect::<Vec<_>>().join(", ")),
        (None, true) => "no Vulkan driver".into(),
    };
    let ok = !drivers.is_empty() && (name.is_some() || !icds.is_empty());
    check("Graphics", if ok { Pass } else { Warn }, format!("{kernel}; {vulkan}"), "The game and Path of Building need Vulkan: set VIDEO_CARDS in /etc/portage/make.conf and build media-libs/mesa with USE=vulkan. The overlay itself draws without the graphics card.")
}

fn game_files(cfg: &Config) -> Check {
    match game::dir(&cfg.game_dir) {
        Some(d) if d.join("logs/Client.txt").is_file() => check("Game", Pass, format!("{} (with log file)", d.display()), ""),
        Some(d) => check("Game", Pass, format!("{} (no log file yet; it appears after the first start)", d.display()), ""),
        None if !cfg.game_dir.is_empty() => check("Game", Warn, format!("the folder {} does not exist", cfg.game_dir), "Correct game_dir in ~/.config/wraelay/config.json or in Settings."),
        None => check("Game", Warn, "Path of Exile 2 was not found in the Steam libraries", "Campaign, Maps, Trade and the passives in the Build window need it. Set game_dir in ~/.config/wraelay/config.json if the game is somewhere else."),
    }
}

fn path_of_building(cfg: &Config) -> Check {
    const NAME: &str = "Path of Building";
    let Some(l) = guest::pob(cfg) else {
        return check(NAME, Warn, "not installed; its web version opens instead", "Run \"wraelay install\" from the unpacked archive, which contains it.");
    };
    let path = l.program.display().to_string();
    let Some(libs) = sys::capture("ldd", &[&path], Duration::from_secs(5)) else {
        return check(NAME, Fail, format!("{path} cannot run on this system"), "It needs glibc 2.31 or newer (not a musl system).");
    };
    let mut missing: Vec<&str> = libs.lines().filter(|l| l.contains("not found")).filter_map(|l| l.split_whitespace().next()).collect();
    // These are loaded while it runs, so `ldd` does not know them.
    let known = sys::capture("ldconfig", &["-p"], Duration::from_secs(5)).unwrap_or_default();
    missing.extend(guest::POB_LIBS.iter().filter(|l| !known.is_empty() && !known.contains(**l)));
    if missing.is_empty() {
        check(NAME, Pass, path, "")
    } else {
        check(NAME, Warn, format!("libraries are missing: {}", missing.join(", ")), "emerge dev-libs/wayland x11-libs/libxkbcommon media-libs/vulkan-loader media-libs/fontconfig")
    }
}

fn browser(cfg: &Config) -> Check {
    if !cfg.browser.is_empty() && sys::which(&cfg.browser).is_none() {
        return check("Browser", Warn, format!("{} was not found", cfg.browser), "Correct \"browser\" in ~/.config/wraelay/config.json or leave it empty.");
    }
    match guest::browsers().first() {
        _ if !cfg.browser.is_empty() => check("Browser", Pass, cfg.browser.clone(), ""),
        Some(b) => check("Browser", Pass, b.display().to_string(), ""),
        None => check("Browser", Warn, "no supported browser was found", "Websites open in the default browser, behind the game. For websites inside the overlay: emerge www-client/firefox-bin"),
    }
}

fn files() -> Check {
    let mut bad = Vec::new();
    for dir in [sys::config_dir(), sys::state_dir(), sys::cache_dir()] {
        let probe = dir.join(".probe");
        if let Err(e) = sys::write_cache(&probe, b"") {
            bad.push(format!("{}: {e}", dir.display()));
        }
        std::fs::remove_file(probe).ok();
    }
    let cfg = sys::config_dir().join("config.json");
    if let Ok(t) = std::fs::read_to_string(&cfg)
        && let Err(e) = serde_json::from_str::<Config>(&t)
    {
        bad.push(format!("{}: {e}", cfg.display()));
    }
    let state = if bad.is_empty() { Pass } else { Fail };
    let detail = if bad.is_empty() { format!("settings are in {}", cfg.display()) } else { bad.join("; ") };
    check("Files", state, detail, "Check the owner and the free space of these folders, or correct the file.")
}

fn overlay() -> Check {
    match ipc::send("status") {
        Ok(Some(s)) => check("Overlay", Pass, s, ""),
        Ok(None) => check("Overlay", Pass, "not running; the first key press starts it", ""),
        Err(e) => check("Overlay", Warn, e, "Run: wraelay quit, then press the key again."),
    }
}

fn internet() -> Vec<Check> {
    let sites = [
        ("poe2db", "https://poe2db.tw/us/Chaos_Orb", "Search results and pages"),
        ("poe.ninja", "https://poe.ninja/poe2/api/economy/leagues", "Prices"),
        ("Trade site", "https://www.pathofexile.com/api/trade2/data/leagues", "The item check"),
    ];
    let work: Vec<_> = sites
        .into_iter()
        .map(|(name, url, what)| {
            std::thread::spawn(move || {
                let start = Instant::now();
                match net::request(url, None) {
                    // Any answer shows that the way there is open.
                    Ok(r) if r.status < 500 && r.status != 403 => check(name, Pass, format!("answers after {} ms", start.elapsed().as_millis()), ""),
                    Ok(r) => check(name, Warn, format!("answers with error {}", r.status), format!("{what} may not work at the moment. Try again later.")),
                    Err(e) => check(name, Fail, e, format!("{what} need a connection. Check network, DNS and the clock of the computer.")),
                }
            })
        })
        .collect();
    work.into_iter().filter_map(|t| t.join().ok()).collect()
}

/// The report for the terminal.
pub fn report(all: &[Check]) -> String {
    let mut out = String::new();
    for c in all {
        let mark = match c.state {
            Pass => "ok  ",
            Warn => "WARN",
            Fail => "FAIL",
        };
        writeln!(out, "{mark}  {:<18}{}", c.name, c.detail).ok();
        if !c.fix.is_empty() {
            writeln!(out, "      {:<18}fix: {}", "", c.fix).ok();
        }
    }
    let n = |s: State| all.iter().filter(|c| c.state == s).count();
    writeln!(out, "\n{} ok, {} warnings, {} failures", n(Pass), n(Warn), n(Fail)).ok();
    out
}
