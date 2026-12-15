//! What the overlay shows: the search field on top, the dock at the bottom, windows in between.

use crate::{
    build::BuildTool,
    campaign::Campaign as CampaignTool,
    check::ItemTool,
    config::{Store, Win},
    game,
    guest::{self, Guest},
    hub::{self, Action, Hub},
    market::Market,
    notes::{self, Notes as NotesTool},
    page::PageWin,
    pobfiles::{self, Install, Phase, Wish},
    reader,
    regex::RegexTool,
    runs::Runs,
    settings::Settings as SettingsTool,
    sys,
    theme::{self, ASH, BASALT, BONE, CANDLE, SEAM, icon, solid},
    update::{self, Updater},
    web::Web as WebTool,
};
use egui::{
    Align, Align2, Area, Color32, Context, CursorIcon, Id, Key, Layout, Modifiers, Order, Popup, Pos2, Rect, RichText,
    Sense, Ui, UiBuilder, Vec2, pos2, vec2,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Build,
    Item,
    Exchange,
    Campaign,
    Maps,
    Trade,
    Regex,
    Notes,
    Web,
    Settings,
}

use Tool::*;

impl Tool {
    /// Order on the dock: five on each side of the search node.
    pub const ALL: [Tool; 10] = [Build, Item, Exchange, Campaign, Maps, Trade, Regex, Notes, Web, Settings];

    pub fn key(self) -> &'static str {
        match self {
            Build => "build",
            Item => "item",
            Exchange => "exchange",
            Campaign => "campaign",
            Maps => "maps",
            Trade => "trade",
            Regex => "regex",
            Notes => "notes",
            Web => "web",
            Settings => "settings",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Build => "Build",
            Item => "Item check",
            Exchange => "Exchange",
            Campaign => "Campaign",
            Maps => "Maps",
            Trade => "Trade",
            Regex => "Regex",
            Notes => "Notes",
            Web => "Web",
            Settings => "Settings",
        }
    }

    fn icons(self) -> (&'static str, &'static str) {
        match self {
            Build => (icon::GRAPH, solid::GRAPH),
            Item => (icon::SWORD, solid::SWORD),
            Exchange => (icon::COINS, solid::COINS),
            Campaign => (icon::MAP_TRIFOLD, solid::MAP_TRIFOLD),
            Maps => (icon::SKULL, solid::SKULL),
            Trade => (icon::CHAT_CIRCLE_TEXT, solid::CHAT_CIRCLE_TEXT),
            Regex => (icon::ASTERISK, solid::ASTERISK),
            Notes => (icon::NOTE_PENCIL, solid::NOTE_PENCIL),
            Web => (icon::GLOBE, solid::GLOBE),
            Settings => (icon::GEAR_SIX, solid::GEAR_SIX),
        }
    }

    pub fn from_key(s: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.key() == s)
    }

    /// First position: share of the free space (x, y) and size.
    fn home(self) -> (f32, f32, Vec2) {
        match self {
            Build => (0.5, 0.5, vec2(980.0, 680.0)),
            Item => (0.1, 0.3, vec2(760.0, 600.0)),
            Exchange => (0.9, 0.25, vec2(460.0, 620.0)),
            Campaign => (0.97, 0.6, vec2(430.0, 600.0)),
            Maps => (0.03, 0.8, vec2(430.0, 460.0)),
            Trade => (0.97, 0.1, vec2(440.0, 460.0)),
            Regex => (0.2, 0.7, vec2(620.0, 640.0)),
            Notes => (0.85, 0.85, vec2(400.0, 460.0)),
            Web => (0.5, 0.6, vec2(460.0, 420.0)),
            Settings => (0.5, 0.4, vec2(560.0, 600.0)),
        }
    }
}

pub struct App {
    pub open: bool,
    /// Pinned windows are out of sight until the overlay is opened again (`wraelay pins`).
    pub pins_hidden: bool,
    pub quit: bool,
    /// Start the updated program, with this command.
    pub restart: Option<&'static str>,
    pub update: Updater,
    pub store: Store,
    hub: Hub,
    ctx: Context,
    changed: bool,
    query: String,
    /// Which search result the arrow keys have reached.
    chosen: usize,
    focus_search: bool,
    pages: Vec<PageWin>,
    build: BuildTool,
    item: ItemTool,
    market: Market,
    campaign: CampaignTool,
    runs: Runs,
    /// The folder that `campaign` looked in.
    game_dir: String,
    regex: RegexTool,
    notes: NotesTool,
    web: WebTool,
    settings: SettingsTool,
    /// Timers that have rung, and until when that is shown.
    rung: Vec<(String, Instant)>,
    guests: Vec<Guest>,
    /// Path of Building gets its files.
    files: Option<Install>,
    /// They are complete, and the user does not know it yet.
    ready: bool,
    small: Win,
    /// The program that has the keyboard instead of the overlay.
    typing: Option<&'static str>,
    /// A program has a new window in front of the overlay.
    behind: bool,
    /// The window that comes to the front, and for how many more frames. Windows that appear
    /// for the first time also want to be there, so once is not enough.
    front: Option<(Id, u8)>,
    /// Opened for something certain, so a copied item does not push itself in front of it.
    asked: bool,
    /// What the overlay copied last, so that it is not offered back.
    own: String,
    save_at: Instant,
    /// Logical pixels of the screen per unit of the overlay.
    pub zoom: f32,
    /// Whether other programs can be shown inside the overlay here.
    pub embeds: bool,
    /// A short message and when it goes away.
    notice: Option<(String, Instant)>,
    pub screen: Rect,
}

/// How long the message of a timer stays.
const RING: Duration = Duration::from_secs(12);

/// Closing the overlay saves everything. If it stays open, notes are saved this often.
const SAVE_EVERY: Duration = Duration::from_secs(10);

