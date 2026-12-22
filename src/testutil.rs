//! Fakes, factories and writers for Steam's file formats, shared by the tests.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use indexmap::IndexMap;

use crate::games::Apps;
use crate::kv::{Map, Value};
use crate::model::{AchievementState, GameData, Number, StatKind, StatState};
use crate::schema::schema_path;
use crate::service::GameClient;
use crate::steam::SteamError;

/// Builds a KeyValues map from JSON-like syntax.
macro_rules! kv {
    ({$($key:literal: $value:tt),* $(,)?}) => {
        $crate::kv::Map::from_iter([$(($key.to_owned(), $crate::testutil::kv!(@value $value))),*])
    };
    (@value {$($body:tt)*}) => { $crate::kv::Value::Map($crate::testutil::kv!({$($body)*})) };
    (@value $value:expr) => { $crate::kv::Value::from($value) };
    ({$($key:literal: $value:expr),* $(,)?}) => {
        $crate::kv::Map::from_iter([$(($key.to_owned(), $crate::kv::Value::from($value))),*])
    };
}
pub(crate) use kv;

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_owned())
    }
}

impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Value::Int(v.into())
    }
}

impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Value::UInt(v)
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Float(v)
    }
}

/// Writes binary KeyValues.
pub fn dumps(map: &Map) -> Vec<u8> {
    let mut out = Vec::new();
    for (key, value) in map {
        let (kind, payload) = match value {
            Value::Map(m) => (0, dumps(m)),
            Value::Str(s) => (1, [s.as_bytes(), b"\0"].concat()),
            Value::Int(n) => (2, i32::try_from(*n).unwrap().to_le_bytes().to_vec()),
            Value::Float(n) => (3, (*n as f32).to_le_bytes().to_vec()),
            Value::UInt(n) => (7, n.to_le_bytes().to_vec()),
        };
        out.push(kind);
        out.extend(key.as_bytes());
        out.push(0);
        out.extend(payload);
    }
    out.push(8);
    out
}

pub fn packageinfo(packages: &[(u32, Map)], magic: u32) -> Vec<u8> {
    let mut out = [magic.to_le_bytes(), 1u32.to_le_bytes()].concat();
    for (id, kv) in packages {
        out.extend(id.to_le_bytes());
        out.extend([0; 20]);
        out.extend(7u32.to_le_bytes());
        if magic == 0x0656_5528 {
            out.extend([0; 8]);
        }
        out.extend(dumps(kv));
    }
    out.extend(u32::MAX.to_le_bytes());
    out
}

pub fn write_schema(steam_root: &Path, appid: u32, schema: &Map) {
    let path = schema_path(steam_root, appid);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, dumps(schema)).unwrap();
}

/// An achievement, unlocked if it has an unlock time.
pub fn ach(id: &str, unlocked: Option<u32>) -> AchievementState {
    AchievementState {
        id: id.to_owned(),
        name: id.to_uppercase(),
        description: String::new(),
        icon_url: String::new(),
        icon_gray_url: String::new(),
        hidden: false,
        protected: false,
        achieved: unlocked.is_some(),
        unlock_time: unlocked.unwrap_or(0),
        global_percent: None,
    }
}

pub fn protected(id: &str, unlocked: Option<u32>) -> AchievementState {
    AchievementState { protected: true, ..ach(id, unlocked) }
}

pub fn stat(id: &str, value: Number) -> StatState {
    StatState {
        id: id.to_owned(),
        name: id.to_owned(),
        kind: if matches!(value, Number::Int(_)) { StatKind::Int } else { StatKind::Float },
        value,
        min: None,
        max: None,
        increment_only: false,
        protected: false,
    }
}

pub fn game(achievements: Vec<AchievementState>, stats: Vec<StatState>) -> GameData {
    GameData { appid: 620, name: "Portal 2".to_owned(), achievements, stats, has_schema: true }
}

