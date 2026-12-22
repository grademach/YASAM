//! High-level Steam client: one instance per process, bound to one AppID (0 = none).

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::thread::sleep;
use std::time::{Duration, Instant};

use super::SteamError;
use super::native::{Interface, Library, c_string, steam_root, steamclient_path, string_from, vcall};
use crate::games::Apps;
use crate::model::{Number, StatKind};
use crate::service::GameClient;

const USER_STATS_RECEIVED: i32 = 1101;
const USER_STATS_STORED: i32 = 1102;
const RESULT_OK: i32 = 1;

const TIMEOUT: Duration = Duration::from_secs(10);
const PERCENT_TIMEOUT: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(30);

/// A connection to Steam, released on drop.
struct Session {
    client: Interface,
    pipe: i32,
    /// 0 until a user is connected.
    user: i32,
}

impl Session {
    fn open(client: Interface) -> Result<Self, SteamError> {
        // SAFETY: SteamClient018 slots 0 (CreateSteamPipe) and 2 (ConnectToGlobalUser).
        unsafe {
            let pipe = vcall!(client, 0, fn() -> i32);
            if pipe == 0 {
                return Err(SteamError::new("Could not connect to Steam. Start Steam and log in, then try again."));
            }
            let mut session = Session { client, pipe, user: 0 };
            session.user = vcall!(client, 2, fn(pipe => i32) -> i32);
            if session.user == 0 {
                return Err(SteamError::new("Steam is running but no user is logged in."));
            }
            Ok(session)
        }
    }

    /// Gets an interface through one of SteamClient018's (user, pipe, version) getters.
    ///
    /// # Safety
    /// `slot` must be such a getter.
    unsafe fn interface(&self, slot: usize, version: &CStr) -> Result<Interface, SteamError> {
        // SAFETY: the signature holds per this function's contract; Steam returns null or an
        // interface that lives as long as the session.
        unsafe {
            let ptr = vcall!(self.client, slot,
                fn(self.user => i32, self.pipe => i32, version.as_ptr() => *const c_char) -> *mut c_void);
            Interface::new(ptr, &version.to_string_lossy())
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: SteamClient018 slots 4 (ReleaseUser) and 1 (BReleaseSteamPipe), on live handles.
        unsafe {
            if self.user != 0 {
                vcall!(self.client, 4, fn(self.pipe => i32, self.user => i32));
            }
            vcall!(self.client, 1, fn(self.pipe => i32) -> bool);
        }
    }
}

pub struct SteamClient {
    appid: u32,
    lib: Library,
    session: Session,
    utils: Interface,
    steam_user: Interface,
    apps1: Interface,
    apps8: Interface,
    stats: Interface,
}

// Every `vcall!` below names a slot of the exact interface version requested in `connect`, with
// that method's signature. Pointers passed in outlive the call, and strings coming back are
// copied before the next one.
impl SteamClient {
    /// Connects as `appid`, which must also have been given to [`super::set_app_id`].
    pub fn connect(appid: u32) -> Result<Self, SteamError> {
        let lib = Library::load(&steamclient_path(&steam_root()?)?)?;
        let session = Session::open(lib.create_interface(c"SteamClient018")?)?;
        // SAFETY: see the comment on this impl. GetISteamUtils (9) takes no user.
        let client = unsafe {
            let version = c"SteamUtils005";
            let utils = vcall!(session.client, 9,
                fn(session.pipe => i32, version.as_ptr() => *const c_char) -> *mut c_void);
            SteamClient {
                appid,
                utils: Interface::new(utils, "SteamUtils005")?,
                steam_user: session.interface(5, c"SteamUser012")?,
                apps1: session.interface(15, c"STEAMAPPS_INTERFACE_VERSION001")?,
                apps8: session.interface(15, c"STEAMAPPS_INTERFACE_VERSION008")?,
                stats: session.interface(13, c"STEAMUSERSTATS_INTERFACE_VERSION013")?,
                lib,
                session,
            }
        };
        // SAFETY: BLoggedOn.
        if !unsafe { vcall!(client.steam_user, 1, fn() -> bool) } {
            return Err(SteamError::new("Steam is not logged in (offline mode or still connecting)."));
        }
        // SAFETY: GetAppID.
        let bound = unsafe { vcall!(client.utils, 9, fn() -> u32) };
        if appid != 0 && bound != appid {
            return Err(SteamError::new(format!("Steam bound this session to app {bound} instead of {appid}.")));
        }
        Ok(client)
    }

