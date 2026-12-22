//! Low-level access to the running Steam client through steamclient.so.
//!
//! Steam's interfaces are C++ classes; on Linux (Itanium ABI) a virtual call is a plain C call
//! through the object's vtable with `this` as the first argument, and overloads keep their
//! declaration order (unlike MSVC, which SAM targets).
//!
//! Everything specific to the platform's Steam installation lives in this file.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::{env, mem, ptr, slice};

use super::SteamError;

fn home() -> PathBuf {
    env::home_dir().unwrap_or_default()
}

pub fn steam_root() -> Result<PathBuf, SteamError> {
    let home = home();
    [".steam/root", ".steam/steam", ".local/share/Steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam"]
        .iter()
        .map(|dir| home.join(dir))
        .find(|dir| dir.join("linux64/steamclient.so").exists() || dir.join("appcache").is_dir())
        .and_then(|dir| dir.canonicalize().ok())
        .ok_or_else(|| SteamError::new("Could not find a Steam installation. Is Steam installed?"))
}

pub fn steamclient_path(root: &Path) -> Result<PathBuf, SteamError> {
    [root.join("linux64/steamclient.so"), home().join(".steam/sdk64/steamclient.so")]
        .into_iter()
        .find(|path| path.exists())
        .ok_or_else(|| SteamError::new("Could not find steamclient.so in the Steam installation."))
}

/// Tells steamclient.so which app this process is (0 = none). It reads this when connecting.
///
/// # Safety
/// Changes the environment, so no other thread may be running yet.
pub unsafe fn set_app_id(appid: u32) {
    for key in ["SteamAppId", "SteamGameId"] {
        // SAFETY: the caller guarantees this process is still single-threaded.
        unsafe {
            if appid == 0 {
                env::remove_var(key);
            } else {
                env::set_var(key, appid.to_string());
            }
        }
    }
}

pub fn c_string(s: &str) -> Result<CString, SteamError> {
    CString::new(s).map_err(|_| SteamError::new(format!("Invalid name {s:?}")))
}

/// Copies a string returned by Steam; null reads as empty.
///
/// # Safety
/// `s` must be null or a valid C string.
pub unsafe fn string_from(s: *const c_char) -> String {
    if s.is_null() {
        return String::new();
    }
    // SAFETY: not null, and valid per this function's contract.
    unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned()
}

/// A C++ interface pointer whose methods are called by vtable slot, with [`vcall!`].
#[derive(Clone, Copy)]
pub struct Interface(*mut c_void);

impl Interface {
    /// # Safety
    /// `ptr` must be null or point to a C++ object with a vtable that stays alive while this is used.
    pub unsafe fn new(ptr: *mut c_void, name: &str) -> Result<Self, SteamError> {
        if ptr.is_null() { Err(SteamError::new(format!("Steam did not provide {name}"))) } else { Ok(Interface(ptr)) }
    }

    pub fn this(self) -> *mut c_void {
        self.0
    }

    /// # Safety
    /// The vtable must have this slot, and `F` must be the function pointer type of its method.
    pub unsafe fn method<F: Copy>(self, slot: usize) -> F {
        const { assert!(mem::size_of::<F>() == mem::size_of::<*const c_void>()) };
        // SAFETY: a polymorphic object starts with its vtable pointer; the rest is the caller's contract.
        unsafe {
            let vtable = *self.0.cast::<*const *const c_void>();
            mem::transmute_copy(&*vtable.add(slot))
        }
    }
}

/// Calls a method: `vcall!(interface, slot, fn(arg: Type, ...) -> Return)`.
///
/// Must be used in an `unsafe` block: the slot and signature have to match the interface version.
macro_rules! vcall {
    ($interface:expr, $slot:expr, fn($($arg:expr => $ty:ty),*) $(-> $ret:ty)?) => {{
        let interface: $crate::steam::native::Interface = $interface;
        let method: unsafe extern "C" fn(*mut std::ffi::c_void $(, $ty)*) $(-> $ret)? = interface.method($slot);
        method(interface.this() $(, $arg)*)
    }};
}
pub(super) use vcall;

#[repr(C)]
struct CallbackMsg {
    user: i32,
    id: i32,
    param: *const u8,
    size: c_int,
}

pub struct Callback {
    pub id: i32,
    pub payload: Vec<u8>,
}

/// The entry points of steamclient.so. It is never unloaded: Steam keeps threads running in it.
pub struct Library {
    create_interface: unsafe extern "C" fn(*const c_char, *mut c_int) -> *mut c_void,
    get_callback: unsafe extern "C" fn(i32, *mut CallbackMsg, *mut i32) -> bool,
    free_last_callback: unsafe extern "C" fn(i32) -> bool,
}

impl Library {
    pub fn load(path: &Path) -> Result<Self, SteamError> {
        let fail = |e: libloading::Error| SteamError::new(format!("Could not load {}: {e}", path.display()));
        // SAFETY: this is Valve's client library, made to be loaded into games; the signatures are
        // those of its exported C functions, and leaking the handle keeps the pointers valid.
        unsafe {
            let lib = Box::leak(Box::new(libloading::Library::new(path).map_err(fail)?));
            Ok(Library {
                create_interface: *lib.get(b"CreateInterface\0").map_err(fail)?,
                get_callback: *lib.get(b"Steam_BGetCallback\0").map_err(fail)?,
                free_last_callback: *lib.get(b"Steam_FreeLastCallback\0").map_err(fail)?,
            })
        }
    }

    pub fn create_interface(&self, version: &CStr) -> Result<Interface, SteamError> {
        // SAFETY: the return code pointer is optional, and the result is null or a global object.
        unsafe {
            Interface::new((self.create_interface)(version.as_ptr(), ptr::null_mut()), &version.to_string_lossy())
        }
    }

    /// Drains the pending callbacks.
    pub fn pump(&self, pipe: i32) -> Vec<Callback> {
        let mut out = Vec::new();
        let mut msg = CallbackMsg { user: 0, id: 0, param: ptr::null(), size: 0 };
        let mut call = 0;
        // SAFETY: Steam fills in `msg`, whose payload stays valid until it is freed below.
        unsafe {
            while (self.get_callback)(pipe, &mut msg, &mut call) {
                let payload = match usize::try_from(msg.size) {
                    Ok(size) if !msg.param.is_null() => slice::from_raw_parts(msg.param, size).to_vec(),
                    _ => Vec::new(),
                };
                out.push(Callback { id: msg.id, payload });
                (self.free_last_callback)(pipe);
            }
        }
        out
    }
}
