use crate::catalog::Catalog;
use crate::i18n;
use crate::live::{RuntimeRow, SystemProbe};
use crate::local::{epoch, home, leaf, parent, safe_path, subpath, LocalStore};
use crate::storage::{
    supports_cloud_evict, Cleanup, ExternalStorage, ExternalStorageKind, StorageItem, Volume,
};
use crate::Failure;
use ahash::AHashSet;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use strata_platform::{
    current_uid, is_background_priority, process_cwd, process_exists, process_info,
    process_open_paths, processes, restore_no_overwrite, set_background_priority, trash_dir,
    trash_item, FileIdentity, Walk,
};

static UUID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Generate a UUID-shaped identifier without an external RNG dependency.
pub fn new_uuid() -> String {
    let counter = UUID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut state = DefaultHasher::new();
    (std::process::id(), nanos, counter).hash(&mut state);
    let a = state.finish();
    let mut state2 = DefaultHasher::new();
    (a, nanos.wrapping_mul(0x9E37_79B9_7F4A_7C15), counter ^ 0x5A5A_5A5A).hash(&mut state2);
    let b = state2.finish();
    let hex = format!("{a:016X}{b:016X}");
    let bytes = hex.as_bytes();
    let text = |range: std::ops::Range<usize>| {
        std::str::from_utf8(&bytes[range])
            .unwrap_or("000000000000")
            .to_string()
    };
    format!(
        "{}-{}-4{}-A{}-{}",
        text(0..8),
        text(8..12),
        text(13..16),
        text(17..20),
        text(20..32)
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashRecord {
    pub source: String,
    pub destination: String,
    pub identity: FileIdentity,
    #[serde(rename = "parentID")]
    pub parent_id: FileIdentity,
    pub stamp: String,
    pub files: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Activity {
    pub id: String,
    pub at: i64,
    pub action: String,
    pub target: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<TrashRecord>,
    #[serde(default)]
    pub restored: bool,
    #[serde(default)]
    pub purged: bool,
    #[serde(default)]
    pub failed: bool,
}

impl Activity {
    pub fn new(
        action: &str,
        target: &str,
        message: &str,
        bytes: Option<u64>,
        record: Option<TrashRecord>,
        failed: bool,
        at: i64,
    ) -> Self {
        Self {
            id: new_uuid(),
            at,
            action: action.to_string(),
            target: target.to_string(),
            message: message.to_string(),
            bytes,
            record,
            restored: false,
            purged: false,
            failed,
        }
    }

    pub fn simple(action: &str, target: &str, message: &str) -> Self {
        Self::new(action, target, message, None, None, false, epoch())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulatorDevice {
    pub udid: String,
    pub name: String,
    pub runtime: String,
    pub state: String,
    pub available: bool,
    pub bytes: u64,
}

fn simulator_runtime_label(key: &str) -> String {
    let raw = key.rsplit('.').next().unwrap_or(key);
    let raw = raw.trim_start_matches("SimRuntime.");
    let mut parts = raw.split('-');
    let Some(family) = parts.next() else {
        return key.to_string();
    };
    let versions: Vec<&str> = parts.collect();
    if family.is_empty()
        || versions.is_empty()
        || !versions
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return key.to_string();
    }
    format!("{} {}", family, versions.join("."))
}

pub fn parse_simctl_devices(json_str: &str) -> Result<Vec<SimulatorDevice>, Failure> {
    let value: serde_json::Value = serde_json::from_str(json_str)
        .map_err(|_| Failure::new(i18n::pick("Could not read the simulator list.", "无法读取模拟器列表。", "シミュレータ一覧を読み取れませんでした。")))?;
    let Some(devices) = value.get("devices").and_then(|entry| entry.as_object()) else {
        return Ok(Vec::new());
    };
    let mut list = Vec::new();
    for (runtime_key, entries) in devices {
        let Some(entries) = entries.as_array() else {
            continue;
        };
        let runtime = simulator_runtime_label(runtime_key);
        for entry in entries {
            let Some(udid) = entry.get("udid").and_then(|field| field.as_str()) else {
                continue;
            };
            if udid.is_empty() {
                continue;
            }
            let name = entry
                .get("name")
                .and_then(|field| field.as_str())
                .unwrap_or("")
                .to_string();
            let state = entry
                .get("state")
                .and_then(|field| field.as_str())
                .unwrap_or("Shutdown")
                .to_string();
            let available = entry
                .get("isAvailable")
                .and_then(|field| field.as_bool())
                .unwrap_or(false);
            let bytes = entry
                .get("dataPathSize")
                .and_then(|field| field.as_u64())
                .unwrap_or(0);
            if bytes == 0 && available {
                continue;
            }
            list.push(SimulatorDevice {
                udid: udid.to_string(),
                name,
                runtime: runtime.clone(),
                state,
                available,
                bytes,
            });
        }
    }
    list.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.name.cmp(&right.name))
    });
    Ok(list)
}

#[cfg(target_os = "macos")]
pub fn list_simulators() -> Vec<SimulatorDevice> {
    let output = Command::new("/usr/bin/xcrun")
        .args(["simctl", "list", "devices", "-j"])
        .stdin(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_simctl_devices(&text).unwrap_or_default()
}

#[cfg(not(target_os = "macos"))]
pub fn list_simulators() -> Vec<SimulatorDevice> {
    Vec::new()
}

pub fn valid_simulator_udid(udid: &str) -> bool {
    let bytes = udid.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            byte.is_ascii_hexdigit()
        }
    })
}

#[cfg(target_os = "macos")]
fn run_simctl(args: &[&str]) -> Result<String, Failure> {
    let output = Command::new("/usr/bin/xcrun")
        .arg("simctl")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| Failure::new(i18n::pick(format!("Could not run xcrun: {error}"), format!("无法执行 xcrun：{error}"), format!("xcrun を実行できませんでした: {error}"))))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let detail = if stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    } else {
        stderr
    };
    if detail.is_empty() {
        Err(Failure::new(i18n::pick("xcrun simctl failed.", "xcrun simctl 执行失败。", "xcrun simctl が失敗しました。")))
    } else {
        Err(Failure::new(i18n::pick(
            format!(
                "xcrun simctl failed: {}",
                truncate_command_summary(&detail, 300)
            ),
            format!(
                "xcrun simctl 执行失败：{}",
                truncate_command_summary(&detail, 300)
            ),
            format!(
                "xcrun simctl が失敗しました: {}",
                truncate_command_summary(&detail, 300)
            ),
        )))
    }
}

pub fn erase_simulator(
    udid: &str,
    name: &str,
    bytes: u64,
    booted: bool,
) -> Result<Activity, Failure> {
    if !valid_simulator_udid(udid) {
        return Err(Failure::new(i18n::pick("Could not verify the simulator identifier.", "无法确认模拟器的标识符。", "シミュレータの識別子を確認できません。")));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (name, bytes, booted);
        return Err(Failure::new(i18n::pick("This operation is only available on macOS.", "此操作仅在 macOS 上可用。", "この操作は macOS でのみ利用できます。")));
    }
    #[cfg(target_os = "macos")]
    {
        if booted {
            let _ = run_simctl(&["shutdown", udid]);
        }
        run_simctl(&["erase", udid])?;
        Ok(Activity::new(
            "sim-erase",
            &format!("Simulator · {name}"),
            i18n::pick("Reset the simulator's apps and data.", "已重置模拟器的应用和数据。", "シミュレータのアプリとデータを初期化しました。"),
            Some(bytes),
            None,
            false,
            epoch(),
        ))
    }
}

