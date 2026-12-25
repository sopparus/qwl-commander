mod api;
mod clipboard;
mod discord;
mod ping;
mod quit;
mod search;
mod session_store;
use search::{QUEUES, Search, ended};
mod sound;
mod ui;
use sound::{Cue, Outcome};
mod wheel;
use wheel::Wheel;

use api::{Api, Request, Update};
use crossterm::event::{self, Event, KeyCode as K, KeyEvent, KeyEventKind, KeyModifiers};
use serde_json::{Value, json};
use std::io::{self, IsTerminal, Write};
use std::sync::{atomic::Ordering, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MODES: [&str; 5] = ["1on1", "2on2", "4on4", "aim", "4on4x"];
const CONTINENTS: [&str; 4] = ["eu", "na", "oce", "sa"];
const SITE: &str = "https://qwleague.com";
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn txt(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

const LADDER_ROWS: usize = 50;
const RECENT_ROWS: usize = 30;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Queue,
    Live,
    // The last field is the offset of the first loaded row.
    Ladder(usize, usize, usize),
    Recent(usize),
    Match,
    Ping,
}
impl Page {
    fn path(self) -> String {
        match self {
            Self::Queue => "/queue/stats".into(),
            Self::Live => "/active-games".into(),
            Self::Ladder(m, c, offset) => format!(
                "/leaderboard?mode={}&region={}&limit={LADDER_ROWS}&offset={offset}",
                MODES[m], CONTINENTS[c]
            ),
            Self::Recent(offset) => format!("/matches?limit={RECENT_ROWS}&offset={offset}"),
            _ => unreachable!(),
        }
    }
    /// Offset and page size for lists the server returns in pages.
    fn paging(self) -> Option<(usize, usize)> {
        match self {
            Self::Ladder(_, _, offset) => Some((offset, LADDER_ROWS)),
            Self::Recent(offset) => Some((offset, RECENT_ROWS)),
            _ => None,
        }
    }
    fn at(self, offset: usize) -> Self {
        match self {
            Self::Ladder(m, c, _) => Self::Ladder(m, c, offset),
            Self::Recent(_) => Self::Recent(offset),
            other => other,
        }
    }
}

/// Requests the client repeats by itself.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Poll {
    Restore,
    Page(Page),
    Heartbeat,
    Report,
}
impl Poll {
    fn of(request: &Request) -> Option<Self> {
        match request {
            Request::Restore => Some(Self::Restore),
            Request::Page(page) => Some(Self::Page(*page)),
            Request::Heartbeat(_) => Some(Self::Heartbeat),
            Request::Report(_) => Some(Self::Report),
            _ => None,
        }
    }
}

