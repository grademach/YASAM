//! Loads images (local files or Steam CDN URLs) off the main thread into downscaled textures.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;
use std::{fs, io};

use adw::prelude::*;
use gtk::{gdk, gdk_pixbuf, glib};
use indexmap::IndexMap;
use sha1::{Digest, Sha1};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const MAX_TEXTURES: usize = 800;
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    File(PathBuf),
    Url(String),
}

type Key = (Source, i32, i32);

static POOL: LazyLock<glib::ThreadPool> =
    LazyLock::new(|| glib::ThreadPool::shared(Some(6)).expect("can create a thread pool"));
/// URLs that failed; not tried again until the next start.
static FAILED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Mutex::default);

thread_local! {
    /// Least recently used first.
    static TEXTURES: RefCell<IndexMap<Key, gdk::Texture>> = RefCell::default();
}

fn cached(key: &Key) -> Option<gdk::Texture> {
    TEXTURES.with_borrow_mut(|textures| {
        let index = textures.get_index_of(key)?;
        textures.move_index(index, textures.len() - 1);
        textures.last().map(|(_, texture)| texture.clone())
    })
}

fn remember(key: Key, texture: gdk::Texture) {
    TEXTURES.with_borrow_mut(|textures| {
        textures.insert(key, texture);
        if textures.len() > MAX_TEXTURES {
            textures.shift_remove_index(0);
        }
    });
}

/// A picture showing the first of several sources that can be loaded.
pub struct ImageSlot {
    picture: gtk::Picture,
    size: (i32, i32),
    sources: RefCell<Vec<Source>>,
    /// Goes up with every change, so a slow load can tell that it is outdated.
    generation: Rc<Cell<u64>>,
}

impl ImageSlot {
    /// Images are scaled down to fit `width` by `height` pixels.
    pub fn new(picture: &gtk::Picture, width: i32, height: i32) -> Self {
        ImageSlot {
            picture: picture.clone(),
            size: (width, height),
            sources: RefCell::default(),
            generation: Rc::default(),
        }
    }

    pub fn set(&self, sources: Vec<Source>) {
        if *self.sources.borrow() == sources {
            return;
        }
        self.sources.replace(sources.clone());
        let generation = self.generation.get() + 1;
        self.generation.set(generation);

        let (width, height) = self.size;
        let keys: Vec<Key> = sources.into_iter().map(|source| (source, width, height)).collect();
        // Without a trip through the main loop there is no blank frame while scrolling.
        let ready = keys.first().and_then(cached);
        self.picture.set_paintable(ready.as_ref());
        if ready.is_some() || keys.is_empty() {
            return;
        }
        let (picture, current) = (self.picture.clone(), self.generation.clone());
        glib::spawn_future_local(async move {
            for key in keys {
                let texture = load(key).await;
                if current.get() != generation {
                    return;
                }
                if texture.is_some() {
                    picture.set_paintable(texture.as_ref());
                    return;
                }
            }
        });
    }
}

async fn load(key: Key) -> Option<gdk::Texture> {
    if let Some(texture) = cached(&key) {
        return Some(texture);
    }
    let (source, width, height) = key.clone();
    let texture = POOL.push_future(move || decode(&source, width, height)).ok()?.await.ok()??;
    remember(key, texture.clone());
    Some(texture)
}

fn decode(source: &Source, width: i32, height: i32) -> Option<gdk::Texture> {
    let path = match source {
        Source::File(path) => path.clone(),
        Source::Url(url) => fetch(url)?,
    };
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, width, height, true).ok()?;
    let format = if pixbuf.has_alpha() { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    let (width, height, stride) = (pixbuf.width(), pixbuf.height(), pixbuf.rowstride() as usize);
    Some(gdk::MemoryTexture::new(width, height, format, &pixbuf.read_pixel_bytes(), stride).upcast())
}

/// Downloads a URL into the cache folder, unless it is already there.
fn fetch(url: &str) -> Option<PathBuf> {
    let failed = || FAILED.lock().unwrap_or_else(PoisonError::into_inner);
    if failed().contains(url) {
        return None;
    }
    let path = cache_path(url);
    if path.exists() {
        return Some(path);
    }
    match download(url, &path) {
        Ok(()) => Some(path),
        Err(_) => {
            failed().insert(url.to_owned());
            None
        }
    }
}

fn cache_path(url: &str) -> PathBuf {
    let hash: String = Sha1::digest(url).iter().map(|byte| format!("{byte:02x}")).collect();
    let name = url.split('?').next().unwrap_or(url);
    let extension = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("img");
    glib::user_cache_dir().join("yasam/img").join(format!("{hash}.{extension}"))
}

fn download(url: &str, path: &Path) -> io::Result<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let get = || -> Result<Vec<u8>, ureq::Error> {
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
        let request = ureq::get(url).config().timeout_global(Some(TIMEOUT)).tls_config(tls).build();
        request.header("User-Agent", "yasam").call()?.body_mut().read_to_vec()
    };
    let data = get().map_err(io::Error::other)?;
    // Write elsewhere first, so that nobody finds a partial image. The name is unique because
    // two rows can want the same picture at once.
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let part = path.with_extension(format!("{}-{id}.part", std::process::id()));
    fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    fs::write(&part, data)?;
    fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_names() {
        // Same names as earlier versions, so their cache is still used.
        let path = cache_path("https://example.com/a/b.jpg?t=1");
        assert_eq!(path.file_name().unwrap(), "f5924dbc4504160c336f8f3ef9cb946ae8cc3313.jpg");
        assert_eq!(cache_path("https://example.com").extension().unwrap(), "com");
        assert_eq!(cache_path("https://example.com/plain").extension().unwrap(), "img");
    }
}