pub fn delete_simulator(
    udid: &str,
    name: &str,
    bytes: u64,
    booted: bool,
) -> Result<Activity, Failure> {
    if !valid_simulator_udid(udid) {
        return Err(Failure::new(i18n::pick("Could not verify the simulator identifier.", "无法确认模拟器的标识符。", "シミュレータの識別子を確認できません。")));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (name, bytes, booted);
        return Err(Failure::new(i18n::pick("This operation is only available on macOS.", "此操作仅在 macOS 上可用。", "この操作は macOS でのみ利用できます。")));
    }
    #[cfg(target_os = "macos")]
    {
        if booted {
            let _ = run_simctl(&["shutdown", udid]);
        }
        run_simctl(&["delete", udid])?;
        Ok(Activity::new(
            "sim-delete",
            &format!("Simulator · {name}"),
            i18n::pick("Deleted the simulator device.", "已删除模拟器设备。", "シミュレータデバイスを削除しました。"),
            Some(bytes),
            None,
            false,
            epoch(),
        ))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLine {
    pub item: StorageItem,
    pub warning: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub lines: Vec<ReviewLine>,
    pub bytes: u64,
    pub can_proceed: bool,
}

impl Review {
    pub fn allowed(&self) -> bool {
        !self.lines.is_empty() && self.lines.iter().all(|line| line.block.is_none())
    }
}

pub trait Recycler {
    fn send(&self, path: &str) -> Result<String, Failure>;
}

pub struct FinderTrash;

impl FinderTrash {
    pub fn new() -> Self {
        Self
    }
}

impl Default for FinderTrash {
    fn default() -> Self {
        Self
    }
}

impl Recycler for FinderTrash {
    fn send(&self, path: &str) -> Result<String, Failure> {
        trash_item(path)
            .map(|target| target.to_string_lossy().into_owned())
            .map_err(|error| Failure::new(error.to_string()))
    }
}

struct PathIndex {
    roots: Vec<(String, Vec<String>)>,
}

impl PathIndex {
    fn new(entries: Vec<(String, String)>) -> Self {
        let mut sorted = entries;
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut roots: Vec<(String, Vec<String>)> = Vec::new();
        for (path, id) in sorted {
            if let Some(last) = roots.last_mut() {
                if last.0 == path {
                    last.1.push(id);
                    continue;
                }
            }
            roots.push((path, vec![id]));
        }
        Self { roots }
    }

    fn mark_ancestors(&self, path: &str, found: &mut AHashSet<String>) {
        let trimmed = path.trim_end_matches(|c| c == '/');
        let mut current = if trimmed.is_empty() {
            "/".to_string()
        } else {
            trimmed.to_string()
        };
        loop {
            if let Ok(index) = self
                .roots
                .binary_search_by(|(root, _)| root.as_str().cmp(current.as_str()))
            {
                for id in &self.roots[index].1 {
                    found.insert(id.clone());
                }
            }
            if current == "/" || current.is_empty() {
                break;
            }
            let next = parent(&current);
            if next == current {
                break;
            }
            current = next;
        }
    }
}

pub struct CleanupService {
    recycler: Box<dyn Recycler>,
}

impl Default for CleanupService {
    fn default() -> Self {
        Self::new()
    }
}

fn is_derived_name(name: &str) -> bool {
    for length in 24..=32usize {
        if name.len() >= length + 1 {
            let split = name.len() - length;
            if name.as_bytes()[split - 1] == b'-'
                && name[split..]
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase())
            {
                return true;
            }
        }
    }
    false
}

fn ignore_walk(_: &strata_platform::WalkContext, _: &[strata_platform::BulkEntry], _: &mut [strata_platform::Assignment]) {}

const PROTECTED_HOME_DIRS: [&str; 15] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Library",
    "Applications",
    "Pictures",
    "Movies",
    "Music",
    "Public",
    "Library/Application Support",
    "Library/Caches",
    "Library/Containers",
    "Library/Group Containers",
    "Library/Preferences",
    "Library/Developer",
];

fn manual_trash_location(path: &str) -> bool {
    #[cfg(not(target_os = "windows"))]
    if parent(path) == "/Applications" && path.ends_with(".app") && leaf(path) != "Strata.app" {
        return true;
    }
    let home = home();
    if path == home || !subpath(path, &home) {
        return false;
    }
    !PROTECTED_HOME_DIRS
        .iter()
        .any(|relative| path == format!("{home}/{relative}"))
}

impl CleanupService {
    pub fn new() -> Self {
        Self {
            recycler: Box::new(FinderTrash::new()),
        }
    }

    pub fn with_recycler(recycler: Box<dyn Recycler>) -> Self {
        Self { recycler }
    }

    // Never rely on a path or permission sent from the UI or stored in an old scan.
    fn matches_cleanup_policy(&self, item: &StorageItem) -> bool {
        let Some(cleanup) = item.cleanup else {
            return false;
        };
        let Some(identity) = item.identity else {
            return false;
        };
        if item.partial
            || item.path.is_empty()
            || identity.uid != current_uid()
            || !identity.is_dir
            || item.errors != 0
            || item.files == 0
        {
            return false;
        }
        let path = &item.path;
        let dir = parent(path);
        if Catalog::is_repository(path) {
            return false;
        }
        match cleanup {
            Cleanup::Cache => {
                if Catalog::tools().iter().any(|tool| {
                    tool.cleanup == Some(Cleanup::Cache)
                        && path == &format!("{}/{}", home(), tool.suffix)
                }) {
                    return true;
                }
                if path == &format!("{}/Library/Caches/Homebrew/downloads", home()) {
                    return true;
                }
                let parent_cache = format!("{}/Library/Caches", home());
                let local_cache = format!("{}/.cache", home());
                (dir == parent_cache || dir == local_cache)
                    && Catalog::cache_rule(&leaf(path))
                        .map(|(_, _, rule_cleanup)| rule_cleanup == Some(Cleanup::Cache))
                        .unwrap_or(false)
            }
            Cleanup::Derived => {
                dir == format!("{}/Library/Developer/Xcode/DerivedData", home())
                    && is_derived_name(&leaf(path))
            }
            Cleanup::Dependencies | Cleanup::Build => {
                let rule = Catalog::artifact(path, &leaf(path));
                rule.map(|(kind, rule_cleanup)| {
                    rule_cleanup == Some(cleanup) && kind == item.kind
                })
                .unwrap_or(false)
                    && !LocalStore::protects(path)
            }
        }
    }

