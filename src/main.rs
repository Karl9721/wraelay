//! Wraelay: a Path of Exile 2 overlay for Wayland and X11.

mod app;
mod build;
mod campaign;
mod check;
mod config;
mod daemon;
mod doctor;
mod embed;
mod game;
mod gnome;
mod guest;
mod hub;
mod install;
mod ipc;
mod item;
mod market;
mod names;
mod net;
mod niri;
mod notes;
mod page;
mod pob;
mod pobfiles;
mod poe2db;
mod prices;
mod raster;
mod reader;
mod regex;
mod route;
mod runs;
mod screen;
mod settings;
mod share;
mod sheet;
mod sys;
mod theme;
mod trade;
mod tree;
mod treeview;
mod update;
mod web;
mod wl;
mod x11;

use std::{
    process::ExitCode,
    time::{Duration, Instant},
};

#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

const HELP: &str = "\
Wraelay, an overlay for Path of Exile 2

  wraelay toggle [TOOL]    open or close the overlay, or one tool in it
  wraelay show [TOOL]      open the overlay
  wraelay hide             close it
  wraelay pins             hide the pinned windows, or show them again
  wraelay search TEXT      open it with a search
  wraelay page NAME        open a poe2db page, for example: wraelay page Chaos Orb
  wraelay open URL         open a website in the overlay
  wraelay pob              open Path of Building
  wraelay status           say whether the overlay is running
  wraelay quit             end it completely

  wraelay install [--key Mod+G | --no-key]
  wraelay uninstall [--purge]
  wraelay update           install the newest version now
  wraelay update --back    return to the version before the last update
  wraelay doctor [--json]  check whether this computer has everything
  wraelay version

Tools: build, item, exchange, campaign, maps, trade, regex, notes, web, settings
The first command that shows something starts the overlay in the background.
Inside the overlay, Escape closes it.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("wraelay: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    let rest = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        None | Some("help" | "-h" | "--help") => print!("{HELP}"),
        Some("version" | "-V" | "--version") => println!("wraelay {}", env!("CARGO_PKG_VERSION")),
        Some("daemon") => daemon::run(&rest.join(" "))?,
        Some("install") => install::install(rest)?,
        Some("uninstall") => install::uninstall(rest)?,
        Some("update") => update::command(rest)?,
        // A new version must pass this before it replaces the old one.
        Some("selftest") => {
            daemon::selftest()?;
            println!("ok");
        }
        Some("doctor") => {
            let all = doctor::run(&config::Store::load().cfg);
            if rest.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?);
            } else {
                print!("{}", doctor::report(&all));
            }
            if all.iter().any(|c| c.state == doctor::State::Fail) {
                return Ok(ExitCode::FAILURE);
            }
        }
        Some("status") => match ipc::send("status")? {
            Some(s) => println!("{s}"),
            None => {
                println!("not running");
                return Ok(ExitCode::FAILURE);
            }
        },
        Some("hide") => drop(ipc::send("hide")?),
        Some("pins") => drop(ipc::send("pins")?),
        Some("quit") => drop(ipc::quit()?),
        Some("toggle" | "show" | "search" | "page" | "open" | "pob") => {
            let cmd = args.join(" ");
            match ipc::send(&cmd)? {
                // The answer says what was wrong with the command.
                Some(answer) if !answer.is_empty() => return Err(answer),
                Some(_) => {}
                None => start(args)?,
            }
        }
        Some(other) => return Err(format!("unknown command: {other}. See: wraelay help")),
    }
    Ok(ExitCode::SUCCESS)
}

/// Starts the overlay in the background with its first command.
fn start(args: &[String]) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let log = sys::state_dir().join("daemon.log");
    std::fs::create_dir_all(sys::state_dir()).map_err(|e| format!("{}: {e}", sys::state_dir().display()))?;
    let out = std::fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
    let mut c = sys::detached(&me);
    c.arg("daemon").args(args).stderr(out);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(15));
        if child.try_wait().is_ok_and(|s| s.is_some()) {
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            return Err(format!("the overlay ended right away. {}", text.trim().trim_start_matches("wraelay: ")));
        }
        if matches!(ipc::send(""), Ok(Some(_))) {
            return Ok(());
        }
    }
    Err(format!("the overlay does not answer; see {}", log.display()))
}
