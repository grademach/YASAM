//! Achievement and stat definitions from Steam's UserGameStatsSchema_<appid>.bin.

use std::path::{Path, PathBuf};

use crate::kv::{Map, Value, load_binary};
use crate::model::{Number, StatKind};

const ICON_BASE: &str = "https://cdn.steamstatic.com/steamcommunity/public/images/apps";

#[derive(Debug)]
pub struct AchievementDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon: String,
    pub icon_gray: String,
    pub hidden: bool,
    pub protected: bool,
}

#[derive(Debug)]
pub struct StatDef {
    pub id: String,
    pub name: String,
    pub kind: StatKind,
    pub min: Option<Number>,
    pub max: Option<Number>,
    pub increment_only: bool,
    pub protected: bool,
}

#[derive(Debug, Default)]
pub struct Schema {
    pub achievements: Vec<AchievementDef>,
    pub stats: Vec<StatDef>,
}

enum Entry {
    Achievements,
    Stat(StatKind),
}

pub fn icon_url(appid: u32, icon: &str) -> String {
    if icon.is_empty() { String::new() } else { format!("{ICON_BASE}/{appid}/{icon}") }
}

fn localized(node: Option<&Value>, language: &str, fallback: &str) -> String {
    let text = match node {
        Some(Value::Map(by_language)) => {
            [language, "english"].iter().filter_map(|lang| by_language.get(*lang)?.as_str()).find(|s| !s.is_empty())
        }
        Some(Value::Str(s)) if !s.is_empty() => Some(s.as_str()),
        _ => None,
    };
    text.unwrap_or(fallback).to_owned()
}

fn text(node: &Map, key: &str) -> String {
    node.get(key).map(Value::to_string).unwrap_or_default()
}

fn int(node: &Map, key: &str) -> i64 {
    node.get(key).and_then(Value::as_f64).unwrap_or(0.0) as i64
}

fn limit(node: &Map, key: &str, kind: StatKind) -> Option<Number> {
    let n = node.get(key)?.as_f64()?;
    Some(if kind == StatKind::Int { Number::Int(n as i64) } else { Number::Float(n) })
}

/// Any of the low two permission bits means only the game's servers may write it.
fn protected(node: &Map) -> bool {
    int(node, "permission") & 3 != 0
}

fn entry_type(stat: &Map) -> Option<Entry> {
    let named = stat.get("type").and_then(Value::as_str).map(str::to_ascii_uppercase);
    let code = match named.as_deref() {
        Some("INT") => 1,
        Some("FLOAT") => 2,
        Some("AVGRATE") => 3,
        Some("ACHIEVEMENTS" | "GROUPACHIEVEMENTS") => 4,
        _ if stat.contains_key("type_int") => int(stat, "type_int"),
        _ => int(stat, "type"),
    };
    match code {
        1 => Some(Entry::Stat(StatKind::Int)),
        2 => Some(Entry::Stat(StatKind::Float)),
        3 => Some(Entry::Stat(StatKind::AvgRate)),
        4 | 5 => Some(Entry::Achievements),
        _ => None,
    }
}

pub fn parse_schema(root: &Map, appid: u32, language: &str) -> Schema {
    let mut schema = Schema::default();
    let empty = Map::new();
    let child = |node: &Map, key: &str| node.get(key).and_then(Value::as_map).cloned().unwrap_or_default();
    let stats = root
        .get(&appid.to_string())
        .and_then(Value::as_map)
        .and_then(|game| game.get("stats")?.as_map())
        .unwrap_or(&empty);

    for stat in stats.values().filter_map(Value::as_map) {
        match entry_type(stat) {
            Some(Entry::Achievements) => {
                for bit in child(stat, "bits").values().filter_map(Value::as_map) {
                    let id = text(bit, "name");
                    if id.is_empty() {
                        continue;
                    }
                    let display = child(bit, "display");
                    schema.achievements.push(AchievementDef {
                        name: localized(display.get("name"), language, &id),
                        description: localized(display.get("desc"), language, ""),
                        icon: text(&display, "icon"),
                        icon_gray: text(&display, "icon_gray"),
                        hidden: int(&display, "hidden") != 0,
                        protected: protected(bit),
                        id,
                    });
                }
            }
            Some(Entry::Stat(kind)) => {
                let id = text(stat, "name");
                if id.is_empty() {
                    continue;
                }
                schema.stats.push(StatDef {
                    name: localized(child(stat, "display").get("name"), language, &id),
                    kind,
                    min: limit(stat, "min", kind),
                    max: limit(stat, "max", kind),
                    increment_only: int(stat, "incrementonly") != 0,
                    protected: protected(stat),
                    id,
                });
            }
            None => {}
        }
    }
    schema
}