    fn matches_manual_trash_policy(&self, item: &StorageItem) -> bool {
        let Some(identity) = item.identity else {
            return false;
        };
        if identity.is_link
            || identity.uid != current_uid()
            || item.partial
            || item.path.is_empty()
            || item.errors != 0
            || item.files == 0
            || !safe_path(&item.path)
            || LocalStore::protects(&item.path)
            || Catalog::is_repository(&item.path)
            || !manual_trash_location(&item.path)
        {
            return false;
        }
        true
    }

    fn tracked(&self, path: &str) -> bool {
        let mut directory = parent(path);
        let mut found = false;
        while directory != "/" && !directory.is_empty() {
            if std::path::Path::new(&format!("{directory}/.git")).exists() {
                found = true;
                break;
            }
            directory = parent(&directory);
        }
        if !found {
            return false;
        }
        #[cfg(not(target_os = "windows"))]
        let git = "/usr/bin/git";
        #[cfg(target_os = "windows")]
        let git = "git";
        let mut command = Command::new(git);
        command
            .arg("--no-optional-locks")
            .arg("-c")
            .arg("core.fsmonitor=false")
            .arg("-c")
            .arg("core.hooksPath=/dev/null")
            .arg("-C")
            .arg(parent(path))
            .arg("ls-files")
            .arg("--error-unmatch")
            .arg("--")
            .arg(leaf(path))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match command.status() {
            Ok(status) => status.code() != Some(1),
            Err(_) => true,
        }
    }

    fn open_items(&self, items: &[StorageItem]) -> AHashSet<String> {
        if items.is_empty() {
            return AHashSet::new();
        }
        let mut found: AHashSet<String> = AHashSet::new();
        let all_ids = || -> AHashSet<String> { items.iter().map(|item| item.id.clone()).collect() };
        let projects: Vec<&StorageItem> = items
            .iter()
            .filter(|item| {
                item.cleanup == Some(Cleanup::Dependencies) || item.cleanup == Some(Cleanup::Build)
            })
            .collect();
        if !projects.is_empty() {
            let (process_list, skipped) = processes();
            if skipped < 0 {
                return all_ids();
            }
            let index = PathIndex::new(
                projects
                    .iter()
                    .map(|item| (parent(&item.path), item.id.clone()))
                    .collect(),
            );
            let uid = current_uid();
            let self_pid = std::process::id() as i32;
            for process in process_list {
                if process.raw.uid != uid || process.raw.pid == self_pid {
                    continue;
                }
                if !SystemProbe::is_runtime(&leaf(&process.path)) {
                    continue;
                }
                let Some(cwd) = process_cwd(process.raw.pid) else {
                    continue;
                };
                index.mark_ancestors(&cwd, &mut found);
            }
        }
        let Some(open_paths) = process_open_paths() else {
            return all_ids();
        };
        let index = PathIndex::new(
            items
                .iter()
                .map(|item| (item.path.clone(), item.id.clone()))
                .collect(),
        );
        for path in open_paths {
            if !path.starts_with('/') {
                continue;
            }
            index.mark_ancestors(&path, &mut found);
        }
        found
    }

    fn unchanged(&self, item: &StorageItem) -> Option<String> {
        let path = &item.path;
        if item.identity != FileIdentity::from_path(path) || !safe_path(path) {
            return Some(i18n::pick("The location or owner changed. Scan again.", "位置或所有者已改变，请重新扫描。", "場所または所有者が変わりました。再スキャンしてください。").to_string());
        }
        if !self.matches_cleanup_policy(item) && !self.matches_manual_trash_policy(item) {
            return Some(i18n::pick("Protected because regenerability could not be verified.", "无法确认可以重新生成，因此已保护。", "再生成できることを確認できないため、保護しています。").to_string());
        }
        if self.tracked(path) {
            return Some(i18n::pick("This contains Git-tracked files, or the Git state could not be checked.", "包含 Git 管理的文件，或无法确认管理状态。", "Git の管理対象が含まれるか、管理状態を確認できません。").to_string());
        }
        let mut walk = Walk::new(epoch());
        walk.walk(path, 0, false, &mut ignore_walk);
        let stats = walk.stats(0);
        if walk.cancelled()
            || stats.errors != 0
            || stats.files != item.files
            || format!("{:x}", stats.digest) != item.stamp
            || FileIdentity::from_path(path) != item.identity
        {
            return Some(i18n::pick("The contents changed after the scan. Scan again.", "扫描后内容已改变，请重新扫描。", "スキャン後に内容が変わりました。再スキャンしてください。").to_string());
        }
        if stats.accessed > item.accessed.unwrap_or(0) {
            return Some(i18n::pick("It was accessed after the scan. Scan again.", "扫描后被访问过，请重新扫描。", "スキャン後に参照されました。再スキャンしてください。").to_string());
        }
        None
    }

    pub fn review(&self, items: &[StorageItem]) -> Review {
        let busy = self.open_items(items);
        let mut seen: AHashSet<String> = AHashSet::new();
        let mut lines: Vec<ReviewLine> = Vec::new();
        for item in items {
            if !seen.insert(item.id.clone()) {
                continue;
            }
            let reason = if busy.contains(&item.id) {
                Some(i18n::pick("Files are in use. Finish the related work first.", "有文件正在使用中，请结束相关作业。", "使用中のファイルがあります。関連する作業を終了してください。").to_string())
            } else {
                self.unchanged(item)
            };
            let warning = match item.cleanup {
                Some(cleanup) => cleanup.effect().to_string(),
                None if reason.is_none() => {
                    i18n::pick("This data will not be regenerated. Check that no needed items are included.", "这是不会重新生成的数据，请确认其中没有需要的项目。", "再生成されないデータです。必要な項目が含まれていないか確認してください。")
                        .to_string()
                }
                None => i18n::pick("This item is protected.", "这是受保护的项目。", "保護対象です。").to_string(),
            };
            lines.push(ReviewLine {
                item: item.clone(),
                warning,
                block: reason,
            });
        }
        let bytes = lines.iter().map(|line| line.item.bytes).sum();
        let can_proceed = !lines.is_empty() && lines.iter().all(|line| line.block.is_none());
        Review {
            lines,
            bytes,
            can_proceed,
        }
    }

    pub fn send(&self, item: &StorageItem) -> Result<Activity, Failure> {
        self.send_inner(item, None)
    }

    pub fn send_with_journal<F>(&self, item: &StorageItem, mut journal: F) -> Result<Activity, Failure>
    where
        F: FnMut(&Activity) -> Result<(), Failure>,
    {
        self.send_inner(item, Some(&mut journal))
    }

