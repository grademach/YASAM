//! Pure planning logic: what an action would change. Shared by the GUI and the CLI.

use std::cmp::Reverse;

use indexmap::IndexMap;

use crate::model::{AchievementState, GameData, Number, StatKind, StatState};

pub const CHEAT_DISCLAIMER: &str = "This is a simple timestamp match, not cheat detection. It selects every \
    unlocked achievement whose unlock time is within the chosen window of the one you picked. It does not use any \
    advanced heuristics, so achievements you earned legitimately at the same moment will be selected too, and \
    cheated ones unlocked at other times will not. Review the list before applying.";

/// Achievement id to its wanted state (`true` = unlocked).
pub type Plan = IndexMap<String, bool>;

/// Everything that isn't already in the wanted state and may be changed.
pub fn plan_all(achievements: &[AchievementState], achieved: bool) -> Plan {
    achievements.iter().filter(|a| !a.protected && a.achieved != achieved).map(|a| (a.id.clone(), achieved)).collect()
}

/// Unlocked, editable achievements whose unlock time is within `tolerance` seconds of the anchor's.
pub fn same_time<'a>(
    achievements: &'a [AchievementState],
    anchor_id: &str,
    tolerance: u32,
) -> Result<Vec<&'a AchievementState>, String> {
    let anchor =
        achievements.iter().find(|a| a.id == anchor_id).ok_or_else(|| format!("Unknown achievement {anchor_id}"))?;
    if !anchor.achieved || anchor.unlock_time == 0 {
        return Err(format!("{} is not unlocked, or Steam has no unlock time for it", anchor.name));
    }
    let mut matches: Vec<_> = achievements
        .iter()
        .filter(|a| a.achieved && !a.protected && a.unlock_time > 0)
        .filter(|a| a.unlock_time.abs_diff(anchor.unlock_time) <= tolerance)
        .collect();
    matches.sort_by_cached_key(|a| (a.unlock_time, a.name.to_lowercase()));
    Ok(matches)
}

/// Achievements unlocked at a known time, most recent first.
pub fn unlocked_with_time(achievements: &[AchievementState]) -> Vec<&AchievementState> {
    let mut found: Vec<_> = achievements.iter().filter(|a| a.achieved && a.unlock_time > 0).collect();
    found.sort_by_cached_key(|a| (Reverse(a.unlock_time), a.name.to_lowercase()));
    found
}

/// Parses text typed for a stat and checks it against the stat's rules.
pub fn validate_stat(s: &StatState, raw: &str) -> Result<Number, String> {
    let fail = |why: String| Err(format!("{}: {why}", s.name));
    let Some(number) = raw.trim().parse::<f64>().ok().filter(|n| n.is_finite()) else {
        return fail("enter a number".into());
    };
    let (value, fits) = if s.kind == StatKind::Int {
        if number.fract() != 0.0 {
            return fail("must be a whole number".into());
        }
        (Number::Int(number as i64), i32::try_from(number as i64).is_ok())
    } else {
        // Steam keeps an f32, so compare and stage what it would actually store.
        let stored = number as f32;
        (Number::Float(stored.into()), stored.is_finite())
    };
    if let Some(min) = s.min.filter(|min| number < min.as_f64()) {
        return fail(format!("must be at least {min}"));
    }
    if let Some(max) = s.max.filter(|max| number > max.as_f64()) {
        return fail(format!("must be at most {max}"));
    }
    if !fits {
        return fail("is too large for Steam to store".into());
    }
    if s.increment_only && value.as_f64() < s.value.as_f64() {
        return fail(format!("this stat can only increase (currently {})", s.value));
    }
    Ok(value)
}

/// Staged edits; an entry exists only while it differs from the current state.
#[derive(Debug, Default)]
pub struct PendingChanges {
    pub achievements: Plan,
    pub stats: IndexMap<String, Number>,
}

/// Staged edits resolved against a game, for showing to the user.
pub struct Summary<'a> {
    pub unlock: Vec<&'a AchievementState>,
    pub lock: Vec<&'a AchievementState>,
    pub stats: Vec<(&'a StatState, Number)>,
}

impl PendingChanges {
    pub fn count(&self) -> usize {
        self.achievements.len() + self.stats.len()
    }

    pub fn set_achievement(&mut self, a: &AchievementState, achieved: bool) {
        if a.protected {
            return;
        }
        if a.achieved == achieved {
            self.achievements.shift_remove(&a.id);
        } else {
            self.achievements.insert(a.id.clone(), achieved);
        }
    }

    pub fn update(&mut self, plan: &Plan, game: &GameData) {
        for (id, &achieved) in plan {
            if let Some(a) = game.achievement(id) {
                self.set_achievement(a, achieved);
            }
        }
    }

    pub fn set_stat(&mut self, s: &StatState, value: Number) {
        if s.protected {
            return;
        }
        if value == s.value {
            self.stats.shift_remove(&s.id);
        } else {
            self.stats.insert(s.id.clone(), value);
        }
    }

    pub fn unset_stat(&mut self, id: &str) {
        self.stats.shift_remove(id);
    }

    pub fn target_achieved(&self, a: &AchievementState) -> bool {
        self.achievements.get(&a.id).copied().unwrap_or(a.achieved)
    }

    pub fn clear(&mut self) {
        self.achievements.clear();
        self.stats.clear();
    }

    pub fn summary<'a>(&self, game: &'a GameData) -> Summary<'a> {
        let (unlock, lock) = split_plan(&self.achievements, game);
        let stats = game.stats.iter().filter_map(|s| Some((s, *self.stats.get(&s.id)?))).collect();
        Summary { unlock, lock, stats }
    }
}

