use crate::{Value, rows, txt};
use std::f64::consts::TAU;
use std::time::{Duration, Instant};

const REST: Duration = Duration::from_millis(450);
const SPIN: Duration = Duration::from_millis(3050);
const ROUND: Duration = SPIN.saturating_add(Duration::from_millis(1000));
pub const FRAME: Duration = Duration::from_millis(33);

pub struct Wheel {
    started: Instant,
    pub order: Vec<String>,
    pool: Vec<String>,
    pub preview: bool,
}

pub fn map_order(s: &Value) -> Vec<&str> {
    let mut order: Vec<_> = rows(&s["series_maps"])
        .iter()
        .map(|m| txt(&m["map"]))
        .filter(|m| !m.is_empty())
        .collect();
    if order.is_empty()
        && let Some(map) = s["chosen_map"].as_str().filter(|m| !m.is_empty())
    {
        order.push(map);
    }
    order
}

impl Wheel {
    pub fn preview() -> Self {
        Self {
            started: Instant::now(),
            order: ["dm3", "e1m2", "dm2"].map(String::from).into(),
            pool: [
                "dm3",
                "dm2",
                "e1m2",
                "schloss",
                "phantombase",
                "qube",
                "steam",
            ]
            .map(String::from)
            .into(),
            preview: true,
        }
    }

    pub fn from_vote(vote: &Value, result: &Value) -> Option<Self> {
        if !vote["tournament_fixture_id"].is_null() || !vote["prac_id"].is_null() {
            return None;
        }
        let order = map_order(result);
        if order.is_empty() {
            return None;
        }
        Some(Self {
            started: Instant::now(),
            order: order.into_iter().map(str::to_owned).collect(),
            pool: rows(&vote["pool"])
                .iter()
                .map(txt)
                .filter(|m| !m.is_empty())
                .map(str::to_owned)
                .collect(),
            preview: false,
        })
    }

    pub fn finished(&self) -> bool {
        self.started.elapsed() >= ROUND * self.order.len() as u32
    }

    pub fn frame(&self) -> Spin<'_> {
        self.at(self.started.elapsed())
    }

    pub(crate) fn at(&self, elapsed: Duration) -> Spin<'_> {
        let index = ((elapsed.as_millis() / ROUND.as_millis()) as usize).min(self.order.len() - 1);
        let time = elapsed - ROUND * index as u32;
        let target = &self.order[index];
        let mut maps: Vec<&str> = self
            .pool
            .iter()
            .filter(|m| !self.order[..index].contains(m))
            .map(String::as_str)
            .collect();
        let winner = maps.iter().position(|m| *m == target).unwrap_or_else(|| {
            maps.push(target);
            maps.len() - 1
        });

        // Angles increase clockwise from twelve o'clock. Begin with a
        // stationary board, then coast to the exact centre of the winning wedge.
        let n = maps.len() as f64;
        let start = (maps.len() / 2) as f64;
        let travel = 1.0 + (start - winner as f64).rem_euclid(n) / n;
        let t = (time.saturating_sub(REST).as_secs_f64() / (SPIN - REST).as_secs_f64()).min(1.0);
        let turns = -start / n + travel * (1.0 - (1.0 - t).powi(2));
        let pointer = (-turns * n).round().rem_euclid(n) as usize;
        Spin {
            index,
            maps,
            pointer,
            angle: TAU * turns,
            landed: time >= SPIN,
        }
    }
}

pub struct Spin<'a> {
    pub index: usize,
    pub maps: Vec<&'a str>,
    pub pointer: usize,
    pub landed: bool,
    angle: f64,
}

impl<'a> Spin<'a> {
    pub fn map(&self) -> &'a str {
        self.maps[self.pointer]
    }
    pub fn angle(&self, slot: f64) -> f64 {
        self.angle + TAU * slot / self.maps.len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reveals_the_entire_mix_in_order_once_each() {
        let vote = json!({"pool":["dm2","dm3","e1m2","cmt4"]});
        let result =
            json!({"chosen_map":"dm3", "series_maps":[{"map":"dm3"},{"map":"e1m2"},{"map":"dm2"}]});
        let w = Wheel::from_vote(&vote, &result).unwrap();
        assert_eq!(w.order, ["dm3", "e1m2", "dm2"]);
        for (i, map) in w.order.iter().enumerate() {
            let start = ROUND * i as u32;
            for step in 0..(ROUND.as_millis() / FRAME.as_millis()) as u32 {
                let t = FRAME * step;
                let spin = w.at(start + t);
                assert_eq!(spin.index, i);
                assert_eq!(spin.landed, t >= SPIN);
                assert!(!w.order[..i].iter().any(|m| m == spin.map()));
                if spin.landed {
                    assert_eq!(spin.map(), map);
                    assert!((spin.angle(spin.pointer as f64).cos() - 1.0).abs() < 1e-8);
                }
            }
        }
    }

    #[test]
    fn lands_on_the_server_result_even_if_missing_from_pool() {
        let vote = json!({"pool":["dm2","dm4"]});
        for s in [
            json!({"chosen_map":"dm3"}),
            json!({"series_maps":[{"map":"dm3"}]}),
        ] {
            let wheel = Wheel::from_vote(&vote, &s).unwrap();
            assert!(!wheel.at(Duration::ZERO).landed);
            for ms in (0..4600).step_by(50) {
                let spin = wheel.at(Duration::from_millis(ms));
                assert!(spin.maps.contains(&"dm3"));
                if spin.landed {
                    assert_eq!(spin.map(), "dm3");
                }
            }
            assert!(wheel.at(SPIN).landed);
        }
        assert!(Wheel::from_vote(&vote, &json!({})).is_none());
    }
}