    fn send_inner(
        &self,
        item: &StorageItem,
        journal: Option<&mut dyn FnMut(&Activity) -> Result<(), Failure>>,
    ) -> Result<Activity, Failure> {
        let check = self.review(std::slice::from_ref(item));
        if !check.allowed() {
            let message = check
                .lines
                .first()
                .and_then(|line| line.block.clone())
                .unwrap_or_else(|| i18n::pick("Could not verify the target.", "无法确认目标。", "対象を確認できません。").to_string());
            return Err(Failure::new(message));
        }
        let Some(before) = item.identity else {
            return Err(Failure::new(i18n::pick("The folder changed before moving.", "移动前文件夹已改变。", "移動前にフォルダが変わりました。")));
        };
        let Some(container) = FileIdentity::from_path(&parent(&item.path)) else {
            return Err(Failure::new(i18n::pick("The folder changed before moving.", "移动前文件夹已改变。", "移動前にフォルダが変わりました。")));
        };
        if !container.is_dir || FileIdentity::from_path(&item.path) != Some(before) {
            return Err(Failure::new(i18n::pick("The folder changed before moving.", "移动前文件夹已改变。", "移動前にフォルダが変わりました。")));
        }
        let destination = self.recycler.send(&item.path)?;
        if FileIdentity::from_path(&item.path).is_some()
            || FileIdentity::from_path(&destination) != Some(before)
        {
            return Err(Failure::new(
                i18n::pick("Could not verify the destination after moving. Check the Trash in Finder.", "无法验证移动后的位置。请在访达中确认废纸篓。", "移動後の場所を検証できません。Finder のゴミ箱を確認してください。"),
            ));
        }
        let record = TrashRecord {
            source: item.path.clone(),
            destination,
            identity: before,
            parent_id: container,
            stamp: item.stamp.clone(),
            files: item.files,
        };
        let event = Activity::new(
            "trash",
            &format!("{} · {}", item.owner, item.name),
            i18n::pick("Moved to the Trash.", "已移到废纸篓。", "ゴミ箱に移動しました。"),
            Some(item.bytes),
            Some(record),
            false,
            epoch(),
        );
        if let Some(journal) = journal {
            if journal(&event).is_err() {
                return match self.restore(&event) {
                    Ok(_) => Err(Failure::new(
                        i18n::pick("Could not save the history needed for restore, so the item was returned to its original location.", "无法保存恢复所需的历史记录，已放回原位置。", "復元に必要な履歴を保存できなかったため、元の場所に戻しました。"),
                    )),
                    Err(_) => Err(Failure::new(
                        i18n::pick("Could not save the destination or return the item. Check the Trash in Finder.", "无法保存移动位置，也无法放回原位置。请在访达中确认废纸篓。", "移動先を保存できず、元の場所にも戻せません。Finder のゴミ箱を確認してください。"),
                    )),
                };
            }
        }
        Ok(event)
    }

    /// Permanently removes an eligible cleanup item after applying the same
    /// safety review as a move to the Trash.
    pub fn delete(&self, item: &StorageItem) -> Result<Activity, Failure> {
        let check = self.review(std::slice::from_ref(item));
        if !check.allowed() {
            let message = check
                .lines
                .first()
                .and_then(|line| line.block.clone())
                .unwrap_or_else(|| i18n::pick("Could not verify the target.", "无法确认目标。", "対象を確認できません。").to_string());
            return Err(Failure::new(message));
        }
        if item.cleanup.is_none()
            || LocalStore::protects(&item.path)
            || !self.matches_cleanup_policy(item)
        {
            return Err(Failure::new(i18n::pick("Cannot delete a protected item.", "受保护的项目无法删除。", "保護対象のため削除できません。")));
        }
        let Some(before) = item.identity else {
            return Err(Failure::new(i18n::pick("The folder changed before deleting.", "删除前文件夹已改变。", "削除前にフォルダが変わりました。")));
        };
        if before.is_link
            || item.path.is_empty()
            || !safe_path(&item.path)
            || FileIdentity::from_path(&item.path) != Some(before)
        {
            return Err(Failure::new(i18n::pick("The folder changed before deleting.", "删除前文件夹已改变。", "削除前にフォルダが変わりました。")));
        }
        let result = if before.is_dir {
            std::fs::remove_dir_all(&item.path)
        } else {
            std::fs::remove_file(&item.path)
        };
        if let Err(error) = result {
            return Err(Failure::new(error.to_string()));
        }
        if FileIdentity::from_path(&item.path).is_some() {
            return Err(Failure::new(i18n::pick("Could not verify the deletion.", "无法确认删除结果。", "削除結果を確認できませんでした。")));
        }
        let mut event = Activity::new(
            "delete",
            &format!("{} · {}", item.owner, item.name),
            i18n::pick("Permanently deleted.", "已永久删除。", "完全に削除しました。"),
            Some(item.bytes),
            None,
            false,
            epoch(),
        );
        event.restored = false;
        event.purged = true;
        Ok(event)
    }

    pub fn purge_confirmed(&self, event: &Activity) -> Result<Activity, Failure> {
        let Some(record) = event.record.as_ref() else {
            return Err(Failure::new(
                i18n::pick("Could not identify the moved item. Nothing was deleted.", "无法确定已移动的项目，未执行删除。", "移動した項目を特定できません。削除は行いませんでした。"),
            ));
        };
        if event.action != "trash"
            || event.failed
            || event.restored
            || event.purged
            || record.identity.uid != current_uid()
            || !record.identity.is_dir
            || record.files == 0
            || FileIdentity::from_path(&record.destination) != Some(record.identity)
            || !safe_path(&record.destination)
        {
            return Err(Failure::new(
                i18n::pick("Could not identify the moved item. Nothing was deleted.", "无法确定已移动的项目，未执行删除。", "移動した項目を特定できません。削除は行いませんでした。"),
            ));
        }
        let trash = trash_dir().ok();
        let Some(trash) = trash else {
            return Err(Failure::new(
                i18n::pick("Could not verify that the item is directly in this user's Trash.", "无法确认该项目位于此用户的废纸篓顶层。", "このユーザーのゴミ箱直下にあることを確認できません。"),
            ));
        };
        let Some(expected) = FileIdentity::from_path(&trash.to_string_lossy()) else {
            return Err(Failure::new(
                i18n::pick("Could not verify that the item is directly in this user's Trash.", "无法确认该项目位于此用户的废纸篓顶层。", "このユーザーのゴミ箱直下にあることを確認できません。"),
            ));
        };
        if !expected.is_dir
            || expected.is_link
            || expected.uid != current_uid()
            || FileIdentity::from_path(&parent(&record.destination)) != Some(expected)
        {
            return Err(Failure::new(
                i18n::pick("Could not verify that the item is directly in this user's Trash.", "无法确认该项目位于此用户的废纸篓顶层。", "このユーザーのゴミ箱直下にあることを確認できません。"),
            ));
        }
        let Some(open_paths) = process_open_paths() else {
            return Err(Failure::new(i18n::pick("The item may be in use, or its state could not be checked.", "无法确认项目是否正在使用。", "項目が使用中か、確認できません。")));
        };
        if open_paths
            .iter()
            .any(|path| subpath(path, &record.destination))
        {
            return Err(Failure::new(i18n::pick("The item may be in use, or its state could not be checked.", "无法确认项目是否正在使用。", "項目が使用中か、確認できません。")));
        }
        let mut walk = Walk::new(epoch());
        walk.walk(&record.destination, 0, false, &mut ignore_walk);
        let stats = walk.stats(0);
        if walk.cancelled()
            || stats.errors != 0
            || stats.files != record.files
            || format!("{:x}", stats.digest) != record.stamp
            || FileIdentity::from_path(&record.destination) != Some(record.identity)
        {
            return Err(Failure::new(
                i18n::pick("The contents changed after moving to the Trash. Nothing was deleted.", "移到废纸篓后内容已改变，未执行删除。", "ゴミ箱への移動後に内容が変わりました。削除は行いませんでした。"),
            ));
        }
        if let Err(error) = std::fs::remove_dir_all(&record.destination) {
            return Err(Failure::new(error.to_string()));
        }
        if FileIdentity::from_path(&record.destination).is_some() {
            return Err(Failure::new(i18n::pick("Could not verify the deletion.", "无法确认删除结果。", "削除結果を確認できませんでした。")));
        }
        Ok(Activity::new(
            "purge",
            &event.target,
            i18n::pick("Deleted the selected item from the Trash.", "已从废纸篓删除选中的 1 项。", "選択した1件をゴミ箱から削除しました。"),
            event.bytes,
            None,
            false,
            epoch(),
        ))
    }