    fn pump(&self) -> Vec<super::native::Callback> {
        self.lib.pump(self.session.pipe)
    }

    /// Waits for a callback about this game and returns its result code.
    fn wait_result(&self, id: i32) -> Result<i32, SteamError> {
        let deadline = Instant::now() + TIMEOUT;
        while Instant::now() < deadline {
            for callback in self.pump().iter().filter(|c| c.id == id) {
                // Both callbacks start with a u64 game id and an i32 result.
                let Some((game, rest)) = callback.payload.split_first_chunk() else { continue };
                let Some(result) = rest.first_chunk() else { continue };
                if u64::from_le_bytes(*game) & 0xFF_FFFF == u64::from(self.appid) {
                    return Ok(i32::from_le_bytes(*result));
                }
            }
            sleep(POLL);
        }
        Err(SteamError::new("Steam did not answer in time. Try again."))
    }
}

impl Apps for SteamClient {
    fn owns(&self, appid: u32) -> bool {
        // SAFETY: BIsSubscribedApp.
        unsafe { vcall!(self.apps8, 6, fn(appid => u32) -> bool) }
    }

    fn app_data(&self, appid: u32, key: &str) -> String {
        let Ok(key) = c_string(key) else { return String::new() };
        let mut buf = [0u8; 4096];
        // SAFETY: GetAppData, which writes at most the length it is given.
        let len = unsafe {
            vcall!(self.apps1, 0, fn(appid => u32, key.as_ptr() => *const c_char,
                buf.as_mut_ptr().cast() => *mut c_char, buf.len() as c_int => c_int) -> c_int)
        };
        match CStr::from_bytes_until_nul(&buf) {
            Ok(value) if len > 0 => value.to_string_lossy().into_owned(),
            _ => String::new(),
        }
    }
}

impl GameClient for SteamClient {
    fn language(&self) -> String {
        // SAFETY: GetCurrentGameLanguage.
        let language = unsafe { string_from(vcall!(self.apps8, 4, fn() -> *const c_char)) };
        if language.is_empty() { "english".to_owned() } else { language }
    }

    fn request_stats(&self) -> Result<(), SteamError> {
        // SAFETY: GetSteamID, then RequestUserStats, which answers with a callback.
        unsafe {
            let steam_id = vcall!(self.steam_user, 2, fn() -> u64);
            vcall!(self.stats, 15, fn(steam_id => u64) -> u64);
        }
        match self.wait_result(USER_STATS_RECEIVED)? {
            RESULT_OK => Ok(()),
            code => Err(SteamError::new(format!("Steam could not load stats for this game (result {code})."))),
        }
    }

    fn achievement_ids(&self) -> Vec<String> {
        // SAFETY: GetNumAchievements and GetAchievementName.
        unsafe {
            let count = vcall!(self.stats, 13, fn() -> u32);
            (0..count)
                .map(|i| string_from(vcall!(self.stats, 14, fn(i => u32) -> *const c_char)))
                .filter(|id| !id.is_empty())
                .collect()
        }
    }

    fn achievement(&self, id: &str) -> Result<(bool, u32), SteamError> {
        let name = c_string(id)?;
        let (mut achieved, mut time) = (false, 0);
        // SAFETY: GetAchievementAndUnlockTime.
        let ok = unsafe {
            vcall!(self.stats, 8, fn(name.as_ptr() => *const c_char, &mut achieved => *mut bool,
                &mut time => *mut u32) -> bool)
        };
        if ok { Ok((achieved, time)) } else { Err(SteamError::new(format!("Unknown achievement {id}"))) }
    }