impl App {
    pub fn new(ctx: &Context) -> App {
        let store = Store::load();
        theme::install(ctx, store.cfg.animations);
        // A download that the last run could not finish.
        let files = if store.state.pob_files && !pobfiles::complete() { guest::pob(&store.cfg).filter(|l| pobfiles::knows(&l.program)).map(|l| Install::start(&l.program)) } else { None };
        App {
            open: false,
            pins_hidden: false,
            quit: false,
            restart: None,
            update: Updater::default(),
            hub: Hub::new(),
            ctx: ctx.clone(),
            changed: true,
            query: String::new(),
            chosen: 0,
            focus_search: false,
            pages: Vec::new(),
            build: BuildTool::default(),
            item: ItemTool::default(),
            market: Market::default(),
            campaign: CampaignTool::default(),
            runs: Runs::default(),
            game_dir: store.cfg.game_dir.clone(),
            store,
            regex: RegexTool::default(),
            notes: NotesTool::default(),
            web: WebTool::default(),
            settings: SettingsTool::default(),
            rung: Vec::new(),
            guests: Vec::new(),
            files,
            ready: false,
            small: Win::default(),
            typing: None,
            behind: false,
            front: None,
            asked: false,
            own: String::new(),
            save_at: Instant::now(),
            zoom: 1.0,
            embeds: true,
            notice: None,
            screen: Rect::from_min_size(Pos2::ZERO, vec2(1920.0, 1080.0)),
        }
    }

    /// Carries out a command from the command line and returns the answer.
    pub fn command(&mut self, cmd: &str) -> String {
        let (verb, rest) = cmd.split_once(char::is_whitespace).unwrap_or((cmd, ""));
        if verb.is_empty() {
            // Somebody only wants to know whether the overlay is there.
            return String::new();
        }
        self.changed = true;
        self.update.used = Instant::now();
        self.asked = !rest.is_empty() || verb == "pob";
        match verb {
            "toggle" if rest.is_empty() => self.open = !self.open,
            "toggle" | "show" => match Tool::from_key(rest) {
                Some(t) => {
                    let shown = self.open && self.win(t.key()).open;
                    self.open = verb == "show" || !shown;
                    if self.open {
                        self.raise(t.key());
                    }
                }
                None if rest.is_empty() => self.open = true,
                None => return format!("unknown tool: {rest}"),
            },
            "hide" => self.open = false,
            "pins" => self.pins_hidden = !self.pins_hidden && !self.open,
            "quit" => self.quit = true,
            "search" if !rest.is_empty() => {
                (self.open, self.focus_search) = (true, true);
                self.query = rest.to_string();
                self.take_back();
            }
            "page" if !rest.is_empty() => {
                self.open = true;
                let slug = self.hub.index.by_label(rest).map_or_else(|| rest.replace(' ', "_"), |e| e.slug.clone());
                self.show_page(&slug, false);
            }
            "open" if rest.starts_with("http://") || rest.starts_with("https://") => {
                self.open = true;
                self.open_url(rest);
            }
            "pob" => {
                self.open = true;
                self.open_pob();
            }
            _ => return format!("unknown command: {verb}"),
        }
        String::new()
    }

    pub fn opened(&mut self) {
        self.pins_hidden = false;
        self.focus_search = true;
        self.typing = None;
        self.guests.iter_mut().for_each(|g| g.show(true));
        self.settings.forget();
        self.save_at = Instant::now() + SAVE_EVERY;
        let state = &mut self.store.state;
        if state.version != update::VERSION {
            // Without a version, but with windows, it was one from before 1.0.2.
            if update::newer(update::VERSION, &state.version) || state.version.is_empty() && !state.windows.is_empty() {
                let text = format!("Wraelay {} is here. {}", update::VERSION, update::NEWS);
                self.notice = Some((text, Instant::now() + Duration::from_secs(12)));
            }
            state.version = update::VERSION.into();
        }
        if std::mem::take(&mut self.ready) {
            self.notice = Some(("Path of Building is ready. Open it in the Build window.".into(), Instant::now() + Duration::from_secs(8)));
        }
        if let Some(p) = self.store.take_problem() {
            self.notice = Some((p, Instant::now() + Duration::from_secs(12)));
        }
    }

    /// Whether nobody would notice if the overlay started again now.
    pub fn may_restart(&self, copied: bool) -> bool {
        self.restart_in(copied).is_some_and(|t| t.is_zero())
    }

    /// How long until the installed update may start, if there is one and nothing is in its way.
    pub fn restart_in(&self, copied: bool) -> Option<Duration> {
        // A restart closes programs and pages, so it waits while one of them is in use.
        let page = self.pages.iter().any(|p| self.store.state.windows.get(&p.key).is_some_and(|w| w.pinned));
        if self.open || page || !self.guests.is_empty() || !self.rung.is_empty() || self.files.as_ref().is_some_and(Install::busy) {
            return None;
        }
        self.update.restart_in(copied)
    }

    pub fn closed(&mut self) {
        self.update.used = Instant::now();
        self.guests.iter_mut().for_each(|g| g.show(false));
        Popup::close_all(&self.ctx);
        self.store.save();
        self.hub.rest();
    }

    pub fn shut_down(&mut self) {
        // Programs may have something to save, so they are closed as if the user did it.
        self.guests.iter_mut().for_each(Guest::close);
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until && self.guests.iter().any(|g| g.ended().is_none()) {
            std::thread::sleep(Duration::from_millis(20));
        }
        self.guests.clear();
        self.store.save();
        self.store.settle();
    }