    pub fn restore(&self, event: &Activity) -> Result<Activity, Failure> {
        let Some(record) = event.record.as_ref() else {
            return Err(Failure::new(i18n::pick("Nothing to restore.", "没有可恢复的对象。", "復元対象がありません。")));
        };
        if event.action != "trash" || event.restored || event.purged {
            return Err(Failure::new(i18n::pick("Nothing to restore.", "没有可恢复的对象。", "復元対象がありません。")));
        }
        if FileIdentity::from_path(&record.destination) != Some(record.identity)
            || !safe_path(&record.destination)
        {
            return Err(Failure::new(
                i18n::pick("The item was not found in the Trash. It may have been moved or the Trash is empty.", "废纸篓中找不到该项目。它可能已被移动，或废纸篓已清空。", "ゴミ箱に同じ項目が見つかりません。移動済みか、ゴミ箱が空になっています。"),
            ));
        }
        let source_parent = parent(&record.source);
        if FileIdentity::from_path(&source_parent) != Some(record.parent_id)
            || !safe_path(&source_parent)
        {
            return Err(Failure::new(
                i18n::pick("Restore was canceled because the original parent folder changed.", "原父文件夹已改变，已中止恢复。", "元の親フォルダが変わったため、復元を中止しました。"),
            ));
        }
        if FileIdentity::from_path(&record.source).is_some() {
            return Err(Failure::new(
                i18n::pick("An item with the same name already exists at the original location. It will not be overwritten.", "原位置已有同名项目，不会覆盖。", "元の場所に同名の項目があります。上書きはしません。"),
            ));
        }
        if restore_no_overwrite(&record.destination, &record.source).is_err()
            || FileIdentity::from_path(&record.source) != Some(record.identity)
        {
            return Err(Failure::new(
                i18n::pick("Could not return the item to its original location. Check the Trash in Finder.", "无法放回原位置。请在访达中确认废纸篓。", "元の場所に戻せませんでした。Finder のゴミ箱を確認してください。"),
            ));
        }
        Ok(Activity::new(
            "restore",
            &event.target,
            i18n::pick("Restored to the original location.", "已放回原位置。", "元の場所へ戻しました。"),
            event.bytes,
            None,
            false,
            epoch(),
        ))
    }
}

#[derive(Clone, Debug, Default)]
pub struct TrashOutcome {
    pub moved_ids: Vec<String>,
    pub moved_bytes: u64,
    pub failed: usize,
    pub history_error: bool,
    pub first_error: Option<String>,
}

/// Moves rule-selected items to the Trash while journaling every result to history.
pub struct TrashAction;

impl TrashAction {
    pub fn new() -> Self {
        Self
    }

    pub fn move_items<F>(&self, items: &[StorageItem], mut append: F) -> TrashOutcome
    where
        F: FnMut(&Activity) -> Result<(), Failure>,
    {
        let cleaner = CleanupService::new();
        let mut outcome = TrashOutcome::default();
        for item in items {
            let result = if item.cleanup.is_none() {
                Err(Failure::new(i18n::pick("Cannot move a protected item.", "受保护的项目无法移动。", "保護対象のため移動できません。")))
            } else {
                cleaner.send_with_journal(item, |event| append(event))
            };
            match result {
                Ok(_) => {
                    outcome.moved_ids.push(item.id.clone());
                    outcome.moved_bytes += item.bytes;
                }
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.first_error.is_none() {
                        outcome.first_error = Some(error.message.clone());
                    }
                    let event = Activity::new(
                        "trash",
                        &item.name,
                        &error.message,
                        None,
                        None,
                        true,
                        epoch(),
                    );
                    if append(&event).is_err() {
                        outcome.history_error = true;
                        break;
                    }
                }
            }
        }
        outcome
    }
}

impl Default for TrashAction {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Default)]
pub struct DeleteOutcome {
    pub deleted_ids: Vec<String>,
    pub deleted_bytes: u64,
    pub failed: usize,
    pub history_error: bool,
    pub first_error: Option<String>,
}

/// Permanently removes rule-selected cleanup items while journaling every result to history.
pub struct DeleteAction;

impl DeleteAction {
    pub fn new() -> Self {
        Self
    }

    pub fn delete_items<F>(&self, items: &[StorageItem], mut append: F) -> DeleteOutcome
    where
        F: FnMut(&Activity) -> Result<(), Failure>,
    {
        let cleaner = CleanupService::new();
        let mut outcome = DeleteOutcome::default();
        for item in items {
            match cleaner.delete(item) {
                Ok(event) => {
                    outcome.deleted_ids.push(item.id.clone());
                    outcome.deleted_bytes += item.bytes;
                    if append(&event).is_err() {
                        outcome.history_error = true;
                        break;
                    }
                }
                Err(error) => {
                    outcome.failed += 1;
                    if outcome.first_error.is_none() {
                        outcome.first_error = Some(error.message.clone());
                    }
                    let event = Activity::new(
                        "delete",
                        &item.name,
                        &error.message,
                        None,
                        None,
                        true,
                        epoch(),
                    );
                    if append(&event).is_err() {
                        outcome.history_error = true;
                        break;
                    }
                }
            }
        }
        outcome
    }
}

impl Default for DeleteAction {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Default)]
pub struct OffloadOutcome {
    pub moved_ids: Vec<String>,
    pub moved_bytes: u64,
    pub failed: usize,
    pub failures: Vec<String>,
    pub history_error: bool,
    pub evicted: usize,
    pub pending_sync: usize,
}

