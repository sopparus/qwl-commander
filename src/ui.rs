mod dial;
mod report;
use crate::{App, CONTINENTS, Dialog, MODES, Page, clipboard, rows, txt};
use crate::{Search, search};
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{DisableBracketedPaste, EnableBracketedPaste},
    execute, queue,
    style::{Color, Colors, Print, ResetColor, SetColors},
    terminal::{self, DisableLineWrap, EnableLineWrap, EnterAlternateScreen, LeaveAlternateScreen},
};
use serde_json::Value;
use std::io::{self, Write, stdout};
use std::time::{SystemTime, UNIX_EPOCH};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ink {
    Cyan,
    White,
    Yellow,
    Green,
    Selected,
    Black,
    Bar,
    Red,
    Win,
    Coral,
    Action,
    Wedge(usize),
}
use Ink::*;
impl Ink {
    fn colors(self) -> Colors {
        let blue = Color::Rgb { r: 0, g: 0, b: 162 };
        let cyan = Color::Rgb {
            r: 85,
            g: 255,
            b: 255,
        };
        let teal = Color::Rgb {
            r: 0,
            g: 183,
            b: 183,
        };
        let (fg, bg) = match self {
            White => (Color::White, blue),
            Yellow => (Color::Yellow, blue),
            Green => (Color::Green, blue),
            Cyan => (cyan, blue),
            Selected => (Color::Black, cyan),
            Bar => (Color::Black, teal),
            Black => (Color::White, Color::Black),
            Red => (Color::White, Color::DarkRed),
            Win => (Color::Black, Color::Green),
            Coral => (
                Color::Rgb {
                    r: 255,
                    g: 153,
                    b: 122,
                },
                blue,
            ),
            Action => (Color::Black, Color::Yellow),
            Wedge(i) => {
                let (r, g, b) = [
                    (0, 99, 127),
                    (124, 37, 106),
                    (26, 60, 159),
                    (146, 52, 30),
                    (10, 100, 77),
                    (85, 44, 138),
                ][i];
                (Color::White, Color::Rgb { r, g, b })
            }
        };
        Colors::new(fg, bg)
    }
}
type Line = Vec<(Ink, String)>;
type Frame = Vec<Line>;
type Panel = Vec<(Ink, String)>;