    /// Collects background results and carries out what the tools asked for.
    pub fn tick(&mut self) {
        let mut any = self.hub.poll(&self.ctx);
        if self.open {
            self.hub.refresh(&self.store.cfg.league);
            if self.save_at <= Instant::now() {
                self.save_at = Instant::now() + SAVE_EVERY;
                self.store.save();
            }
        }
        any |= self.item.poll(&self.hub.league);
        any |= self.build.poll(&mut self.store.state.builds, &mut self.store.state.build);
        for p in &mut self.pages {
            any |= p.poll();
        }
        for a in std::mem::take(&mut self.hub.act) {
            any = true;
            self.act(a);
        }
        if self.notice.as_ref().is_some_and(|(_, t)| *t <= Instant::now()) {
            self.notice = None;
            any = true;
        }
        any |= self.settings.poll();
        any |= self.update.poll(self.store.cfg.auto_update);
        if self.game_dir != self.store.cfg.game_dir {
            self.game_dir.clone_from(&self.store.cfg.game_dir);
            self.campaign.forget();
            self.runs.forget();
            self.build.forget();
        }
        for name in notes::ring(&mut self.store.state.timers) {
            self.rung.push((name, Instant::now() + RING));
            self.store.save();
            any = true;
        }
        let before = self.rung.len();
        self.rung.retain(|(_, end)| *end > Instant::now());
        any |= before != self.rung.len() || (self.visible(Notes) && self.store.state.timers.iter().any(|t| t.ends.is_some()));
        if self.visible(Campaign) {
            let dir = &self.store.cfg.game_dir;
            any |= self.campaign.follow(|| game::dir(dir), &mut self.store.state.story, &mut self.store.state.campaign);
        }
        if self.visible(Build) {
            let dir = &self.store.cfg.game_dir;
            any |= self.build.follow(|| game::dir(dir), &self.store.state.passives_after);
        }
        if self.visible(Maps) || self.visible(Trade) {
            let (dir, clock) = (&self.store.cfg.game_dir, self.visible(Maps));
            any |= self.runs.follow(|| game::dir(dir), clock, self.store.state.maps_after);
        }
        any |= self.tend_files();
        any |= self.tend_guests();
        self.changed |= any;
    }

    fn visible(&self, t: Tool) -> bool {
        self.store.state.windows.get(t.key()).is_some_and(|w| w.open && (self.open || w.pinned && !self.pins_hidden))
    }

    /// Looks after the download for Path of Building. Returns true if something changed.
    fn tend_files(&mut self) -> bool {
        let Some(f) = &mut self.files else { return false };
        if !f.poll() {
            return false;
        }
        match f.phase() {
            Phase::Done => {
                self.files = None;
                self.store.state.pob_files = false;
                let waiting = std::mem::take(&mut self.win(guest::POB).open);
                if waiting && self.open {
                    self.open_pob();
                } else if self.open {
                    self.say("Path of Building is ready. Open it in the Build window.");
                } else {
                    self.ready = true;
                }
                self.store.save();
            }
            Phase::Failed(_) => {
                self.store.state.pob_files = false;
                self.store.save();
            }
            _ => {}
        }
        true
    }

    /// Reacts to what the embedded programs did. Returns true if something changed.
    fn tend_guests(&mut self) -> bool {
        let mut any = false;
        let pause = self.store.cfg.pause_programs;
        for g in &mut self.guests {
            g.rest(pause);
            let news = g.news();
            any |= news.changed;
            self.behind |= news.mapped;
            if news.mapped || news.clicked {
                self.typing = Some(g.key);
                Popup::close_all(&self.ctx);
            }
            if news.clicked {
                self.front = Some((Id::new(g.key), 2));
            }
        }
        let mut i = 0;
        while i < self.guests.len() {
            let Some(message) = self.guests[i].ended() else {
                i += 1;
                continue;
            };
            let g = self.guests.remove(i);
            self.win(g.key).open = false;
            self.typing = self.typing.filter(|k| *k != g.key);
            if !message.is_empty() {
                // Longer than other messages, because it explains why a window is gone.
                self.notice = Some((message, Instant::now() + Duration::from_secs(12)));
            }
            any = true;
        }
        any
    }

