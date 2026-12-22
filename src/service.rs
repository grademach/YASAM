//! Game-level operations on a Steam client bound to that game. Used by the worker and the CLI.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use indexmap::IndexMap;

use crate::changes::Plan;
use crate::games::Apps;
use crate::model::{AchievementState, GameData, Number, StatKind, StatState};
use crate::schema::{icon_url, load_schema};
use crate::steam::SteamError;

/// A Steam client bound to one game.
pub trait GameClient: Apps {
    fn language(&self) -> String;
    /// Must succeed before any of the achievement or stat calls below.
    fn request_stats(&self) -> Result<(), SteamError>;
    fn achievement_ids(&self) -> Vec<String>;
    /// Whether it is unlocked, and when (0 if unknown).
    fn achievement(&self, id: &str) -> Result<(bool, u32), SteamError>;
    /// `key` is "name", "desc" or "hidden".
    fn achievement_attr(&self, id: &str, key: &str) -> String;
    fn set_achievement(&self, id: &str, achieved: bool) -> Result<(), SteamError>;
    fn stat(&self, id: &str, kind: StatKind) -> Result<Number, SteamError>;
    fn set_stat(&self, id: &str, value: Number) -> Result<(), SteamError>;
    /// Uploads everything set so far.
    fn store(&self) -> Result<(), SteamError>;
    fn global_percentages(&self, ids: &[String]) -> HashMap<String, f64>;
}

pub fn load_game(
    client: &impl GameClient,
    appid: u32,
    steam_root: &Path,
    with_global: bool,
) -> Result<GameData, SteamError> {
    client.request_stats()?;
    let name = client.app_data(appid, "name");
    let ids = client.achievement_ids();
    let percents = if with_global && !ids.is_empty() { client.global_percentages(&ids) } else { HashMap::new() };
    let schema = load_schema(steam_root, appid, &client.language());
    let has_schema = schema.is_some();
    let schema = schema.unwrap_or_default();
    let mut achievements = Vec::with_capacity(ids.len());

    // The schema has the better metadata, but Steam decides which achievements exist.
    let mut missing: HashSet<&String> = ids.iter().collect();
    for d in schema.achievements {
        if !missing.remove(&d.id) {
            continue;
        }
        let (achieved, unlock_time) = client.achievement(&d.id)?;
        achievements.push(AchievementState {
            icon_url: icon_url(appid, &d.icon),
            icon_gray_url: icon_url(appid, &d.icon_gray),
            global_percent: percents.get(&d.id).copied(),
            id: d.id,
            name: d.name,
            description: d.description,
            hidden: d.hidden,
            protected: d.protected,
            achieved,
            unlock_time,
        });
    }
    for id in ids.iter().filter(|id| missing.contains(id)) {
        let (achieved, unlock_time) = client.achievement(id)?;
        let name = client.achievement_attr(id, "name");
        achievements.push(AchievementState {
            id: id.clone(),
            name: if name.is_empty() { id.clone() } else { name },
            description: client.achievement_attr(id, "desc"),
            icon_url: String::new(),
            icon_gray_url: String::new(),
            hidden: client.achievement_attr(id, "hidden") == "1",
            protected: false,
            achieved,
            unlock_time,
            global_percent: percents.get(id).copied(),
        });
    }

    let stats = schema
        .stats
        .into_iter()
        .filter_map(|d| {
            let value = client.stat(&d.id, d.kind).ok()?;
            Some(StatState {
                id: d.id,
                name: d.name,
                kind: d.kind,
                value,
                min: d.min,
                max: d.max,
                increment_only: d.increment_only,
                protected: d.protected,
            })
        })
        .collect();
    Ok(GameData {
        appid,
        name: if name.is_empty() { format!("App {appid}") } else { name },
        achievements,
        stats,
        has_schema,
    })
}

