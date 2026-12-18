use super::{App, Ink, Ink::*, Panels, Value, columns, fit, label, number, rows, txt};
use std::cmp::Reverse;

fn flag(v: &Value) -> bool {
    v == true || v == 1
}

fn side(team: i64, a: i64, b: i64) -> (i64, i64) {
    if team == 2 { (b, a) } else { (a, b) }
}

fn outcome(winner: Option<i64>, team: i64, scores: Option<(i64, i64)>) -> (Ink, &'static str) {
    if team == 0 {
        return (Cyan, "FINAL");
    }
    let win = match winner {
        Some(n @ (1 | 2)) => Some(n == team),
        _ => match scores {
            Some((x, y)) if x != y => Some(x > y),
            Some(_) => return (Yellow, "DRAW"),
            None => None,
        },
    };
    match win {
        Some(true) => (Green, "VICTORY"),
        Some(false) => (Coral, "DEFEAT"),
        None => (Cyan, "FINAL"),
    }
}

fn pair(a: &Value, b: &Value, team: i64) -> Option<(i64, i64)> {
    Some(side(team, a.as_i64()?, b.as_i64()?))
}

fn total(players: &[Value], team: i64) -> Option<i64> {
    let mut list = players.iter().filter(|p| p["team"] == team).peekable();
    list.peek()?;
    list.map(|p| p["frags"].as_i64()).sum()
}

struct Player<'a> {
    name: &'a str,
    team: i64,
    frags: Option<i64>,
    kills: Option<i64>,
    deaths: Option<i64>,
}
impl<'a> Player<'a> {
    fn new(p: &'a Value, maps: &[Value]) -> Self {
        let name = label(p);
        // The canonical match is the last played map. Series stats need
        // each map exactly once, excluding unplayed and awarded maps.
        let sum = |key: &str| {
            if maps.is_empty() {
                return p[key].as_i64();
            }
            let mut played = maps
                .iter()
                .filter(|m| !flag(&m["forfeit"]) && !rows(&m["players"]).is_empty())
                .peekable();
            played.peek()?;
            played
                .map(|m| rows(&m["players"]).iter().find(|q| label(q) == name)?[key].as_i64())
                .sum::<Option<i64>>()
        };
        Self {
            name,
            team: p["team"].as_i64().unwrap_or(0),
            frags: sum("frags"),
            kills: sum("kills"),
            deaths: sum("deaths"),
        }
    }
}

fn stat(v: Option<i64>) -> String {
    v.map_or_else(|| "–".into(), |n| n.to_string())
}

fn rating(match_: &Value, s: &Value, me: &Value) -> Option<(Ink, String)> {
    for (field, title) in [("test_match", "Test match"), ("quick_play", "Quick Play")] {
        if flag(&match_[field]) || flag(&s[field]) {
            return Some((Cyan, format!("{title} • Unrated")));
        }
    }
    if ["custom_lobby_id", "tournament_fixture_id", "prac_id"]
        .iter()
        .any(|key| !match_[*key].is_null() || !s[*key].is_null())
    {
        return Some((Cyan, "Unrated".into()));
    }
    if me["ranked"] == false || me["ranked"] == 0 {
        return Some((Yellow, "Placement match".into()));
    }
    let before = me["elo_before"].as_f64()?;
    let after = me["elo_after"].as_f64()?;
    let delta = s["my_elo_delta"]
        .as_i64()
        .unwrap_or_else(|| (after - before).round() as i64);
    Some((
        match delta.cmp(&0) {
            std::cmp::Ordering::Less => Coral,
            std::cmp::Ordering::Equal => White,
            _ => Green,
        },
        format!("Points  {before:.0} → {after:.0}  ({delta:+})"),
    ))
}

