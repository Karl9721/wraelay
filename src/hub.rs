//! What all tools share: pictures, pop-up explanations, the search index and requests to the app.

use crate::{
    net::{self, Icons, Load},
    poe2db::{self, Block, Index},
    prices::{Price, Prices},
    sys,
};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

pub enum Action {
    /// A poe2db page; `true` asks for an extra window.
    Page(String, bool),
    /// A website, inside the overlay if possible.
    Web(String),
    Copy(String, &'static str),
    /// Say something for a few seconds.
    Say(String),
    Tool(crate::app::Tool),
    /// Start Path of Building, with a build code to copy first.
    Pob,
}

pub struct Hub {
    pub icons: Icons,
    pub index: Arc<Index>,
    fresh: Load<Index>,
    hovers: HashMap<Arc<str>, Load<Vec<Block>>>,
    /// The explanation under the pointer and since when.
    hover: Option<(Arc<str>, f64, egui::Pos2)>,
    hover_seen: bool,
    pub act: Vec<Action>,
    /// Leagues that exist now, the current challenge league first.
    pub leagues: Load<Vec<String>>,
    /// The league for prices: the chosen one, or the first one.
    pub league: String,
    pub prices: Option<Prices>,
    /// The download of newer prices.
    pub new_prices: Load<Prices>,
    prices_since: Option<Instant>,
    leagues_since: Option<Instant>,
}

impl Hub {
    pub fn new() -> Hub {
        Hub {
            icons: Icons::new(),
            index: Arc::new(Index::bundled()),
            fresh: Load::start(Index::download),
            hovers: HashMap::new(),
            hover: None,
            hover_seen: false,
            act: Vec::new(),
            leagues: Load::Empty,
            league: String::new(),
            prices: None,
            new_prices: Load::Empty,
            prices_since: None,
            leagues_since: None,
        }
    }

    /// Collects finished background work. Returns true when something visible may have changed.
    pub fn poll(&mut self, ctx: &egui::Context) -> bool {
        let mut any = self.icons.poll(ctx);
        for l in self.hovers.values_mut() {
            any |= l.poll();
        }
        any |= self.leagues.poll();
        if self.new_prices.poll() {
            any = true;
            if matches!(self.new_prices, Load::Ready(_))
                && let Load::Ready(p) = std::mem::take(&mut self.new_prices)
            {
                self.prices = Some(p);
            }
        }
        if self.fresh.poll() {
            // Without a connection the built-in list is good enough, so a failure stays silent.
            if let Load::Ready(i) = std::mem::take(&mut self.fresh) {
                self.index = Arc::new(i);
                any = true;
            }
        }
        any
    }

    /// Makes sure that league and prices are there and not too old. `chosen` is the league from
    /// the settings.
    pub fn refresh(&mut self, chosen: &str) {
        let wait = Duration::from_secs(20);
        if matches!(self.leagues, Load::Empty | Load::Failed(_)) && self.leagues_since.is_none_or(|t| t.elapsed() > wait) {
            self.leagues_since = Some(Instant::now());
            self.leagues = Load::start(leagues);
        }
        self.set_league(chosen);
        if self.prices_since.is_some_and(|t| t.elapsed() > net::HOUR) {
            self.prices_since = None;
            self.load_prices();
        }
    }

    pub fn set_league(&mut self, chosen: &str) {
        let first = self.leagues.ready().and_then(|l| l.first()).cloned().unwrap_or_default();
        let want = if chosen.is_empty() { first } else { chosen.to_string() };
        if want != self.league && !want.is_empty() {
            self.league = want;
            self.prices = None;
            self.new_prices = Load::Empty;
            self.load_prices();
        }
    }

    /// Loads the prices again. The old ones stay until the new ones are there.
    pub fn load_prices(&mut self) {
        if !self.league.is_empty() && !self.new_prices.is_busy() {
            let l = self.league.clone();
            self.prices_since = Some(Instant::now());
            self.new_prices = Load::start(move || Prices::fetch(&l));
        }
    }

    /// Seconds since the prices were loaded.
    pub fn prices_age(&self) -> Option<u64> {
        self.prices.as_ref()?;
        self.prices_since.map(|t| t.elapsed().as_secs())
    }

    pub fn price(&self, name: &str) -> Option<&Price> {
        self.prices.as_ref()?.by_name(name)
    }

    pub fn page(&mut self, slug: impl Into<String>, extra: bool) {
        self.act.push(Action::Page(slug.into(), extra));
    }

    /// Follows a link from a page.
    pub fn follow(&mut self, link: &str, extra: bool) {
        if link.starts_with("http") {
            self.act.push(Action::Web(link.into()));
        } else {
            self.page(link, extra);
        }
    }

    /// Text that has an explanation is under the pointer in this frame.
    pub fn explain(&mut self, ctx: &egui::Context, url: &Arc<str>, at: egui::Pos2) {
        let now = ctx.input(|i| i.time);
        match &self.hover {
            Some((u, ..)) if u == url => {}
            _ => self.hover = Some((url.clone(), now, at)),
        }
        self.hover_seen = true;
    }

    /// Draws the explanation after everything else.
    pub fn explanations(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.hover_seen) {
            self.hover = None;
            return;
        }
        let Some((url, since, at)) = self.hover.clone() else { return };
        let wait = since + 0.22 - ctx.input(|i| i.time);
        if wait > 0.0 {
            ctx.request_repaint_after(Duration::from_secs_f64(wait));
            return;
        }
        if !self.hovers.contains_key(&url) {
            let u = url.clone();
            self.hovers.insert(url.clone(), Load::start(move || poe2db::fetch_hover(&u)));
        }
        let state = self.hovers.remove(&url).unwrap_or_default();
        if let Load::Ready(blocks) = &state {
            crate::reader::popup(ctx, self, blocks, at);
        }
        self.hovers.insert(url, state);
    }

    /// Frees what can be loaded again quickly.
    pub fn rest(&mut self) {
        self.icons.forget();
        self.hovers.retain(|_, l| l.is_busy());
        self.hover = None;
    }
}

fn leagues() -> Result<Vec<String>, String> {
    #[derive(serde::Deserialize)]
    struct Reply {
        result: Vec<League>,
    }
    #[derive(serde::Deserialize)]
    struct League {
        id: String,
        #[serde(default)]
        realm: String,
    }
    let r: Reply = net::get_json("https://www.pathofexile.com/api/trade2/data/leagues", 6 * net::HOUR)?;
    let l: Vec<String> = r.result.into_iter().filter(|l| matches!(l.realm.as_str(), "" | "poe2")).map(|l| l.id).collect();
    if l.is_empty() { Err("the trade site lists no leagues".into()) } else { Ok(l) }
}

/// Opens an address with the system's default program.
pub fn open_outside(url: &str) -> Result<(), String> {
    let opener = sys::which("xdg-open").ok_or("xdg-open is missing (package x11-misc/xdg-utils)")?;
    let mut c = sys::detached(&opener);
    c.arg(url);
    sys::launch(c).map(|_| ()).map_err(|e| e.to_string())
}