pub fn evict_cloud_path(path: &str) -> Result<(), Failure> {
    #[cfg(target_os = "macos")]
    {
        if !safe_path(path) || !supports_cloud_evict(path) {
            return Err(Failure::new(i18n::pick("Local copies cannot be automatically evicted here.", "无法在此位置自动释放本地副本。", "この場所ではローカル複製を自動解放できません。")));
        }
        let output = Command::new("/usr/bin/brctl")
            .arg("evict")
            .arg(path)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| Failure::new(i18n::pick(format!("Could not run brctl: {error}"), format!("无法执行 brctl：{error}"), format!("brctl を実行できませんでした: {error}"))))?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if stderr.is_empty() { stdout } else { stderr };
        if detail.is_empty() {
            Err(Failure::new(i18n::pick("Could not release the local copy.", "无法释放本地副本。", "ローカル複製を解放できませんでした。")))
        } else {
            Err(Failure::new(i18n::pick(
                format!(
                    "Could not release the local copy: {}",
                    truncate_command_summary(&detail, 300)
                ),
                format!(
                    "无法释放本地副本：{}",
                    truncate_command_summary(&detail, 300)
                ),
                format!(
                    "ローカル複製を解放できませんでした: {}",
                    truncate_command_summary(&detail, 300)
                ),
            )))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        Err(Failure::new(
            i18n::pick("Automatic eviction of local copies is not supported in this environment.", "此环境不支持自动释放本地副本。", "この環境ではローカル複製の自動解放に対応していません。"),
        ))
    }
}

fn offload_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|character| match character {
            '/' | '\\' | '\0' => '_',
            _ => character,
        })
        .collect();
    let cleaned = cleaned.replace("..", "_");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "item".to_string()
    } else {
        trimmed.to_string()
    }
}

fn copy_offload_tree(source: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(source)?;
    if metadata.file_type().is_symlink() {
        #[cfg(unix)]
        {
            let link = std::fs::read_link(source)?;
            std::os::unix::fs::symlink(&link, target)?;
            return Ok(());
        }
        #[cfg(not(unix))]
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "symlinks are not supported",
            ));
        }
    }
    if metadata.is_dir() {
        std::fs::create_dir_all(target)?;
        for entry in std::fs::read_dir(source)? {
            let entry = entry?;
            copy_offload_tree(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else {
        std::fs::copy(source, target)?;
    }
    Ok(())
}

fn remove_offload_target(target: &str) {
    let path = std::path::Path::new(target);
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return;
    };
    if metadata.is_dir() && !metadata.file_type().is_symlink() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn move_to_external_storage(
    cleaner: &CleanupService,
    item: &StorageItem,
    destination: &ExternalStorage,
) -> Result<(String, Option<bool>), Failure> {
    if !cleaner.matches_cleanup_policy(item) && !cleaner.matches_manual_trash_policy(item) {
        return Err(Failure::new(i18n::pick("Cannot offload a protected item.", "受保护的项目无法迁移。", "保護対象のため退避できません。")));
    }
    if subpath(&destination.path, &item.path) {
        return Err(Failure::new(
            i18n::pick("The source is inside the destination. Choose another location.", "迁移目标中包含源位置，请选择其他位置。", "退避先の中に移動元があります。別の場所を選んでください。"),
        ));
    }
    let Some(before) = item.identity else {
        return Err(Failure::new(
            i18n::pick("The item changed before moving. Scan again.", "移动前项目已改变，请重新扫描。", "移動前に項目が変わりました。再スキャンしてください。"),
        ));
    };
    if item.path.is_empty()
        || !safe_path(&item.path)
        || FileIdentity::from_path(&item.path) != Some(before)
    {
        return Err(Failure::new(
            i18n::pick("The item changed before moving. Scan again.", "移动前项目已改变，请重新扫描。", "移動前に項目が変わりました。再スキャンしてください。"),
        ));
    }
    let root = if destination.path == "/" {
        String::new()
    } else {
        destination.path.trim_end_matches('/').to_string()
    };
    let owner = offload_component(&item.owner);
    let name = offload_component(&item.name);
    let folder = format!("{root}/Strata Offload/{owner}");
    let mut target = format!("{folder}/{name}");
    let mut suffix = 2u32;
    while std::fs::symlink_metadata(&target).is_ok() {
        target = format!("{folder}/{name}-{suffix}");
        suffix += 1;
    }
    if subpath(&target, &item.path) {
        return Err(Failure::new(
            i18n::pick("The source is inside the destination. Choose another location.", "迁移目标中包含源位置，请选择其他位置。", "退避先の中に移動元があります。別の場所を選んでください。"),
        ));
    }
    std::fs::create_dir_all(&folder).map_err(|error| {
        Failure::new(i18n::pick(format!("Could not create the destination folder: {error}"), format!("无法创建迁移目标文件夹：{error}"), format!("退避先のフォルダを作成できませんでした: {error}")))
    })?;
    match std::fs::rename(&item.path, &target) {
        Ok(()) => {}
        Err(_) => {
            if let Err(error) = copy_offload_tree(
                std::path::Path::new(&item.path),
                std::path::Path::new(&target),
            ) {
                remove_offload_target(&target);
                return Err(Failure::new(i18n::pick(
                    format!("Could not copy the files: {error}"),
                    format!("无法复制文件：{error}"),
                    format!("ファイルをコピーできませんでした: {error}"),
                )));
            }
            if std::fs::symlink_metadata(&target).is_err() {
                remove_offload_target(&target);
                return Err(Failure::new(i18n::pick("Could not verify the offloaded files.", "无法确认迁移后的文件。", "退避後のファイルを確認できませんでした。")));
            }
            let removed = if before.is_dir {
                std::fs::remove_dir_all(&item.path)
            } else {
                std::fs::remove_file(&item.path)
            };
            if let Err(error) = removed {
                return Err(Failure::new(i18n::pick(
                    format!("Could not delete the source: {error}"),
                    format!("无法删除源位置：{error}"),
                    format!("移動元を削除できませんでした: {error}"),
                )));
            }
        }
    }
    if FileIdentity::from_path(&item.path).is_some() {
        return Err(Failure::new(i18n::pick("Could not delete the source.", "无法删除源位置。", "移動元を削除できませんでした。")));
    }
    let symlink = if destination.symlink {
        #[cfg(unix)]
        let created = std::os::unix::fs::symlink(&target, &item.path);
        #[cfg(windows)]
        let created = if before.is_dir {
            std::os::windows::fs::symlink_dir(&target, &item.path)
        } else {
            std::os::windows::fs::symlink_file(&target, &item.path)
        };
        #[cfg(not(any(unix, windows)))]
        let created: std::io::Result<()> = Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "symlinks are not supported",
        ));
        Some(created.is_ok())
    } else {
        None
    };
    Ok((target, symlink))
}

/// Moves user-selected items to an external SSD or cloud sync folder while journaling every result.
pub struct OffloadService;

impl OffloadService {
    pub fn new() -> Self {
        Self
    }

    fn fail_all<F>(
        &self,
        items: &[StorageItem],
        destination: &ExternalStorage,
        message: String,
        append: &mut F,
    ) -> OffloadOutcome
    where
        F: FnMut(&Activity) -> Result<(), Failure>,
    {
        let mut outcome = OffloadOutcome::default();
        outcome.failed = items.len().max(1);
        outcome.failures.push(message.clone());
        let event = Activity::new(
            "offload",
            &destination.name,
            &message,
            None,
            None,
            true,
            epoch(),
        );
        if append(&event).is_err() {
            outcome.history_error = true;
        }
        outcome
    }