enum Dialog {
    Help,
    Discord(discord::SignIn),
    Login {
        name: String,
        password: String,
        second: bool,
    },
    Confirm(&'static str, Request),
}
struct App {
    base: String,
    page: Page,
    data: Value,
    stats: Value,
    next_stats: Instant,
    marks: Search,
    queue_cursor: usize,
    queued_since: Option<Instant>,
    cursor: usize,
    user: Value,
    beat: Value,
    session: Value,
    report: Option<Value>,
    report_retried: bool,
    wheel: Option<Wheel>,
    cue: Option<Cue>,
    pings: Vec<Value>,
    dialog: Option<Dialog>,
    status: String,
    error: String,
    // A failed poll. Its message goes away when the same poll works again.
    poll_error: Option<(Poll, String)>,
    // Set while a saved login could not be checked because of an outage.
    next_restore: Option<Instant>,
    // Server time in Unix seconds and when it was received.
    clock: Option<(f64, Instant)>,
    next_page: Instant,
    next_beat: Instant,
    pending: Option<Request>,
}
impl App {
    fn new(base: String) -> Self {
        Self {
            base,
            page: Page::Queue,
            data: Value::Null,
            stats: Value::Null,
            next_stats: Instant::now(),
            marks: Search::default(),
            queue_cursor: 0,
            queued_since: None,
            cursor: 0,
            user: Value::Null,
            beat: Value::Null,
            session: Value::Null,
            report: None,
            report_retried: false,
            wheel: None,
            cue: None,
            pings: vec![],
            dialog: None,
            status: String::new(),
            error: String::new(),
            poll_error: None,
            next_restore: None,
            clock: None,
            next_page: Instant::now(),
            next_beat: Instant::now(),
            pending: None,
        }
    }
    fn count(&self) -> usize {
        match self.page {
            Page::Queue => QUEUES,
            Page::Ping => self.pings.len(),
            Page::Match => rows(&self.session["pool"]).len(),
            _ => rows(&self.data["items"]).len(),
        }
    }
    fn offset(&self) -> usize {
        self.page.paging().map_or(0, |(offset, _)| offset)
    }
    /// Rows in the whole list, including pages that are not loaded.
    fn total(&self) -> usize {
        let loaded = self.offset() + self.count();
        match self.page.paging() {
            Some(_) => self.data["total"].as_u64().map_or(loaded, |n| n as usize),
            None => loaded,
        }
    }
    /// Select a row by its position in the whole list, loading its page if needed.
    fn select(&mut self, row: usize) {
        let row = row.min(self.total().saturating_sub(1));
        let Some((offset, size)) = self.page.paging() else {
            self.cursor = row;
            return;
        };
        if self.data.is_null() {
            return;
        }
        let start = row / size * size;
        if start != offset {
            self.show(self.page.at(start));
        }
        self.cursor = row - start;
    }
    fn clamp_cursor(&mut self) {
        // While a page loads, keep the row it was opened for.
        if self.page.paging().is_none() || !self.data.is_null() {
            self.cursor = self.cursor.min(self.count().saturating_sub(1));
        }
    }
    fn show(&mut self, page: Page) {
        if self.page == Page::Match && !self.in_match() {
            self.cue = Some(Cue::Stop);
        }
        if self.page == Page::Queue {
            self.queue_cursor = self.cursor;
        }
        self.cursor = if page == Page::Queue {
            self.next_stats = Instant::now();
            let current = Search::from_beat(&self.beat);
            if self.waiting() {
                (0..QUEUES)
                    .find(|&i| current.contains(i))
                    .unwrap_or(self.queue_cursor)
            } else if let Page::Ladder(mode, ..) = self.page
                && self.marks.empty()
            {
                mode
            } else {
                self.queue_cursor
            }
        } else {
            0
        };
        self.data = Value::Null;
        if page != Page::Match {
            self.wheel = None;
        }
        self.page = page;
        self.next_page = Instant::now();
        self.clear_messages();
    }
    fn login(&mut self) {
        self.dialog = Some(Dialog::Login {
            name: String::new(),
            password: String::new(),
            second: false,
        });
    }
    fn signed_in(&self) -> bool {
        self.user["username"].is_string()
    }
    fn waiting(&self) -> bool {
        self.beat["status"] == "waiting"
    }
    fn stage(&self) -> &str {
        txt(&self.session["status"])
    }
    fn report_id(&self) -> Option<u64> {
        if self.stage() == "finished" {
            self.session["recorded_match_id"].as_u64()
        } else {
            None
        }
    }
    fn in_match(&self) -> bool {
        !self.session.is_null() && !ended(&self.session)
    }
    fn paused(&self) -> bool {
        self.stats["matchmaking_enabled"] == false && self.user["is_admin"] != true
    }
    fn home(&self) -> &str {
        self.user["pref_continent"].as_str().unwrap_or("eu")
    }
    /// Deadlines are in server time, and the local clock may be wrong.
    fn server_time(&self) -> u64 {
        match self.clock {
            Some((now, at)) => (now + at.elapsed().as_secs_f64()) as u64,
            None => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        }
    }
    fn clear_messages(&mut self) {
        self.status.clear();
        self.error.clear();
        self.poll_error = None;
    }
    fn elapsed(&self) -> String {
        let secs = self
            .queued_since
            .map(|start| start.elapsed().as_secs())
            .unwrap_or_default();
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
    fn action(&mut self, req: Request) {
        self.clear_messages();
        if matches!(req, Request::Session(_, "ready" | "decline", _)) {
            self.cue = Some(Cue::Stop);
        }
        self.pending = Some(req);
    }
    fn key(&mut self, key: KeyEvent, busy: bool) -> bool {
        // Windows reports AltGr as Ctrl+Alt alongside the translated character.
        // Leave those events to text input, including @ on Swedish keyboards.
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL)
            && !key.modifiers.contains(KeyModifiers::ALT);
        let k = key.code;
        if (ctrl && matches!(k, K::Char('c' | 'C'))) || k == K::F(10) {
            return false;
        }
        if k == K::Esc && self.dialog.is_some() {
            self.dialog = None;
            return true;
        }
        if let Some(dialog) = self.dialog.as_mut() {
            match dialog {
                Dialog::Help => self.dialog = None,
                Dialog::Discord(_) => {}
                Dialog::Login { .. } if !busy && (k == K::F(3) || (ctrl && k == K::Char('d'))) => {
                    self.dialog = match discord::SignIn::start(&self.base) {
                        Ok(flow) => Some(Dialog::Discord(flow)),
                        Err(message) => {
                            self.error = message;
                            None
                        }
                    };
                }
                Dialog::Confirm(_, _) => {
                    if matches!(k, K::Char('y' | 'Y')) {
                        // While busy, keep the question open for another try.
                        if !busy && let Some(Dialog::Confirm(_, req)) = self.dialog.take() {
                            self.action(req);
                        }
                    } else {
                        self.dialog = None;
                    }
                }
                Dialog::Login {
                    name,
                    password,
                    second,
                } => {
                    let field = if *second { &mut *password } else { &mut *name };
                    match k {
                        K::Char('u') if ctrl => field.clear(),
                        K::Char(ch) if !ctrl && !ch.is_control() && field.len() < 512 => {
                            field.push(ch)
                        }
                        K::Backspace => {
                            field.pop();
                        }
                        K::Tab | K::BackTab => *second = !*second,
                        K::Enter if !*second => *second = true,
                        K::Enter if !name.trim().is_empty() && !password.is_empty() && !busy => {
                            let req =
                                Request::Login(name.trim().to_owned(), std::mem::take(password));
                            self.dialog = None;
                            self.action(req);
                        }
                        _ => {}
                    }
                }
            }
            return true;
        }
        let k = match k {
            K::Char(ch @ '1'..='9') => K::F(ch as u8 - b'0'),
            K::Char(ch) => K::Char(ch.to_ascii_lowercase()),
            other => other,
        };
        let row = self.offset() + self.cursor;
        match k {
            K::Char('q') => return false,
            K::F(1) | K::Char('?') => self.dialog = Some(Dialog::Help),
            K::F(2) if !busy => {
                if self.signed_in() {
                    self.dialog = Some(Dialog::Confirm(
                        "Sign out and stop your local search?",
                        Request::Logout,
                    ));
                } else {
                    self.login();
                }
            }
            K::F(3) => self.show(Page::Queue),
            K::Esc if self.page != Page::Queue => self.show(Page::Queue),
            K::F(4) if !busy => {
                if self.signed_in() {
                    self.show(Page::Live)
                } else {
                    self.login()
                }
            }
            K::F(5) => {
                let c = CONTINENTS
                    .iter()
                    .position(|v| self.user["pref_continent"] == *v)
                    .unwrap_or(0);
                let m = if self.page == Page::Queue {
                    self.cursor % MODES.len()
                } else {
                    0
                };
                self.show(Page::Ladder(m, c, 0));
            }
            K::F(6) => self.show(Page::Recent(0)),
            K::F(7) => {
                self.show(Page::Match);
                self.next_beat = Instant::now();
            }
            K::F(8) if !busy => {
                if self.signed_in() {
                    self.show(Page::Ping);
                    if !self.waiting() && !self.in_match() {
                        self.action(Request::Ping);
                    }
                } else {
                    self.login();
                }
            }
            K::F(9) | K::Char('r') => {
                if self.page == Page::Match && self.stage() == "finished" {
                    self.report = None;
                    self.report_retried = false;
                }
                self.next_stats = Instant::now();
                self.next_page = Instant::now();
                self.next_beat = Instant::now();
                self.next_restore = self.next_restore.map(|_| Instant::now());
                self.clear_messages();
            }
            K::Down | K::Char('j') => self.select(row + 1),
            K::Up | K::Char('k') => self.select(row.saturating_sub(1)),
            K::Home => self.select(0),
            K::End => self.select(usize::MAX),
            K::PageDown => self.select(row + 10),
            K::PageUp => self.select(row.saturating_sub(10)),
            K::Left | K::Right | K::Tab => {
                if let Page::Ladder(m, c, _) = self.page {
                    let step = if k == K::Left { MODES.len() - 1 } else { 1 };
                    self.show(if k == K::Tab {
                        Page::Ladder(m, (c + 1) % CONTINENTS.len(), 0)
                    } else {
                        Page::Ladder((m + step) % MODES.len(), c, 0)
                    });
                }
            }
            K::Char('t') if self.page == Page::Match && !self.in_match() => {
                self.cue = Some(Cue::Play);
                self.clear_messages();
            }
            K::Char('s') if self.page == Page::Match && !self.in_match() => {
                self.wheel = Some(Wheel::preview());
                self.clear_messages();
            }
            K::Char(' ') if self.wheel.is_some() => self.wheel = None,
            K::Char('o') if self.page == Page::Match && self.report_id().is_some() => {
                self.error.clear();
                if let Some(id) = self.report_id()
                    && !discord::open_url(&format!("{}/matchreport/{id}", self.base))
                {
                    self.error = "Could not open match report".into();
                }
            }
            K::Char('v') if self.page == Page::Match && !ctrl => {
                self.clear_messages();
                match discord::open_voice(&self.session) {
                    Ok(()) => self.status = "Opening team voice in Discord...".into(),
                    Err(message) => self.error = message.into(),
                }
            }
            K::Char('c') => {
                self.clear_messages();
                let command = match self.page {
                    Page::Match => clipboard::connect(&self.session),
                    Page::Live => clipboard::qtv(&self.data["items"][self.cursor]),
                    _ => None,
                };
                match command {
                    Some(cmd) if clipboard::copy(&cmd) => {
                        self.status = if self.page == Page::Match {
                            "Private connect copied. Paste into the ezQuake console."
                        } else {
                            "QTV command copied. Paste into the ezQuake console."
                        }
                        .into()
                    }
                    Some(_) => {
                        self.error =
                            "Clipboard unavailable. Install wl-copy or xclip on Linux.".into()
                    }
                    None => self.error = "No connect command available".into(),
                }
            }
            K::Char('x') if !busy && self.waiting() => {
                self.dialog = Some(Dialog::Confirm(
                    "Cancel the current account search?",
                    Request::Leave,
                ));
            }
            K::Enter if matches!(self.page, Page::Ladder(..)) => self.show(Page::Queue),
            K::Char(' ')
                if self.page == Page::Queue && !self.waiting() && !self.in_match() && !busy =>
            {
                self.marks.toggle(self.cursor);
            }
            K::Esc if self.page == Page::Queue && !self.marks.empty() && !self.waiting() => {
                self.marks = Search::default()
            }
            K::Enter if !busy && self.page == Page::Queue => {
                if !self.signed_in() {
                    self.login();
                } else if self.waiting() || self.in_match() {
                    self.show(Page::Match);
                } else if self.paused() {
                    self.error = "Matchmaking is paused".into();
                } else {
                    self.action(Request::Join(self.marks.selected(self.cursor)));
                }
            }
            _ if self.page == Page::Match && !busy => self.match_key(k),
            _ => {}
        }
        self.clamp_cursor();
        true
    }
    fn match_key(&mut self, k: K) {
        let Some(id) = self.session["id"].as_u64() else {
            return;
        };
        match (self.stage(), k) {
            ("ready_check", K::Enter) => self.action(Request::Session(id, "ready", json!({}))),
            ("ready_check", K::Char('d')) => {
                self.dialog = Some(Dialog::Confirm(
                    "Decline this match? A penalty may apply.",
                    Request::Session(id, "decline", json!({})),
                ))
            }
            ("banning", K::Char('p' | 'b')) => {
                let map = &self.session["pool"][self.cursor];
                if map.is_string()
                    && self.session["tournament_fixture_id"].is_null()
                    && self.session["prac_id"].is_null()
                {
                    self.action(Request::Session(
                        id,
                        "vote",
                        json!({"map":map,"kind":if k==K::Char('p'){"pick"}else{"ban"}}),
                    ));
                }
            }
            ("finished" | "aborted", K::Enter) => self.action(Request::Leave),
            _ => {}
        }
    }

