use crate::i18n;
use crate::Failure;
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use strata_platform::{
    atomic_write_private, current_uid, exclusive_lock, realpath, ExclusiveLock, FileIdentity,
    PlatformError,
};

pub const GIB: u64 = 1 << 30;
pub const MIB: u64 = 1 << 20;

pub fn epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn reported_home() -> String {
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

/// Resolve only a user-selected location or the OS-provided home. Paths found by scanning
/// must continue to pass safe_path without resolving symlinks.
pub fn physical_directory(path: &str) -> Option<String> {
    #[cfg(not(target_os = "windows"))]
    {
        if !path.starts_with('/') || path.as_bytes().contains(&0) {
            return None;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if path.as_bytes().contains(&0) {
            return None;
        }
        let p = Path::new(path);
        if !p.is_absolute() {
            return None;
        }
    }
    let target = realpath(path)?;
    if FileIdentity::from_path(&target)
        .map(|i| i.is_dir)
        .unwrap_or(false)
    {
        Some(target)
    } else {
        None
    }
}

pub fn home() -> String {
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| {
        let reported = reported_home();
        physical_directory(&reported).unwrap_or(reported)
    })
    .clone()
}

pub fn compact(path: &str) -> String {
    let home = home();
    if path == home {
        return "~".to_string();
    }
    let prefix = format!("{home}/");
    if let Some(rest) = path.strip_prefix(&prefix) {
        format!("~{rest}")
    } else {
        path.to_string()
    }
}

pub fn subpath(path: &str, root: &str) -> bool {
    if path == root {
        return true;
    }
    if root == "/" {
        path.starts_with('/')
    } else {
        path.starts_with(&format!("{root}/"))
    }
}

fn separator_index(path: &str) -> Option<usize> {
    #[cfg(target_os = "windows")]
    {
        path.rfind(['/', '\\'])
    }
    #[cfg(not(target_os = "windows"))]
    {
        path.rfind('/')
    }
}

fn trim_end_separators(path: &str) -> &str {
    #[cfg(target_os = "windows")]
    {
        path.trim_end_matches(['/', '\\'])
    }
    #[cfg(not(target_os = "windows"))]
    {
        path.trim_end_matches('/')
    }
}

pub fn leaf(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = trim_end_separators(path);
    if trimmed.is_empty() {
        return "/".to_string();
    }
    #[cfg(target_os = "windows")]
    let name = trimmed.rsplit(['/', '\\']).next();
    #[cfg(not(target_os = "windows"))]
    let name = trimmed.rsplit('/').next();
    match name {
        Some(name) => name.to_string(),
        None => trimmed.to_string(),
    }
}

fn is_volume_root(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() == 3 && bytes[1] == b':' {
        #[cfg(target_os = "windows")]
        {
            return bytes[2] == b'/' || bytes[2] == b'\\';
        }
        #[cfg(not(target_os = "windows"))]
        {
            return bytes[2] == b'/';
        }
    }
    false
}

pub fn parent(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    if path == "/" {
        return "/".to_string();
    }
    let trimmed = trim_end_separators(path);
    if trimmed.is_empty() {
        return "/".to_string();
    }
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        return format!("{trimmed}/");
    }
    match separator_index(trimmed) {
        None => String::new(),
        Some(0) => "/".to_string(),
        Some(2) if trimmed.as_bytes().get(1) == Some(&b':') => format!("{}/", &trimmed[..2]),
        Some(i) => trimmed[..i].to_string(),
    }
}

pub fn number(n: u64) -> String {
    if n >= GIB {
        format!("{:.1} GiB", n as f64 / GIB as f64)
    } else if n >= MIB {
        format!("{:.1} MiB", n as f64 / MIB as f64)
    } else {
        format!("{} KiB", n / 1024)
    }
}