    pub fn offload_items<F>(
        &self,
        items: &[StorageItem],
        destination: &ExternalStorage,
        mut append: F,
    ) -> OffloadOutcome
    where
        F: FnMut(&Activity) -> Result<(), Failure>,
    {
        let destination_identity = FileIdentity::from_path(&destination.path);
        if destination.path.is_empty()
            || !safe_path(&destination.path)
            || !destination_identity
                .map(|identity| identity.is_dir && !identity.is_link)
                .unwrap_or(false)
        {
            return self.fail_all(
                items,
                destination,
                i18n::pick("Could not verify the destination folder. Check the location and permissions.", "无法确认迁移目标文件夹。请检查位置和访问权限。", "退避先のフォルダを確認できません。場所とアクセス権を確認してください。")
                    .to_string(),
                &mut append,
            );
        }
        let requested: u64 = items.iter().map(|item| item.bytes).sum();
        if requested > 0 {
            if let Some(volume) = Volume::new(&destination.path) {
                if volume.free < requested {
                    return self.fail_all(
                        items,
                        destination,
                        i18n::pick("The destination does not have enough free space.", "迁移目标的可用空间不足。", "退避先の空き容量が不足しています。").to_string(),
                        &mut append,
                    );
                }
            }
        }
        let cleaner = CleanupService::new();
        let mut outcome = OffloadOutcome::default();
        for item in items {
            match move_to_external_storage(&cleaner, item, destination) {
                Ok((target, symlink)) => {
                    outcome.moved_ids.push(item.id.clone());
                    outcome.moved_bytes += item.bytes;
                    let mut detail = if destination.kind == ExternalStorageKind::Cloud {
                        if supports_cloud_evict(&target) {
                            if evict_cloud_path(&target).is_ok() {
                                outcome.evicted += 1;
                                i18n::pick(
                                    format!(
                                        "Offloaded to {} and released the local copy ({})",
                                        destination.name, target
                                    ),
                                    format!(
                                        "已迁移到 {} 并释放本地副本（{}）",
                                        destination.name, target
                                    ),
                                    format!(
                                        "{} に退避し、ローカル複製を解放しました（{}）",
                                        destination.name, target
                                    ),
                                )
                            } else {
                                outcome.pending_sync += 1;
                                i18n::pick(
                                    format!(
                                        "Moved to {}. After upload finishes, choose Remove Download in Finder to free internal SSD space ({}).",
                                        destination.name, target
                                    ),
                                    format!(
                                        "已移动到 {}。上传完成后在访达中选择“移除下载项”可增加内置 SSD 可用空间（{}）。",
                                        destination.name, target
                                    ),
                                    format!(
                                        "{} に移動しました。アップロード完了後に Finder で「ダウンロードを削除」すると内蔵 SSD の空きが増えます（{}）",
                                        destination.name, target
                                    ),
                                )
                            }
                        } else {
                            outcome.pending_sync += 1;
                            i18n::pick(
                                format!(
                                    "Moved to {}. Set it to online-only in the sync app to free internal SSD space ({}).",
                                    destination.name, target
                                ),
                                format!(
                                    "已移动到 {}。在同步应用中设为“仅在线”可增加内置 SSD 可用空间（{}）。",
                                    destination.name, target
                                ),
                                format!(
                                    "{} に移動しました。同期アプリ側で「オンラインのみ」に設定すると内蔵 SSD の空きが増えます（{}）",
                                    destination.name, target
                                ),
                            )
                        }
                    } else {
                        i18n::pick(format!("Offloaded to {} ({})", destination.name, target), format!("已迁移到 {}（{}）", destination.name, target), format!("{} に退避しました（{}）", destination.name, target))
                    };
                    match symlink {
                        Some(true) => detail.push_str(i18n::pick(" (created a symlink at the original location)", "（已在原位置创建符号链接）", "（元の場所にシンボリックリンクを作成）")),
                        Some(false) => detail.push_str(
                            i18n::pick(" (offload completed, but creating the symlink failed)", "（迁移已完成，但创建符号链接失败）", "（退避は完了しましたが、シンボリックリンクの作成に失敗しました）"),
                        ),
                        None => {}
                    }
                    let event = Activity::new(
                        "offload",
                        &format!("{} · {}", item.owner, item.name),
                        &detail,
                        Some(item.bytes),
                        None,
                        false,
                        epoch(),
                    );
                    if append(&event).is_err() {
                        outcome.history_error = true;
                        break;
                    }
                }
                Err(error) => {
                    outcome.failed += 1;
                    outcome.failures.push(error.message.clone());
                    let event = Activity::new(
                        "offload",
                        &format!("{} · {}", item.owner, item.name),
                        &error.message,
                        None,
                        None,
                        true,
                        epoch(),
                    );
                    if append(&event).is_err() {
                        outcome.history_error = true;
                        break;
                    }
                }
            }
        }
        outcome
    }
}

impl Default for OffloadService {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub pid: i32,
    pub start: u64,
    pub owner: String,
    pub name: String,
    pub until: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    #[serde(rename = "ownerID", skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
}

fn background_state(pid: i32) -> i32 {
    match is_background_priority(pid) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }
}

impl Limit {
    pub fn active(&self) -> bool {
        ProcessPolicy::valid(self.pid, self.start) && background_state(self.pid) == 1
    }
}

pub enum ProcessPolicy {}

#[cfg(unix)]
struct TempScriptFile {
    path: std::path::PathBuf,
}

#[cfg(unix)]
impl Drop for TempScriptFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn truncate_command_summary(text: &str, limit: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= limit {
        trimmed.to_string()
    } else {
        let mut output: String = trimmed.chars().take(limit).collect();
        output.push('…');
        output
    }
}

fn spawn_pipe_reader<R: Read + Send + 'static>(mut reader: R) -> Receiver<String> {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        let _ = sender.send(String::from_utf8_lossy(&buffer).into_owned());
    });
    receiver
}