    fn achievement_attr(&self, id: &str, key: &str) -> String {
        let (Ok(id), Ok(key)) = (c_string(id), c_string(key)) else { return String::new() };
        // SAFETY: GetAchievementDisplayAttribute.
        unsafe {
            string_from(vcall!(self.stats, 11,
                fn(id.as_ptr() => *const c_char, key.as_ptr() => *const c_char) -> *const c_char))
        }
    }

    fn set_achievement(&self, id: &str, achieved: bool) -> Result<(), SteamError> {
        let name = c_string(id)?;
        let slot = if achieved { 6 } else { 7 };
        // SAFETY: SetAchievement (6) and ClearAchievement (7) share a signature.
        let ok = unsafe { vcall!(self.stats, slot, fn(name.as_ptr() => *const c_char) -> bool) };
        if ok { Ok(()) } else { Err(SteamError::new(format!("Steam refused to change {id}"))) }
    }

    fn stat(&self, id: &str, kind: StatKind) -> Result<Number, SteamError> {
        let name = c_string(id)?;
        // SAFETY: GetStat for int32 (0) and for float (1).
        let value = unsafe {
            if kind == StatKind::Int {
                let mut n = 0i32;
                vcall!(self.stats, 0, fn(name.as_ptr() => *const c_char, &mut n => *mut i32) -> bool)
                    .then(|| Number::Int(n.into()))
            } else {
                let mut n = 0f32;
                vcall!(self.stats, 1, fn(name.as_ptr() => *const c_char, &mut n => *mut f32) -> bool)
                    .then(|| Number::Float(n.into()))
            }
        };
        value.ok_or_else(|| SteamError::new(format!("Unknown stat {id}")))
    }

    fn set_stat(&self, id: &str, value: Number) -> Result<(), SteamError> {
        let name = c_string(id)?;
        let refused = || SteamError::new(format!("Steam refused the value for {id}"));
        // SAFETY: SetStat for int32 (2) and for float (3).
        let ok = unsafe {
            match value {
                Number::Int(n) => {
                    let n = i32::try_from(n).map_err(|_| refused())?;
                    vcall!(self.stats, 2, fn(name.as_ptr() => *const c_char, n => i32) -> bool)
                }
                Number::Float(n) => {
                    vcall!(self.stats, 3, fn(name.as_ptr() => *const c_char, n as f32 => f32) -> bool)
                }
            }
        };
        if ok { Ok(()) } else { Err(refused()) }
    }

    fn store(&self) -> Result<(), SteamError> {
        self.pump(); // drop stale callbacks, so the one waited for is about this call
        // SAFETY: StoreStats.
        if !unsafe { vcall!(self.stats, 9, fn() -> bool) } {
            return Err(SteamError::new("Steam refused to store the changes."));
        }
        match self.wait_result(USER_STATS_STORED)? {
            RESULT_OK => Ok(()),
            code => Err(SteamError::new(format!("Steam rejected the changes (result {code})."))),
        }
    }

    fn global_percentages(&self, ids: &[String]) -> HashMap<String, f64> {
        // SAFETY: RequestGlobalAchievementPercentages, whose handle IsAPICallCompleted takes.
        let done = unsafe {
            let call = vcall!(self.stats, 33, fn() -> u64);
            if call == 0 {
                return HashMap::new();
            }
            let mut failed = false;
            let deadline = Instant::now() + PERCENT_TIMEOUT;
            loop {
                if vcall!(self.utils, 11, fn(call => u64, &mut failed => *mut bool) -> bool) {
                    break !failed;
                }
                if Instant::now() > deadline {
                    break false;
                }
                self.pump();
                sleep(POLL);
            }
        };
        if !done {
            return HashMap::new();
        }
        ids.iter()
            .filter_map(|id| {
                let name = c_string(id).ok()?;
                let mut percent = 0f32;
                // SAFETY: GetAchievementAchievedPercent.
                let ok = unsafe {
                    vcall!(self.stats, 36, fn(name.as_ptr() => *const c_char, &mut percent => *mut f32) -> bool)
                };
                ok.then(|| (id.clone(), (f64::from(percent) * 10.0).round() / 10.0))
            })
            .collect()
    }
}