pub(super) fn render(a: &App, l: usize, r: usize) -> Panels {
    let s = &a.session;
    let detail = a.report.as_ref().unwrap_or(&Value::Null);
    let series = &detail["series"];
    let maps = rows(&series["maps"]);
    let players = rows(&detail["players"]);
    let username = txt(&a.user["username"]);
    let me = players
        .iter()
        .find(|p| p["username"] == username)
        .unwrap_or(&Value::Null);
    let team = me["team"].as_i64().or(s["my_team"].as_i64()).unwrap_or(0);
    let multi = series.is_object()
        || s["bestof"].as_u64().unwrap_or(1) > 1
        || rows(&s["series_maps"]).len() > 1;
    let score = if multi {
        pair(&series["score"][0], &series["score"][1], team)
            .or_else(|| pair(&s["series_score"][0], &s["series_score"][1], team))
    } else {
        total(players, 1)
            .zip(total(players, 2))
            .map(|(x, y)| side(team, x, y))
            .or_else(|| {
                pair(
                    &s["series_maps"][0]["t1_frags"],
                    &s["series_maps"][0]["t2_frags"],
                    team,
                )
            })
    };
    let winner = series["winner_team"]
        .as_i64()
        .or(s["series_winner_team"].as_i64())
        .or(s["series_maps"][0]["winner_team"]
            .as_i64()
            .filter(|_| !multi));
    let (ink, title) = outcome(winner, team, score);
    let mut p = Panels::new("Scoreboard", "Match report", "F3 Play again    Enter Close");
    if a.report_id().is_some() {
        p.hint.push_str("    O Full report");
    }
    let mode = txt(&s["mode"]);
    let id = a
        .report_id()
        .map_or_else(|| number(&s["id"]), |n| n.to_string());
    p.right = format!("{mode} • #{id}");
    let result = score.map_or_else(String::new, |(x, y)| format!("{x} : {y}"));
    p.line(ink, columns(title, &result, r));
    if let Some((color, text)) = rating(detail, s, me) {
        p.line(color, text);
    }
    if let Some(reason) = s["my_end_title"].as_str() {
        p.line(Yellow, reason);
    }
    p.line(Cyan, "");
    p.line(
        Cyan,
        columns("MAP", if team == 0 { "T1 : T2" } else { "US : THEM" }, r),
    );
    let entries = if maps.is_empty() {
        rows(&s["series_maps"])
    } else {
        maps
    };
    let mut printed = false;
    for m in entries {
        let scores = pair(&m["result_t1_frags"], &m["result_t2_frags"], team)
            .or_else(|| pair(&m["t1_frags"], &m["t2_frags"], team));
        let win = m["winner_team"].as_i64();
        if scores.is_none() && win.is_none() && !flag(&m["forfeit"]) {
            continue;
        }
        let (color, state) = outcome(win, team, scores);
        let tag = match state {
            "VICTORY" => "W",
            "DEFEAT" => "L",
            "DRAW" => "D",
            _ => " ",
        };
        let result = if flag(&m["forfeit"]) {
            "Forfeit".into()
        } else {
            scores.map_or_else(|| "–".into(), |(x, y)| format!("{x} : {y}"))
        };
        p.line(
            color,
            columns(&format!("{tag}  {}", txt(&m["map"])), &result, r),
        );
        printed = true;
    }
    if !printed
        && !multi
        && let Some(map) = detail["map"].as_str().or(s["chosen_map"].as_str())
    {
        p.line(ink, columns(map, &result, r));
    }
    let mut board: Vec<_> = players.iter().map(|p| Player::new(p, maps)).collect();
    board.sort_by_key(|p| Reverse(p.frags));
    let first = if team == 2 { 2 } else { 1 };
    for t in [first, 3 - first] {
        let heading = if team == 0 {
            format!("TEAM {t}")
        } else if t == team {
            "YOUR TEAM".into()
        } else {
            "OPPONENTS".into()
        };
        p.list.push((Cyan, columns(&heading, "FRAGS    K    D", l)));
        for player in board.iter().filter(|p| p.team == t) {
            let mine = player.name == username;
            let name = format!("{} {}", if mine { "►" } else { " " }, player.name);
            p.list.push((
                if mine { Selected } else { White },
                format!(
                    "{}{:>5}{:>5}{:>5}",
                    fit(&name, l - 15),
                    stat(player.frags),
                    stat(player.kills),
                    stat(player.deaths)
                ),
            ));
        }
        p.item("");
    }
    if board.is_empty() {
        p.list.clear();
        p.subtitle(if a.report_id().is_none() {
            "No recorded stats"
        } else if a.report.is_some() {
            "Stats unavailable • F9 retry"
        } else {
            "Loading scoreboard..."
        });
        for player in rows(&s["players"]) {
            p.item(format!("T{}  {}", number(&player["team"]), label(player)));
        }
    }
    if let Some(player) = board.iter().find(|p| p.name == username) {
        p.line(Cyan, "");
        p.line(Yellow, columns("Your frags", &stat(player.frags), r));
        p.line(
            White,
            columns(
                "Kills / deaths",
                &format!("{} / {}", stat(player.kills), stat(player.deaths)),
                r,
            ),
        );
    }
    if let Some(mvp) = rows(&series["player_of_match"]).first() {
        p.line(Cyan, columns("MVP", label(mvp), r));
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Page, Request, SITE, Update};
    use serde_json::json;
    use unicode_width::UnicodeWidthStr;

    fn game() -> App {
        let mut a = App::new(SITE.into());
        a.user = json!({"username":"player"});
        a.set_session(json!({"id":8,"status":"active"}));
        a.set_session(
            json!({"id":8,"my_team":2,"mode":"4on4","status":"finished","recorded_match_id":44}),
        );
        assert!(a.page == Page::Match);
        a
    }
    fn text(a: &App) -> String {
        let lines = super::super::frame(a, "", 68, 18);
        lines
            .iter()
            .map(|line| {
                let s: String = line.iter().map(|(_, text)| text.as_str()).collect();
                assert_eq!(s.width(), 68);
                s
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn sums_series_maps_once_from_our_side() {
        let mut a = game();
        a.update(Update::Report(44,json!({"players":[{"username":"player","team":2,"frags":19,"ranked":true,"elo_before":1501,"elo_after":1516}],
            "series":{"score":[0,2],"winner_team":2,"maps":[
            {"map":"dm3","winner_team":2,"result_t1_frags":30,"result_t2_frags":48,"players":[{"username":"player","frags":16,"kills":18,"deaths":4}]},
            {"map":"dm2","winner_team":2,"result_t1_frags":20,"result_t2_frags":52,"players":[{"username":"player","frags":19,"kills":20,"deaths":7}]},
            {"map":"unused","players":[]}
        ]}})));
        let f = text(&a);
        for x in [
            "VICTORY",
            "2 : 0",
            "W  dm3",
            "48 : 30",
            "Your frags",
            "35",
            "38 / 11",
            "(+15)",
            "O Full report",
        ] {
            assert!(f.contains(x), "{x} missing\n{f}");
        }
        assert!(!f.contains("unused"));
    }

    #[test]
    fn one_map_draw_quick_play_and_placement() {
        let mut a = game();
        let mut m = json!({"map":"dm2","players":[{"username":"player","team":2,"frags":12,"ranked":false,"elo_before":1567,"elo_after":1600},{"username":"other","team":1,"frags":12}]});
        a.update(Update::Report(44, m.clone()));
        let f = text(&a);
        assert!(
            f.contains("DRAW")
                && f.contains("12 : 12")
                && f.contains("Placement match")
                && !f.contains("1567")
        );
        m["quick_play"] = 1.into();
        m["players"][1]["frags"] = 22.into();
        a.update(Update::Report(44, m));
        let f = text(&a);
        assert!(
            f.contains("DEFEAT")
                && f.contains("Quick Play")
                && f.contains("12 : 22")
                && !f.contains("1600")
        );
    }

    #[test]
    fn retries_missing_detail_and_ignores_old_replies() {
        let mut a = game();
        a.next_beat = std::time::Instant::now() + std::time::Duration::from_secs(60);
        assert!(matches!(a.request(), Some(Request::Report(44))));
        a.update(Update::Report(44, Value::Null));
        assert!(text(&a).contains("F9 retry"));
        a.update(Update::State(json!({"status":"idle"}), Value::Null));
        assert!(matches!(a.request(), Some(Request::Report(44))));
        a.update(Update::Report(44, Value::Null));
        a.update(Update::State(json!({"status":"idle"}), Value::Null));
        assert!(!matches!(a.request(), Some(Request::Report(_))));
        a.set_session(json!({"id":9,"status":"ready_check"}));
        a.update(Update::Report(44, json!({"id":44})));
        assert!(a.report.is_none() && a.stage() == "ready_check");
    }

    #[test]
    fn session_only_forfeit_is_not_a_zero_frag_draw() {
        let mut a = game();
        a.set_session(json!({"id":8,"status":"finished","my_team":2,"bestof":3,"series_score":[2,0],"series_winner_team":1,"series_maps":[{"map":"dm3","winner_team":1,"forfeit":true},{"map":"dm2"}]}));
        let f = text(&a);
        assert!(f.contains("DEFEAT") && f.contains("Forfeit") && !f.contains("dm2"));
    }
}
