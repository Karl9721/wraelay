//! Maps and Trade: what the log of the game says about finished maps, deaths and levels, and
//! the messages of players who want to buy something.

use crate::{
    game::{self, AREAS, Log, Tail},
    hub::{Action, Hub},
    notes::clock,
    sys,
    theme::{self, ASH, BONE, CANDLE, EMBER, MOSS, SLATE, icon},
};
use egui::{Align2, RichText, ScrollArea, Sense, Ui, pos2, vec2};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The log writes nothing while nothing happens. After this long the game may be gone.
const SILENCE: u64 = 45 * 60;
/// When the game starts again within this time, the same session goes on.
const BREAK: u64 = 60 * 60;
/// More messages than this are not kept.
const MESSAGES: usize = 40;

/// One visit to an area of the endgame, with the way back after a trip to town.
#[derive(Debug, PartialEq)]
struct Run {
    code: String,
    level: u32,
    /// The same area with the same number is the same one, not a new map.
    seed: String,
    /// Time inside, without town and hideout.
    seconds: u64,
    deaths: u32,
    left: u64,
}

impl Run {
    fn name(&self) -> String {
        AREAS.get(self.code.as_str()).map_or_else(|| self.code.trim_start_matches("Map").to_string(), |a| a.name.to_string())
    }

    fn is_map(&self) -> bool {
        self.code.starts_with("Map")
    }
}

/// What somebody wants to buy.
#[derive(Debug, PartialEq)]
struct Wish {
    item: String,
    price: String,
    /// Stash tab, column and row.
    place: String,
}

#[derive(Debug, PartialEq)]
struct Message {
    time: u64,
    from: String,
    text: String,
    wish: Option<Wish>,
}

/// Everything since the player began to play, also when the game was restarted in between.
pub struct Session {
    tail: Tail,
    /// Knows which character is the player's own.
    me: Log,
    start: u64,
    last: u64,
    /// When the player cleared the list last.
    after: u64,
    runs: Vec<Run>,
    /// Since when the player is in the newest run or in one that was entered again.
    inside: Option<(usize, u64)>,
    deaths: u32,
    levels: u32,
    messages: VecDeque<Message>,
}

impl Session {
    fn open(game: &Path, after: u64) -> Session {
        Session { after, tail: Tail::open(game), me: Log::open(game), start: 0, last: 0, runs: Vec::new(), inside: None, deaths: 0, levels: 0, messages: VecDeque::new() }
    }

    /// Reads what was added since the last time. Returns true if something is different now.
    fn read(&mut self) -> bool {
        let before = self.tail.behind;
        let (emptied, lines) = self.tail.lines();
        if emptied {
            self.begin(0);
            self.messages.clear();
        }
        let any = game::each(&lines).filter(|l| self.line(l)).count() > 0;
        emptied || any || before != self.tail.behind
    }

    fn begin(&mut self, time: u64) {
        (self.start, self.last, self.deaths, self.levels) = (time, time, 0, 0);
        self.runs.clear();
        self.inside = None;
    }

    /// Counts from this time on, with the map that the player is in.
    fn clear(&mut self, time: u64) {
        self.after = time;
        let here = self.inside.map(|(i, _)| self.runs.swap_remove(i));
        self.begin(time);
        if let Some(r) = here {
            self.runs.push(Run { seconds: 0, deaths: 0, left: time, ..r });
            self.inside = Some((0, time));
        }
    }

    /// The player left the area at this time.
    fn leave(&mut self, time: u64) {
        if let Some((i, since)) = self.inside.take()
            && let Some(r) = self.runs.get_mut(i)
        {
            r.seconds += time.saturating_sub(since);
            r.left = time;
        }
    }

