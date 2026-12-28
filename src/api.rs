use crate::search::{Search, ended};
use crate::session_store::Store;
use crate::{CONTINENTS, Page, ping, rows};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use ureq::{Agent, Body, http::Response};

pub enum Request {
    Restore,
    Page(Page),
    Login(String, String),
    Exchange(String, String),
    Heartbeat(Option<u64>),
    Report(u64),
    Ping,
    Join(Search),
    Leave,
    Session(u64, &'static str, Value),
    Logout,
}
pub enum Update {
    Guest,
    Warning(String),
    Data(Page, Value),
    User(Value),
    State(Value, Value),
    Session(Value),
    Report(u64, Value),
    Left,
    Pings(Value),
    LoggedOut,
}
type Result<T> = std::result::Result<T, String>;

pub struct Api {
    base: String,
    store: Store,
    agent: Agent,
    session: String,
    csrf: String,
    continent: String,
    last_ping: Option<Instant>,
    own_search: Option<Search>,
    pub closing: Arc<AtomicBool>,
}

impl Api {
    pub fn new(base: &str) -> Self {
        let config = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(6)))
            .user_agent(concat!("QWL-Commander/", env!("CARGO_PKG_VERSION")))
            .build();
        Self {
            store: Store::new(base),
            base: format!("{base}/api"),
            agent: config.into(),
            session: String::new(),
            csrf: String::new(),
            continent: String::new(),
            last_ping: None,
            own_search: None,
            closing: Arc::new(AtomicBool::new(false)),
        }
    }

    fn decode(&mut self, mut response: Response<Body>) -> Result<Value> {
        let status = response.status();
        if status.as_u16() == 401 && self.signed_in() {
            self.clear();
            self.store
                .remove()
                .map_err(|_| "Could not remove expired session")?;
            return Err("Session expired. Press F2 to sign in again.".into());
        }
        if !status.is_success() {
            let error: Value = response.body_mut().read_json().unwrap_or_default();
            return Err(error["detail"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| status.to_string()));
        }
        // Accept only the two first-party cookies for this API origin.
        for value in response.headers().get_all("set-cookie") {
            if let Ok(cookie) = value.to_str()
                && let Some((key, val)) = cookie.split(';').next().unwrap_or("").split_once('=')
            {
                match key {
                    "qwl_session" => self.session = val.to_owned(),
                    "qwl_csrf" => self.csrf = val.to_owned(),
                    _ => {}
                }
            }
        }
        response
            .body_mut()
            .read_json()
            .map_err(|_| "Invalid API response".to_string())
    }

    fn cookie(&self) -> String {
        format!("qwl_session={}; qwl_csrf={}", self.session, self.csrf)
    }
    fn get(&mut self, path: &str) -> Result<Value> {
        let mut req = self.agent.get(format!("{}{path}", self.base));
        if self.signed_in() {
            req = req.header("Cookie", self.cookie());
        }
        self.decode(req.call().map_err(|e| e.to_string())?)
    }
    fn post(&mut self, path: &str, body: Value) -> Result<Value> {
        let mut req = self.agent.post(format!("{}{path}", self.base));
        if self.signed_in() {
            req = req
                .header("Cookie", self.cookie())
                .header("X-CSRF-Token", &self.csrf);
        } else if !matches!(path, "/login" | "/auth/client/exchange") {
            return Err("Sign in first (F2)".into());
        }
        self.decode(req.send_json(body).map_err(|e| e.to_string())?)
    }
    pub fn signed_in(&self) -> bool {
        !self.session.is_empty() && !self.csrf.is_empty()
    }
    fn clear(&mut self) {
        self.session.clear();
        self.csrf.clear();
        self.continent.clear();
        self.own_search = None;
        self.last_ping = None;
    }
    fn heartbeat(&mut self) -> Result<Value> {
        let beat = self.post("/queue/heartbeat", json!({}))?;
        if let Some(own) = &self.own_search
            && (beat["status"] != "waiting" || !own.same(&Search::from_beat(&beat)))
        {
            self.own_search = None;
        }
        Ok(beat)
    }

    fn current_match(&mut self, beat: &Value) -> Result<Value> {
        match beat["session_id"].as_u64() {
            Some(id) => self.get(&format!("/session/{id}")),
            None => Ok(Value::Null),
        }
    }

    fn ping(&mut self) -> Result<Value> {
        if !CONTINENTS.contains(&self.continent.as_str()) {
            return Err("Set your home continent in QWLeague settings first".into());
        }
        let targets = self.get(&format!("/pings/targets?continent={}", self.continent))?;
        let mut result = ping::sweep(&targets)?;
        if self.closing.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let any = ["results", "proxies"].iter().any(|key| {
            rows(&result[*key])
                .iter()
                .any(|v| v["median_ms"].is_number())
        });
        if any {
            self.post("/pings", result.clone())?;
            self.last_ping = Some(Instant::now());
        } else {
            self.last_ping = None;
        }
        for (src, dest) in [("targets", "results"), ("proxies", "proxies")] {
            for (i, t) in rows(&targets[src]).iter().enumerate() {
                result[dest][i]["label"] = t["city"]
                    .as_str()
                    .or(t["label"].as_str())
                    .unwrap_or_default()
                    .into();
                result[dest][i]["host"] = t["host"].clone();
            }
        }
        Ok(result)
    }

    fn identify(&mut self, new_login: bool, notify: impl Fn(Update)) -> Result<Update> {
        let before = self.cookie();
        let user = match self.get("/me") {
            Ok(user) => user,
            Err(error) => {
                // Keep the saved login through temporary outages. A 401 is
                // handled separately in decode and removes the expired entry.
                self.clear();
                return Err(error);
            }
        };
        self.continent = user["pref_continent"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if (new_login || before != self.cookie())
            && self.store.save(&self.session, &self.csrf).is_err()
        {
            notify(Update::Warning(
                "Signed in, but this login could not be saved.".into(),
            ));
        }
        Ok(Update::User(user))
    }

    pub fn run(&mut self, request: Request, notify: impl Fn(Update)) -> Result<Update> {
        use Request::*;
        Ok(match request {
            Page(page) => Update::Data(page, self.get(&page.path())?),
            Restore => {
                let (session, csrf) = match self.store.load() {
                    Ok(Some(saved)) => saved,
                    Ok(None) => return Ok(Update::Guest),
                    Err(_) => {
                        notify(Update::Warning(
                            "Could not read saved login. Press F2 to sign in.".into(),
                        ));
                        return Ok(Update::Guest);
                    }
                };
                self.session = session;
                self.csrf = csrf;
                self.identify(false, notify)?
            }
            Exchange(code, verifier) => {
                self.post(
                    "/auth/client/exchange",
                    json!({"code":code,"verifier":verifier}),
                )?;
                if !self.signed_in() {
                    return Err("Discord login did not return session cookies".into());
                }
                self.identify(true, notify)?
            }
            Login(identifier, password) => {
                self.post(
                    "/login",
                    json!({ "identifier":identifier, "password":password }),
                )?;
                if !self.signed_in() {
                    return Err("Login did not return session cookies".into());
                }
                self.identify(true, notify)?
            }
            Heartbeat(active) => {
                let beat = self.heartbeat()?;
                let mut session = self.current_match(&beat)?;
                // Sometimes the queue row disappears before the final poll.
                if session.is_null()
                    && beat["status"] == "idle"
                    && let Some(id) = active
                    && let Ok(last) = self.get(&format!("/session/{id}"))
                    && ended(&last)
                {
                    session = last;
                }
                Update::State(beat, session)
            }
            Report(id) => {
                let mut data = self.get(&format!("/matches/{id}")).unwrap_or_default();
                if data["id"] != id {
                    data = Value::Null;
                }
                Update::Report(id, data)
            }
            Ping => Update::Pings(self.ping()?),
            Join(search) => {
                if self
                    .last_ping
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(3600))
                {
                    notify(Update::Pings(self.ping()?));
                }
                if self.last_ping.is_none() {
                    return Err("No UDP replies. Check your connection and retry with F8".into());
                }
                // The server can rearm a finished queue row in place. Never leave
                // it first: another device could already be waiting or in a game.
                let beat = self.heartbeat()?;
                if beat["status"] != "idle" {
                    let session = self.current_match(&beat)?;
                    if beat["status"] == "waiting" || !ended(&session) {
                        return Ok(Update::State(beat, session));
                    }
                }
                if self.closing.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let mut state = self.post("/queue/join", search.payload())?;
                if state["status"] == "waiting" {
                    let payload = search.payload();
                    state["modes"] = payload["modes"].clone();
                    state["quick_play"] = payload["quick_play"].clone();
                    state["qp_modes"] = payload["quick_play_modes"].clone();
                    self.own_search = Some(search);
                }
                let session = self.current_match(&state)?;
                Update::State(state, session)
            }
            Leave => {
                self.post("/queue/leave", json!({}))?;
                self.own_search = None;
                Update::Left
            }
            Session(id, action, body) => {
                Update::Session(self.post(&format!("/session/{id}/{action}"), body)?)
            }
            Logout => {
                self.logout()?;
                Update::LoggedOut
            }
        })
    }

    pub fn stop_search(&mut self) -> Result<()> {
        if !self.signed_in() {
            return Ok(());
        }
        // Never decline a match on exit or cancel a different search from another device.
        if self.own_search.is_some() {
            self.heartbeat()?;
        }
        if self.own_search.is_some() {
            self.post("/queue/leave", json!({}))?;
        }
        self.own_search = None;
        Ok(())
    }

    fn logout(&mut self) -> Result<()> {
        let search = self.stop_search();
        let server = self.post("/logout", json!({}));
        self.clear();
        self.store
            .remove()
            .map_err(|_| "Unable to remove the saved login")?;
        server.map_err(|_| "Signed out locally. Server logout could not be confirmed.")?;
        search
    }
}