    fn act(&mut self, a: Action) {
        match a {
            Action::Page(slug, extra) => self.show_page(&slug, extra),
            Action::Web(url) => self.open_url(&url),
            Action::Copy(text, what) => {
                self.own.clone_from(&text);
                self.ctx.copy_text(text);
                self.say(what);
            }
            Action::Say(t) => self.say(t),
            Action::Tool(t) => {
                self.raise(t.key());
            }
            Action::Pob => self.open_pob(),
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), Instant::now() + Duration::from_secs(4)));
    }

    /// Opens a poe2db page: in the window that shows it already, else in the newest
    /// window that is not pinned, else in a new one.
    fn show_page(&mut self, slug: &str, extra: bool) {
        let base = slug.split('#').next().unwrap_or_default().to_string();
        if !base.is_empty() {
            let recent = &mut self.store.state.recent;
            recent.retain(|s| *s != base);
            recent.insert(0, base);
            recent.truncate(12);
        }
        let same = self.pages.iter().position(|p| p.slug() == slug);
        let free = self.pages.iter().rposition(|p| !self.store.state.windows.get(&p.key).is_some_and(|w| w.pinned));
        let key = match same.or(if extra { None } else { free }) {
            Some(i) => {
                if same.is_none() {
                    self.pages[i].go(slug);
                }
                self.pages[i].key.clone()
            }
            None => {
                let n = (1..).find(|n| !self.pages.iter().any(|p| p.key == format!("page{n}"))).unwrap_or(1);
                let key = format!("page{n}");
                self.pages.push(PageWin::new(key.clone(), slug));
                key
            }
        };
        self.raise(&key);
    }

    /// The overlay itself has the keyboard again, and no menu is in the way.
    fn take_back(&mut self) {
        self.typing = None;
        Popup::close_all(&self.ctx);
    }

    /// Opens a window in front of the others.
    fn raise(&mut self, key: &str) {
        self.take_back();
        self.win(key).open = true;
        self.front = Some((Id::new(key), 2));
    }

    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    pub fn next_wake(&self) -> Option<Duration> {
        let notice = self.notice.as_ref().map(|(_, t)| t.saturating_duration_since(Instant::now()));
        let rest = self.guests.iter().filter_map(Guest::rest_in).min();
        let log = self.visible(Campaign).then(|| self.campaign.look_in());
        let runs = (self.visible(Maps) || self.visible(Trade)).then(|| self.runs.look_in());
        let passives = self.visible(Build).then(|| self.build.look_in());
        let timer = notes::next(&self.store.state.timers, self.visible(Notes));
        let rung = self.rung.iter().map(|(_, t)| t.saturating_duration_since(Instant::now())).min();
        let update = self.update.next_wake(self.store.cfg.auto_update);
        [notice, rest, log, runs, passives, timer, rung, update].into_iter().flatten().min()
    }

    /// The game scales its interface with the height of the screen, so the overlay does too,
    /// but more gently because it has more text.
    pub fn ui_scale(&self, height: f32) -> f32 {
        match self.store.cfg.ui_scale {
            s if s > 0.0 => s,
            _ => (1.0 + (height / 1080.0 - 1.0) * 0.6).clamp(0.85, 2.2),
        }
    }

    fn inside(&self) -> bool {
        self.embeds && self.store.cfg.embed
    }

    /// Opens a website in the browser window of the overlay, or in the normal browser.
    pub fn open_url(&mut self, url: &str) {
        let launch = if self.inside() { guest::browser(&self.store.cfg, url) } else { None };
        let done = match launch {
            Some(l) => self.open_guest(guest::BROWSER, &l),
            None => hub::open_outside(url).map(|()| self.open = false),
        };
        if let Err(e) = done {
            self.say(e);
        }
    }

    fn open_pob(&mut self) {
        let Some(l) = guest::pob(&self.store.cfg) else {
            self.say("Path of Building is not installed here, so this is its web version.");
            return self.open_url("https://pob.cool/");
        };
        if !pobfiles::complete() && pobfiles::knows(&l.program) {
            if self.files.is_none() {
                self.files = Some(Install::start(&l.program));
                self.store.state.pob_files = true;
                self.store.save();
            }
            return self.raise(guest::POB);
        }
        let done = if self.inside() {
            self.open_guest(guest::POB, &l)
        } else {
            let mut c = crate::sys::detached(&l.program);
            c.args(&l.args);
            // Its window opens behind the overlay.
            crate::sys::launch(c).map(|_| self.open = false).map_err(|e| e.to_string())
        };
        if let Err(e) = done {
            self.say(e);
        }
    }

    /// Brings a program to the front, after starting it if necessary.
    fn open_guest(&mut self, key: &'static str, l: &guest::Launch) -> Result<(), String> {
        match self.guests.iter_mut().find(|g| g.key == key) {
            Some(g) if key == guest::BROWSER => g.again(l)?,
            Some(_) => {}
            None => self.guests.push(Guest::start(key, l)?),
        }
        self.raise(key);
        self.typing = Some(key);
        Ok(())
    }

    /// The clipboard has new text, or the overlay was opened and looks at it.
    pub fn clipboard_seen(&mut self, text: &str) {
        if text == self.own {
            return;
        }
        self.build.seen(text);
        if self.item.take(text, &self.hub) && self.store.cfg.item_on_open && !self.asked {
            self.act(Action::Tool(Item));
        }
    }

    /// The user clicked on something that the overlay itself draws.
    pub fn clicked_overlay(&mut self) {
        self.typing = None;
    }

    /// True once after a program came in front of the overlay.
    pub fn take_behind(&mut self) -> bool {
        std::mem::take(&mut self.behind)
    }

    /// From back to front: where input belongs to the overlay (`true`) or to a program.
    pub fn input_areas(&self) -> Vec<(bool, Rect)> {
        if self.guests.iter().all(|g| g.holes.is_empty()) {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.ctx.memory(|m| {
            for l in m.layer_ids().filter(|l| m.areas().is_visible(l)) {
                out.extend(m.area_rect(l.id).map(|r| (true, r)));
                if let Some(g) = self.guests.iter().find(|g| Id::new(g.key) == l.id) {
                    out.extend(g.holes.iter().map(|r| (false, *r)));
                }
            }
        });
        out
    }

    pub fn guest_has_keyboard(&self) -> bool {
        self.typing.is_some()
    }

    /// Tells the programs which one of them has the keyboard.
    pub fn hand_over(&mut self) {
        for g in &mut self.guests {
            g.set_keyboard(self.typing == Some(g.key));
        }
    }

    pub fn win(&mut self, key: &str) -> &mut Win {
        self.store.state.windows.entry(key.to_string()).or_default()
    }

    /// Bounding box of everything that stays visible while the overlay is closed.
    pub fn pinned_area(&self) -> Option<Rect> {
        if self.pins_hidden {
            return None;
        }
        let mut area = Rect::NOTHING;
        for w in self.store.state.windows.values().filter(|w| w.open && w.pinned) {
            if let Some([x, y, w, h]) = w.rect {
                area = area.union(Rect::from_min_size(pos2(x, y), vec2(w, h)));
            }
        }
        for i in 0..self.rung.len() {
            area = area.union(self.ring_area(i));
        }
        area.is_positive().then_some(area)
    }

    pub fn pins_ui(&mut self, ui: &mut Ui) {
        if self.pins_hidden {
            return;
        }
        self.windows(ui.ctx(), true);
        self.rings(ui.ctx());
    }

    /// Where the message of a timer appears: at the top, below the search field.
    fn ring_area(&self, i: usize) -> Rect {
        let size = vec2(380f32.min(self.screen.width() - 20.0), 50.0);
        Rect::from_min_size(pos2((self.screen.center().x - size.x / 2.0).round(), 84.0 + 58.0 * i as f32), size)
    }

    /// Timers that are over, also while the overlay is closed.
    fn rings(&self, ctx: &Context) {
        let p = ctx.layer_painter(egui::LayerId::new(Order::Foreground, Id::new("rings")));
        for (i, (name, _)) in self.rung.iter().enumerate() {
            let r = self.ring_area(i);
            theme::plate(&p, r, 8.0, BASALT, CANDLE);
            p.text(pos2(r.min.x + 28.0, r.center().y), Align2::CENTER_CENTER, icon::BELL_RINGING, theme::body(22.0), CANDLE);
            theme::line(&p, pos2(r.min.x + 52.0, r.center().y), r.max.x - 14.0, name, theme::medium(18.0), BONE);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.screen = ctx.viewport_rect();
        // An open menu closes first, and it has to see the key for that.
        if !Popup::is_any_open(&ctx) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.open = false;
            return;
        }
        let back = ctx.layer_painter(egui::LayerId::background());
        theme::rect(&back, self.screen, Color32::from_black_alpha((self.store.cfg.dim * 255.0) as u8));
        self.type_to_search(&ctx);
        self.windows(&ctx, false);
        self.top_bar(&ctx);
        self.dock(&ctx);
        self.corner(&ctx);
        self.rings(&ctx);
        self.messages(&ctx);
        self.hub.explanations(&ctx);
    }

    /// Letters that are typed while no field is active go to the search field.
    fn type_to_search(&mut self, ctx: &Context) {
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let typed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if t.starts_with(char::is_alphanumeric))));
        if typed {
            self.query.clear();
            ctx.memory_mut(|m| m.request_focus(Id::new("search-field")));
        }
    }

    /// The time, and what a Divine Orb costs.
    fn corner(&self, ctx: &Context) {
        let p = ctx.layer_painter(egui::LayerId::background());
        let x = self.screen.max.x - 24.0;
        p.text(pos2(x, 36.0), Align2::RIGHT_CENTER, sys::clock(), theme::title(24.0), BONE);
        if let Some(all) = &self.hub.prices {
            let text = format!("1 div = {} ex", crate::prices::amount(all.exalted));
            p.text(pos2(x, 60.0), Align2::RIGHT_CENTER, text, theme::body(15.0), ASH);
        }
        let version = format!("Wraelay {}", update::VERSION);
        p.text(pos2(x, self.screen.max.y - 18.0), Align2::RIGHT_CENTER, version, theme::body(13.5), ASH);
        if let Some(f) = &self.files {
            p.text(pos2(x, self.screen.max.y - 38.0), Align2::RIGHT_CENTER, f.brief(), theme::body(13.5), BONE);
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        ctx.request_repaint_after(Duration::from_secs(60 - sys::unix_now() % 60));
    }

    fn messages(&self, ctx: &Context) {
        let Some((text, _)) = &self.notice else { return };
        let p = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("notice")));
        let g = p.layout(text.clone(), theme::body(16.0), BONE, 520.0);
        let r = Rect::from_center_size(pos2(self.screen.center().x, self.screen.max.y - 150.0), g.size() + vec2(36.0, 20.0));
        theme::plate(&p, r, 8.0, BASALT, CANDLE);
        p.galley(r.center() - g.size() / 2.0, g, BONE);
    }

    /// The search field, and under it the results or the pages that were used before.
    fn top_bar(&mut self, ctx: &Context) {
        const ROW: f32 = 36.0;
        let w = 640f32.min(self.screen.width() - 420.0).max(320.0);
        let at = pos2((self.screen.center().x - w / 2.0).round(), 22.0);
        let price = |label: &str| self.hub.prices.as_ref().and_then(|all| Some(all.of(all.by_name(label)?)));
        let found: Vec<(String, String, Color32, std::sync::Arc<str>, Option<String>)> = self
            .hub
            .index
            .search(&self.query, 9)
            .into_iter()
            .map(|e| (e.slug.clone(), e.label.clone(), reader::color(e.kind), e.desc.clone(), price(&e.label)))
            .collect();
        self.chosen = self.chosen.min(found.len().saturating_sub(1));
        let id = Id::new("search-field");
        Area::new(Id::new("search")).order(Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            let focus = ui.memory(|m| m.has_focus(id)) && ui.input(|i| i.focused);
            let list = if self.query.trim().is_empty() || !focus { 0.0 } else { found.len().max(1) as f32 * ROW + 12.0 };
            let r = Rect::from_min_size(at, vec2(w, 46.0 + list));
            ui.allocate_rect(r, Sense::hover());
            theme::plate(ui.painter(), r, 10.0, BASALT, if focus { CANDLE } else { SEAM });
            let line = Rect::from_min_size(at, vec2(w, 46.0));
            ui.painter().text(pos2(r.min.x + 25.0, line.center().y), Align2::CENTER_CENTER, icon::MAGNIFYING_GLASS, theme::body(20.0), ASH);

            let (mut pick, mut extra) = (None, false);
            if focus {
                ui.input_mut(|i| {
                    if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                        self.chosen = (self.chosen + 1).min(found.len().saturating_sub(1));
                    }
                    if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                        self.chosen = self.chosen.saturating_sub(1);
                    }
                    for (m, x) in [(Modifiers::NONE, false), (Modifiers::COMMAND, true)] {
                        if i.consume_key(m, Key::Enter) {
                            (pick, extra) = (Some(self.chosen), x);
                        }
                    }
                });
            }
            let inner = Rect::from_min_max(pos2(r.min.x + 44.0, line.min.y), pos2(r.max.x - 14.0, line.max.y));
            ui.scope_builder(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)), |ui| {
                let edit = egui::TextEdit::singleline(&mut self.query)
                    .id(id)
                    .font(theme::body(20.0))
                    .hint_text(RichText::new("Search items, gems, mods and keywords").size(20.0).color(Color32::from_rgb(0x7d, 0x81, 0x7c)))
                    .frame(egui::Frame::NONE)
                    .desired_width(inner.width());
                let resp = ui.add(edit);
                if resp.changed() {
                    self.chosen = 0;
                }
                if std::mem::take(&mut self.focus_search) {
                    resp.request_focus();
                    // Typing replaces the previous search.
                    let mut st = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(self.query.chars().count()));
                    st.cursor.set_char_range(Some(all));
                    st.store(ui.ctx(), id);
                    ui.ctx().request_repaint();
                }
            });
            if list == 0.0 {
                return;
            }
            if found.is_empty() {
                ui.painter().text(pos2(r.min.x + 46.0, line.max.y + ROW / 2.0), Align2::LEFT_CENTER, "No page has this name. Enter searches the web.", theme::body(16.0), ASH);
                if pick.is_some() {
                    self.hub.act.push(Action::Web(crate::web::address(&self.query, "poe2 ")));
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
                return;
            }
            for (i, (_, label, color, desc, price)) in found.iter().enumerate() {
                let row = Rect::from_min_size(pos2(r.min.x + 6.0, line.max.y + i as f32 * ROW), vec2(w - 12.0, ROW));
                let resp = ui.interact(row, id.with(i), Sense::click());
                theme::name(&resp, label);
                if resp.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                    self.chosen = i;
                }
                if self.chosen == i {
                    theme::rect(ui.painter(), row, theme::SLATE);
                }
                if resp.clicked() || resp.middle_clicked() {
                    pick = Some(i);
                    extra = resp.middle_clicked() || ui.input(|i| i.modifiers.command);
                }
                let mut end = row.max.x - 14.0;
                if let Some(v) = price {
                    end = ui.painter().text(pos2(end, row.center().y), Align2::RIGHT_CENTER, v, theme::medium(15.0), BONE).min.x - 14.0;
                }
                let d = ui.painter().layout_no_wrap(desc.to_string(), theme::body(14.5), ASH);
                let dx = end - d.size().x;
                ui.painter().galley(pos2(dx, row.center().y - d.size().y / 2.0), d, ASH);
                theme::line(ui.painter(), pos2(row.min.x + 40.0, row.center().y), dx - 12.0, label, theme::medium(17.0), *color);
            }
            if let Some((slug, ..)) = pick.and_then(|i| found.get(i)) {
                self.hub.page(slug.clone(), extra);
                self.query.clear();
                self.chosen = 0;
                ui.memory_mut(|m| m.surrender_focus(id));
            }
        });
        if self.query.trim().is_empty() && !self.store.state.windows.values().any(|w| w.open) {
            self.shelf(ctx, pos2(at.x, at.y + 62.0), w);
        }
    }

    /// Starred and recent pages, shown while nothing else is open.
    fn shelf(&mut self, ctx: &Context, at: Pos2, w: f32) {
        let (star, recent) = (&self.store.state.starred, &self.store.state.recent);
        if star.is_empty() && recent.is_empty() {
            return;
        }
        let mut go = None;
        Area::new(Id::new("shelf")).order(Order::Middle).fixed_pos(at).show(ctx, |ui| {
            ui.set_width(w);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let rest = recent.iter().filter(|s| !star.contains(s)).map(|s| (s, false));
                for (slug, starred) in star.iter().map(|s| (s, true)).chain(rest).take(16) {
                    let name = self.hub.index.by_slug(slug).map_or_else(|| slug.replace('_', " "), |e| e.label.clone());
                    let text = if starred { format!("{}  {name}", icon::STAR) } else { name };
                    let r = theme::chip(ui, false, &text);
                    if r.clicked() || r.middle_clicked() {
                        go = Some((slug.clone(), r.middle_clicked()));
                    }
                }
            });
        });
        if let Some((slug, extra)) = go {
            self.hub.page(slug, extra);
        }
    }

    /// The dock is a path on the passive tree: the search node is the start, and opening a
    /// tool lights the way to it.
    fn dock(&mut self, ctx: &Context) {
        let step = ((self.screen.width() - 160.0) / 10.0).min(104.0);
        let y = self.screen.max.y - 74.0;
        let mid = self.screen.center().x;
        let slot = |k: i32| pos2(mid + k as f32 * step, y);
        let area = Rect::from_center_size(pos2(mid, y + 8.0), vec2(step * 11.0, 110.0));
        let back = ctx.layer_painter(egui::LayerId::background());
        let shade = Rect::from_min_max(pos2(self.screen.min.x, y - 90.0), self.screen.max);
        theme::fade(&back, shade, Color32::TRANSPARENT, Color32::from_black_alpha(200));

        Area::new(Id::new("dock")).order(Order::Foreground).fixed_pos(area.min).show(ctx, |ui| {
            ui.allocate_rect(area, Sense::hover());
            let p = ui.painter().clone();
            // How far the light has travelled from the middle, in steps, on both sides.
            let mut reach = [0f32; 2];
            for (i, t) in Tool::ALL.into_iter().enumerate() {
                if self.win(t.key()).open {
                    let (side, d) = if i < 5 { (0, 5 - i) } else { (1, i - 4) };
                    reach[side] = reach[side].max(d as f32);
                }
            }
            for side in 0..2 {
                let dir = if side == 0 { -1.0 } else { 1.0 };
                let lit = ctx.animate_value_with_time(Id::new(("dock-light", side)), reach[side], if self.store.cfg.animations { 0.22 } else { 0.0 });
                for k in 0..5 {
                    let (r0, r1) = (if k == 0 { 31.0 } else { 23.0 }, 23.0);
                    let x0 = mid + dir * (k as f32 * step + r0);
                    let x1 = mid + dir * ((k + 1) as f32 * step - r1);
                    p.line_segment([pos2(x0, y), pos2(x1, y)], theme::stroke(3.0, SEAM));
                    let f = (lit - k as f32).clamp(0.0, 1.0);
                    if f > 0.0 {
                        let end = pos2(x0 + (x1 - x0) * f, y);
                        p.line_segment([pos2(x0, y), end], theme::stroke(9.0, CANDLE.gamma_multiply(0.18)));
                        p.line_segment([pos2(x0, y), end], theme::stroke(3.0, CANDLE));
                    }
                }
            }
            if node(ui, slot(0), 29.0, icon::MAGNIFYING_GLASS, solid::MAGNIFYING_GLASS, "Search", true).clicked() {
                self.focus_search = true;
            }
            for (i, t) in Tool::ALL.into_iter().enumerate() {
                let k = if i < 5 { i as i32 - 5 } else { i as i32 - 4 };
                let on = self.win(t.key()).open;
                let (off_icon, on_icon) = t.icons();
                if node(ui, slot(k), 21.0, off_icon, on_icon, t.label(), on).clicked() {
                    if on {
                        self.win(t.key()).open = false;
                    } else {
                        self.raise(t.key());
                    }
                }
            }
        });
    }

    fn windows(&mut self, ctx: &Context, pins: bool) {
        for t in Tool::ALL {
            let (fx, fy, size) = t.home();
            let room = self.room();
            let size = size.min(room.size());
            let at = room.min + (room.size() - size) * vec2(fx, fy);
            let mut win = self.win(t.key()).clone();
            let look = WindowLook { title: t.label(), home: Rect::from_min_size(at, size), min: vec2(300.0, 220.0), pins, opacity: self.store.cfg.pin_opacity, room, bare: false };
            window(ctx, Id::new(t.key()), &mut win, look, |ui| match t {
                Item => self.item.ui(ui, &mut self.hub, &mut self.store.state.map_mods),
                Exchange => self.market.ui(ui, &mut self.hub, pins),
                Campaign => self.campaign.ui(ui, &mut self.hub, &mut self.store.state.campaign, &mut self.store.state.story, pins),
                Maps => self.runs.maps_ui(ui, pins, &mut self.store.state.maps_after),
                Trade => self.runs.trade_ui(ui, &mut self.hub, pins),
                Regex => self.regex.ui(ui, &mut self.hub, &mut self.store.state.regex, pins),
                Notes => self.notes.ui(ui, &mut self.store.state, pins),
                Web => self.web.ui(ui, &mut self.hub, &mut self.store.cfg),
                Settings => {
                    if self.settings.ui(ui, &mut self.hub, &mut self.store.cfg, &mut self.update, self.embeds) {
                        self.restart = Some("show settings");
                    }
                }
                Build => self.build.ui(ui, &mut self.hub, &mut self.store.state.builds, &mut self.store.state.build, &mut self.store.state.passives_after, pins),
            });
            *self.win(t.key()) = win;
        }
        let room = self.room();
        let opacity = self.store.cfg.pin_opacity;
        for i in 0..self.pages.len() {
            let key = self.pages[i].key.clone();
            let title = self.pages[i].title();
            let size = vec2(720.0, 620.0).min(room.size());
            // Further windows start a little lower and to the right.
            let n = (i % 6) as f32;
            let at = room.min + vec2((room.width() - size.x) * 0.4 + n * 46.0, n * 34.0);
            let mut win = self.win(&key).clone();
            let look = WindowLook { title: &title, home: Rect::from_min_size(at, size), min: vec2(340.0, 240.0), pins, opacity, room, bare: false };
            let (page, hub, state) = (&mut self.pages[i], &mut self.hub, &mut self.store.state);
            window(ctx, Id::new(&key), &mut win, look, |ui| page.ui(ui, hub, &mut state.starred, pins));
            *self.win(&key) = win;
        }
        let windows = &mut self.store.state.windows;
        self.pages.retain(|p| windows.get(&p.key).is_some_and(|w| w.open));
        if let Some(f) = &self.files {
            let size = vec2(620.0, 420.0).min(room.size());
            let win = self.store.state.windows.entry(guest::POB.into()).or_default();
            // The place of this small window is not that of the program.
            let mut small = Win { open: win.open, ..self.small.clone() };
            let look = WindowLook { title: "Path of Building", home: Rect::from_center_size(room.center(), size), min: vec2(420.0, 340.0), pins, opacity, room, bare: true };
            let mut wish = None;
            window(ctx, Id::new(guest::POB), &mut small, look, |ui| wish = f.ui(ui));
            win.open = small.open;
            self.small = small;
            match wish {
                Some(Wish::Cancel) => {
                    f.cancel();
                    self.files = None;
                    self.store.state.pob_files = false;
                    self.win(guest::POB).open = false;
                }
                Some(Wish::Again) => {
                    self.files = None;
                    self.hub.act.push(Action::Pob);
                }
                Some(Wish::Web) => {
                    self.files = None;
                    self.win(guest::POB).open = false;
                    self.hub.act.push(Action::Web("https://pob.cool/".into()));
                }
                None => {}
            }
        }
        let zoom = self.zoom;
        for g in &mut self.guests {
            let title = g.title();
            let win = self.store.state.windows.entry(g.key.to_string()).or_default();
            win.pinned = false;
            let home = Rect::from_center_size(room.center(), room.size() * vec2(0.8, 0.94));
            let look = WindowLook { title: &title, home, min: vec2(480.0, 320.0), pins, opacity, room, bare: true };
            window(ctx, Id::new(g.key), win, look, |ui| g.ui(ui, zoom));
            if !win.open {
                // The program may want to ask something first, so its window stays until it ends.
                win.open = true;
                g.close();
            }
        }
        if let Some((id, n)) = self.front.take() {
            ctx.move_to_top(egui::LayerId::new(Order::Middle, id));
            ctx.request_repaint();
            self.front = (n > 1).then_some((id, n - 1));
        }
    }

    /// Where windows may be: between the search field and the dock.
    fn room(&self) -> Rect {
        Rect::from_min_max(pos2(16.0, 84.0), pos2(self.screen.max.x - 16.0, self.screen.max.y - 122.0))
    }
}