    fn accepted(&self, s: &Value) -> bool {
        let me = s["my_user_id"]
            .as_u64()
            .or_else(|| self.user["id"].as_u64());
        rows(&s["players"]).iter().any(|p| {
            me.is_some() && p["user_id"].as_u64() == me && (p["ready"] == 1 || p["ready"] == true)
        })
    }

    fn set_session(&mut self, s: Value) {
        if self.session["id"] != s["id"]
            || self.session["recorded_match_id"] != s["recorded_match_id"]
            || s["status"] != "finished"
        {
            self.report = None;
            self.report_retried = false;
        }
        let needs_ready = s["status"] == "ready_check" && !self.accepted(&s);
        if self.stage() == "ready_check" && !needs_ready {
            self.cue = Some(Cue::Stop);
        }
        if s["id"] != self.session["id"] || s["status"] != self.session["status"] {
            let same = s["id"] == self.session["id"];
            if !same || !matches!(txt(&s["status"]), "spawning" | "active") {
                self.wheel = None;
            } else if self.stage() == "banning" {
                self.wheel = Wheel::from_vote(&self.session, &s);
            }
            // On restore a completed result stays available via F7 without
            // stealing focus. Show the result when a live match actually ends.
            if ended(&s) && !self.in_match() {
                self.session = s;
                return;
            }
            self.dialog = None;
            if !s.is_null() {
                self.show(Page::Match);
                self.cue = Some(if needs_ready { Cue::Play } else { Cue::Stop });
            } else if self.page == Page::Match {
                self.show(Page::Queue);
            }
        }
        self.session = s;
    }
    /// Apply the final reply to a request.
    fn finish(&mut self, poll: Option<Poll>, result: Result<Update, String>, expired: bool) {
        if expired {
            self.update(Update::LoggedOut);
        }
        match result {
            Ok(update) => {
                if poll.is_some() && self.poll_error.as_ref().map(|(p, _)| *p) == poll {
                    self.poll_error = None;
                }
                self.update(update);
            }
            Err(message) => match poll {
                Some(poll) if !expired => {
                    let retry = Instant::now() + Duration::from_secs(5);
                    match poll {
                        Poll::Restore => self.next_restore = Some(retry),
                        Poll::Page(page) if page == self.page => self.next_page = retry,
                        // The user has already left this page.
                        Poll::Page(page) if page != Page::Queue => return,
                        _ => {}
                    }
                    self.poll_error = Some((poll, message));
                }
                _ => self.error = message,
            },
        }
    }
    fn update(&mut self, update: Update) {
        match update {
            Update::Data(Page::Queue, data) => self.stats = data,
            Update::Data(page, data) if self.page == page => {
                let key = |v: &Value| [v["id"].clone(), v["username"].clone()];
                let selected = key(&self.data["items"][self.cursor]);
                self.data = data;
                // Follow the selected game or player when a refresh moves it.
                if selected.iter().any(|v| !v.is_null())
                    && let Some(i) = rows(&self.data["items"])
                        .iter()
                        .position(|v| key(v) == selected)
                {
                    self.cursor = i;
                }
                if self.count() == 0 && self.offset() > 0 {
                    // The list shrank since this page was opened.
                    self.select(usize::MAX);
                }
            }
            Update::Data(..) => {}
            Update::User(user) => {
                self.user = user;
                self.next_restore = None;
                if matches!(self.dialog, Some(Dialog::Login { .. })) {
                    self.dialog = None;
                }
                self.next_beat = Instant::now();
                self.next_page = Instant::now();
                self.status.clear();
            }
            Update::Guest => self.next_restore = None,
            Update::Warning(message) => self.error = message,
            Update::LoggedOut => {
                *self = Self::new(self.base.clone());
                self.cue = Some(Cue::Stop);
            }
            Update::Report(id, data) => {
                if self.report_id() == Some(id) {
                    self.report = Some(data);
                }
            }
            Update::Left => {
                self.set_session(Value::Null);
                self.update(Update::State(json!({"status":"idle"}), Value::Null));
            }
            Update::State(beat, session) => {
                if let Some(now) = beat["now"].as_f64() {
                    self.clock = Some((now, Instant::now()));
                }
                let waiting = beat["status"] == "waiting";
                if self.waiting() != waiting {
                    self.next_stats = Instant::now();
                    self.next_beat = Instant::now();
                    self.marks = Search::default();
                    self.queued_since = waiting.then(Instant::now);
                }
                if waiting {
                    if let (Some(now), Some(joined)) =
                        (beat["now"].as_f64(), beat["joined_at"].as_f64())
                    {
                        let elapsed = Duration::from_secs((now - joined).max(0.) as u64);
                        self.queued_since = Instant::now().checked_sub(elapsed);
                    }
                    let active = Search::from_beat(&beat);
                    if !self.waiting() && self.page == Page::Queue {
                        self.cursor = (0..QUEUES)
                            .find(|&i| active.contains(i))
                            .unwrap_or(self.cursor);
                    }
                }
                self.beat = beat;
                if self.stage() == "finished"
                    && !self.report_retried
                    && self.report.as_ref().is_some_and(Value::is_null)
                {
                    self.report_retried = true;
                    self.report = None;
                }
                if !(self.stage() == "finished"
                    && self.beat["status"] == "idle"
                    && session.is_null())
                {
                    self.set_session(session);
                }
            }
            Update::Session(session) => {
                self.set_session(session);
                self.next_beat = Instant::now();
            }
            Update::Pings(v) => {
                self.pings = rows(&v["results"])
                    .iter()
                    .chain(rows(&v["proxies"]))
                    .cloned()
                    .collect();
                if !self.pings.iter().any(|r| r["median_ms"].is_number()) {
                    self.error = "No usable UDP replies. Previous server measurements kept.".into();
                }
            }
        }
        self.clamp_cursor();
    }
    fn feed(&self) -> bool {
        !matches!(self.page, Page::Queue | Page::Match | Page::Ping)
            && (self.page != Page::Live || self.signed_in())
    }
    fn request(&mut self) -> Option<Request> {
        let now = Instant::now();
        if let Some(req) = self.pending.take() {
            return Some(req);
        }
        // Wait while a sign-in form is open, so a retry never interrupts it.
        if self.dialog.is_none() && self.next_restore.is_some_and(|at| now >= at) {
            self.next_restore = None;
            return Some(Request::Restore);
        }
        if self.signed_in() && now >= self.next_beat {
            self.next_beat = now
                + Duration::from_secs(if self.waiting() || self.in_match() {
                    3
                } else {
                    10
                });
            let active = if self.stage() == "active" {
                self.session["id"].as_u64()
            } else {
                None
            };
            return Some(Request::Heartbeat(active));
        }
        if self.page == Page::Match
            && self.report.is_none()
            && let Some(id) = self.report_id()
        {
            return Some(Request::Report(id));
        }
        if now >= self.next_stats {
            self.next_stats = now
                + Duration::from_secs(if self.waiting() || self.page == Page::Queue {
                    5
                } else {
                    15
                });
            return Some(Request::Page(Page::Queue));
        }
        if self.feed() && now >= self.next_page {
            self.next_page = now
                + Duration::from_secs(match self.page {
                    Page::Live => 5,
                    _ => 60,
                });
            return Some(Request::Page(self.page));
        }
        None
    }
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let base = match args.as_slice() {
        [] => SITE.to_owned(),
        [flag, port] if flag == "--local" && port.parse::<u16>().is_ok() => {
            format!("http://127.0.0.1:{port}")
        }
        [flag] if flag == "--dev" => "https://dev.qwleague.com".into(),
        _ => {
            println!(
                "QWL Commander {}  |  qwl [--dev | --local PORT]\nF1 help   F2 sign in   Ctrl+C quit",
                env!("CARGO_PKG_VERSION")
            );
            return Ok(());
        }
    };
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(io::Error::other("Run qwl in a terminal"));
    }
    quit::watch();
    let mut api = Api::new(&base);
    let closing = api.closing.clone();
    let (send, requests) = mpsc::channel();
    let (replies, recv) = mpsc::channel();
    let (done, cleanup) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(request) = requests.recv() {
            if api.closing.load(Ordering::Relaxed) {
                break;
            }
            let signed_in = api.signed_in();
            let result = api.run(request, |upd| {
                let _ = replies.send((Ok(upd), false, false));
            });
            if replies
                .send((result, true, signed_in && !api.signed_in()))
                .is_err()
            {
                break;
            }
        }
        let _ = done.send(api.stop_search());
    });
    let result = run(App::new(base), &send, recv);
    closing.store(true, Ordering::Relaxed);
    drop(send);
    match cleanup.recv_timeout(Duration::from_secs(2)) {
        Ok(Ok(())) => {}
        _ => {
            // The terminal may be gone, which would make eprintln! panic.
            let _ = writeln!(
                io::stderr(),
                "Could not confirm cleanup. Check any active search in QWLeague."
            );
        }
    }
    result
}