/// Executes an automation script. A script starting with `#!` runs directly
/// through its interpreter (so Python, Bun, Node, Ruby, Swift and others work);
/// other scripts run with `/bin/sh -c`.
pub fn run_automation_script(
    script: &str,
    envs: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<String, Failure> {
    if script.trim().is_empty() {
        return Err(Failure::new(i18n::pick("No code to run.", "要执行的代码为空。", "実行するコードが空です。")));
    }
    #[cfg(unix)]
    let mut temp: Option<TempScriptFile> = None;
    #[cfg(not(unix))]
    let temp: Option<()> = None;
    let mut command;
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let trimmed = script.trim_start();
        if trimmed.starts_with("#!") {
            let path = std::env::temp_dir().join(format!("strata-automation-{}.script", new_uuid()));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true).mode(0o700);
            let mut file = options
                .open(&path)
                .map_err(|error| Failure::new(i18n::pick(format!("Could not create a temporary file: {error}"), format!("无法创建临时文件：{error}"), format!("一時ファイルを作成できませんでした: {error}"))))?;
            let guard = TempScriptFile { path: path.clone() };
            file.write_all(trimmed.as_bytes())
                .map_err(|error| Failure::new(i18n::pick(format!("Could not write the code: {error}"), format!("无法写入代码：{error}"), format!("コードを書き込めませんでした: {error}"))))?;
            let _ = std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o700));
            drop(file);
            temp = Some(guard);
            command = Command::new(&path);
        } else {
            command = Command::new("/bin/sh");
            command.arg("-c").arg(script);
        }
    }
    #[cfg(windows)]
    {
        command = Command::new("cmd");
        command.arg("/C").arg(script);
    }
    #[cfg(not(any(unix, windows)))]
    {
        command = Command::new("/bin/sh");
        command.arg("-c").arg(script);
    }
    for (key, value) in envs {
        command.env(key, value);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| Failure::new(i18n::pick(format!("Could not start the code: {error}"), format!("无法启动代码：{error}"), format!("コードを開始できませんでした: {error}"))))?;
    let stdout_reader = child.stdout.take().map(spawn_pipe_reader);
    let stderr_reader = child.stderr.take().map(spawn_pipe_reader);
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    timed_out = true;
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let status = child.wait().ok();
                    break status;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => {
                #[cfg(unix)]
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                drop(temp);
                return Err(Failure::new(i18n::pick(
                    format!("Could not confirm the code exited: {error}"),
                    format!("无法确认代码退出：{error}"),
                    format!("コードの終了を確認できませんでした: {error}"),
                )));
            }
        }
    };
    let collect_wait = if timed_out {
        Duration::from_millis(250)
    } else {
        Duration::from_millis(1500)
    };
    let collect = |reader: Option<Receiver<String>>| -> String {
        reader
            .and_then(|receiver| receiver.recv_timeout(collect_wait).ok())
            .unwrap_or_default()
    };
    let stdout = collect(stdout_reader);
    let stderr = collect(stderr_reader);
    drop(temp);
    if timed_out {
        return Err(Failure::new(i18n::pick("Code execution timed out.", "代码执行超时。", "コードの実行がタイムアウトしました。")));
    }
    let Some(status) = status else {
        return Err(Failure::new(i18n::pick("Could not confirm code execution.", "无法确认代码执行结果。", "コードの実行を確認できませんでした。")));
    };
    if status.success() {
        let summary = if !stdout.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        Ok(truncate_command_summary(summary, 300))
    } else {
        let code = status
            .code()
            .map(|code| code.to_string())
            .unwrap_or_else(|| i18n::pick("signal", "信号", "シグナル").to_string());
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        let detail = truncate_command_summary(detail, 300);
        if detail.is_empty() {
            Err(Failure::new(i18n::pick(
                format!("Code execution failed (exit code {code})."),
                format!("代码执行失败（退出码 {code}）。"),
                format!("コードの実行に失敗しました（終了コード {code}）。"),
            )))
        } else {
            Err(Failure::new(i18n::pick(
                format!("Code execution failed (exit code {code}): {detail}"),
                format!("代码执行失败（退出码 {code}）：{detail}"),
                format!("コードの実行に失敗しました（終了コード {code}）: {detail}"),
            )))
        }
    }
}

impl ProcessPolicy {
    pub fn valid(pid: i32, start: u64) -> bool {
        if pid <= 1 || pid == std::process::id() as i32 {
            return false;
        }
        match process_info(pid) {
            Some(current) => current.uid == current_uid() && current.start == start,
            None => false,
        }
    }

    pub fn lower(row: &RuntimeRow, seconds: i64, rule: Option<&str>) -> Result<Limit, Failure> {
        if !row.adjustable || !Self::valid(row.pid, row.start) {
            return Err(Failure::new(
                i18n::pick("The process exited or is not eligible for this action.", "进程已结束或不在操作范围内。", "プロセスが終了したか、操作の対象外です。"),
            ));
        }
        if background_state(row.pid) != 0 {
            return Err(Failure::new(
                i18n::pick("Priority was already adjusted, so nothing was changed.", "优先级已被调整，因此未更改。", "すでに優先度が調整されているため、変更しませんでした。"),
            ));
        }
        if set_background_priority(row.pid, true).is_err() {
            return Err(Failure::new(
                i18n::pick("macOS did not allow changing the priority.", "macOS 不允许更改优先级。", "macOS が優先度の変更を許可しませんでした。"),
            ));
        }
        let limit = Limit {
            pid: row.pid,
            start: row.start,
            owner: row.owner.clone(),
            name: row.name.clone(),
            until: epoch() + seconds,
            rule: rule.map(|value| value.to_string()),
            owner_id: row
                .classification
                .as_ref()
                .map(|classification| classification.id.clone()),
        };
        if !limit.active() {
            if Self::valid(row.pid, row.start) {
                let _ = set_background_priority(row.pid, false);
            }
            return Err(Failure::new(i18n::pick("Could not verify the priority change.", "无法验证优先级更改。", "優先度の変更を検証できませんでした。")));
        }
        Ok(limit)
    }

    pub fn restore(limit: &Limit) -> Result<(), Failure> {
        // Exited processes need no reset. Never touch a new process reusing the same PID.
        if limit.pid <= 1 || limit.pid == std::process::id() as i32 {
            return Err(Failure::new(i18n::pick("Could not verify the target.", "无法确认目标。", "対象を確認できません。")));
        }
        let Some(process) = process_info(limit.pid) else {
            if !process_exists(limit.pid) {
                return Ok(());
            }
            return Err(Failure::new(
                i18n::pick("Could not read the process state to check its priority.", "无法读取进程状态，不能确认优先级。", "プロセスの状態が読めないため、優先度を確認できません。"),
            ));
        };
        if process.start != limit.start || process.uid != current_uid() {
            return Ok(());
        }
        let state = background_state(limit.pid);
        if state == 0 {
            return Ok(());
        }
        if state != 1
            || set_background_priority(limit.pid, false).is_err()
            || background_state(limit.pid) != 0
        {
            return Err(Failure::new(
                i18n::pick("Could not restore the priority. Try again.", "无法恢复优先级，请重试。", "優先度を戻せませんでした。再試行してください。"),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_trash_location_blocks_root_containers_and_allows_children() {
        let home = home();
        assert!(!manual_trash_location(&home));
        for relative in PROTECTED_HOME_DIRS {
            assert!(
                !manual_trash_location(&format!("{home}/{relative}")),
                "{relative} should be protected"
            );
            assert!(manual_trash_location(&format!("{home}/{relative}/Example")));
        }
        assert!(manual_trash_location(&format!("{home}/OldProject")));
        assert!(!manual_trash_location("/"));
        #[cfg(not(target_os = "windows"))]
        {
            assert!(manual_trash_location("/Applications/Example.app"));
            assert!(!manual_trash_location("/Applications/Strata.app"));
            assert!(!manual_trash_location("/Applications/Example.app/Contents"));
            assert!(!manual_trash_location("/Applications/Nested/Example.app"));
        }
    }
}
