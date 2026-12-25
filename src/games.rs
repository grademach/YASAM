//! Detect the games the logged-in account owns, using only the Steam client's local caches.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::packageinfo::package_app_ids;

pub const COVER: &str = "library_600x900.jpg";
pub const HERO: &str = "library_hero.jpg";
const STORE_ART: &str = "https://shared.cloudflare.steamstatic.com/store_item_assets/steam/apps";

/// What the Steam client knows about apps.
pub trait Apps {
    fn owns(&self, appid: u32) -> bool;
    /// Empty if Steam doesn't have the value.
    fn app_data(&self, appid: u32, key: &str) -> String;
}

#[derive(Clone, Debug)]
pub struct GameInfo {
    pub appid: u32,
    pub name: String,
    pub has_achievements: bool,
    pub installed: bool,
    pub cover: Option<PathBuf>,
}

fn schema_ids(steam_root: &Path) -> BTreeSet<u32> {
    let Ok(entries) = fs::read_dir(steam_root.join("appcache/stats")) else {
        return BTreeSet::new();
    };
    entries
        .flatten()
        .filter_map(|e| {
            e.file_name().to_str()?.strip_prefix("UserGameStatsSchema_")?.strip_suffix(".bin")?.parse().ok()
        })
        .collect()
}

/// The folders Steam installs games to, from a text KeyValues file.
fn library_folders(steam_root: &Path) -> Vec<PathBuf> {
    let text = fs::read_to_string(steam_root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
    let paths = text.lines().filter_map(|line| {
        let path = line.trim().strip_prefix("\"path\"")?.trim().strip_prefix('"')?.strip_suffix('"')?;
        Some(PathBuf::from(path.replace("\\\"", "\"").replace("\\\\", "\\")))
    });
    paths.chain([steam_root.to_owned()]).collect()
}

fn installed_ids(steam_root: &Path) -> BTreeSet<u32> {
    let folders = library_folders(steam_root);
    let files = folders.iter().filter_map(|folder| fs::read_dir(folder.join("steamapps")).ok()).flatten().flatten();
    files
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("appmanifest_")?.strip_suffix(".acf")?.parse().ok())
        .collect()
}

fn packaged_ids(steam_root: &Path) -> BTreeSet<u32> {
    fs::read(steam_root.join("appcache/packageinfo.vdf"))
        .ok()
        .and_then(|data| package_app_ids(&data))
        .unwrap_or_default()
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut entries: Vec<_> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    entries.sort();
    entries
        .iter()
        .find(|p| p.is_file() && p.ends_with(name))
        .cloned()
        .or_else(|| entries.iter().filter(|p| p.is_dir() && !p.is_symlink()).find_map(|p| find_file(p, name)))
}

/// Artwork from Steam's own library cache, which may sit in a hashed subfolder.
pub fn local_art(steam_root: &Path, appid: u32, name: &str) -> Option<PathBuf> {
    find_file(&steam_root.join(format!("appcache/librarycache/{appid}")), name)
}

pub fn store_art_url(appid: u32, name: &str) -> String {
    format!("{STORE_ART}/{appid}/{name}")
}