    fn line(&mut self, l: &str) -> bool {
        let Some(time) = l.get(..19).and_then(sys::parse_time) else { return false };
        // The log is read from its beginning when the overlay starts.
        if self.start > 0 && self.last <= self.after && time > self.after {
            self.clear(self.after);
        }
        // `2026/12/13 12:00:00 ***** LOG FILE OPENING *****`, with or without more in front.
        if game::is_login(l) {
            self.me.line(l);
            // The time of the line before, because the game may have been closed for days.
            self.leave(self.last);
            if l.contains("***** LOG FILE OPENING") && (self.start == 0 || time.saturating_sub(self.last) >= BREAK) {
                self.begin(time);
            }
            self.last = time;
            return true;
        }
        if self.start == 0 {
            self.start = time;
        }
        self.last = time;
        let Some((_, text)) = l.split_once("] ") else { return false };
        let text = text.trim_end();
        if let Some(r) = text.strip_prefix("Generating level ") {
            self.me.line(l);
            let mut q = r.split('"');
            let level = q.next().and_then(|n| n.split(' ').next()?.parse().ok());
            let (Some(level), Some(code), Some(seed)) = (level, q.next(), q.next()) else { return false };
            self.leave(time);
            self.enter(time, level, code, seed.trim_start_matches(" with seed "));
            return true;
        }
        if let Some(text) = text.strip_prefix(": ") {
            if text.contains(" is now level ") {
                let before = (self.me.name.clone(), self.me.level);
                let mine = self.me.line(l);
                self.levels += u32::from(mine && (before.0.is_empty() || before.0 == self.me.name && before.1 < self.me.level));
                return mine;
            }
            let name = text.strip_suffix(" has been slain.").or(text.strip_suffix(" has committed suicide."));
            let Some(name) = name.filter(|n| !n.contains([' ', ':'])) else { return false };
            // Others in the party die too.
            if !self.me.name.is_empty() && self.me.name != name {
                return false;
            }
            self.deaths += 1;
            if let Some(r) = self.inside.and_then(|(i, _)| self.runs.get_mut(i)) {
                r.deaths += 1;
            }
            return true;
        }
        let Some(m) = text.strip_prefix("@From ").and_then(|t| message(time, t)) else { return false };
        self.messages.push_front(m);
        self.messages.truncate(MESSAGES);
        true
    }

    fn enter(&mut self, time: u64, level: u32, code: &str, seed: &str) {
        let town = AREAS.get(code).is_some_and(|a| a.town);
        if level < 65 || town || code.starts_with('G') || code.starts_with("Hideout") {
            return;
        }
        let i = self.runs.iter().rposition(|r| r.code == code && r.seed == seed).unwrap_or_else(|| {
            self.runs.push(Run { code: code.into(), level, seed: seed.into(), seconds: 0, deaths: 0, left: time });
            self.runs.len() - 1
        });
        self.inside = Some((i, time));
    }

    /// Seconds in a run, counting on while the player is inside.
    fn seconds(&self, i: usize, now: u64) -> u64 {
        let more = self.inside.filter(|x| x.0 == i).map_or(0, |(_, since)| self.until(now).saturating_sub(since));
        self.runs[i].seconds + more
    }

    /// Now, or the last line if the game says nothing any more.
    fn until(&self, now: u64) -> u64 {
        if now.saturating_sub(self.last) > SILENCE { self.last } else { now.max(self.last) }
    }

    /// How many maps are finished, and how long one takes.
    fn average(&self) -> Option<(u64, u64)> {
        let here = self.inside.map(|x| x.0);
        let done = self.runs.iter().enumerate().filter(|(i, r)| r.is_map() && Some(*i) != here).map(|(_, r)| r.seconds);
        let (n, sum) = done.fold((0, 0), |(n, s), x| (n + 1, s + x));
        (n > 0).then(|| (n, sum / n))
    }
}

/// `Name: text`, or with a guild `<TAG> Name: text`.
fn message(time: u64, text: &str) -> Option<Message> {
    let (who, text) = text.split_once(": ")?;
    let from = who.rsplit(' ').next().filter(|n| !n.is_empty())?;
    Some(Message { time, from: from.into(), text: text.into(), wish: wish(text) })
}

/// Reads the text that the trade site puts together for a buyer:
/// `Hi, I would like to buy your X listed for 1 alch in League (stash tab "T"; position: left 7, top 1)`
fn wish(text: &str) -> Option<Wish> {
    let (item, rest) = text.split_once("I would like to buy your ")?.1.split_once(" listed for ")?;
    let (price, rest) = rest.split_once(" in ")?;
    let place = rest.split_once("(stash tab \"").and_then(|(_, r)| {
        // The name of a tab can have any characters, so its end is searched from behind.
        let (tab, at) = r.rsplit_once("\"; position: ")?;
        Some(format!("{tab}, {}", at.split(')').next()?))
    });
    Some(Wish { item: item.into(), price: price.into(), place: place.unwrap_or_default() })
}