/// The achievements a plan unlocks and the ones it locks, in the game's order.
pub fn split_plan<'a>(plan: &Plan, game: &'a GameData) -> (Vec<&'a AchievementState>, Vec<&'a AchievementState>) {
    game.achievements.iter().filter(|a| plan.contains_key(&a.id)).partition(|a| plan[&a.id])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{ach, game, protected, stat};

    fn plan(entries: &[(&str, bool)]) -> Plan {
        entries.iter().map(|(id, on)| (id.to_string(), *on)).collect()
    }

    fn ids(achievements: &[&AchievementState]) -> Vec<String> {
        achievements.iter().map(|a| a.id.clone()).collect()
    }

    #[test]
    fn plan_all_skips_protected_and_noops() {
        let achs = [ach("a", None), ach("b", Some(5)), protected("c", None)];
        assert_eq!(plan_all(&achs, true), plan(&[("a", true)]));
        assert_eq!(plan_all(&achs, false), plan(&[("b", false)]));
    }

    #[test]
    fn pending_drops_noops() {
        let a = ach("a", Some(1));
        let mut p = PendingChanges::default();
        p.set_achievement(&a, false);
        assert_eq!((&p.achievements, p.count()), (&plan(&[("a", false)]), 1));
        p.set_achievement(&a, true);
        assert_eq!(p.count(), 0);
    }

    #[test]
    fn pending_ignores_protected() {
        let mut p = PendingChanges::default();
        p.set_achievement(&protected("a", None), true);
        let mut s = stat("s", Number::Int(0));
        s.protected = true;
        p.set_stat(&s, Number::Int(5));
        assert_eq!(p.count(), 0);
    }

    #[test]
    fn pending_summary() {
        let g = game(vec![ach("a", None), ach("b", Some(3)), ach("c", None)], vec![stat("kills", Number::Int(1))]);
        let mut p = PendingChanges::default();
        p.update(&plan(&[("a", true), ("b", false), ("missing", true)]), &g);
        p.set_stat(&g.stats[0], Number::Int(9));
        p.unset_stat(&g.stats[0].id);
        assert!(p.stats.is_empty());
        p.set_stat(&g.stats[0], Number::Int(9));
        let s = p.summary(&g);
        assert_eq!((ids(&s.unlock), ids(&s.lock)), (vec!["a".into()], vec!["b".into()]));
        assert_eq!(s.stats, [(&g.stats[0], Number::Int(9))]);
        assert_eq!(p.count(), 3);
        p.clear();
        assert_eq!(p.count(), 0);
    }

    #[test]
    fn same_time_exact() {
        let achs = [
            ach("a", Some(1000)),
            ach("b", Some(1000)),
            ach("c", Some(1001)),
            ach("d", None),
            protected("e", Some(1000)),
        ];
        assert_eq!(ids(&same_time(&achs, "a", 0).unwrap()), ["a", "b"]);
    }

    #[test]
    fn same_time_tolerance() {
        let achs = [ach("a", Some(1000)), ach("b", Some(1030)), ach("c", Some(970)), ach("d", Some(1100))];
        assert_eq!(ids(&same_time(&achs, "a", 30).unwrap()), ["c", "a", "b"]);
    }

    #[test]
    fn same_time_rejects_bad_anchors() {
        assert!(same_time(&[ach("a", None)], "a", 0).is_err());
        assert!(same_time(&[ach("a", Some(0))], "a", 0).is_err());
        assert!(same_time(&[ach("a", Some(5))], "missing", 0).is_err());
    }

    #[test]
    fn unlocked_most_recent_first() {
        let achs = [ach("a", Some(1)), ach("b", None), ach("c", Some(9)), ach("d", Some(0))];
        assert_eq!(ids(&unlocked_with_time(&achs)), ["c", "a"]);
    }

    #[track_caller]
    fn rejects(s: &StatState, raw: &str, why: &str) {
        let e = validate_stat(s, raw).unwrap_err();
        assert!(e.contains(why), "{e}");
    }

    #[test]
    fn stat_bounds() {
        let mut s = stat("k", Number::Int(5));
        (s.min, s.max) = (Some(Number::Int(0)), Some(Number::Int(10)));
        assert_eq!(validate_stat(&s, " 7 "), Ok(Number::Int(7)));
        rejects(&s, "11", "at most 10");
        rejects(&s, "-1", "at least 0");
        for bad in ["abc", "", "nan", "inf"] {
            rejects(&s, bad, "enter a number");
        }
    }

    #[test]
    fn stat_increment_only() {
        let mut s = stat("k", Number::Int(5));
        s.increment_only = true;
        assert_eq!(validate_stat(&s, "6"), Ok(Number::Int(6)));
        rejects(&s, "4", "only increase");
    }

    #[test]
    fn stat_must_fit() {
        rejects(&stat("k", Number::Int(0)), "1.5", "whole number");
        rejects(&stat("k", Number::Int(0)), "5000000000", "too large");
        rejects(&stat("f", Number::Float(0.0)), "1e300", "too large");
        assert_eq!(validate_stat(&stat("f", Number::Float(0.0)), "1.5"), Ok(Number::Float(1.5)));
    }

    #[test]
    fn retyping_a_float_is_not_a_change() {
        let mut s = stat("f", Number::Float(0.1f32.into()));
        s.increment_only = true;
        s.max = Some(Number::Float(0.1));
        let mut p = PendingChanges::default();
        p.set_stat(&s, validate_stat(&s, "0.1").unwrap());
        assert_eq!(p.count(), 0);
    }
}
