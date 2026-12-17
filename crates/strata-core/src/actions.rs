use crate::catalog::Catalog;
use crate::live::{RuntimeRow, SystemProbe};
use crate::local::{epoch, home, leaf, parent, safe_path, subpath, LocalStore};
use crate::storage::{Cleanup, StorageItem};
use crate::Failure;
use ahash::AHashSet;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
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
    fn matches_policy(&self, item: &StorageItem) -> bool {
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
            return Some("場所または所有者が変わりました。再スキャンしてください。".to_string());
        }
        if !self.matches_policy(item) {
            return Some("再生成できることを確認できないため、保護しています。".to_string());
        }
        if self.tracked(path) {
            return Some("Git の管理対象が含まれるか、管理状態を確認できません。".to_string());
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
            return Some("スキャン後に内容が変わりました。再スキャンしてください。".to_string());
        }
        if stats.accessed > item.accessed.unwrap_or(0) {
            return Some("スキャン後に参照されました。再スキャンしてください。".to_string());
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
                Some("使用中のファイルがあります。関連する作業を終了してください。".to_string())
            } else {
                self.unchanged(item)
            };
            lines.push(ReviewLine {
                item: item.clone(),
                warning: item
                    .cleanup
                    .map(|cleanup| cleanup.effect().to_string())
                    .unwrap_or_else(|| "保護対象です。".to_string()),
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
                .unwrap_or_else(|| "対象を確認できません。".to_string());
            return Err(Failure::new(message));
        }
        let Some(before) = item.identity else {
            return Err(Failure::new("移動前にフォルダが変わりました。"));
        };
        let Some(container) = FileIdentity::from_path(&parent(&item.path)) else {
            return Err(Failure::new("移動前にフォルダが変わりました。"));
        };
        if !container.is_dir || FileIdentity::from_path(&item.path) != Some(before) {
            return Err(Failure::new("移動前にフォルダが変わりました。"));
        }
        let destination = self.recycler.send(&item.path)?;
        if FileIdentity::from_path(&item.path).is_some()
            || FileIdentity::from_path(&destination) != Some(before)
        {
            return Err(Failure::new(
                "移動後の場所を検証できません。Finder のゴミ箱を確認してください。",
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
            "ゴミ箱に移動しました。",
            Some(item.bytes),
            Some(record),
            false,
            epoch(),
        );
        if let Some(journal) = journal {
            if journal(&event).is_err() {
                return match self.restore(&event) {
                    Ok(_) => Err(Failure::new(
                        "復元に必要な履歴を保存できなかったため、元の場所に戻しました。",
                    )),
                    Err(_) => Err(Failure::new(
                        "移動先を保存できず、元の場所にも戻せません。Finder のゴミ箱を確認してください。",
                    )),
                };
            }
        }
        Ok(event)
    }

    pub fn purge_confirmed(&self, event: &Activity) -> Result<Activity, Failure> {
        let Some(record) = event.record.as_ref() else {
            return Err(Failure::new(
                "移動した項目を特定できません。削除は行いませんでした。",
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
                "移動した項目を特定できません。削除は行いませんでした。",
            ));
        }
        let trash = trash_dir().ok();
        let Some(trash) = trash else {
            return Err(Failure::new(
                "このユーザーのゴミ箱直下にあることを確認できません。",
            ));
        };
        let Some(expected) = FileIdentity::from_path(&trash.to_string_lossy()) else {
            return Err(Failure::new(
                "このユーザーのゴミ箱直下にあることを確認できません。",
            ));
        };
        if !expected.is_dir
            || expected.is_link
            || expected.uid != current_uid()
            || FileIdentity::from_path(&parent(&record.destination)) != Some(expected)
        {
            return Err(Failure::new(
                "このユーザーのゴミ箱直下にあることを確認できません。",
            ));
        }
        let Some(open_paths) = process_open_paths() else {
            return Err(Failure::new("項目が使用中か、確認できません。"));
        };
        if open_paths
            .iter()
            .any(|path| subpath(path, &record.destination))
        {
            return Err(Failure::new("項目が使用中か、確認できません。"));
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
                "ゴミ箱への移動後に内容が変わりました。削除は行いませんでした。",
            ));
        }
        if let Err(error) = std::fs::remove_dir_all(&record.destination) {
            return Err(Failure::new(error.to_string()));
        }
        if FileIdentity::from_path(&record.destination).is_some() {
            return Err(Failure::new("削除結果を確認できませんでした。"));
        }
        Ok(Activity::new(
            "purge",
            &event.target,
            "選択した1件をゴミ箱から削除しました。",
            event.bytes,
            None,
            false,
            epoch(),
        ))
    }

    pub fn restore(&self, event: &Activity) -> Result<Activity, Failure> {
        let Some(record) = event.record.as_ref() else {
            return Err(Failure::new("復元対象がありません。"));
        };
        if event.action != "trash" || event.restored || event.purged {
            return Err(Failure::new("復元対象がありません。"));
        }
        if FileIdentity::from_path(&record.destination) != Some(record.identity)
            || !safe_path(&record.destination)
        {
            return Err(Failure::new(
                "ゴミ箱に同じ項目が見つかりません。移動済みか、ゴミ箱が空になっています。",
            ));
        }
        let source_parent = parent(&record.source);
        if FileIdentity::from_path(&source_parent) != Some(record.parent_id)
            || !safe_path(&source_parent)
        {
            return Err(Failure::new(
                "元の親フォルダが変わったため、復元を中止しました。",
            ));
        }
        if FileIdentity::from_path(&record.source).is_some() {
            return Err(Failure::new(
                "元の場所に同名の項目があります。上書きはしません。",
            ));
        }
        if restore_no_overwrite(&record.destination, &record.source).is_err()
            || FileIdentity::from_path(&record.source) != Some(record.identity)
        {
            return Err(Failure::new(
                "元の場所に戻せませんでした。Finder のゴミ箱を確認してください。",
            ));
        }
        Ok(Activity::new(
            "restore",
            &event.target,
            "元の場所へ戻しました。",
            event.bytes,
            None,
            false,
            epoch(),
        ))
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
                "プロセスが終了したか、操作の対象外です。",
            ));
        }
        if background_state(row.pid) != 0 {
            return Err(Failure::new(
                "すでに優先度が調整されているため、変更しませんでした。",
            ));
        }
        if set_background_priority(row.pid, true).is_err() {
            return Err(Failure::new(
                "macOS が優先度の変更を許可しませんでした。",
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
            return Err(Failure::new("優先度の変更を検証できませんでした。"));
        }
        Ok(limit)
    }

    pub fn restore(limit: &Limit) -> Result<(), Failure> {
        // Exited processes need no reset. Never touch a new process reusing the same PID.
        if limit.pid <= 1 || limit.pid == std::process::id() as i32 {
            return Err(Failure::new("対象を確認できません。"));
        }
        let Some(process) = process_info(limit.pid) else {
            if !process_exists(limit.pid) {
                return Ok(());
            }
            return Err(Failure::new(
                "プロセスの状態が読めないため、優先度を確認できません。",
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
                "優先度を戻せませんでした。再試行してください。",
            ));
        }
        Ok(())
    }
}
