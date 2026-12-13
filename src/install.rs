//! Copies the overlay into the home folder, binds the key, and undoes all of that again.

use crate::{gnome, guest, ipc, niri, sys, update};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

pub const POB_FILE: &str = "rusty-path-of-building";

/// The node of the passive tree that the overlay uses as its sign.
const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
<path d="M4 32h14M46 32h14" stroke="#f0d08a" stroke-width="4"/>
<circle cx="32" cy="32" r="19" fill="#1e2124" stroke="#f0d08a" stroke-width="4"/>
<circle cx="30" cy="30" r="7" fill="none" stroke="#f0d08a" stroke-width="3.5"/>
<path d="M35 35l7 7" stroke="#f0d08a" stroke-width="4" stroke-linecap="round"/>
</svg>
"##;

pub fn program() -> PathBuf {
    sys::home().join(".local/bin/wraelay")
}

pub fn pob() -> PathBuf {
    sys::data_home().join("wraelay").join(POB_FILE)
}

fn menu_entry() -> PathBuf {
    sys::data_home().join("applications/wraelay.desktop")
}

fn icon() -> PathBuf {
    sys::data_home().join("icons/hicolor/scalable/apps/wraelay.svg")
}

/// Copies a program so that an older copy that is running does not get in the way.
fn copy_program(from: &Path, to: &Path) -> Result<bool, String> {
    if from.canonicalize().ok() == to.canonicalize().ok() && to.exists() {
        return Ok(false);
    }
    let fail = |e: std::io::Error| format!("{} cannot be written: {e}", to.display());
    let data = fs::read(from).map_err(|e| format!("{}: {e}", from.display()))?;
    sys::write_atomic(to, &data).map_err(fail)?;
    fs::set_permissions(to, fs::Permissions::from_mode(0o755)).map_err(fail)?;
    Ok(true)
}

/// The key that opens the overlay in this session, if we can know it.
pub fn shortcut() -> Option<String> {
    if gnome::here() {
        gnome::shortcut()
    } else {
        niri::shortcut().filter(|_| niri::here())
    }
}

fn add_key(wish: Option<&str>, program: &Path) -> Result<Vec<String>, String> {
    if gnome::here() {
        return gnome::add_key(wish, program);
    }
    if niri::here() {
        return niri::add_key(wish, program).map(|(_, steps)| steps);
    }
    // Every other desktop has its own place for keys.
    let to = format!("{} toggle", program.display());
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    Err(match desktop.split(':').next().unwrap_or_default() {
        "i3" => format!("i3 has its keys in ~/.config/i3/config. Add this line there, then reload i3:\n      bindsym $mod+g exec --no-startup-id {to}"),
        "sway" => format!("sway has its keys in ~/.config/sway/config. Add this line there, then reload sway:\n      bindsym $mod+g exec {to}"),
        "hyprland" => format!("Hyprland has its keys in ~/.config/hypr/hyprland.conf. Add this line there:\n      bind = SUPER, G, exec, {to}"),
        "xfce" => format!("Xfce has its keys in its settings. This command adds one:\n      xfconf-query -c xfce4-keyboard-shortcuts -p '/commands/custom/<Super>g' -n -t string -s '{to}'"),
        _ => format!("this desktop has its own settings for keys. Bind one there to this command:\n      {to}"),
    })
}

/// With `sudo` the files would belong to root, or lie in the home folder of root.
fn not_for_somebody_else() -> Result<(), String> {
    let through = ["SUDO_USER", "DOAS_USER"].iter().any(|v| std::env::var(v).is_ok_and(|u| !u.is_empty() && u != "root"));
    if rustix::process::geteuid().is_root() && through {
        return Err("run this as yourself, without sudo or doas. Everything goes into your home folder".into());
    }
    Ok(())
}