enum Undo<'a> {
    Achievement(&'a str, bool),
    Stat(&'a str, Number),
}

/// Writes staged changes and stores them.
///
/// If any write fails before storing, the values already written are put back, so a later
/// store cannot upload changes the user never saw succeed.
pub fn apply(
    client: &impl GameClient,
    achievements: &Plan,
    stats: &IndexMap<String, Number>,
) -> Result<(), SteamError> {
    let mut undo = Vec::new();
    if let Err(e) = write(client, achievements, stats, &mut undo) {
        for step in undo.into_iter().rev() {
            // Best effort: the first error is the one worth reporting.
            let _ = match step {
                Undo::Achievement(id, before) => client.set_achievement(id, before),
                Undo::Stat(id, before) => client.set_stat(id, before),
            };
        }
        return Err(e);
    }
    if achievements.is_empty() && stats.is_empty() {
        return Ok(());
    }
    client.store()
}

fn write<'a>(
    client: &impl GameClient,
    achievements: &'a Plan,
    stats: &'a IndexMap<String, Number>,
    undo: &mut Vec<Undo<'a>>,
) -> Result<(), SteamError> {
    for (id, &achieved) in achievements {
        let (before, _) = client.achievement(id)?;
        client.set_achievement(id, achieved)?;
        undo.push(Undo::Achievement(id, before));
    }
    for (id, &value) in stats {
        let kind = if matches!(value, Number::Int(_)) { StatKind::Int } else { StatKind::Float };
        let before = client.stat(id, kind)?;
        client.set_stat(id, value)?;
        undo.push(Undo::Stat(id, before));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kv::Map;
    use crate::testutil::{Call, FakeClient, kv, write_schema};

    fn schema() -> Map {
        kv!({"620": {"stats": {
            "1": {"type": "ACHIEVEMENTS", "bits": {
                "0": {"name": "A", "display": {"name": "Alpha", "desc": "First", "icon": "a.jpg",
                                               "icon_gray": "ag.jpg", "hidden": 1}},
                "1": {"name": "B", "permission": 2, "display": {"name": "Beta"}}
            }},
            "2": {"type": "INT", "name": "kills", "min": 0, "max": 10, "display": {"name": "Kills"}}
        }}})
    }

    fn root_with_schema() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        write_schema(dir.path(), 620, &schema());
        dir
    }

    fn plan(entries: &[(&str, bool)]) -> Plan {
        entries.iter().map(|(id, on)| (id.to_string(), *on)).collect()
    }

    fn kills(n: i64) -> IndexMap<String, Number> {
        IndexMap::from([("kills".to_owned(), Number::Int(n))])
    }

    #[test]
    fn load_merges_schema_and_state() {
        let mut client = FakeClient::new(&[("A", Some(123), ""), ("B", None, "")]).with_stat("kills", 4);
        client.percents.insert("A".into(), 12.5);
        let g = load_game(&client, 620, root_with_schema().path(), true).unwrap();
        assert!(g.name == "Portal 2" && g.has_schema);
        let [a, b] = &g.achievements[..] else { panic!("{g:?}") };
        assert_eq!((&*a.id, &*a.name, &*a.description, a.hidden), ("A", "Alpha", "First", true));
        assert_eq!((a.achieved, a.unlock_time, a.global_percent), (true, 123, Some(12.5)));
        assert!(a.icon_url.ends_with("/620/a.jpg") && a.icon_gray_url.ends_with("/620/ag.jpg"));
        assert_eq!((b.protected, b.global_percent), (true, None));
        assert_eq!(g.stats.len(), 1);
        assert_eq!((g.stats[0].value, g.stats[0].max), (Number::Int(4), Some(Number::Int(10))));
    }

    #[test]
    fn load_without_schema() {
        let client = FakeClient::new(&[("X", None, "Ex")]);
        let g = load_game(&client, 620, tempfile::tempdir().unwrap().path(), false).unwrap();
        assert!(!g.has_schema && g.stats.is_empty());
        assert_eq!((&*g.achievements[0].name, &*g.achievements[0].icon_url), ("Ex", ""));
    }

    #[test]
    fn load_reconciles_schema_with_steam() {
        // B is only in the schema, NEW only in Steam, and Steam has no value for the stat.
        let client = FakeClient::new(&[("NEW", None, "New"), ("A", None, "")]);
        let g = load_game(&client, 620, root_with_schema().path(), false).unwrap();
        assert_eq!(g.achievements.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["Alpha", "New"]);
        assert!(g.stats.is_empty());
    }

    #[test]
    fn apply_sets_and_stores() {
        let client = FakeClient::new(&[("A", None, "")]).with_stat("kills", 1);
        apply(&client, &plan(&[("A", true)]), &kills(5)).unwrap();
        let expected =
            [Call::SetAchievement("A".into(), true), Call::SetStat("kills".into(), Number::Int(5)), Call::Store];
        assert_eq!(*client.calls.borrow(), expected);
    }

    #[test]
    fn apply_nothing_does_not_store() {
        let client = FakeClient::new(&[]);
        apply(&client, &Plan::new(), &IndexMap::new()).unwrap();
        assert!(client.calls.borrow().is_empty());
    }

    #[test]
    fn apply_reports_store_failure() {
        let mut client = FakeClient::new(&[("A", None, "")]);
        client.fail_store = true;
        assert!(apply(&client, &plan(&[("A", true)]), &IndexMap::new()).is_err());
    }

    #[test]
    fn apply_rolls_back_achievements() {
        let client = FakeClient::new(&[("A", None, ""), ("B", Some(5), "")]);
        apply(&client, &plan(&[("A", true), ("B", false), ("MISSING", true)]), &IndexMap::new()).unwrap_err();
        assert!(!client.achieved("A") && client.achieved("B"));
        assert_eq!(client.stored(), 0);
    }

    #[test]
    fn apply_rolls_back_stats() {
        let client = FakeClient::new(&[("A", None, "")]).with_stat("kills", 1);
        let mut stats = kills(3);
        stats.insert("missing".into(), Number::Int(1));
        apply(&client, &plan(&[("A", true)]), &stats).unwrap_err();
        assert!(!client.achieved("A"));
        assert_eq!(client.stats.borrow()["kills"], Number::Int(1));
        assert_eq!(client.stored(), 0);
    }
}