/// One node of the dock with its label.
fn node(ui: &mut Ui, at: Pos2, r: f32, off: &str, on_icon: &str, label: &str, on: bool) -> egui::Response {
    let hit = Rect::from_min_max(pos2(at.x - 44.0, at.y - r - 4.0), pos2(at.x + 44.0, at.y + 52.0));
    let resp = ui.interact(hit, Id::new(("dock", label)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    theme::name(&resp, label);
    let hot = resp.hovered() || resp.has_focus();
    let p = ui.painter();
    if on {
        p.circle_filled(at, r + 6.0, CANDLE.gamma_multiply(0.12));
    }
    let ring = if on { CANDLE } else if hot { BONE } else { Color32::from_rgb(0x6b, 0x72, 0x76) };
    p.circle(at, r, if hot { theme::SLATE } else { BASALT }, theme::stroke(if on { 2.5 } else { 1.5 }, ring));
    let (glyph, font) = if on { (on_icon, theme::solid_icon(r * 1.05)) } else { (off, theme::body(r * 1.05)) };
    p.text(at, Align2::CENTER_CENTER, glyph, font, if on { CANDLE } else if hot { Color32::WHITE } else { BONE });
    p.text(pos2(at.x, at.y + 43.0), Align2::CENTER_CENTER, label, theme::body(14.5), if on || hot { BONE } else { ASH });
    resp
}

pub struct WindowLook<'a> {
    pub title: &'a str,
    pub home: Rect,
    pub min: Vec2,
    pub pins: bool,
    pub opacity: f32,
    pub room: Rect,
    /// Holds another program: hardly any margin, and it cannot be pinned.
    pub bare: bool,
}

/// A movable, resizable plate. While the overlay is closed only pinned windows are drawn,
/// without controls.
pub fn window(ctx: &Context, id: Id, win: &mut Win, look: WindowLook, add: impl FnOnce(&mut Ui)) {
    if !win.open || (look.pins && !win.pinned) {
        return;
    }
    let mut r = match win.rect {
        Some([x, y, w, h]) => Rect::from_min_size(pos2(x, y), vec2(w, h)),
        None => look.home,
    };
    let room = look.room;
    let keep = |r: Rect| {
        let size = r.size().max(look.min).min(room.size());
        let x = r.min.x.clamp(room.min.x, (room.max.x - size.x).max(room.min.x));
        let top = ceiling(x, size.x, room);
        Rect::from_min_size(pos2(x, r.min.y.clamp(top, (room.max.y - size.y).max(top))), size)
    };
    if !look.pins {
        // The screen may have become smaller since the position was saved.
        r = keep(r);
    }
    let layer = egui::LayerId::new(Order::Middle, id);
    let area = Area::new(id).order(Order::Middle).fixed_pos(r.min).constrain(false).interactable(!look.pins);
    area.show(ctx, |ui| {
        ui.allocate_rect(r, Sense::hover());
        if look.pins {
            ui.set_opacity(look.opacity);
        }
        let top = ctx.top_layer_id().is_none_or(|l| l == layer || l.order != Order::Middle);
        let plate = ui.painter().add(egui::Shape::Noop);
        let bar = Rect::from_min_size(r.min, vec2(r.width(), 42.0));
        let drag = ui.interact(bar, id.with("bar"), Sense::click_and_drag());
        if let Some((start, by)) = pulled(&drag, r) {
            r = keep(start.translate(by));
            ctx.set_cursor_icon(CursorIcon::Grabbing);
        }
        if !look.pins {
            resize(ui, id, &mut r, look.min, room);
        }
        let head = Rect::from_min_max(pos2(bar.min.x + 16.0, bar.min.y + 3.0), pos2(bar.max.x - 9.0, bar.max.y - 1.0));
        ui.scope_builder(UiBuilder::new().max_rect(head).layout(Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if !look.pins {
                if theme::icon_button(ui, icon::X, "Close", false).clicked() {
                    win.open = false;
                }
                let hint = if win.pinned { "Unpin" } else { "Keep over the game" };
                let glyph = if win.pinned { solid::PUSH_PIN } else { icon::PUSH_PIN };
                if !look.bare && theme::icon_button(ui, glyph, hint, win.pinned).clicked() {
                    win.pinned = !win.pinned;
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(RichText::new(look.title).font(theme::title(20.0)).color(BONE)).truncate());
            });
        });
        let (left, right) = if look.bare { (6.0, 6.0) } else { (16.0, 12.0) };
        let inner = Rect::from_min_max(pos2(r.min.x + left, bar.max.y + 2.0), pos2(r.max.x - right, r.max.y - right));
        let body = ui.scope_builder(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)), |ui| {
            ui.set_clip_rect(inner.expand2(vec2(4.0, 2.0)).intersect(ui.clip_rect()));
            add(ui);
        });
        let mut back = r;
        if look.pins {
            // It hides no more of the game than its content needs.
            back.max.y = (body.response.rect.max.y + right).min(r.max.y);
        }
        let line = if top && !look.pins { Color32::from_rgb(0x66, 0x6d, 0x72) } else { SEAM };
        ui.painter().set(plate, theme::plate_shape(ui.painter().pixels_per_point(), back, 10.0, BASALT, line));
    });
    win.rect = Some([r.min.x, r.min.y, r.width(), r.height()].map(f32::round));
}

