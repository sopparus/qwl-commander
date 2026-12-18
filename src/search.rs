use crate::{MODES, rows, txt};
use serde_json::{Value, json};

pub const QUEUES: usize = MODES.len() + 3;

pub fn mode(index: usize) -> (&'static str, bool) {
    (MODES[index % MODES.len()], index >= MODES.len())
}

pub fn ended(session: &Value) -> bool {
    matches!(txt(&session["status"]), "finished" | "aborted")
}

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct Search {
    pub ranked: Vec<String>,
    pub quick: Vec<String>,
}

impl Search {
    pub fn from_beat(beat: &Value) -> Self {
        let list = |v: &Value| {
            rows(v)
                .iter()
                .filter_map(|m| m.as_str().map(String::from))
                .collect()
        };
        if beat["quick_play"] == true {
            Self {
                ranked: vec![],
                quick: list(&beat["modes"]),
            }
        } else {
            Self {
                ranked: list(&beat["modes"]),
                quick: list(&beat["qp_modes"]),
            }
        }
    }

    pub fn contains(&self, index: usize) -> bool {
        let (id, quick) = mode(index);
        let pool = if quick { &self.quick } else { &self.ranked };
        pool.iter().any(|m| m == id)
    }
    pub fn toggle(&mut self, index: usize) {
        let (id, quick) = mode(index);
        let pool = if quick {
            &mut self.quick
        } else {
            &mut self.ranked
        };
        if let Some(i) = pool.iter().position(|m| m == id) {
            pool.remove(i);
        } else {
            pool.push(id.into());
        }
    }
    pub fn empty(&self) -> bool {
        self.ranked.is_empty() && self.quick.is_empty()
    }
    pub fn selected(&self, cursor: usize) -> Self {
        let mut choice = self.clone();
        if choice.empty() {
            choice.toggle(cursor);
        }
        choice
    }
    // A mixed search is a ranked search with additional Quick Play modes.
    pub fn payload(&self) -> Value {
        if self.ranked.is_empty() {
            json!({"quick_play":true,"modes":self.quick})
        } else {
            json!({"quick_play":false,"modes":self.ranked,"quick_play_modes":self.quick})
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_is_only_used_without_marks() {
        let mut s = Search::default();
        assert_eq!(
            s.selected(7).payload(),
            json!({"modes":["4on4"],"quick_play":true})
        );
        s.toggle(1);
        s.toggle(7);
        assert_eq!(
            s.selected(3).payload(),
            json!({"modes":["2on2"],"quick_play":false,"quick_play_modes":["4on4"]})
        );
        assert_eq!(
            s,
            Search::from_beat(&json!({"modes":["2on2"],"qp_modes":["4on4"]}))
        );
        s.toggle(1);
        assert_eq!(
            s,
            Search::from_beat(&json!({"modes":["4on4"],"quick_play":true}))
        );
    }
}