type Reply = (Result<Update, String>, bool, bool);
fn run(mut app: App, send: &mpsc::Sender<Request>, recv: mpsc::Receiver<Reply>) -> io::Result<()> {
    let mut screen = ui::Screen::open()?;
    let mut player = None;
    app.pending = Some(Request::Restore);
    let mut in_flight = false;
    let mut dirty = true;
    let mut busy = "";
    let mut poll = None;
    let mut restoring = false;
    while !quit::requested() {
        while let Ok((result, finished, expired)) = recv.try_recv() {
            dirty = true;
            if finished {
                app.finish(poll.take(), result, expired);
                in_flight = false;
                busy = "";
            } else if let Ok(update) = result {
                app.update(update);
            }
        }
        if let Some(Dialog::Discord(flow)) = &mut app.dialog
            && let Some(result) = flow.poll()
        {
            app.dialog = None;
            dirty = true;
            match result {
                Ok((code, verifier)) => app.action(Request::Exchange(code, verifier)),
                Err(message) => app.error = message,
            }
        }
        let mut silent = false;
        if let Some(cue) = app.cue.take() {
            drop(player.take());
            if cue == Cue::Play {
                player = sound::play();
                silent = player.is_none();
            }
        }
        match player.as_mut().map(sound::Playback::outcome) {
            Some(Outcome::Failed) => {
                player = None;
                silent = true;
            }
            Some(Outcome::Done) => player = None,
            _ => {}
        }
        if silent {
            dirty = true;
            print!("\x07");
            if !app.in_match() {
                app.error = "Unable to play alert. Check your local MP3 player".into();
            }
        }
        if !in_flight && let Some(request) = app.request() {
            busy = match &request {
                Request::Page(_) | Request::Heartbeat(_) | Request::Report(_) => "",
                Request::Ping => "Measuring UDP round trips...",
                Request::Join(..) => "Checking ping and joining queue...",
                // Later attempts run in the background.
                Request::Restore if restoring => "",
                Request::Restore => {
                    restoring = true;
                    "Checking saved session..."
                }
                Request::Login(..) | Request::Exchange(..) => "Signing in...",
                _ => "Updating...",
            };
            poll = Poll::of(&request);
            send.send(request)
                .map_err(|_| io::Error::other("Network worker stopped"))?;
            in_flight = true;
        }
        let countdown = app.waiting() || matches!(app.stage(), "ready_check" | "banning");
        if app.wheel.as_ref().is_some_and(Wheel::finished) {
            app.wheel = None;
            dirty = true;
        }
        if dirty || countdown || app.wheel.is_some() {
            screen.draw(&app, busy)?;
            dirty = false;
        }
        let mut wake = app.next_stats;
        if app.feed() {
            wake = wake.min(app.next_page);
        }
        if app.signed_in() {
            wake = wake.min(app.next_beat);
        }
        if app.dialog.is_none()
            && let Some(at) = app.next_restore
        {
            wake = wake.min(at);
        }
        let mut wait = wake.saturating_duration_since(Instant::now());
        if in_flight || matches!(app.dialog, Some(Dialog::Discord(_))) {
            wait = Duration::from_millis(60);
        }
        if countdown || (cfg!(unix) && player.is_some()) {
            wait = wait.min(Duration::from_secs(1));
        }
        if app.wheel.is_some() {
            wait = wait.min(wheel::FRAME);
        }
        if !event::poll(wait)? {
            continue;
        }
        dirty = true;
        match event::read()? {
            Event::Key(k) if k.kind == KeyEventKind::Press => {
                if !app.key(k, !busy.is_empty() || app.pending.is_some()) {
                    return Ok(());
                }
            }
            Event::Paste(text) => {
                if let Some(Dialog::Login {
                    name,
                    password,
                    second,
                }) = &mut app.dialog
                {
                    let field = if *second { password } else { name };
                    for c in text.chars().filter(|c| !c.is_control()) {
                        if field.len() >= 512 {
                            break;
                        }
                        field.push(c);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn press(app: &mut App, key: K) {
        assert!(app.key(KeyEvent::new(key, KeyModifiers::NONE), false));
    }
    #[test]
    fn altgr_types_in_both_login_fields_and_ctrl_u_still_clears() {
        let mut a = App::new(SITE.into());
        press(&mut a, K::F(2));
        let altgr = KeyModifiers::CONTROL | KeyModifiers::ALT;
        press(&mut a, K::Char('a'));
        assert!(a.key(KeyEvent::new(K::Char('@'), altgr), false));
        for c in "b.se".chars() {
            press(&mut a, K::Char(c));
        }
        press(&mut a, K::Enter);
        press(&mut a, K::Char('x'));
        assert!(a.key(KeyEvent::new(K::Char('u'), KeyModifiers::CONTROL), false));
        for c in "@€cu".chars() {
            assert!(a.key(KeyEvent::new(K::Char(c), altgr), false));
        }
        press(&mut a, K::Enter);
        assert!(
            matches!(a.request(),Some(Request::Login(name,password)) if name=="a@b.se" && password=="@€cu")
        );
    }

    #[test]
    fn spin_once_after_voting_and_never_on_reconnect() {
        let mut a = App::new(SITE.into());
        let vote = json!({"id":4,"status":"banning","pool":["dm3","dm2"]});
        let spawning = json!({"id":4,"status":"spawning","chosen_map":"dm3"});
        let active = json!({"id":4,"status":"active","chosen_map":"dm3"});
        a.set_session(active.clone());
        assert!(a.wheel.is_none());
        a.set_session(vote.clone());
        a.set_session(spawning.clone());
        assert!(!a.wheel.as_ref().unwrap().preview);
        press(&mut a, K::Char(' '));
        a.set_session(active.clone());
        assert!(a.wheel.is_none());
        a.set_session(vote.clone());
        a.set_session(spawning);
        a.set_session(active.clone());
        assert!(a.wheel.is_some());
        a.set_session(vote);
        assert!(a.wheel.is_none());
        a.set_session(active);
        assert!(a.wheel.is_some());
        press(&mut a, K::F(3));
        assert!(a.wheel.is_none());
    }
    #[test]
    fn preview_is_local_and_yields_to_ready_checks() {
        let mut a = App::new(SITE.into());
        press(&mut a, K::F(7));
        press(&mut a, K::Char('s'));
        assert!(a.wheel.as_ref().unwrap().preview && a.pending.is_none());
        a.set_session(json!({"id":8,"status":"ready_check"}));
        assert!(a.wheel.is_none());
        press(&mut a, K::Char('s'));
        assert!(a.wheel.is_none());
    }
    #[test]
    fn sound_only_once_per_unanswered_ready_check() {
        let mut a = App::new(SITE.into());
        a.user = json!({"id":9, "username":"test"});
        let mut game = json!({"id":42, "status":"ready_check","my_user_id":9,
            "players":[{"user_id":7,"ready":1},{"user_id":9,"ready":0}]});
        a.set_session(game.clone());
        assert_eq!(a.cue.take(), Some(Cue::Play));
        a.set_session(game.clone());
        press(&mut a, K::F(7));
        assert_eq!(a.cue.take(), None);
        press(&mut a, K::Enter);
        assert_eq!(a.cue.take(), Some(Cue::Stop));
        game["players"][1]["ready"] = true.into();
        game.as_object_mut().unwrap().remove("my_user_id");
        a.set_session(game.clone());
        assert!(a.accepted(&game));
        assert_eq!(a.cue.take(), Some(Cue::Stop));
        let mut restored = App::new(SITE.into());
        restored.user = a.user.clone();
        restored.set_session(game.clone());
        assert_ne!(restored.cue.take(), Some(Cue::Play));
        game["players"][1]["ready"] = 0.into();
        game["id"] = 43.into();
        restored.set_session(game.clone());
        assert_eq!(restored.cue.take(), Some(Cue::Play));
        game["status"] = "aborted".into();
        restored.set_session(game);
        assert_eq!(restored.cue.take(), Some(Cue::Stop));
    }

    #[test]
    fn test_sound_does_not_queue_and_stops_on_escape() {
        let mut a = App::new(SITE.into());
        press(&mut a, K::F(7));
        press(&mut a, K::Char('t'));
        assert_eq!(a.cue.take(), Some(Cue::Play));
        assert!(a.pending.is_none());
        press(&mut a, K::Esc);
        assert_eq!(a.cue.take(), Some(Cue::Stop));
    }

    #[test]
    fn guest_and_ctrl_c_never_join() {
        let mut a = App::new(SITE.into());
        press(&mut a, K::Enter);
        assert!(matches!(a.dialog, Some(Dialog::Login { .. })));
        assert!(!a.key(KeyEvent::new(K::Char('c'), KeyModifiers::CONTROL), false));
        assert!(a.pending.is_none());
    }
    #[test]
    fn old_result_never_blocks_another_search() {
        for status in ["finished", "aborted"] {
            let mut a = App::new(SITE.into());
            a.update(Update::User(json!({"username":"player"})));
            a.update(Update::State(
                json!({"status":"matched","session_id":11}),
                json!({"id":11,"status":status}),
            ));
            assert!(a.page == Page::Queue && !a.in_match());
            a.show(Page::Ladder(2, 0, 0));
            press(&mut a, K::Enter);
            assert!(a.page == Page::Queue && a.cursor == 2 && a.pending.is_none());
            press(&mut a, K::Enter);
            assert!(matches!(a.request(),Some(Request::Join(s)) if s.ranked==["4on4"]));
        }
    }

    #[test]
    fn search_and_ready_are_separate_actions() {
        let mut a = App::new(SITE.into());
        a.update(Update::User(json!({"username":"player"})));
        press(&mut a, K::End);
        press(&mut a, K::Enter);
        assert!(matches!(a.request(), Some(Request::Join(s)) if s.quick==["4on4"]));
        a.update(Update::State(json!({"status":"waiting"}), Value::Null));
        assert!(matches!(a.request(), Some(Request::Heartbeat(None))));
        press(&mut a, K::Char('x'));
        press(&mut a, K::Esc);
        assert!(a.pending.is_none());
        a.update(Update::State(
            json!({"status":"matched"}),
            json!({"id":42,"status":"ready_check"}),
        ));
        assert!(a.page == Page::Match);
        assert!(a.pending.is_none());
        press(&mut a, K::Enter);
        assert!(matches!(
            a.request(),
            Some(Request::Session(42, "ready", _))
        ));
        a.update(Update::Session(
            json!({"id":42,"status":"banning","pool":["dm2","dm4"]}),
        ));
        press(&mut a, K::Down);
        press(&mut a, K::Char('p'));
        assert!(
            matches!(a.request(),Some(Request::Session(42,"vote",v)) if v==json!({"map":"dm4","kind":"pick"}))
        );
    }

    #[test]
    fn long_lists_page_through_every_row() {
        fn load(a: &mut App, total: usize) {
            let page = a.page;
            let (offset, size) = page.paging().unwrap();
            let items: Vec<_> = (offset..total.min(offset + size))
                .map(|id| json!({ "id": id }))
                .collect();
            a.update(Update::Data(page, json!({"items":items,"total":total})));
        }
        let mut a = App::new(SITE.into());
        press(&mut a, K::F(6));
        assert_eq!(a.page.path(), "/matches?limit=30&offset=0");
        press(&mut a, K::Down);
        assert_eq!(a.cursor, 0);
        load(&mut a, 65);
        for _ in 0..29 {
            press(&mut a, K::Down);
        }
        assert!(a.page == Page::Recent(0) && a.cursor == 29);
        press(&mut a, K::Down);
        assert!(a.page == Page::Recent(30) && a.cursor == 0 && a.data.is_null());
        load(&mut a, 65);
        press(&mut a, K::PageUp);
        assert!(a.page == Page::Recent(0) && a.cursor == 20);
        // An unrelated update or a late reply must not move the selection.
        a.update(Update::Data(Page::Queue, json!({})));
        a.update(Update::Data(Page::Recent(30), json!({"items":[]})));
        assert!(a.cursor == 20 && a.data.is_null());
        load(&mut a, 65);
        press(&mut a, K::End);
        assert!(a.page == Page::Recent(60) && a.cursor == 4);
        load(&mut a, 65);
        press(&mut a, K::Down);
        assert!(a.page == Page::Recent(60) && a.cursor == 4);
        load(&mut a, 60);
        assert!(a.page == Page::Recent(30) && a.cursor == 29);
        load(&mut a, 60);
        press(&mut a, K::Home);
        assert!(a.page == Page::Recent(0) && a.cursor == 0);

        a.show(Page::Ladder(2, 0, 50));
        assert!(a.page.path().ends_with("&limit=50&offset=50"));
        press(&mut a, K::Right);
        assert!(a.page == Page::Ladder(3, 0, 0));
    }

    #[test]
    fn selection_follows_the_game_when_the_list_moves() {
        let mut a = App::new(SITE.into());
        a.user = json!({"username":"x"});
        a.show(Page::Live);
        let load = |a: &mut App, ids: &[u64]| {
            let items: Vec<_> = ids.iter().map(|id| json!({ "id": id })).collect();
            a.update(Update::Data(Page::Live, json!({ "items": items })));
        };
        load(&mut a, &[1, 2, 3]);
        press(&mut a, K::Down);
        load(&mut a, &[2, 3]);
        assert_eq!(a.cursor, 0);
        load(&mut a, &[4, 5, 2]);
        assert_eq!(a.cursor, 2);
        load(&mut a, &[4, 5]);
        assert_eq!(a.cursor, 1);
        a.show(Page::Ladder(2, 0, 0));
        let ladder = |names: [&str; 2]| json!({"items":names.map(|n| json!({"username":n}))});
        a.update(Update::Data(a.page, ladder(["a", "b"])));
        a.update(Update::Data(a.page, ladder(["b", "a"])));
        assert_eq!(a.cursor, 1);
    }

    #[test]
    fn confirm_accepts_capital_y_and_survives_busy() {
        for key in ['y', 'Y'] {
            let mut a = App::new(SITE.into());
            a.dialog = Some(Dialog::Confirm("?", Request::Leave));
            a.key(KeyEvent::new(K::Char(key), KeyModifiers::NONE), true);
            assert!(a.pending.is_none() && a.dialog.is_some());
            press(&mut a, K::Char(key));
            assert!(matches!(a.pending, Some(Request::Leave)) && a.dialog.is_none());
        }
    }

    #[test]
    fn poll_errors_clear_when_that_poll_recovers() {
        let fail = || Err("down".to_string());
        let mut a = App::new(SITE.into());
        a.show(Page::Recent(0));
        let page = Some(Poll::Page(a.page));
        let stats = Some(Poll::Page(Page::Queue));
        a.finish(page, fail(), false);
        assert!(a.poll_error.is_some());
        assert!(a.next_page <= Instant::now() + Duration::from_secs(5));
        a.finish(stats, Ok(Update::Data(Page::Queue, json!({}))), false);
        assert!(a.poll_error.is_some());
        a.finish(page, Ok(Update::Data(a.page, json!({"items":[]}))), false);
        assert!(a.poll_error.is_none());
        // A late failure for a page the user has left is irrelevant.
        a.show(Page::Queue);
        a.finish(page, fail(), false);
        assert!(a.poll_error.is_none());
        // Errors from user actions and expired logins stay.
        a.finish(None, fail(), false);
        a.finish(stats, Ok(Update::Data(Page::Queue, json!({}))), false);
        assert_eq!(a.error, "down");
        a.finish(Some(Poll::Heartbeat), Err("expired".into()), true);
        assert!(a.error == "expired" && a.poll_error.is_none());
    }

    #[test]
    fn saved_login_is_retried_after_an_outage() {
        let mut a = App::new(SITE.into());
        a.finish(Some(Poll::Restore), Err("down".into()), false);
        assert!(a.next_restore.is_some());
        press(&mut a, K::F(9));
        press(&mut a, K::F(2));
        assert!(!matches!(a.request(), Some(Request::Restore)));
        press(&mut a, K::Esc);
        assert!(matches!(a.request(), Some(Request::Restore)));
        a.finish(
            Some(Poll::Restore),
            Ok(Update::User(json!({"username":"x"}))),
            false,
        );
        assert!(a.signed_in() && a.next_restore.is_none());
    }

    #[test]
    fn deadlines_use_server_time() {
        let mut a = App::new(SITE.into());
        a.update(Update::State(
            json!({"status":"idle","now":1000.5}),
            Value::Null,
        ));
        assert!((1000..1003).contains(&a.server_time()));
    }
}
