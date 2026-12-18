//! Cross-platform filesystem, process, and system measurement primitives for Baleen.
//!
//! macOS uses direct BSD/Mach/libproc/CoreServices calls. Windows uses Win32 APIs.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub mod i18n;
pub mod tray_glyph;

pub const GIB: u64 = 1 << 30;
pub const MIB: u64 = 1 << 20;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::*;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn open_url(_url: &str) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported("open_url"))
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn notify(_title: &str, _body: &str) -> Result<(), PlatformError> {
    Err(PlatformError::Unsupported("notify"))
}

/// Identity of a path as observed with lstat semantics (symlinks are not followed).
///
/// Equality intentionally ignores `mode` and `is_regular`: identities returned by
/// `FileIdentity::from_path` and identities decoded from JSON must compare equal.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileIdentity {
    pub dev: u64,
    pub ino: u64,
    pub uid: u32,
    pub mode: u32,
    pub is_dir: bool,
    pub is_link: bool,
    pub is_regular: bool,
}

impl PartialEq for FileIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.dev == other.dev
            && self.ino == other.ino
            && self.uid == other.uid
            && self.is_dir == other.is_dir
            && self.is_link == other.is_link
    }
}
impl Eq for FileIdentity {}

impl FileIdentity {
    pub fn from_path(path: &str) -> Option<Self> {
        file_identity(path)
    }
}

impl Serialize for FileIdentity {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut s = serializer.serialize_struct("FileIdentity", 5)?;
        // Swift stores st_dev as Int32. Keep the decimal value for compatibility.
        let device = if self.dev <= i32::MAX as u64 {
            self.dev as i64
        } else {
            self.dev as i64
        };
        s.serialize_field("device", &device)?;
        s.serialize_field("inode", &self.ino)?;
        s.serialize_field("owner", &self.uid)?;
        s.serialize_field("isDir", &self.is_dir)?;
        s.serialize_field("link", &self.is_link)?;
        s.end()
    }
}

impl<'de> Deserialize<'de> for FileIdentity {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            device: i64,
            inode: u64,
            owner: u32,
            is_dir: bool,
            link: bool,
        }
        let w = Wire::deserialize(deserializer)?;
        let dev = if w.device < 0 {
            w.device as i32 as u32 as u64
        } else {
            w.device as u64
        };
        Ok(FileIdentity {
            dev,
            ino: w.inode,
            uid: w.owner,
            mode: 0,
            is_dir: w.is_dir,
            is_link: w.link,
            is_regular: !w.is_dir && !w.link,
        })
    }
}

/// Low-level metadata returned by the platform lstat wrapper.
#[derive(Clone, Copy, Debug, Default)]
pub struct FileStat {
    pub identity: FileIdentity,
    pub size: i64,
    pub allocated: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: i64,
    pub atime_sec: i64,
    pub link_count: u32,
}

/// One entry produced by `getattrlistbulk` on macOS or `FindFirstFileExW` on Windows.
#[derive(Clone, Debug, Default)]
pub struct BulkEntry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub is_regular: bool,
    pub is_mount_point: bool,
    pub is_firmlink: bool,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub mtime_sec: i64,
    pub mtime_nsec: i32,
    pub atime_sec: i64,
    pub dev: u64,
    pub ino: u64,
    pub link_count: u32,
    pub uid: u32,
    pub mode: u32,
}

/// Public, owned scan entry form (includes its full path).
#[derive(Clone, Debug, Default)]
pub struct ScanEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub is_regular: bool,
    pub is_mount_point: bool,
    pub is_firmlink: bool,
    pub allocated_bytes: u64,
    pub logical_bytes: u64,
    pub mtime_sec: i64,
    pub atime_sec: i64,
    pub dev: u64,
    pub ino: u64,
    pub link_count: u32,
    pub uid: u32,
    pub mode: u32,
}

impl BulkEntry {
    pub fn to_scan_entry(&self, parent: &str) -> ScanEntry {
        ScanEntry {
            name: self.name.clone(),
            path: join_path(parent, &self.name),
            is_dir: self.is_dir,
            is_link: self.is_link,
            is_regular: self.is_regular,
            is_mount_point: self.is_mount_point,
            is_firmlink: self.is_firmlink,
            allocated_bytes: self.allocated_bytes,
            logical_bytes: self.logical_bytes,
            mtime_sec: self.mtime_sec,
            atime_sec: self.atime_sec,
            dev: self.dev,
            ino: self.ino,
            link_count: self.link_count,
            uid: self.uid,
            mode: self.mode,
        }
    }
}