/// `args`: `--key Mod+G` or `--no-key`.
pub fn install(args: &[String]) -> Result<(), String> {
    let mut key = None;
    let mut bind = true;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match (a.as_str(), a.strip_prefix("--key=")) {
            ("--no-key", _) => bind = false,
            ("--key", _) => key = Some(it.next().ok_or("--key needs a key, for example --key Mod+G")?.clone()),
            (_, Some(k)) => key = Some(k.to_string()),
            _ => return Err(format!("unknown option: {a}")),
        }
    }
    not_for_somebody_else()?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let to = program();
    if copy_program(&me, &to)? {
        println!("ok    Program: {}", to.display());
        // The next key press starts the new version.
        if ipc::quit() == Ok(true) {
            println!("ok    The running overlay was closed");
        }
    } else {
        println!("ok    Program: {} (this one)", to.display());
    }
    let near = me.with_file_name(POB_FILE);
    if near.is_file() {
        copy_program(&near, &pob())?;
        println!("ok    Path of Building: {}", pob().display());
    } else if !pob().is_file() {
        println!("WARN  {POB_FILE} is not next to this program, so Path of Building opens as a website");
    }
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Wraelay\nComment=Path of Exile 2 overlay\nExec=\"{}\" show\nIcon=wraelay\nCategories=Game;\nStartupNotify=false\n",
        to.display()
    );
    sys::write_atomic(&icon(), ICON.as_bytes()).and_then(|()| sys::write_atomic(&menu_entry(), entry.as_bytes())).map_err(|e| e.to_string())?;
    println!("ok    Menu entry: {}", menu_entry().display());

    let mut failed = false;
    if bind {
        match add_key(key.as_deref(), &to) {
            Ok(steps) => steps.iter().for_each(|s| println!("ok    {s}")),
            Err(e) => {
                println!("WARN  The key was not bound: {e}");
                match shortcut() {
                    Some(k) => println!("      {k} still opens the overlay"),
                    // Unless the reason already says how.
                    None if e.contains(" toggle") => {}
                    None => println!("      Bind a key yourself to this command: {} toggle", to.display()),
                }
                failed = true;
            }
        }
    }
    let on_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| Some(d.as_path()) == to.parent()));
    if !on_path {
        println!("note  {} is not in PATH. The key works anyway; in a terminal use the full path.", to.parent().unwrap_or(&to).display());
    }
    println!("\nNext: {} doctor", to.display());
    if failed { Err("installed, but the key was not bound".into()) } else { Ok(()) }
}

/// Removes everything that `install` added. With `--purge` also settings, notes and caches.
pub fn uninstall(args: &[String]) -> Result<(), String> {
    let purge = match args {
        [] => false,
        [a] if a == "--purge" => true,
        _ => return Err("the only option is --purge".into()),
    };
    not_for_somebody_else()?;
    ipc::quit().ok();
    for (place, done) in [("niri configuration", niri::remove_key()), ("GNOME settings", gnome::remove_key())] {
        match done {
            Ok(true) => println!("ok    The key was removed from the {place}"),
            Ok(false) => {}
            Err(e) => println!("WARN  {e}"),
        }
    }
    let data = sys::data_home().join("wraelay");
    for f in [program(), pob(), update::previous(), menu_entry(), icon()] {
        if fs::remove_file(&f).is_ok() {
            println!("ok    Removed {}", f.display());
        }
    }
    if purge {
        for d in [data, sys::config_dir(), sys::state_dir(), sys::cache_dir()] {
            if fs::remove_dir_all(&d).is_ok() {
                println!("ok    Removed {}", d.display());
            }
        }
        return Ok(());
    }
    fs::remove_dir(&data).ok();
    let kept: Vec<String> = [sys::config_dir(), sys::state_dir(), data].iter().filter(|d| d.is_dir()).map(|d| format!("      {}", d.display())).collect();
    if !kept.is_empty() {
        println!("note  Settings, notes and the browser profile are still there; \"uninstall --purge\" removes them too:\n{}", kept.join("\n"));
    }
    Ok(())
}

/// Where the programs are, for the settings window.
pub fn pob_path(cfg: &crate::config::Config) -> Option<PathBuf> {
    guest::pob(cfg).map(|l| l.program)
}