/// Follows the log for both windows.
#[derive(Default)]
pub struct Runs {
    session: Option<Session>,
    looked: Option<Instant>,
    /// The minute that the ages of the messages were drawn for.
    minute: u64,
    /// The list is cleared only after a second click.
    clear: Option<Instant>,
}

const LOOK_EVERY: Duration = Duration::from_secs(1);
/// So long a first click on "Start again" counts.
const SURE: Duration = Duration::from_secs(4);

impl Runs {
    /// How long it takes until the log should be read again.
    pub fn look_in(&self) -> Duration {
        if self.behind() { Duration::from_millis(30) } else { LOOK_EVERY }
    }

    fn behind(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.tail.behind)
    }

    /// Follows the log file while one of the windows is visible.
    pub fn follow(&mut self, game: impl FnOnce() -> Option<PathBuf>, clock: bool, after: u64) -> bool {
        if self.looked.is_some_and(|t| t.elapsed() < self.look_in()) {
            return false;
        }
        self.looked = Some(Instant::now());
        if self.session.is_none() {
            self.session = game().as_deref().map(|g| Session::open(g, after));
        }
        let Some(s) = &mut self.session else { return false };
        let minute = sys::unix_now() / 60;
        let later = std::mem::replace(&mut self.minute, minute) != minute;
        s.read() || later || clock && s.inside.is_some()
    }

    /// Looks for the game again, after its folder was changed in the settings.
    pub fn forget(&mut self) {
        *self = Runs::default();
    }

    /// The session, or a text that says why there is none.
    fn ready(&self, ui: &mut Ui) -> Option<&Session> {
        let text = match &self.session {
            None => "The game was not found. Its folder can be set in Settings.",
            Some(s) if s.tail.behind => "Reading the log of the game",
            Some(s) if s.start == 0 => "The game has not written a log yet.",
            Some(s) => return Some(s),
        };
        ui.label(theme::dim(text));
        None
    }

    /// `after` is when the list was cleared last, which is kept for the next start.
    pub fn maps_ui(&mut self, ui: &mut Ui, pins: bool, after: &mut u64) {
        if self.list(ui, pins) {
            if self.clear.take().is_some_and(|t| t.elapsed() < SURE) {
                *after = sys::local_now();
                if let Some(s) = &mut self.session {
                    s.clear(*after);
                }
            } else {
                self.clear = Some(Instant::now());
                ui.ctx().request_repaint_after(SURE);
            }
        }
    }

    /// Returns true if the player wants to clear the list.
    fn list(&self, ui: &mut Ui, pins: bool) -> bool {
        let Some(s) = self.ready(ui) else { return false };
        let now = sys::local_now();
        if let Some((i, _)) = s.inside {
            let r = &s.runs[i];
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(clock(s.seconds(i, now))).font(theme::medium(20.0)).color(CANDLE));
                ui.label(RichText::new(r.name()).font(theme::medium(17.0)).color(BONE));
                ui.label(theme::dim(format!("level {}", r.level)));
                if r.deaths > 0 {
                    ui.colored_label(EMBER, count(r.deaths.into(), "death"));
                }
            });
        }
        let mut about = Vec::new();
        if let Some((n, each)) = s.average() {
            about.push(format!("{}, {} each", count(n, "map"), clock(each)));
        }
        about.push(count(s.deaths.into(), "death"));
        if s.levels > 0 {
            about.push(count(s.levels.into(), "level"));
        }
        ui.label(about.join(",  "));
        if pins {
            return false;
        }
        ui.label(theme::small(format!("Since {} ago. Time in town and in the hideout does not count.", sys::span(now.saturating_sub(s.start)))));
        let mut clear = false;
        if !s.runs.is_empty() {
            ui.add_space(4.0);
            let sure = self.clear.is_some_and(|t| t.elapsed() < SURE);
            clear = ui.button(if sure { "Click again to clear" } else { "Start again" }).on_hover_text("Clears the list and counts from now on").clicked();
        }
        ui.add_space(8.0);
        if s.runs.is_empty() {
            ui.label(theme::dim("No maps yet. They appear here by themselves when you enter one."));
            return clear;
        }
        theme::heading(ui, "Maps, newest first");
        ui.add_space(2.0);
        let height = ui.available_height();
        let total = s.runs.len();
        theme::rows(ui, height, false, 30.0, total, |ui, n| {
            let i = total - 1 - n;
            let r = &s.runs[i];
            let here = s.inside.is_some_and(|x| x.0 == i);
            let (at, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
            if resp.hovered() {
                theme::rect(ui.painter(), at, SLATE);
            }
            let (p, y) = (ui.painter(), at.center().y);
            let color = if here { CANDLE } else { BONE };
            let right = at.max.x - 8.0;
            p.text(pos2(right, y), Align2::RIGHT_CENTER, clock(s.seconds(i, now)), theme::medium(16.0), color);
            if r.deaths > 0 {
                p.text(pos2(right - 66.0, y), Align2::RIGHT_CENTER, count(r.deaths.into(), "death"), theme::body(15.0), EMBER);
            }
            let end = theme::line(p, pos2(at.min.x + 8.0, y), right - 190.0, r.name(), theme::medium(16.0), color);
            p.text(pos2(end + 10.0, y), Align2::LEFT_CENTER, format!("level {}", r.level), theme::body(15.0), ASH);
        });
        clear
    }

    pub fn trade_ui(&self, ui: &mut Ui, hub: &mut Hub, pins: bool) {
        let Some(s) = self.ready(ui) else { return };
        let now = sys::local_now();
        if pins {
            // Only what somebody may still be waiting for.
            let recent: Vec<&Message> = s.messages.iter().filter(|m| now.saturating_sub(m.time) < 15 * 60).take(4).collect();
            if recent.is_empty() {
                ui.label(theme::dim("No messages"));
            }
            for m in recent {
                summary(ui, m, now);
            }
            return;
        }
        ui.label(theme::small("A button copies a command. Press Enter in the game, then Ctrl+V and Enter."));
        ui.add_space(6.0);
        if s.messages.is_empty() {
            ui.label(theme::dim("Nobody has written to you yet. Messages from buyers appear here with what they want and where it lies."));
            return;
        }
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for m in &s.messages {
                summary(ui, m, now);
                ui.horizontal_wrapped(|ui| {
                    let name = &m.from;
                    let mut all = vec![("Invite", format!("/invite {name}")), ("Trade", format!("/tradewith {name}")), ("Thanks", format!("@{name} Thank you!")), ("Remove", format!("/kick {name}"))];
                    if let Some(w) = &m.wish {
                        all.push(("Sold", format!("@{name} Sorry, {} is already sold.", w.item)));
                    }
                    for (label, text) in all {
                        if ui.button(label).on_hover_text(&text).clicked() {
                            hub.act.push(Action::Copy(text, "Copied. Paste it into the chat of the game."));
                        }
                    }
                });
                ui.add_space(10.0);
            }
        });
    }
}