/// Per-group counters matching the semantics of `STStats`.
#[derive(Clone, Debug, Default)]
pub struct WalkStats {
    pub bytes: u64,
    pub shared: u64,
    pub logical: u64,
    pub files: u64,
    pub dirs: u64,
    pub digest: u64,
    pub recent: u64,
    pub idle_7: u64,
    pub idle_30: u64,
    pub idle_90: u64,
    pub idle_180: u64,
    pub age_unknown: u64,
    pub accessed: i64,
    pub modified: i64,
    /// Local calendar days with at least one file accessed (bit 0 = today).
    pub day_mask: u32,
    pub errors: u32,
    pub skipped: u64,
    pub hard_links: u64,
}

/// Assignment returned for one entry during an exploring walk.
#[derive(Clone, Copy, Debug)]
pub struct Assignment {
    pub group: i32,
    pub explore: bool,
}

impl Assignment {
    pub fn skip() -> Self {
        Self {
            group: -1,
            explore: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct WalkContext {
    pub path: String,
    pub group: i32,
    pub depth: u32,
    pub explore: bool,
    pub device: u64,
}

/// Memory pressure as encoded by the OS (raw level: 1 normal, 2 warning, 4 critical).
#[derive(Clone, Copy, Debug, Default)]
pub struct MemorySnapshot {
    pub physical: u64,
    pub used: u64,
    pub wired: u64,
    pub compressed: u64,
    pub swap: u64,
    pub swap_out: u64,
    pub page_size: u64,
    pub pressure: i32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct CpuTicks {
    pub busy: u32,
    pub idle: u32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessRaw {
    pub pid: i32,
    pub ppid: i32,
    pub uid: u32,
    pub start: u64,
    pub memory: u64,
    pub time: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ProcessInfo {
    pub raw: ProcessRaw,
    pub path: String,
}

#[derive(Clone, Debug, Default)]
pub struct VolumeInfo {
    pub name: String,
    pub root: String,
    pub total: u64,
    pub free: u64,
    pub device: i64,
}

#[derive(Clone, Debug, Default)]
pub struct RunningAppInfo {
    pub pid: i32,
    pub name: String,
    pub bundle_id: Option<String>,
    pub path: Option<String>,
    pub activation_policy: i32,
    pub terminated: bool,
    pub foreground: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SpotlightUsage {
    pub last_used: Option<i64>,
    pub use_count: Option<i32>,
}

#[derive(Clone, Debug, Default)]
pub struct ComputerInfo {
    pub model: String,
    pub chip: String,
}

/// Category returned by a Uniform Type Identifier / content query.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UtTypeKind {
    Media,
    Font,
    Code,
    Config,
    Structured,
    Database,
    Documents,
    Archives,
    Executable,
}

#[derive(Debug)]
pub enum PlatformError {
    WouldBlock,
    Unsupported(&'static str),
    Io(std::io::Error),
    Message(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlatformError::WouldBlock => write!(f, "resource is busy"),
            PlatformError::Unsupported(what) => write!(f, "unsupported: {what}"),
            PlatformError::Io(e) => write!(f, "{e}"),
            PlatformError::Message(m) => write!(f, "{m}"),
        }
    }
}
impl std::error::Error for PlatformError {}
impl From<std::io::Error> for PlatformError {
    fn from(e: std::io::Error) -> Self {
        PlatformError::Io(e)
    }
}

pub fn join_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else if parent.ends_with('/') || parent.ends_with('\\') {
        format!("{parent}{name}")
    } else {
        format!("{parent}/{name}")
    }
}

pub fn home_directory() -> String {
    #[cfg(target_os = "windows")]
    {
        if let Ok(p) = std::env::var("USERPROFILE") {
            if !p.is_empty() {
                return p.replace('\\', "/");
            }
        }
    }
    std::env::var("HOME").unwrap_or_else(|_| "/".to_string())
}

/// Cancellation handle shared with a scanning session.
#[derive(Clone, Debug, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Exclusive advisory lock held for the lifetime of this value.
pub struct ExclusiveLock {
    #[cfg(target_os = "macos")]
    pub(crate) fd: i32,
    #[cfg(target_os = "windows")]
    pub(crate) handle: windows::LockHandle,
}

impl Drop for ExclusiveLock {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            if self.fd >= 0 {
                unsafe {
                    libc::close(self.fd);
                }
            }
        }
        #[cfg(target_os = "windows")]
        self.handle.close();
    }
}

/// Result of one `Walk::walk` session.
pub type WalkCallback<'a> =
    dyn FnMut(&WalkContext, &[BulkEntry], &mut [Assignment]) + Send + 'a;