pub fn list_owned_games(apps: &impl Apps, steam_root: &Path) -> Vec<GameInfo> {
    let with_schema = schema_ids(steam_root);
    let candidates = packaged_ids(steam_root);
    let installed = installed_ids(steam_root);
    let mut games: Vec<_> = candidates
        .union(&with_schema)
        .copied()
        .filter(|&appid| apps.owns(appid))
        .filter(|&appid| matches!(&*apps.app_data(appid, "type").to_lowercase(), "game" | "application"))
        .map(|appid| {
            let name = apps.app_data(appid, "name");
            GameInfo {
                appid,
                name: if name.is_empty() { format!("App {appid}") } else { name },
                has_achievements: with_schema.contains(&appid)
                    || apps.app_data(appid, "community_visible_stats") == "1",
                installed: installed.contains(&appid),
                cover: local_art(steam_root, appid, COVER),
            }
        })
        .collect();
    games.sort_by_cached_key(|g| (g.name.to_lowercase(), g.appid));
    games
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::testutil::{kv, packageinfo, write_schema};

    /// Apps by id: (name, type, community_visible_stats), all owned unless listed otherwise.
    #[derive(Default)]
    struct FakeApps {
        apps: HashMap<u32, [&'static str; 3]>,
        not_owned: Vec<u32>,
    }

    impl Apps for FakeApps {
        fn owns(&self, appid: u32) -> bool {
            self.apps.contains_key(&appid) && !self.not_owned.contains(&appid)
        }

        fn app_data(&self, appid: u32, key: &str) -> String {
            let column = ["name", "type", "community_visible_stats"].iter().position(|k| *k == key).unwrap();
            self.apps.get(&appid).map(|a| a[column].to_owned()).unwrap_or_default()
        }
    }

    fn steam_root(apps: &[i32]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("appcache/stats")).unwrap();
        let ids = apps.iter().map(|&id| (id.to_string(), crate::kv::Value::from(id))).collect();
        let mut package = kv!({"1": {"appids": {}}});
        let crate::kv::Value::Map(one) = &mut package["1"] else { unreachable!() };
        one["appids"] = crate::kv::Value::Map(ids);
        fs::write(dir.path().join("appcache/packageinfo.vdf"), packageinfo(&[(1, package)], 0x0656_5528)).unwrap();
        dir
    }

    fn touch(path: PathBuf) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "x").unwrap();
        path
    }

    #[test]
    fn lists_only_owned_games_and_apps() {
        let root = steam_root(&[10, 20, 30, 40, 50]);
        let apps = FakeApps {
            apps: HashMap::from([
                (10, ["Zeta", "Game", ""]),
                (20, ["alpha", "game", ""]),
                (30, ["Proton", "Tool", ""]),
                (40, ["Wallpaper", "Application", ""]),
                (50, ["Not mine", "Game", ""]),
            ]),
            not_owned: vec![50],
        };
        let games = list_owned_games(&apps, root.path());
        let found: Vec<_> = games.iter().map(|g| (g.appid, &*g.name)).collect();
        assert_eq!(found, [(20, "alpha"), (40, "Wallpaper"), (10, "Zeta")]);
    }

    #[test]
    fn schema_files_add_candidates_and_hint_at_achievements() {
        let root = steam_root(&[10, 20]);
        write_schema(root.path(), 30, &kv!({}));
        let apps = FakeApps {
            apps: HashMap::from([(10, ["A", "game", "1"]), (20, ["", "game", ""]), (30, ["C", "game", ""])]),
            ..Default::default()
        };
        let games = list_owned_games(&apps, root.path());
        let found: Vec<_> = games.iter().map(|g| (&*g.name, g.has_achievements)).collect();
        assert_eq!(found, [("A", true), ("App 20", false), ("C", true)]);
    }

    #[test]
    fn finds_installed_games_in_every_library() {
        let root = steam_root(&[10, 20, 30]);
        let other = tempfile::tempdir().unwrap();
        touch(root.path().join("steamapps/appmanifest_10.acf"));
        touch(other.path().join("steamapps/appmanifest_20.acf"));
        let folders =
            format!("\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n", other.path().display());
        fs::write(root.path().join("steamapps/libraryfolders.vdf"), folders).unwrap();
        let game = |name| [name, "game", ""];
        let apps =
            FakeApps { apps: HashMap::from([(10, game("A")), (20, game("B")), (30, game("C"))]), ..Default::default() };
        let games = list_owned_games(&apps, root.path());
        assert_eq!(games.iter().map(|g| g.installed).collect::<Vec<_>>(), [true, true, false]);
    }

    #[test]
    fn missing_caches_mean_no_games() {
        let dir = tempfile::tempdir().unwrap();
        assert!(list_owned_games(&FakeApps::default(), dir.path()).is_empty());
    }

    #[test]
    fn local_art_may_be_nested() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("appcache/librarycache");
        let direct = touch(cache.join("10").join(COVER));
        touch(cache.join("10/aaa").join(COVER));
        let nested = touch(cache.join("20/abc").join(COVER));
        assert_eq!(local_art(dir.path(), 10, COVER), Some(direct));
        assert_eq!(local_art(dir.path(), 20, COVER), Some(nested));
        assert_eq!(local_art(dir.path(), 30, COVER), None);
    }
}
