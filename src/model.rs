//! Runtime state of a game's achievements and stats, serializable for the worker protocol.

use std::cmp::{Ordering, Reverse};
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A stat value or limit. Steam stores stats as `i32` or `f32`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    pub fn as_f64(self) -> f64 {
        match self {
            Number::Int(n) => n as f64,
            Number::Float(n) => n,
        }
    }
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Number::Int(n) => n.fmt(f),
            // The shortest text that gives back the same f32: 0.1, not 0.10000000149.
            Number::Float(n) => (*n as f32).fmt(f),
        }
    }
}

// JSON has no NaN or infinity, but a game's float stats can hold them, so those travel as text.
impl Serialize for Number {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Number::Int(n) => s.serialize_i64(*n),
            Number::Float(n) if n.is_finite() => s.serialize_f64(*n),
            Number::Float(n) => s.serialize_str(&n.to_string()),
        }
    }
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Wire {
            Int(i64),
            Float(f64),
            Text(String),
        }
        Ok(match Wire::deserialize(d)? {
            Wire::Int(n) => Number::Int(n),
            Wire::Float(n) => Number::Float(n),
            Wire::Text(s) => Number::Float(s.parse().map_err(serde::de::Error::custom)?),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatKind {
    Int,
    Float,
    AvgRate,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AchievementState {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon_url: String,
    pub icon_gray_url: String,
    pub hidden: bool,
    pub protected: bool,
    pub achieved: bool,
    /// Unix time; 0 if locked or if Steam doesn't know it.
    pub unlock_time: u32,
    pub global_percent: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatState {
    pub id: String,
    pub name: String,
    pub kind: StatKind,
    pub value: Number,
    pub min: Option<Number>,
    pub max: Option<Number>,
    pub increment_only: bool,
    pub protected: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameData {
    pub appid: u32,
    pub name: String,
    pub achievements: Vec<AchievementState>,
    pub stats: Vec<StatState>,
    pub has_schema: bool,
}

impl GameData {
    pub fn achievement(&self, id: &str) -> Option<&AchievementState> {
        self.achievements.iter().find(|a| a.id == id)
    }

    pub fn unlocked_count(&self) -> usize {
        self.achievements.iter().filter(|a| a.achieved).count()
    }
}

/// How a list of achievements is ordered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortBy {
    /// As the game defines them.
    Game,
    Rarest,
    MostCommon,
    /// Most recently unlocked first, then unlocked at an unknown time, then locked.
    Unlocked,
    Name,
}

impl SortBy {
    /// Equal means "keep the game's order", so this is meant for stable sorts.
    pub fn compare(self, a: &AchievementState, b: &AchievementState) -> Ordering {
        let by_percent = |compare: fn(&f64, &f64) -> Ordering| match (a.global_percent, b.global_percent) {
            (Some(a), Some(b)) => compare(&a, &b),
            // Unknown goes last either way.
            (a, b) => b.is_some().cmp(&a.is_some()),
        };
        match self {
            SortBy::Game => Ordering::Equal,
            SortBy::Rarest => by_percent(f64::total_cmp),
            SortBy::MostCommon => by_percent(|a, b| b.total_cmp(a)),
            SortBy::Unlocked => Reverse((a.achieved, a.unlock_time)).cmp(&Reverse((b.achieved, b.unlock_time))),
            SortBy::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{ach, game, stat};

    #[test]
    fn game_data_roundtrip() {
        let mut float = stat("f", Number::Float(2.0));
        float.kind = StatKind::AvgRate;
        float.min = Some(Number::Int(0));
        let mut a = ach("a", Some(3));
        a.global_percent = Some(12.5);
        let g = game(vec![a], vec![stat("s", Number::Int(2)), float]);
        let json = serde_json::to_string(&g).unwrap();
        assert_eq!(serde_json::from_str::<GameData>(&json).unwrap(), g);
    }

    #[test]
    fn non_finite_floats_survive_json() {
        for n in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let json = serde_json::to_string(&Number::Float(n)).unwrap();
            let back: Number = serde_json::from_str(&json).unwrap();
            assert_eq!(back.as_f64().to_bits(), n.to_bits());
        }
    }

    #[test]
    fn sorting() {
        let with = |id, unlocked, global_percent| AchievementState { global_percent, ..ach(id, unlocked) };
        let list = [
            with("c", None, Some(50.0)),
            with("a", Some(0), None),
            with("d", Some(20), Some(5.0)),
            with("b", Some(30), Some(90.0)),
            with("e", None, None),
        ];
        let sorted = |by: SortBy| {
            let mut list = list.to_vec();
            list.sort_by(|a, b| by.compare(a, b));
            list.into_iter().map(|a| a.id).collect::<String>()
        };
        assert_eq!(sorted(SortBy::Game), "cadbe");
        assert_eq!(sorted(SortBy::Rarest), "dcbae");
        assert_eq!(sorted(SortBy::MostCommon), "bcdae");
        assert_eq!(sorted(SortBy::Unlocked), "bdace");
        assert_eq!(sorted(SortBy::Name), "abcde");
    }

    #[test]
    fn display() {
        assert_eq!(Number::Int(-3).to_string(), "-3");
        assert_eq!(Number::Float(0.1f32.into()).to_string(), "0.1");
        assert_eq!(Number::Float(2.0).to_string(), "2");
        assert_eq!(Number::Float(1234567.0).to_string(), "1234567");
    }
}
