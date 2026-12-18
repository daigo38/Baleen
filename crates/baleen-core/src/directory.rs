use crate::catalog::Partition;
use crate::classification::ProjectContext;
use crate::file_kinds::FileKinds;
use crate::i18n;
use crate::local::{epoch, key, safe_path};
use crate::storage::{InactiveBytes, StorageItem};
use crate::{FileIdentity, Failure};
use serde::Serialize;
use baleen_platform::{
    join_path, list_directory_names, stat_path, Assignment, BulkEntry, Walk, WalkContext,
};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    pub id: String,
    pub path: String,
    pub name: String,
    pub bytes: u64,
    pub directory: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessed: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
    pub inactive_bytes: InactiveBytes,
    pub files: u64,
    pub errors: u32,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryContents {
    #[serde(rename = "itemID")]
    pub item_id: String,
    pub components: Vec<String>,
    pub rows: Vec<DirectoryEntry>,
    pub total: u64,
    pub skipped: u64,
}

pub struct Inspector;

fn includes(
    item: &StorageItem,
    kinds: &mut FileKinds,
    path: &str,
    directory: bool,
    size: i64,
    executable: bool,
) -> bool {
    if !item.partial {
        return true;
    }
    let project = item
        .classification
        .as_ref()
        .map(|c| c.entity == crate::classification::Entity::Project)
        .unwrap_or(false);
    match crate::catalog::partition(path, directory, size, executable, project, kinds) {
        Partition::Descend => ProjectContext::detect_path(path, &item.folder, None).is_none(),
        Partition::File(type_) => type_ == item.kind,
        _ => false,
    }
}

impl Inspector {
    pub fn resolve(item: &StorageItem, components: &[String]) -> Result<String, Failure> {
        let current = FileIdentity::from_path(&item.path);
        if current != item.identity || !safe_path(&item.path) {
            return Err(Failure::new(i18n::pick(
                "The location changed. Scan again.",
                "位置已改变，请重新扫描。",
                "場所が変わりました。再スキャンしてください。",
            )));
        }
        let mut path = item.path.clone();
        for part in components {
            if part.is_empty()
                || part.contains('/')
                || part.as_bytes().contains(&0)
                || part == ".."
                || part == "."
            {
                return Err(Failure::new(i18n::pick(
                    "Invalid folder name.",
                    "文件夹名称无效。",
                    "不正なフォルダ名です。",
                )));
            }
            path = join_path(&path, part);
            let Some(id) = FileIdentity::from_path(&path) else {
                return Err(Failure::new(i18n::pick(
                    "Select an item on the same disk.",
                    "请选择同一磁盘上的项目。",
                    "同じディスク上の項目を選んでください。",
                )));
            };
            if id.dev as i64 != item.device || id.is_link {
                return Err(Failure::new(i18n::pick(
                    "Select an item on the same disk.",
                    "请选择同一磁盘上的项目。",
                    "同じディスク上の項目を選んでください。",
                )));
            }
        }
        Ok(path)
    }

    pub fn inspect(
        item: &StorageItem,
        components: &[String],
    ) -> Result<DirectoryContents, Failure> {
        Self::inspect_with_cancel(item, components, || false)
    }

    pub fn inspect_with_cancel<F: Fn() -> bool>(
        item: &StorageItem,
        components: &[String],
        cancelled: F,
    ) -> Result<DirectoryContents, Failure> {
        let path = Self::resolve(item, components)?;
        if FileIdentity::from_path(&path).map(|i| i.is_dir) != Some(true) {
            return Err(Failure::new(i18n::pick(
                "Select a folder.",
                "请选择文件夹。",
                "フォルダを選んでください。",
            )));
        }
        let mut walk = Walk::new(epoch());
        let mut names = list_directory_names(&path).map_err(|e| Failure::new(e.to_string()))?;
        names.sort();
        let mut rows: Vec<DirectoryEntry> = Vec::new();
        let mut kinds = FileKinds::new();
        for (i, name) in names.iter().enumerate() {
            if cancelled() {
                return Err(Failure::new(i18n::pick(
                    "Measuring the breakdown was canceled.",
                    "已中止明细统计。",
                    "内訳の計測を中止しました。",
                )));
            }
            let child = join_path(&path, name);
            let Some(id) = FileIdentity::from_path(&child) else {
                continue;
            };
            if id.is_link || id.dev as i64 != item.device {
                continue;
            }
            let group = i as i32;
            if item.partial {
                let Some(st) = stat_path(&child) else {
                    continue;
                };
                let executable = (st.identity.mode & 0o111) != 0;
                if !includes(
                    item,
                    &mut kinds,
                    &child,
                    id.is_dir,
                    st.size,
                    executable,
                ) {
                    continue;
                }
                let mut callback = |ctx: &WalkContext,
                                    entries: &[BulkEntry],
                                    assignments: &mut [Assignment]| {
                    for (entry, assignment) in entries.iter().zip(assignments.iter_mut()) {
                        let entry_path = join_path(&ctx.path, &entry.name);
                        let directory = entry.is_dir;
                        let size = entry.logical_bytes as i64;
                        let executable = !directory && (entry.mode & 0o111) != 0;
                        if includes(item, &mut kinds, &entry_path, directory, size, executable) {
                            *assignment = Assignment {
                                group: ctx.group,
                                explore: directory,
                            };
                        } else {
                            *assignment = Assignment::skip();
                        }
                    }
                };
                walk.walk(&child, group, true, &mut callback);
            } else {
                let mut callback = |_: &WalkContext, _: &[BulkEntry], _: &mut [Assignment]| {};
                walk.walk(&child, group, false, &mut callback);
            }
            let stats = walk.stats(group);
            if item.partial && stats.files == 0 && stats.errors == 0 {
                continue;
            }
            let accessed = if stats.accessed > 0 {
                Some(stats.accessed)
            } else {
                None
            };
            let modified = if stats.modified > 0 {
                Some(stats.modified)
            } else {
                None
            };
            rows.push(DirectoryEntry {
                id: key(&child),
                path: child,
                name: name.clone(),
                bytes: stats.bytes,
                directory: id.is_dir,
                accessed,
                modified,
                inactive_bytes: InactiveBytes::from_stats(&stats),
                files: stats.files,
                errors: stats.errors,
            });
        }
        rows.sort_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then_with(|| a.name.cmp(&b.name))
        });
        let total = rows.iter().map(|r| r.bytes).sum();
        Ok(DirectoryContents {
            item_id: item.id.clone(),
            components: components.to_vec(),
            rows,
            total,
            skipped: walk.skipped(),
        })
    }
}