pub fn schema_path(steam_root: &Path, appid: u32) -> PathBuf {
    steam_root.join(format!("appcache/stats/UserGameStatsSchema_{appid}.bin"))
}

/// Returns `None` if Steam has no readable schema for the game.
pub fn load_schema(steam_root: &Path, appid: u32, language: &str) -> Option<Schema> {
    let root = load_binary(&schema_path(steam_root, appid)).ok()?;
    Some(parse_schema(&root, appid, language))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{kv, write_schema};

    fn root() -> Map {
        kv!({"620": {"stats": {
            "1": {
                "type": "ACHIEVEMENTS",
                "bits": {
                    "0": {
                        "name": "ACH.A",
                        "display": {
                            "name": {"english": "Wake Up", "spanish": "Despierta", "token": "T"},
                            "desc": {"english": "Survive"},
                            "icon": "a.jpg",
                            "icon_gray": "a_gray.jpg",
                            "hidden": "1"
                        }
                    },
                    "1": {"name": "ACH.B", "permission": 2, "display": {"name": "Plain", "hidden": 0}}
                }
            },
            "2": {"type": "INT", "name": "kills", "min": 0, "max": 100, "default": 3, "incrementonly": 1,
                  "display": {"name": "Kills"}},
            "3": {"type": "FLOAT", "name": "dist", "min": "0.5", "permission": 1}
        }}})
    }

    #[test]
    fn parses_achievement_bits() {
        let s = parse_schema(&root(), 620, "spanish");
        let [a, b] = &s.achievements[..] else { panic!("{s:?}") };
        assert_eq!((&*a.id, &*a.name, &*a.description), ("ACH.A", "Despierta", "Survive"));
        assert_eq!((&*a.icon, &*a.icon_gray, a.hidden), ("a.jpg", "a_gray.jpg", true));
        assert_eq!((&*b.name, &*b.description, b.hidden), ("Plain", "", false));
    }

    #[test]
    fn localized_falls_back_to_english_then_id() {
        assert_eq!(parse_schema(&root(), 620, "german").achievements[0].name, "Wake Up");
        let bare = kv!({"1": {"stats": {"1": {"type": "ACHIEVEMENTS", "bits": {"0": {"name": "X", "display": {}}}}}}});
        assert_eq!(parse_schema(&bare, 1, "english").achievements[0].name, "X");
    }

    #[test]
    fn old_int_types() {
        let root = kv!({"7": {"stats": {
            "1": {"type_int": 4, "bits": {"0": {"name": "OLD", "display": {"name": "Old"}}}},
            "2": {"type": 2, "name": "f"},
            "3": {"type": "3", "name": "avg"}
        }}});
        let s = parse_schema(&root, 7, "english");
        assert_eq!(s.achievements[0].id, "OLD");
        let kinds: Vec<_> = s.stats.iter().map(|x| (&*x.id, x.kind)).collect();
        assert_eq!(kinds, [("f", StatKind::Float), ("avg", StatKind::AvgRate)]);
    }

    #[test]
    fn stat_limits_and_flags() {
        let s = parse_schema(&root(), 620, "english");
        let [kills, dist] = &s.stats[..] else { panic!("{s:?}") };
        assert_eq!((&*kills.id, &*kills.name, kills.kind), ("kills", "Kills", StatKind::Int));
        assert_eq!((kills.min, kills.max), (Some(Number::Int(0)), Some(Number::Int(100))));
        assert!(kills.increment_only);
        assert_eq!((&*dist.name, dist.kind), ("dist", StatKind::Float));
        assert_eq!((dist.min, dist.max), (Some(Number::Float(0.5)), None));
        assert!(!dist.increment_only);
    }

    #[test]
    fn protected_permission() {
        let s = parse_schema(&root(), 620, "english");
        assert_eq!(s.achievements.iter().map(|a| a.protected).collect::<Vec<_>>(), [false, true]);
        assert_eq!(s.stats.iter().map(|x| x.protected).collect::<Vec<_>>(), [false, true]);
    }

    #[test]
    fn load_schema_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_schema(dir.path(), 620, "english").is_none());
        write_schema(dir.path(), 620, &root());
        assert_eq!(load_schema(dir.path(), 620, "english").unwrap().achievements.len(), 2);
    }

    #[test]
    fn icon_urls() {
        assert_eq!(icon_url(620, "a.jpg"), "https://cdn.steamstatic.com/steamcommunity/public/images/apps/620/a.jpg");
        assert_eq!(icon_url(620, ""), "");
    }
}