fn count(n: u64, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Who wrote, when, and what it is about.
fn summary(ui: &mut Ui, m: &Message, now: u64) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&m.from).font(theme::medium(16.0)).color(BONE));
        ui.label(theme::small(format!("{} ago", sys::span(now.saturating_sub(m.time)))));
    });
    let Some(w) = &m.wish else {
        ui.label(&m.text);
        return;
    };
    ui.label(RichText::new(&w.item).color(CANDLE));
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(MOSS, &w.price);
        if !w.place.is_empty() {
            ui.label(theme::dim(format!("{}  {}", icon::ARCHIVE, w.place)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(text: &str) -> Session {
        session_after(text, 0)
    }

    fn session_after(text: &str, after: u64) -> Session {
        let mut s = Session::open(Path::new("/nowhere"), after);
        for l in text.lines() {
            s.line(l);
        }
        s
    }

    fn area(time: &str, level: u32, code: &str, seed: u32) -> String {
        format!("2026/12/13 {time} 1 2caa [DEBUG Client 1] Generating level {level} area \"{code}\" with seed {seed}\r\n")
    }

    fn said(time: &str, text: &str) -> String {
        format!("2026/12/13 {time} 1 2caa [INFO Client 1] {text}\r\n")
    }

    #[test]
    fn maps_and_deaths() {
        let text = area("09:00:00", 70, "MapAugury", 9)
            + "2026/12/13 10:00:00 ***** LOG FILE OPENING *****\r\n"
            + &area("10:01:00", 65, "G_Endgame_Town", 1)
            + &area("10:02:00", 79, "MapAcademy", 5)
            + &said("10:03:00", ": Abc (Ranger) is now level 80")
            + &said("10:04:00", ": Abc has been slain.")
            + &said("10:04:10", ": Other has been slain.")
            + &said("10:04:20", "#Troll: ] : Abc has been slain.")
            + &area("10:05:00", 65, "HideoutBird", 2)
            // Back into the same map, and then a new one of the same kind.
            + &area("10:10:00", 79, "MapAcademy", 5)
            + &area("10:12:00", 65, "G_Endgame_Town", 1)
            + &area("10:13:00", 80, "MapAcademy", 6);
        let s = session(&text);
        assert_eq!(s.runs.iter().map(|r| (r.name(), r.level, r.seconds, r.deaths)).collect::<Vec<_>>(), [("Academy".into(), 79, 300, 1), ("Academy".into(), 80, 0, 0)]);
        assert_eq!((s.average(), s.deaths, s.levels), (Some((1, 300)), 1, 1));
        let at = s.last;
        assert_eq!((s.seconds(1, at + 90), s.seconds(0, at + 90), s.seconds(1, at + SILENCE + 1)), (90, 300, 0));
    }

    #[test]
    fn another_login_ends_the_map() {
        let s = session(&(area("10:00:00", 79, "MapAcademy", 5) + &said("10:02:00", "anything") + &said("18:00:00", "Connected to fra.login.pathofexile2.com in 32ms.")));
        assert_eq!((s.runs[0].seconds, s.inside), (120, None));
    }

    /// After a crash the evening goes on, but the next day is a new one.
    #[test]
    fn restart_of_the_game() {
        let start = |time: &str| format!("2026/12/13 {time} ***** LOG FILE OPENING *****\r\n");
        let text = start("09:59:00") + &area("10:00:00", 79, "MapAcademy", 5) + &said("10:02:00", "anything") + &start("10:12:00") + &area("10:13:00", 65, "HideoutBird", 1) + &area("10:14:00", 79, "MapAugury", 6);
        let s = session(&text);
        assert_eq!(s.runs.iter().map(|r| r.seconds).collect::<Vec<_>>(), [120, 0]);
        let s = session(&(text + &start("12:20:00")));
        assert!(s.runs.is_empty() && s.start == sys::parse_time("2026/12/13 12:20:00").unwrap());
    }

    #[test]
    fn cleared_by_hand() {
        let text = area("10:00:00", 79, "MapAcademy", 5) + &area("10:05:00", 79, "MapAugury", 6);
        let more = said("10:08:00", ": Abc has been slain.") + &area("10:09:00", 65, "HideoutBird", 1);
        let at = sys::parse_time("2026/12/13 10:07:00").unwrap();
        let mut live = session(&text);
        live.clear(at);
        more.lines().for_each(|l| _ = live.line(l));
        // The same after the overlay was restarted and reads the whole log.
        for s in [live, session_after(&(text + &more), at)] {
            assert_eq!(s.runs.iter().map(|r| (r.code.as_str(), r.seconds, r.deaths)).collect::<Vec<_>>(), [("MapAugury", 120, 1)]);
            assert_eq!((s.start, s.deaths), (at, 1));
        }
    }

    #[test]
    fn campaign_is_no_map() {
        assert!(session(&(area("10:00:00", 12, "G1_4", 5) + &area("10:01:00", 66, "G6_5", 5))).runs.is_empty());
    }

    #[test]
    fn messages() {
        let hi = "Hi, I would like to buy your Hypnotic Horn Horned Crown listed for 1 alch in Conquerors of Wraeclast (stash tab \"~price 1 alch (a)\"; position: left 7, top 1)";
        let s = session(&(said("10:00:00", &format!("@From <TAG> Buyer: {hi}")) + &said("10:01:00", "@From Pal: hello: you") + &said("10:02:00", "@To Pal: hi") + &said("10:03:00", "#Troll: ] @From X: y")));
        assert_eq!(s.messages.len(), 2);
        assert_eq!((s.messages[0].from.as_str(), s.messages[0].text.as_str(), &s.messages[0].wish), ("Pal", "hello: you", &None));
        let m = &s.messages[1];
        assert_eq!(m.from, "Buyer");
        assert_eq!(m.wish, Some(Wish { item: "Hypnotic Horn Horned Crown".into(), price: "1 alch".into(), place: "~price 1 alch (a), left 7, top 1".into() }));
        assert_eq!(wish("Hi, I would like to buy your 5 Chaos Orb listed for 2 divine in Standard").unwrap().place, "");
    }
}