/// The highest place for a window: below the search field, or beside it up to the edge.
fn ceiling(x: f32, width: f32, room: Rect) -> f32 {
    let below = (x + width / 2.0 - room.center().x).abs() < width / 2.0 + 330.0;
    if below { room.min.y } else { room.min.x }
}

/// While something is dragged: where the window was before, and how far the pointer went.
fn pulled(resp: &egui::Response, r: Rect) -> Option<(Rect, Vec2)> {
    let by = resp.total_drag_delta()?;
    let start = resp.ctx.data_mut(|d| {
        if resp.drag_started() {
            d.insert_temp(resp.id, r);
        }
        d.get_temp(resp.id).unwrap_or(r)
    });
    Some((start, by))
}

/// Lets the user drag the edges and corners of a window.
fn resize(ui: &mut Ui, id: Id, r: &mut Rect, min: Vec2, room: Rect) {
    let g = 5.0;
    let start = *r;
    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
        let span = |d: i32, lo: f32, hi: f32| match d {
            -1 => (lo - g, lo + g),
            1 => (hi - g, hi + g),
            _ => (lo + 2.0 * g, hi - 2.0 * g),
        };
        let (x0, x1) = span(dx, start.min.x, start.max.x);
        let (y0, y1) = span(dy, start.min.y, start.max.y);
        let grip = Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)).intersect(start);
        let resp = ui.interact(grip, id.with((dx, dy)), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(match (dx, dy) {
                (_, 0) => CursorIcon::ResizeHorizontal,
                (0, _) => CursorIcon::ResizeVertical,
                (a, b) if a == b => CursorIcon::ResizeNwSe,
                _ => CursorIcon::ResizeNeSw,
            });
        }
        if let Some((old, d)) = pulled(&resp, start) {
            match dx {
                -1 => r.min.x = (old.min.x + d.x).max(room.min.x).min(old.max.x - min.x),
                1 => r.max.x = (old.max.x + d.x).min(room.max.x).max(old.min.x + min.x),
                _ => {}
            }
            match dy {
                -1 => r.min.y = (old.min.y + d.y).max(ceiling(r.min.x, r.width(), room)).min(old.max.y - min.y),
                1 => r.max.y = (old.max.y + d.y).min(room.max.y).max(old.min.y + min.y),
                _ => {}
            }
        }
    }
}