pub fn sha256_key(s: &str) -> String {
    let digest = Sha256::digest(s.as_bytes());
    let mut out = String::with_capacity(20);
    for b in &digest[..10] {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub(crate) fn key(s: &str) -> String {
    sha256_key(s)
}

pub fn safe_path(path: &str) -> bool {
    if path.as_bytes().contains(&0) {
        return false;
    }
    #[cfg(not(target_os = "windows"))]
    {
        if !path.starts_with('/') {
            return false;
        }
        if path.contains("//") {
            return false;
        }
        if path.split('/').any(|c| c == "." || c == "..") {
            return false;
        }
    }
    #[cfg(target_os = "windows")]
    {
        if !Path::new(path).is_absolute() {
            return false;
        }
        // Reject double separators, relative segments in either slash form, and
        // alternate data stream colons after the drive prefix.
        if path.contains("//") || path.contains("\\\\") {
            return false;
        }
        if path.split(['/', '\\']).any(|c| c == "." || c == "..") {
            return false;
        }
        if path.as_bytes().iter().skip(2).any(|&byte| byte == b':') {
            return false;
        }
    }
    let mut current = path.to_string();
    while current != "/" && !current.is_empty() {
        match FileIdentity::from_path(&current) {
            Some(id) if !id.is_link => {}
            _ => return false,
        }
        if is_volume_root(&current) {
            break;
        }
        let next = parent(&current);
        if next == current {
            break;
        }
        current = next;
    }
    true
}

pub fn format_timestamp(at: i64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_opt(at, 0).single() {
        Some(dt) => dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
        None => "1970-01-01T00:00:00+00:00".to_string(),
    }
}

fn timestamp_now() -> String {
    static CACHE: OnceLock<Mutex<Option<(i64, String)>>> = OnceLock::new();
    let now = epoch();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = cache.lock() {
        if let Some((sec, ref ts)) = *guard {
            if sec == now {
                return ts.clone();
            }
        }
        let ts = format_timestamp(now);
        *guard = Some((now, ts.clone()));
        return ts;
    }
    format_timestamp(now)
}

fn json_line_log_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    // ^(app|error)-\d{4}-\d{2}-\d{2}\.jsonl$
    let prefix_len = if name.starts_with("app-") {
        4
    } else if name.starts_with("error-") {
        6
    } else {
        return false;
    };
    if bytes.len() != prefix_len + 10 + 6 {
        return false;
    }
    let rest = &name[prefix_len..];
    if &rest[10..] != ".jsonl" {
        return false;
    }
    let d = rest[..10].as_bytes();
    d[0].is_ascii_digit()
        && d[1].is_ascii_digit()
        && d[2].is_ascii_digit()
        && d[3].is_ascii_digit()
        && d[4] == b'-'
        && d[5].is_ascii_digit()
        && d[6].is_ascii_digit()
        && d[7] == b'-'
        && d[8].is_ascii_digit()
        && d[9].is_ascii_digit()
}

pub struct LocalStore {
    pub root: String,
}

impl Default for LocalStore {
    fn default() -> Self {
        Self::new(Self::user_root())
    }
}

impl LocalStore {
    pub fn user_root() -> String {
        static ROOT: OnceLock<String> = OnceLock::new();
        ROOT.get_or_init(|| {
            #[cfg(target_os = "windows")]
            {
                if let Ok(local) = std::env::var("LOCALAPPDATA") {
                    if !local.is_empty() {
                        return format!("{}/Strata", local.replace('\\', "/"));
                    }
                }
                return format!("{}/AppData/Local/Strata", home());
            }
            #[cfg(not(target_os = "windows"))]
            {
                format!("{}/Library/Application Support/Strata", home())
            }
        })
        .clone()
    }

    pub fn checkout() -> Option<String> {
        static CHECKOUT: OnceLock<Option<String>> = OnceLock::new();
        CHECKOUT
            .get_or_init(|| {
                let record = format!("{}/checkout.txt", Self::user_root());
                let info = FileIdentity::from_path(&record)?;
                if info.uid != current_uid() || info.is_link || info.is_dir {
                    return None;
                }
                let raw = fs::read_to_string(&record).ok()?;
                let path = raw
                    .trim_end_matches(['\n', '\r'])
                    .to_string();
                if path.is_empty() || path == "/" || !safe_path(&path) {
                    return None;
                }
                if FileIdentity::from_path(&path)?.uid != current_uid() {
                    return None;
                }
                let manifest = format!("{path}/Cargo.toml");
                let script = format!("{path}/scripts/package.sh");
                if FileIdentity::from_path(&manifest).map(|i| i.is_link) != Some(false) {
                    return None;
                }
                if FileIdentity::from_path(&script).map(|i| i.is_link) != Some(false) {
                    return None;
                }
                Some(path)
            })
            .clone()
    }

    pub fn protects(path: &str) -> bool {
        if subpath(path, &Self::user_root()) {
            return true;
        }
        Self::checkout()
            .map(|c| subpath(path, &c))
            .unwrap_or(false)
    }

    pub(crate) fn is_private_directory(path: &str) -> bool {
        if path == Self::user_root() {
            return true;
        }
        if let Some(checkout) = Self::checkout() {
            return path == format!("{checkout}/state") || path == format!("{checkout}/logs");
        }
        false
    }

    pub fn new(root: impl Into<String>) -> Self {
        let mut root = root.into();
        while root.len() > 1 && root.ends_with('/') {
            root.pop();
        }
        Self { root }
    }

    pub fn logs(&self) -> String {
        let base = if self.root == Self::user_root() {
            Self::checkout().unwrap_or_else(|| self.root.clone())
        } else {
            self.root.clone()
        };
        format!("{base}/logs")
    }

    pub fn state(&self) -> String {
        format!("{}/state", self.root)
    }

    pub fn prepare(&self) -> Result<(), Failure> {
        let invalid_owner = || {
            Failure::new(i18n::pick(
                "Could not verify the owner or type of the save location.",
                "无法确认保存位置的所有者或类型。",
                "保存先の所有者または種類を確認できません。",
            ))
        };
        for folder in [self.root.clone(), self.logs(), self.state()] {
            fs::create_dir_all(&folder).map_err(|_| invalid_owner())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&folder, fs::Permissions::from_mode(0o700));
            }
            let Some(identity) = FileIdentity::from_path(&folder) else {
                return Err(invalid_owner());
            };
            if identity.uid != current_uid() || !identity.is_dir || identity.is_link {
                return Err(invalid_owner());
            }
            if !Path::new(&folder).is_dir() {
                return Err(Failure::new(i18n::pick(
                    "The save location is not a folder.",
                    "保存位置不是文件夹。",
                    "保存先がフォルダではありません。",
                )));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&folder, fs::Permissions::from_mode(0o700));
            }
        }
        self.rotate();
        Ok(())
    }

    pub fn read<T: serde::de::DeserializeOwned>(&self, name: &str) -> Result<Option<T>, Failure> {
        let file = format!("{}/{}.json", self.state(), name);
        let data = match fs::read(&file) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                self.log(&format!("Cannot read {name}"), "error", empty_values());
                return Err(Failure::new(i18n::pick(
                    format!("Could not read saved data ({name})."),
                    format!("无法读取已保存的数据（{name}）。"),
                    format!("保存したデータ（{name}）を読み込めません。"),
                )));
            }
        };
        match serde_json::from_slice::<T>(&data) {
            Ok(value) => Ok(Some(value)),
            Err(_) => {
                self.log(&format!("Cannot read {name}"), "error", empty_values());
                Err(Failure::new(i18n::pick(
                    format!("Could not read saved data ({name})."),
                    format!("无法读取已保存的数据（{name}）。"),
                    format!("保存したデータ（{name}）を読み込めません。"),
                )))
            }
        }
    }

    pub fn write<T: serde::Serialize>(&self, object: &T, name: &str) -> Result<(), Failure> {
        let file = format!("{}/{}.json", self.state(), name);
        let result = serde_json::to_vec(object)
            .map_err(|e| e.to_string())
            .and_then(|data| {
                atomic_write_private(&file, &data).map_err(|e| e.to_string())
            });
        if result.is_err() {
            self.log(&format!("Cannot write {name}"), "error", empty_values());
            return Err(Failure::new(i18n::pick(
                "Could not save the result. Check permissions and free space at the save location.",
                "无法保存结果。请检查保存位置的权限和可用空间。",
                "結果を保存できません。保存先の権限と空き容量を確認してください。",
            )));
        }
        Ok(())
    }

    pub fn log(
        &self,
        message: &str,
        level: &str,
        values: serde_json::Map<String, serde_json::Value>,
    ) {
        let ts = timestamp_now();
        let mut row = values;
        row.insert("ts".into(), serde_json::Value::String(ts.clone()));
        row.insert("level".into(), serde_json::Value::String(level.into()));
        row.insert("service".into(), serde_json::Value::String("strata".into()));
        row.insert(
            "message".into(),
            serde_json::Value::String(message.to_string()),
        );
        let Ok(mut data) = serde_json::to_vec(&serde_json::Value::Object(row)) else {
            return;
        };
        data.push(b'\n');
        let date: String = ts.chars().take(10).collect();
        let names: &[&str] = if level == "error" || level == "fatal" {
            &["app", "error"]
        } else {
            &["app"]
        };
        let logs = self.logs();
        for name in names {
            let path = format!("{logs}/{name}-{date}.jsonl");
            let mut options = OpenOptions::new();
            options.write(true).append(true).create(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
            }
            if let Ok(mut file) = options.open(&path) {
                let _ = file.write_all(&data);
            }
        }
    }

    pub fn rotate(&self) {
        let logs = self.logs();
        let Ok(entries) = fs::read_dir(&logs) else {
            return;
        };
        let now = SystemTime::now();
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(now);
            let age = now
                .duration_since(modified)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            if json_line_log_name(&name) {
                let keep = if name.starts_with("error") {
                    age < 604_800.0
                } else {
                    let created = meta.created().unwrap_or(modified);
                    let creation_age = now
                        .duration_since(created)
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.0);
                    age < 86_400.0 && creation_age < 172_800.0
                };
                if !keep {
                    let _ = fs::remove_file(&path);
                }
            } else if name == "stdout.log" || name == "stderr.log" {
                if age > 604_800.0 || meta.len() > 10_485_760 {
                    if let Ok(file) = OpenOptions::new().write(true).open(&path) {
                        let _ = file.set_len(0);
                    }
                }
            }
        }
    }

    pub fn acquire_scan(&self) -> Result<ScanLease, Failure> {
        let path = format!("{}/scan.lock", self.state());
        match exclusive_lock(&path) {
            Ok(lock) => Ok(ScanLease { _lock: lock }),
            Err(PlatformError::WouldBlock) => Err(Failure::new(i18n::pick(
                "Another scan or cleanup is in progress. Try again after it finishes.",
                "另一个扫描或清理正在进行中。请在完成后重试。",
                "別のスキャンか整理が進行中です。完了後にお試しください。",
            ))),
            Err(_) => Err(Failure::new(i18n::pick(
                "Could not determine the scan save location.",
                "无法确认扫描的保存位置。",
                "スキャンの保存先を確認できません。",
            ))),
        }
    }

    pub fn scan_version(&self) -> Option<FileIdentity> {
        FileIdentity::from_path(&format!("{}/scan.json", self.state()))
    }
}

fn empty_values() -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::new()
}

/// The CLI and GUI share a cache. A process exiting releases the advisory lock automatically.
pub struct ScanLease {
    _lock: ExclusiveLock,
}

impl ScanLease {
    pub fn acquire(path: &str) -> Result<Self, Failure> {
        match exclusive_lock(path) {
            Ok(lock) => Ok(Self { _lock: lock }),
            Err(PlatformError::WouldBlock) => Err(Failure::new(i18n::pick(
                "Another scan or cleanup is in progress. Try again after it finishes.",
                "另一个扫描或清理正在进行中。请在完成后重试。",
                "別のスキャンか整理が進行中です。完了後にお試しください。",
            ))),
            Err(_) => Err(Failure::new(i18n::pick(
                "Could not determine the scan save location.",
                "无法确认扫描的保存位置。",
                "スキャンの保存先を確認できません。",
            ))),
        }
    }
}