// Never write control sequences embedded in user names, map names or HTTP errors.
fn fit(s: &str, n: usize) -> String {
    let mut out = String::new();
    let mut left = n;
    for ch in s.chars() {
        let Some(w) = ch.width() else { continue };
        if w == 0 || ch.is_control() {
            continue;
        }
        if w > left {
            break;
        }
        out.push(ch);
        left -= w;
    }
    out.push_str(&" ".repeat(left));
    out
}
fn number(v: &Value) -> String {
    v.as_f64()
        .map(|n| format!("{n:.0}"))
        .unwrap_or_else(|| "-".into())
}
fn count(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn score(v: &Value) -> String {
    if v.is_array() {
        format!("{}:{}", number(&v[0]), number(&v[1]))
    } else {
        String::new()
    }
}
fn label(v: &Value) -> &str {
    v["username"]
        .as_str()
        .or(v["name"].as_str())
        .or(v["login"].as_str())
        .unwrap_or("?")
}

struct Panels {
    left: String,
    right: String,
    list: Panel,
    dial: Frame,
    info: Panel,
    hint: String,
    badges: Option<(usize, Line)>,
}
impl Panels {
    fn new(left: &str, right: &str, hint: &str) -> Self {
        Self {
            left: left.into(),
            right: right.into(),
            hint: hint.into(),
            badges: None,
            list: vec![],
            dial: vec![],
            info: vec![],
        }
    }
    fn line(&mut self, ink: Ink, s: impl Into<String>) {
        self.info.push((ink, s.into()));
    }
    fn item(&mut self, s: impl Into<String>) {
        self.list.push((White, s.into()));
    }
    fn subtitle(&mut self, s: &str) {
        self.list.push((Yellow, s.into()));
    }
    fn dialog(&mut self, app: &App, dialog: &Dialog, w: usize) {
        self.info.clear();
        self.badges = None;
        match dialog {
            Dialog::Help => {
                self.right = "Keyboard".into();
                self.line(Yellow, "F1–F9 or number keys");
                self.line(White, "↑ ↓   Select     Esc   Back");
                self.line(White, "F2    Login • then F3 for Discord");
                self.line(White, "F3    Play • Enter to find match");
                self.line(White, "      Space mark modes, X cancel");
                self.line(White, "F4    Live games, C copies QTV");
                self.line(White, "F5    Ladder   ← → mode, Tab area");
                self.line(White, "F6    Results  PgUp PgDn Home End");
                self.line(White, "F7    Match   Enter ready, D decline");
                self.line(White, "      P pick, B ban");
                self.line(White, "      C connect line, V voice");
                self.line(White, "F8    Test UDP when idle");
                self.line(White, "F9    Refresh this page");
                self.line(White, "F10   Quit     Ctrl+C also quits");
                self.line(Cyan, "");
                self.line(Yellow, &app.base);
                self.hint = "Any key closes help".into();
            }
            Dialog::Discord(_) => {
                self.right = "Discord".into();
                self.line(Yellow, "Finish in your browser");
                self.line(Cyan, "");
                self.line(White, "Use your usual Discord account.");
                self.line(White, "If asked to create a new");
                self.line(White, "account, check the login first.");
                self.line(Cyan, "");
                self.line(Green, "Waiting for QWLeague...");
                self.hint = "Esc  Cancel Discord sign-in".into();
            }
            Dialog::Confirm(prompt, _) => {
                self.right = "Confirm".into();
                self.line(Yellow, *prompt);
                self.line(White, "Y  Confirm      Esc  Cancel");
                self.hint = format!("{prompt}   Y / Esc");
            }
            Dialog::Login {
                name,
                password,
                second,
            } => {
                self.right = "Sign in".into();
                self.line(Yellow, &app.base);
                self.line(Cyan, "");
                self.line(Green, "F3  Sign in with Discord");
                self.line(Cyan, "");
                self.line(Cyan, "Username or email");
                let field = |s: &str, focus: bool| {
                    let mut buf = s.to_owned();
                    if focus {
                        buf.push('█');
                    }
                    let skip = buf.chars().count().saturating_sub(w.saturating_sub(4));
                    buf.chars().skip(skip).collect::<String>()
                };
                self.line(if *second { White } else { Selected }, field(name, !second));
                self.line(Cyan, "");
                self.line(Cyan, "Password");
                self.line(
                    if *second { Selected } else { White },
                    field(&"*".repeat(password.chars().count()), *second),
                );
                self.line(Cyan, "");
                self.line(White, "Stay signed in • F2 signs out");
                self.hint = "F3 Discord    Tab Switch field    Enter Continue    Esc Cancel".into();
            }
        }
    }
}

fn columns(left: &str, right: &str, w: usize) -> String {
    let n = right.width().min(w);
    format!("{}{}", fit(left, w - n), fit(right, n))
}

fn centered(text: &str, w: usize) -> String {
    let gap = w.saturating_sub(text.width()) / 2;
    format!("{}{}", " ".repeat(gap), fit(text, w - gap))
}

fn seats(mode: &str) -> usize {
    match mode {
        "1on1" | "aim" => 2,
        "2on2" => 4,
        _ => 8,
    }
}

fn depth(pool: &Value, mode: &str, area: &str) -> Option<usize> {
    pool["by_mode_continent"][mode]
        .as_object()
        .map(|counts| counts.get(area).and_then(Value::as_u64).unwrap_or_default() as usize)
}

fn capacity(n: Option<usize>, size: usize) -> String {
    let Some(n) = n else {
        return format!("    — / {size}");
    };
    let filled = n.min(size);
    format!(
        "{}  {n:>3} / {size}",
        fit(
            &format!("{}{}", "█".repeat(filled), "░".repeat(size - filled)),
            8
        )
    )
}

fn queue_view(a: &App, l: usize, r: usize) -> Panels {
    let area = a.home().to_uppercase();
    let mut p = Panels::new(
        &format!("Select modes • {area}"),
        "Find match",
        "↑↓ Select    Space Mark modes    Enter Find match    F8 Ping",
    );
    let (mode, quick) = search::mode(a.cursor);
    let pool = if quick {
        &a.stats["quick_play"]
    } else {
        &a.stats
    };
    let current = if a.waiting() {
        Search::from_beat(&a.beat)
    } else {
        a.marks.selected(a.cursor)
    };
    for i in 0..search::QUEUES {
        let (id, qp) = search::mode(i);
        if i == 0 || i == MODES.len() {
            if qp {
                p.subtitle("");
            }
            p.subtitle(&columns(
                if qp { "QUICK PLAY" } else { "RANKED" },
                &format!("{area} WAITING"),
                l,
            ));
        }
        let source = if qp { &a.stats["quick_play"] } else { &a.stats };
        let n = depth(source, id, a.home());
        let mark = if a.waiting() && current.contains(i) {
            "[>]"
        } else if !a.waiting() && a.marks.contains(i) {
            "[x]"
        } else {
            "[ ]"
        };
        let label = if id == "aim" { "Aim" } else { id };
        p.item(columns(
            &format!("{mark}  {label}"),
            &capacity(n, seats(id)),
            l,
        ));
    }
    p.subtitle("");
    p.subtitle(&columns(
        "In queue worldwide",
        &number(&a.stats["waiting"]),
        l,
    ));

    let action = if a.waiting() {
        p.right = format!("Searching • {}", a.elapsed());
        p.hint = "X Cancel search    F7 Match room    F8 Last UDP measurements".into();
        "X   Cancel search"
    } else if a.in_match() {
        p.hint = "F7 Open current match".into();
        "F7   Open current match"
    } else if !a.signed_in() {
        p.hint = "↑↓ Select    Space Mark modes    F2 Sign in to play".into();
        "F2   Sign in to play"
    } else if a.paused() {
        p.hint = "Matchmaking paused    F9 Refresh".into();
        "Matchmaking paused"
    } else if a.user["pref_continent"].is_null() {
        p.hint = "Set your home continent on qwleague.com before joining.".into();
        "Set home continent online"
    } else {
        if !a.marks.empty() {
            p.hint = "Space Toggle    Esc Clear marks    Enter Find match".into();
        }
        "ENTER   Find match"
    };
    p.line(Action, centered(action, r));
    p.line(Cyan, "");
    if a.in_match() {
        p.line(
            Yellow,
            format!(
                "Match #{}  •  {}",
                number(&a.session["id"]),
                a.stage().replace('_', " ")
            ),
        );
    } else {
        for (pool, list) in [("Ranked", &current.ranked), ("Quick Play", &current.quick)] {
            if !list.is_empty() {
                p.line(Yellow, columns(pool, &list.join(" "), r));
            }
        }
        if !a.waiting() && a.marks.empty() {
            p.line(
                White,
                if quick {
                    "One map • Unranked"
                } else {
                    "Best of three • Ranked"
                },
            );
        }
    }
    if a.signed_in() {
        p.line(
            White,
            columns(
                &format!("Home  {area}"),
                &format!("Ping cap  {} ms", number(&a.user["ping_cap_ms"])),
                r,
            ),
        );
    }
    p.line(Cyan, "");
    let family = if quick { "Quick Play" } else { "Ranked" };
    p.line(Cyan, columns(&format!("{mode} • {family}"), "WAITING", r));
    p.line(Cyan, "─".repeat(r));
    for continent in CONTINENTS {
        let fill = capacity(depth(pool, mode, continent), seats(mode));
        p.line(
            if continent == a.home() { Yellow } else { White },
            columns(&continent.to_uppercase(), &fill, r),
        );
    }
    if !a.waiting() && !a.in_match() {
        p.line(Cyan, "");
        p.line(
            White,
            if a.marks.empty() {
                "Space  Select multiple modes"
            } else {
                "Esc  Clear marked modes"
            },
        );
    }
    p
}

fn win_rate(v: &Value) -> String {
    if let (Some(w), Some(l)) = (v["wins"].as_u64(), v["losses"].as_u64())
        && w + l > 0
    {
        format!("{}%", (100. * w as f64 / (w + l) as f64).round())
    } else {
        "—".into()
    }
}

fn ladder_row(w: usize, rank: &str, name: &str, country: &str, points: &str, rate: &str) -> String {
    let stats = if w >= 35 {
        format!("  {country:>2}  {points:>5}  {rate:>4}")
    } else {
        format!("  {country:>2}  {points:>5}")
    };
    columns(&format!("{rank:>3}  {name}"), &stats, w)
}

fn player(p: &mut Panels, v: &Value, pos: usize, w: usize) {
    let ranked = v["ranked"] != false;
    p.right = if ranked {
        format!("Player • #{pos}")
    } else {
        "Player • Placement".into()
    };
    p.line(
        Yellow,
        columns(label(v), &txt(&v["country"]).to_uppercase(), w),
    );
    p.line(Cyan, "─".repeat(w));
    let points = if ranked {
        number(&v["elo"])
    } else {
        "Unranked".into()
    };
    p.line(White, columns("Points", &points, w));
    p.line(White, columns("Games", &number(&v["matches"]), w));
    p.line(White, columns("Wins", &number(&v["wins"]), w));
    p.line(White, columns("Losses", &number(&v["losses"]), w));
    p.line(Yellow, columns("Win rate", &win_rate(v), w));
    p.line(Cyan, "");
    p.line(Cyan, columns("RECENT FORM", "Newest first", w));
    p.line(Cyan, "─".repeat(w));
    let form = rows(&v["form"]);
    if form.is_empty() {
        p.line(White, "No recent results");
    } else {
        let mut line = vec![];
        for (i, result) in form.iter().take(5).enumerate() {
            if i > 0 {
                line.push((Cyan, " ".into()));
            }
            let badge = match txt(result) {
                "W" => (Win, " W "),
                "L" => (Red, " L "),
                "D" => (Bar, " D "),
                _ => (Cyan, " ? "),
            };
            line.push((badge.0, badge.1.into()));
        }
        p.badges = Some((p.info.len(), line));
        p.line(Cyan, "");
    }
    if let Some(n) = v["form_delta"].as_i64() {
        let games = count(&v["form_delta_games"]);
        let label = match games {
            0 => "Point change".into(),
            1 => "Last game".into(),
            _ => format!("Last {games} games"),
        };
        let sign = if n > 0 { "+" } else { "" };
        p.line(
            if n > 0 {
                Green
            } else if n < 0 {
                Coral
            } else {
                White
            },
            columns(&label, &format!("{sign}{n} pts"), w),
        );
    }
}

fn ladder_queue(p: &mut Panels, a: &App, w: usize) {
    let Page::Ladder(m, region, _) = a.page else {
        return;
    };
    let area = CONTINENTS[region];
    let mode = MODES[m];
    p.line(Cyan, "");
    p.line(
        Cyan,
        columns(&format!("RANKED • {mode}"), &area.to_uppercase(), w),
    );
    p.line(Cyan, "─".repeat(w));
    p.line(
        White,
        columns(
            "In queue",
            &capacity(depth(&a.stats, mode, area), seats(mode)),
            w,
        ),
    );
    let action = if a.waiting() {
        "F3   View your search".into()
    } else if a.in_match() {
        "F7   Open current match".into()
    } else if !a.marks.empty() {
        "F3   Review marked modes".into()
    } else {
        format!("F3   Select {mode} in {}", a.home().to_uppercase())
    };
    p.line(Action, centered(&action, w));
}

fn listing(a: &App, l: usize, r: usize) -> Panels {
    let mut p = match a.page {
        Page::Ladder(m, c, _) => Panels::new(
            &format!("{} ladder • {}", MODES[m], CONTINENTS[c].to_uppercase()),
            "Player",
            "↑↓ PgUp PgDn Player   ← → Mode   Tab Continent   F3 Play",
        ),
        Page::Live => Panels::new(
            "Active games",
            "Live scoreboard",
            "↑↓ Select    C Copy QTV command    F9 Refresh",
        ),
        _ => Panels::new(
            "Recent games",
            "Match report",
            "↑↓ Select    PgUp PgDn Scroll    F9 Refresh",
        ),
    };
    let items = rows(&a.data["items"]);
    if items.is_empty() {
        p.subtitle(if a.data.is_null() {
            "Loading..."
        } else {
            if matches!(a.page, Page::Ladder(..)) {
                "No players on this ladder"
            } else {
                "No games to show"
            }
        });
        ladder_queue(&mut p, a, r);
        return p;
    }
    let offset = a.offset();
    if a.page.paging().is_some() {
        p.left.push_str(&format!(
            " • {}–{}/{}",
            offset + 1,
            offset + items.len(),
            a.total()
        ));
    }
    if matches!(a.page, Page::Ladder(..)) {
        p.subtitle(&ladder_row(l, "#", "Player", "CC", "Pts", "Win%"));
    } else {
        p.subtitle("Mode    Map             Score");
    }
    for (i, v) in items.iter().enumerate() {
        match a.page {
            Page::Ladder(..) => {
                let rank = if v["ranked"] == false {
                    "?".into()
                } else {
                    (offset + i + 1).to_string()
                };
                let pts = if v["ranked"] == false {
                    "—".into()
                } else {
                    number(&v["elo"])
                };
                p.item(ladder_row(
                    l,
                    &rank,
                    label(v),
                    &txt(&v["country"]).to_uppercase(),
                    &pts,
                    &win_rate(v),
                ));
            }
            _ => {
                let (map, points) = if a.page == Page::Live {
                    (&v["current_map"], &v["series_score"])
                } else {
                    (&v["map"], &v["series"]["score"])
                };
                p.item(format!(
                    "{}  {} {:>5}",
                    fit(txt(&v["mode"]), 6),
                    fit(txt(map), 14),
                    score(points)
                ));
            }
        }
    }
    let v = &items[a.cursor];
    if matches!(a.page, Page::Ladder(..)) {
        player(&mut p, v, offset + a.cursor + 1, r);
        ladder_queue(&mut p, a, r);
    } else if a.page == Page::Live {
        p.line(
            Yellow,
            format!(
                "{}  {}  {}",
                txt(&v["region"]).to_uppercase(),
                txt(&v["current_map"]),
                txt(&v["live_status"])
            ),
        );
        for team in ["team1", "team2"] {
            p.line(
                Cyan,
                format!("{}                 FRAGS", team.to_uppercase()),
            );
            for user in rows(&v[team]) {
                p.line(
                    White,
                    format!("{} {:>5}", fit(label(user), 18), number(&user["frags"])),
                );
            }
        }
        if let Some(cmd) = clipboard::qtv(v) {
            p.line(Green, cmd);
        }
    } else {
        p.line(
            Yellow,
            format!(
                "#{}   {}    {}",
                number(&v["id"]),
                txt(&v["mode"]),
                txt(&v["map"])
            ),
        );
        p.line(Cyan, "TEAM  PLAYER            FRAGS");
        for user in rows(&v["players"]) {
            p.line(
                White,
                format!(
                    "{:>3}   {} {:>5}",
                    number(&user["team"]),
                    fit(label(user), 16),
                    number(&user["frags"])
                ),
            );
        }
        for map in rows(&v["series"]["maps"]) {
            p.line(
                Cyan,
                format!(
                    "{}  {} : {}",
                    fit(txt(&map["map"]), 14),
                    number(&map["result_t1_frags"]),
                    number(&map["result_t2_frags"])
                ),
            );
        }
    }
    p
}

fn ping_view(a: &App) -> Panels {
    let mut p = Panels::new(
        "UDP ping",
        "Route",
        "↑↓ Select    F8 Measure again when idle    F3 Queue",
    );
    p.subtitle("Type  Location      ms    ACK");
    for v in &a.pings {
        let title = if txt(&v["label"]).is_empty() {
            txt(&v["region"])
        } else {
            txt(&v["label"])
        };
        let ms = v["median_ms"]
            .as_f64()
            .map(|m| format!("{m:.1}"))
            .unwrap_or_else(|| "—".into());
        p.item(format!(
            "{:<5} {} {:>6}  {}/{}",
            if v["proxy_id"].is_number() {
                "Proxy"
            } else {
                "Game"
            },
            fit(title, 10),
            ms,
            number(&v["replies"]),
            number(&v["probes"])
        ));
    }
    if let Some(v) = a.pings.get(a.cursor) {
        p.line(Yellow, txt(&v["host"]));
        p.line(
            White,
            if v["proxy_id"].is_number() {
                "External proxy (qwfwd)"
            } else {
                "QWL game server"
            },
        );
        if v["proxy_id"].is_number() {
            p.line(Cyan, "Route to a game server");
        }
        p.line(Cyan, "");
        p.line(
            White,
            format!(
                "Loss       {:.0}%",
                100. * (1. - count(&v["replies"]) as f64 / 9.)
            ),
        );
        p.line(
            White,
            format!("Ping cap   {} ms", number(&a.user["ping_cap_ms"])),
        );
    }
    p.line(Cyan, "");
    p.line(Cyan, "QuakeWorld  /  UDP");
    p.line(White, "Median after one warm-up");
    p.line(White, "At least 5 of 9 replies needed");
    p
}

fn match_view(a: &App, w: usize, r: usize, h: usize) -> Panels {
    if a.stage() == "finished" && a.wheel.is_none() {
        return report::render(a, w, r);
    }
    let mut p = room(a);
    let Some(wheel) = &a.wheel else { return p };
    let spin = wheel.frame();
    p.dial = dial::draw(&spin, w, h);
    p.list.clear();
    p.left = format!(
        "{}  {}/{}",
        if wheel.preview {
            "Preview"
        } else {
            "Map wheel"
        },
        spin.index + 1,
        wheel.order.len()
    );
    p.hint = if wheel.preview {
        "Space Close    S Spin again".into()
    } else {
        format!("Space Skip all    {}", p.hint)
    };
    if wheel.preview {
        p.right = "Demo / 4on4".into();
        p.info.clear();
        p.line(Cyan, "  Q W L   /   M A P   D R A W");
        p.line(White, "");
        p.line(White, "  Preview only");
        p.line(White, "  No votes are sent");
    }
    p.line(White, "");
    p.line(Cyan, "  PLAY ORDER");
    for (i, map) in wheel.order.iter().enumerate() {
        let (ink, label) = if i < spin.index || i == spin.index && spin.landed {
            (if i == spin.index { Action } else { Green }, map.as_str())
        } else if i == spin.index {
            (Yellow, "rolling...")
        } else {
            (Cyan, "?")
        };
        p.line(ink, format!("  {:02}    {label}", i + 1));
    }
    p
}

fn room(a: &App) -> Panels {
    let mut p = Panels::new("Match room", "Your match", "F3 Queue    F9 Refresh");
    let s = &a.session;
    if s.is_null() {
        if a.waiting() {
            let current = Search::from_beat(&a.beat);
            p.subtitle("Searching for a match");
            for (pool, modes) in [("Ranked", current.ranked), ("Quick Play", current.quick)] {
                if modes.is_empty() {
                    continue;
                }
                p.item(format!("{pool}   {}", modes.join(" ")));
            }
            p.line(Yellow, format!("In queue   {}", a.elapsed()));
            p.line(White, "F3  See players waiting");
            p.line(White, "X   Cancel search");
            p.hint = "X Cancel search    F3 Play".into();
        } else {
            p.subtitle("No current match");
            p.line(Action, "F3   Find a match");
            p.line(Cyan, "S    Preview map wheel");
            p.line(Cyan, "T    Test ready sound");
            p.hint = "F3 Play    S Preview map wheel".into();
        }
        return p;
    }
    p.line(
        Yellow,
        format!(
            "#{}   {}   {}  {}",
            number(&s["id"]),
            txt(&s["mode"]),
            txt(&s["region"]),
            score(&s["series_score"])
        ),
    );
    let voting = a.stage() == "banning";
    if voting
        && s["votes_expected"].is_number()
        && s["tournament_fixture_id"].is_null()
        && s["prac_id"].is_null()
    {
        p.line(
            Cyan,
            format!(
                "MAP VOTE   {}/{} votes",
                number(&s["votes_cast"]),
                number(&s["votes_expected"])
            ),
        );
    } else {
        p.line(Cyan, a.stage().replace('_', " ").to_uppercase());
    }
    let deadline = if voting {
        &s["vote_deadline"]
    } else {
        &s["ready_deadline"]
    };
    if matches!(a.stage(), "ready_check" | "banning")
        && let Some(end) = deadline.as_u64()
    {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        p.line(Yellow, format!("{} seconds left", end.saturating_sub(now)));
    }
    for user in rows(&s["players"]) {
        let mark = if user["ready"] == true || user["ready"] == 1 {
            "✓"
        } else {
            "·"
        };
        let row = format!("T{}   {mark}  {}", number(&user["team"]), label(user));
        if voting {
            p.line(White, row);
        } else {
            p.item(row);
        }
    }
    match a.stage() {
        "ready_check" if a.accepted(s) => {
            p.line(Green, "Ready! Waiting for others");
            p.hint = "F9 Refresh    D Decline".into();
        }
        "ready_check" => {
            p.line(Action, " ENTER   Accept match");
            p.hint = "Enter Ready    D Decline".into();
        }
        "banning" if s["tournament_fixture_id"].is_null() && s["prac_id"].is_null() => {
            p.left = "Map vote".into();
            p.subtitle("Map           Picks Bans  You");
            for map in rows(&s["pool"]) {
                let m = txt(map);
                let totals = &s["vote_counts"][m];
                let me = rows(&s["my_votes"])
                    .iter()
                    .find(|r| r["map"] == m)
                    .map(|r| txt(&r["kind"]))
                    .unwrap_or("");
                p.item(format!(
                    "{} {:>4} {:>5}  {}",
                    fit(m, 13),
                    number(&totals["picks"]),
                    number(&totals["bans"]),
                    me
                ));
            }
            p.hint = format!(
                "P Pick ({})    B Ban ({})    Repeat to undo",
                number(&s["picks_per_player"]),
                number(&s["bans_per_player"])
            );
        }
        "banning" => p.line(Yellow, "Use the website for arranged veto"),
        "spawning" => {
            p.line(White, "Starting game server...");
            p.hint = "F9 Refresh".into();
        }
        "active" => {
            if let Some((addr, _)) = clipboard::connect_target(s) {
                p.line(White, addr);
                p.line(Action, " C   Copy connect + token");
                p.line(White, "     Paste in ezQuake console");
                p.hint = "C Copy private connect".into();
            } else {
                p.line(Yellow, "Connect not available yet");
                p.hint = "F9 Refresh".into();
            }
        }
        "finished" | "aborted" => {
            p.line(Yellow, txt(&s["my_end_title"]));
            p.line(Action, "F3   Find a new match");
            p.hint = "F3 Play again    Enter Close result    S Preview wheel".into();
        }
        _ => {}
    }
    if crate::discord::voice_link(s).is_some() {
        p.line(Selected, " V   Discord team voice");
        p.hint.push_str("    V Discord");
    }
    if a.wheel.is_none() {
        for (i, map) in crate::wheel::map_order(s).iter().enumerate() {
            p.line(Cyan, format!("Map {:02}   {map}", i + 1));
        }
    }
    p
}

fn border(w: usize, title: &str) -> String {
    let title = format!(" {title} ");
    let n = title.chars().count().min(w - 2);
    let half = (w - 2 - n) / 2;
    format!(
        "╔{}{}{}╗",
        "═".repeat(half),
        fit(&title, n),
        "═".repeat(w - 2 - n - half)
    )
}
fn panel_row(line: &mut Line, width: usize, entry: Option<&(Ink, String)>, selected: bool) {
    let (ink, text) = entry
        .map(|(ink, text)| (*ink, text.as_str()))
        .unwrap_or((Cyan, ""));
    let style = if selected { Selected } else { ink };
    line.push((Cyan, "║".into()));
    let mark = if selected { "►" } else { " " };
    line.push((style, format!("{mark}{} ", fit(text, width - 4))));
    line.push((Cyan, "║".into()));
}
fn frame(a: &App, busy: &str, width: usize, height: usize) -> Frame {
    if width < 68 || height < 18 {
        return (0..height)
            .map(|i| {
                vec![(
                    White,
                    fit(
                        if i == 0 {
                            "Resize to 68×18 • Ctrl+C quits"
                        } else {
                            ""
                        },
                        width,
                    ),
                )]
            })
            .collect();
    }
    let left = (width / 2).min(62);
    let right = width - left;
    let mut p = match a.page {
        Page::Queue => queue_view(a, left - 4, right - 4),
        Page::Match => match_view(a, left - 4, right - 4, height - 5),
        Page::Ping => ping_view(a),
        _ => listing(a, left - 4, right - 4),
    };
    if let Some(dialog) = &a.dialog {
        p.dialog(a, dialog, right);
    }
    let account = if a.signed_in() {
        label(&a.user)
    } else {
        "Guest"
    };
    let suffix = if a.base == crate::SITE {
        "LIVE"
    } else if a.base.contains("127.0.0.1") {
        "LOCAL"
    } else {
        "DEV"
    };
    let state = if a.waiting() {
        format!("{}   X Cancel", a.elapsed())
    } else if a.in_match() {
        "MATCH   F7 Open".into()
    } else if a.paused() {
        "QUEUE PAUSED".into()
    } else {
        suffix.into()
    };
    let total = number(&a.stats["waiting"]);
    let brand = " QWL Commander ";
    let play = " F3 PLAY ";
    let space = width - brand.len() - play.len() - 19;
    let account_width = (space - 14).min(17);
    let mut f = vec![vec![
        (Black, brand.into()),
        (Action, play.into()),
        (
            Bar,
            fit(&format!("  {total} in queue"), space - account_width),
        ),
        (Bar, fit(account, account_width)),
        (Black, fit(&format!(" {state}"), 19)),
    ]];
    f.push(vec![
        (Cyan, border(left, &p.left)),
        (Cyan, border(right, &p.right)),
    ]);
    let size = height - 5;
    let mut selectable = 0;
    let mut index = None;
    if a.page != Page::Match || a.stage() == "banning" {
        for (i, (ink, _)) in p.list.iter().enumerate() {
            if *ink != White {
                continue;
            }
            if selectable == a.cursor {
                index = Some(i);
                break;
            }
            selectable += 1;
        }
    }
    let start = index.unwrap_or(0).saturating_sub(size - 1);
    for i in 0..size {
        let mut line = vec![];
        if let Some(row) = p.dial.get(i) {
            line.push((Cyan, "║ ".into()));
            line.extend(row.iter().cloned());
            line.push((Cyan, " ║".into()));
        } else {
            panel_row(
                &mut line,
                left,
                p.list.get(
                    if i == 0
                        && start > 0
                        && matches!(a.page, Page::Ladder(..) | Page::Live | Page::Recent(_))
                    {
                        0
                    } else {
                        start + i
                    },
                ),
                Some(start + i) == index && a.dialog.is_none(),
            );
        }
        if let Some((row, badges)) = &p.badges
            && i == *row
        {
            line.push((Cyan, "║ ".into()));
            line.extend(badges.iter().cloned());
            let used: usize = badges.iter().map(|(_, text)| text.width()).sum();
            line.push((Cyan, format!("{}║", " ".repeat(right - 3 - used))));
        } else {
            panel_row(&mut line, right, p.info.get(i), false);
        }
        f.push(line);
    }
    f.push(vec![(
        Cyan,
        format!("╚{}╝╚{}╝", "═".repeat(left - 2), "═".repeat(right - 2)),
    )]);
    let (ink, msg) = if a.dialog.is_some() {
        (Black, p.hint.as_str())
    } else if !busy.is_empty() {
        (Bar, busy)
    } else if !a.error.is_empty() {
        (Red, a.error.as_str())
    } else if !a.status.is_empty() {
        (Black, a.status.as_str())
    } else {
        (Black, p.hint.as_str())
    };
    f.push(vec![(ink, fit(&format!(" {msg}"), width))]);
    let mut footer = vec![];
    let active = match a.page {
        Page::Queue => 3,
        Page::Live => 4,
        Page::Ladder(..) => 5,
        Page::Recent(_) => 6,
        Page::Match => 7,
        Page::Ping => 8,
    };
    for (i, key) in [
        "Help",
        if a.signed_in() { "Logout" } else { "Login" },
        "Play",
        "Live",
        "Ranks",
        "Games",
        "Match",
        "Ping",
        "Sync",
        "Quit",
    ]
    .iter()
    .enumerate()
    {
        let n = i + 1;
        let keynum = n.to_string();
        let size = width * n / 10 - width * i / 10 - keynum.len();
        footer.push((Black, keynum));
        footer.push((if n == active { Selected } else { Bar }, fit(key, size)));
    }
    f.push(footer);
    f
}

pub struct Screen {
    last: Frame,
}
impl Screen {
    pub fn open() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let screen = Self { last: vec![] };
        execute!(
            stdout(),
            EnterAlternateScreen,
            DisableLineWrap,
            EnableBracketedPaste,
            Hide
        )?;
        Ok(screen)
    }
    pub fn draw(&mut self, a: &App, busy: &str) -> io::Result<()> {
        let (w, h) = terminal::size()?;
        let next = frame(a, busy, w as usize, h as usize);
        let mut out = stdout().lock();
        for (y, line) in next.iter().enumerate() {
            if self.last.get(y) == Some(line) {
                continue;
            }
            queue!(out, MoveTo(0, y as u16))?;
            for (ink, text) in line {
                queue!(out, SetColors(ink.colors()), Print(text))?;
            }
        }
        out.flush()?;
        self.last = next;
        Ok(())
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(
            stdout(),
            ResetColor,
            Show,
            DisableBracketedPaste,
            EnableLineWrap,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;
    #[test]
    fn ladder_keeps_alignment_form_and_live_counts() {
        let mut a = App::new(crate::SITE.into());
        a.show(Page::Ladder(2, 0, 0));
        a.data = serde_json::json!({"items":[{"username":"Æ漢","country":"se","ranked":true,
            "wins":1,"losses":7,"matches":8,"elo":1344,"form":["L","W","D"],"form_delta":-8,"form_delta_games":3}]});
        a.stats = serde_json::json!({"waiting":9,"by_mode_continent":{"4on4":{"eu":3}},
            "quick_play":{"by_mode_continent":{"4on4":{"eu":2}}}});
        assert_eq!(win_rate(&a.data["items"][0]), "13%");
        for w in [68, 80, 89, 145] {
            let lines = frame(&a, "", w, 24);
            let mut plain = String::new();
            for line in lines {
                let s: String = line.into_iter().map(|(_, text)| text).collect();
                assert_eq!(s.width(), w, "{s}");
                plain.push_str(&s);
            }
            assert!(plain.contains("9 in queue") && plain.contains("3 / 8"));
            assert!(plain.contains("-8 pts") && plain.contains(" L   W   D "));
        }
        let p = listing(&a, 36, 36);
        let badges = &p.badges.unwrap().1;
        assert!(badges[0].0 == Red && badges[2].0 == Win);
        a.show(Page::Queue);
        let p = queue_view(&a, 36, 36);
        assert!(p.list[3].1.ends_with("3 / 8"));
        assert!(p.list[10].1.ends_with("2 / 8"));
    }

    #[test]
    fn later_pages_show_position_and_true_rank() {
        let mut a = App::new(crate::SITE.into());
        a.show(Page::Ladder(2, 0, 100));
        let items: Vec<_> = (0..20)
            .map(|i| serde_json::json!({"username":format!("p{i}"),"ranked":true}))
            .collect();
        a.data = serde_json::json!({"items":items,"total":120});
        a.cursor = 19;
        let plain: String = frame(&a, "", 68, 18)
            .into_iter()
            .flatten()
            .map(|(_, text)| text)
            .collect();
        assert!(plain.contains("4on4 ladder • EU • 101–120/120"), "{plain}");
        assert!(plain.contains("120  p19") && plain.contains("Player • #120"));
    }

    #[test]
    fn wheel_fits_and_keeps_connect_available_without_spoilers() {
        let mut a = App::new(crate::SITE.into());
        a.set_session(serde_json::json!({"id":4,"status":"banning","pool":["dm3","dm2","steam"]}));
        a.set_session(serde_json::json!({"id":4,"status":"active","series_maps":[{"map":"dm3"},{"map":"dm2"},{"map":"steam"}],
            "my_match_token":"local-only-test","server_host":"se.example","server_port":27500,
            "my_voice_link":"discord://discord.com/channels/12345/67890"}));
        for (w, h) in [(68, 18), (80, 24), (143, 45)] {
            let lines = frame(&a, "", w, h);
            assert_eq!(lines.len(), h);
            let mut plain = String::new();
            for line in lines {
                let s: String = line.into_iter().map(|(_, text)| text).collect();
                assert_eq!(s.width(), w, "{s}");
                plain.push_str(&s);
            }
            assert!(plain.contains("C Copy private connect"));
            assert!(plain.contains("C   Copy connect + token"));
            assert!(plain.contains("V   Discord team voice"));
            assert!(!plain.contains("local-only-test") && !plain.contains("discord://"));
            assert!(plain.contains("1/3") && plain.contains("03    ?"));
            assert!(!plain.contains("steam"));
        }
    }

    #[test]
    fn match_actions_follow_heartbeat_and_stop_at_match_end() {
        let mut a = App::new(crate::SITE.into());
        let mut game = serde_json::json!({"id":1,"status":"active","server_host":"se.example","server_port":27500});
        let actions = |a: &App| {
            let p = room(a);
            (p.hint.contains("C Copy"), p.hint.contains("V Discord"))
        };
        a.set_session(game.clone());
        assert_eq!(actions(&a), (false, false));
        game["my_voice_link"] = "discord://discord.com/channels/12345/67890".into();
        a.set_session(game.clone());
        assert_eq!(actions(&a), (false, true));
        game["my_match_token"] = "test-only".into();
        a.set_session(game.clone());
        assert_eq!(actions(&a), (true, true));
        game["status"] = "finished".into();
        a.set_session(game);
        assert_eq!(actions(&a), (false, false));
    }

    #[test]
    fn branded_header_and_ping_types_fit_small_terminals() {
        let mut a = App::new(crate::SITE.into());
        a.stats = serde_json::json!({"waiting":123});
        a.show(Page::Ping);
        a.update(crate::Update::Pings(serde_json::json!({
            "results":[{"region":"eu","label":"Arena","median_ms":14.1,"replies":9,"probes":9}],
            "proxies":[{"proxy_id":2,"label":"Relay","median_ms":9.2,"replies":9,"probes":9}]
        })));
        a.cursor = 1;
        let screen = frame(&a, "", 68, 18)
            .into_iter()
            .map(|line| line.into_iter().map(|(_, text)| text).collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        for label in [
            "QWL Commander",
            "123 in queue",
            "Game  Arena",
            "Proxy Relay",
            "External proxy (qwfwd)",
        ] {
            assert!(screen.contains(label), "{screen}");
        }
    }

    #[test]
    fn exact_width_even_with_wide_names() {
        let mut a = App::new(crate::SITE.into());
        a.user = serde_json::json!({"username":"æ漢字\x1b[0m\n","pref_continent":"eu"});
        for w in [40, 68, 80, 113, 166] {
            for page in [
                Page::Queue,
                Page::Match,
                Page::Live,
                Page::Recent(0),
                Page::Ladder(0, 0, 0),
                Page::Ping,
            ] {
                a.show(page);
                let frame = frame(&a, "", w, 24);
                assert_eq!(frame.len(), 24);
                for line in frame {
                    let s: String = line.into_iter().map(|(_, text)| text).collect();
                    assert_eq!(s.width(), w, "{s}");
                    assert!(!s.chars().any(char::is_control));
                }
            }
        }
    }
}