#[derive(Debug, PartialEq)]
pub enum Call {
    SetAchievement(String, bool),
    SetStat(String, Number),
    Store,
}

struct FakeAchievement {
    unlocked: Option<u32>,
    name: String,
}

/// Steam client for one game.
#[derive(Default)]
pub struct FakeClient {
    achievements: RefCell<IndexMap<String, FakeAchievement>>,
    pub stats: RefCell<HashMap<String, Number>>,
    pub percents: HashMap<String, f64>,
    pub fail_store: bool,
    /// Every write, in order.
    pub calls: RefCell<Vec<Call>>,
}

impl FakeClient {
    /// Achievements as (id, unlock time if unlocked, name).
    pub fn new(achievements: &[(&str, Option<u32>, &str)]) -> Self {
        let achievements = achievements
            .iter()
            .map(|(id, unlocked, name)| {
                (id.to_string(), FakeAchievement { unlocked: *unlocked, name: name.to_string() })
            })
            .collect();
        FakeClient { achievements: RefCell::new(achievements), ..Default::default() }
    }

    pub fn with_stat(self, id: &str, value: i64) -> Self {
        self.stats.borrow_mut().insert(id.to_owned(), Number::Int(value));
        self
    }

    pub fn achieved(&self, id: &str) -> bool {
        self.achievements.borrow()[id].unlocked.is_some()
    }

    pub fn stored(&self) -> usize {
        self.calls.borrow().iter().filter(|c| **c == Call::Store).count()
    }
}

fn unknown(id: &str) -> SteamError {
    SteamError::new(format!("Unknown {id}"))
}

impl Apps for FakeClient {
    fn owns(&self, _appid: u32) -> bool {
        true
    }

    fn app_data(&self, _appid: u32, key: &str) -> String {
        if key == "name" { "Portal 2".to_owned() } else { String::new() }
    }
}

impl GameClient for FakeClient {
    fn language(&self) -> String {
        "english".to_owned()
    }

    fn request_stats(&self) -> Result<(), SteamError> {
        Ok(())
    }

    fn achievement_ids(&self) -> Vec<String> {
        self.achievements.borrow().keys().cloned().collect()
    }

    fn achievement(&self, id: &str) -> Result<(bool, u32), SteamError> {
        let achievements = self.achievements.borrow();
        let a = achievements.get(id).ok_or_else(|| unknown(id))?;
        Ok((a.unlocked.is_some(), a.unlocked.unwrap_or(0)))
    }

    fn achievement_attr(&self, id: &str, key: &str) -> String {
        if key == "name" { self.achievements.borrow()[id].name.clone() } else { String::new() }
    }

    fn set_achievement(&self, id: &str, achieved: bool) -> Result<(), SteamError> {
        let mut achievements = self.achievements.borrow_mut();
        achievements.get_mut(id).ok_or_else(|| unknown(id))?.unlocked = achieved.then_some(1_700_000_000);
        self.calls.borrow_mut().push(Call::SetAchievement(id.to_owned(), achieved));
        Ok(())
    }

    fn stat(&self, id: &str, _kind: StatKind) -> Result<Number, SteamError> {
        self.stats.borrow().get(id).copied().ok_or_else(|| unknown(id))
    }

    fn set_stat(&self, id: &str, value: Number) -> Result<(), SteamError> {
        self.stats.borrow_mut().insert(id.to_owned(), value);
        self.calls.borrow_mut().push(Call::SetStat(id.to_owned(), value));
        Ok(())
    }

    fn store(&self) -> Result<(), SteamError> {
        if self.fail_store {
            return Err(SteamError::new("Steam rejected the changes (result 8)."));
        }
        self.calls.borrow_mut().push(Call::Store);
        Ok(())
    }

    fn global_percentages(&self, ids: &[String]) -> HashMap<String, f64> {
        self.percents.iter().filter(|(id, _)| ids.contains(id)).map(|(id, p)| (id.clone(), *p)).collect()
    }
}
