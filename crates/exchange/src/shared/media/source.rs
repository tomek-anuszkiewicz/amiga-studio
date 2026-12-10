//! Keep native paths and browser handles in a host-side registry.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};

#[cfg(not(target_arch = "wasm32"))]
type Location = std::path::PathBuf;
#[cfg(target_arch = "wasm32")]
type Location = u32;

struct Registered<T> {
    values: Mutex<BTreeMap<u64, (Weak<SourceKey>, T)>>,
}

impl<T: Clone + PartialEq> Registered<T> {
    const fn new() -> Self {
        Self {
            values: Mutex::new(BTreeMap::new()),
        }
    }

    fn register(&'static self, value: T, key: SourceKey) -> Arc<SourceKey> {
        let mut sources = self
            .values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = sources
            .values()
            .find_map(|(known, location)| (location == &value).then(|| known.upgrade()).flatten())
        {
            return existing;
        }
        sources.retain(|_, (key, _)| key.strong_count() > 0);
        let key = Arc::new(key);
        sources.insert(key.id, (Arc::downgrade(&key), value));
        key
    }

    fn lookup(&self, key: &SourceKey) -> Option<T> {
        self.values
            .lock()
            .ok()?
            .get(&key.id)
            .map(|(_, value)| value.clone())
    }
}

static HOST_FILES: Registered<Location> = Registered::new();
static NEXT_SOURCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Debug, PartialEq, Eq)]
struct SourceKey {
    id: u64,
    #[cfg(not(target_arch = "wasm32"))]
    locator: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    filename: Option<String>,
}

/// The emulation worker compares this reference and uses its display metadata.
/// The host resolves the actual path or IndexedDB handle when it opens a disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskFile(Arc<SourceKey>);

impl DiskFile {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn native(path: std::path::PathBuf) -> Self {
        let locator = std::path::absolute(&path)
            .ok()
            .and_then(|path| path.to_str().map(str::to_owned));
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned);
        Self(HOST_FILES.register(
            path,
            SourceKey {
                id: next_id(),
                locator,
                filename,
            },
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn native_path(&self) -> Option<std::path::PathBuf> {
        HOST_FILES.lookup(&self.0)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn locator(&self) -> Option<&str> {
        self.0.locator.as_deref()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn filename(&self) -> Option<&str> {
        self.0.filename.as_deref()
    }

    #[cfg(target_arch = "wasm32")]
    pub fn browser(file: u32) -> Self {
        Self(HOST_FILES.register(file, SourceKey { id: next_id() }))
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn browser_handle(&self) -> Option<u32> {
        HOST_FILES.lookup(&self.0)
    }
}

fn next_id() -> u64 {
    NEXT_SOURCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryGameLocation {
    pub directory: std::path::PathBuf,
    pub game_id: String,
}

#[cfg(not(target_arch = "wasm32"))]
static LIBRARY_GAMES: Registered<LibraryGameLocation> = Registered::new();

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub struct LibraryDiskLocation {
    key: Arc<SourceKey>,
    pub(crate) game_id: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl LibraryDiskLocation {
    pub fn new(location: LibraryGameLocation) -> Self {
        let game_id = location.game_id.clone();
        let key = LIBRARY_GAMES.register(
            location,
            SourceKey {
                id: next_id(),
                locator: None,
                filename: None,
            },
        );
        Self { key, game_id }
    }

    pub(crate) fn location(&self) -> Option<LibraryGameLocation> {
        LIBRARY_GAMES.lookup(&self.key)
    }
}

/// A native Kickstart file offered for a restore. The host resolves the path.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone)]
pub struct RomFile {
    file: DiskFile,
    pub(crate) sha256: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
impl RomFile {
    pub fn native(path: std::path::PathBuf, sha256: Option<String>) -> Self {
        Self {
            file: DiskFile::native(path),
            sha256,
        }
    }

    pub(crate) fn path(&self) -> Option<std::path::PathBuf> {
        self.file.native_path()
    }
}
