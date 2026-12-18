use crate::classification::{Confidence, Entity};
use crate::i18n;
use crate::live::RuntimeRow;
use crate::local::{epoch, key, leaf};
use crate::storage::{InactiveBytes, StorageItem};
use ahash::AHashMap;
use serde::{Deserialize, Serialize};

fn axis_title(raw: &str) -> &'static str {
    match raw {
        "owner" => i18n::pick("Apps & Projects", "应用与项目", "アプリ・プロジェクト"),
        "project" => i18n::pick("Project", "项目", "プロジェクト"),
        "workspace" => i18n::pick("Workspace", "工作区", "ワークスペース"),
        "kind" => i18n::pick("Data Kind", "数据类型", "データの種類"),
        "manager" => i18n::pick("Package Manager", "包管理器", "パッケージ管理"),
        "purpose" => i18n::pick("Data Purpose", "数据用途", "データの用途"),
        "volume" => i18n::pick("Disk", "磁盘", "ディスク"),
        "confidence" => i18n::pick("Classification Confidence", "分类可信度", "分類の確度"),
        "regeneration" => i18n::pick("Regeneration", "再生成方式", "再生成の方法"),
        "entity" => i18n::pick("Entity Type", "所属类型", "所属の種類"),
        "folder" => i18n::pick("Folder", "文件夹", "フォルダ"),
        "age" => i18n::pick("Last Access", "最后访问", "最終アクセス"),
        "frequency" => i18n::pick("Access Days (30 days)", "访问天数（30 天）", "参照日数（30日間）"),
        "safety" => i18n::pick("Cleanup Safety", "可清理性", "整理の可否"),
        "role" => i18n::pick("Process Type", "进程类型", "プロセスの種類"),
        _ => "",
    }
}

pub trait ReportAxis: Sized + Copy + Eq {
    fn raw(&self) -> &'static str;
    fn from_raw(raw: &str) -> Option<Self>;
    fn title(&self) -> String {
        let raw = self.raw();
        let title = axis_title(raw);
        if title.is_empty() {
            raw.to_string()
        } else {
            title.to_string()
        }
    }
    fn pair(values: Option<&[String]>) -> Option<(Self, Self)> {
        let values = values?;
        if values.len() != 2 {
            return None;
        }
        let first = Self::from_raw(&values[0])?;
        let second = Self::from_raw(&values[1])?;
        if first == second {
            return None;
        }
        Some((first, second))
    }
}

impl Entity {
    pub fn title(&self) -> &'static str {
        match self {
            Entity::Application => i18n::pick("App", "应用", "アプリ"),
            Entity::Project => i18n::pick("Project", "项目", "プロジェクト"),
            Entity::Folder => i18n::pick("Folder", "文件夹", "フォルダ"),
            Entity::Tool => i18n::pick("Tool", "工具", "ツール"),
            Entity::System => i18n::pick("System", "系统", "システム"),
            Entity::Process => i18n::pick("Process", "进程", "プロセス"),
        }
    }
}

impl Confidence {
    pub fn as_str(&self) -> &'static str {
        match self {
            Confidence::High => "高",
            Confidence::Medium => "中",
            Confidence::Low => "低",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StorageDimension {
    Owner,
    Project,
    Workspace,
    Kind,
    Manager,
    Purpose,
    Volume,
    Confidence,
    Regeneration,
    Entity,
    Folder,
    Age,
    Frequency,
    Safety,
}

impl ReportAxis for StorageDimension {
    fn raw(&self) -> &'static str {
        match self {
            StorageDimension::Owner => "owner",
            StorageDimension::Project => "project",
            StorageDimension::Workspace => "workspace",
            StorageDimension::Kind => "kind",
            StorageDimension::Manager => "manager",
            StorageDimension::Purpose => "purpose",
            StorageDimension::Volume => "volume",
            StorageDimension::Confidence => "confidence",
            StorageDimension::Regeneration => "regeneration",
            StorageDimension::Entity => "entity",
            StorageDimension::Folder => "folder",
            StorageDimension::Age => "age",
            StorageDimension::Frequency => "frequency",
            StorageDimension::Safety => "safety",
        }
    }

    fn from_raw(raw: &str) -> Option<Self> {
        Some(match raw {
            "owner" => StorageDimension::Owner,
            "project" => StorageDimension::Project,
            "workspace" => StorageDimension::Workspace,
            "kind" => StorageDimension::Kind,
            "manager" => StorageDimension::Manager,
            "purpose" => StorageDimension::Purpose,
            "volume" => StorageDimension::Volume,
            "confidence" => StorageDimension::Confidence,
            "regeneration" => StorageDimension::Regeneration,
            "entity" => StorageDimension::Entity,
            "folder" => StorageDimension::Folder,
            "age" => StorageDimension::Age,
            "frequency" => StorageDimension::Frequency,
            "safety" => StorageDimension::Safety,
            _ => return None,
        })
    }
}

impl StorageDimension {
    pub const ALL: [StorageDimension; 14] = [
        StorageDimension::Owner,
        StorageDimension::Project,
        StorageDimension::Workspace,
        StorageDimension::Kind,
        StorageDimension::Manager,
        StorageDimension::Purpose,
        StorageDimension::Volume,
        StorageDimension::Confidence,
        StorageDimension::Regeneration,
        StorageDimension::Entity,
        StorageDimension::Folder,
        StorageDimension::Age,
        StorageDimension::Frequency,
        StorageDimension::Safety,
    ];

    pub fn all() -> &'static [StorageDimension] {
        &Self::ALL
    }

    pub fn pair(values: Option<&[String]>) -> Option<(Self, Self)> {
        <Self as ReportAxis>::pair(values)
    }

    pub fn title(&self) -> String {
        <Self as ReportAxis>::title(self)
    }

    pub fn label(&self, item: &StorageItem) -> String {
        let classification = item.classification.as_ref();
        match self {
            StorageDimension::Owner => item.owner.clone(),
            StorageDimension::Folder => {
                let prefix: String = key(&item.folder).chars().take(6).collect();
                format!("{} · {}", leaf(&item.folder), prefix)
            }
            StorageDimension::Age => {
                let Some(time) = item.accessed else {
                    return "記録なし".to_string();
                };
                match ((epoch() - time) / 86400).max(0) {
                    0 => "24時間以内".to_string(),
                    1..=6 => "1〜6日前".to_string(),
                    7..=29 => "7〜29日前".to_string(),
                    30..=89 => "30〜89日前".to_string(),
                    90..=179 => "90〜179日前".to_string(),
                    _ => "180日以上前".to_string(),
                }
            }
            StorageDimension::Frequency => {
                if item.accessed.is_none() {
                    return "記録なし".to_string();
                }
                match item.days {
                    0 => "0日".to_string(),
                    1 => "1日".to_string(),
                    2..=3 => "2〜3日".to_string(),
                    4..=7 => "4〜7日".to_string(),
                    8..=14 => "8〜14日".to_string(),
                    _ => "15日以上".to_string(),
                }
            }
            StorageDimension::Safety => {
                if item.cleanup.is_none() {
                    "確認のみ".to_string()
                } else {
                    "整理可能".to_string()
                }
            }
            StorageDimension::Project => classification
                .filter(|c| c.entity == Entity::Project)
                .map(|_| item.owner.clone())
                .unwrap_or_else(|| "プロジェクト外".to_string()),
            StorageDimension::Workspace => classification
                .and_then(|c| c.workspace.clone())
                .unwrap_or_else(|| "ワークスペース外".to_string()),
            StorageDimension::Kind => item.kind.as_str().to_string(),
            StorageDimension::Manager => classification
                .and_then(|c| c.manager.clone())
                .unwrap_or_else(|| "対象外・不明".to_string()),
            StorageDimension::Purpose => classification
                .map(|c| c.purpose.clone())
                .unwrap_or_else(|| item.kind.as_str().to_string()),
            StorageDimension::Volume => classification
                .and_then(|c| c.volume.clone())
                .unwrap_or_else(|| "不明".to_string()),
            StorageDimension::Confidence => classification
                .map(|c| c.confidence.as_str().to_string())
                .unwrap_or_else(|| "未判定".to_string()),
            StorageDimension::Regeneration => classification
                .and_then(|c| c.regeneration.clone())
                .unwrap_or_else(|| "未確認".to_string()),
            StorageDimension::Entity => classification
                .map(|c| c.entity.title().to_string())
                .unwrap_or_else(|| "未判定".to_string()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageIntersection {
    pub row: String,
    pub column: String,
    pub bytes: u64,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inactive_bytes: Option<InactiveBytes>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupedStorage {
    pub row: StorageDimension,
    pub column: StorageDimension,
    pub cells: Vec<StorageIntersection>,
}

struct StorageAccum {
    bytes: u64,
    count: usize,
    inactive: InactiveBytes,
    inactive_complete: bool,
}

impl GroupedStorage {
    pub fn new(
        items: &[StorageItem],
        row: StorageDimension,
        column: StorageDimension,
        limit: usize,
    ) -> Self {
        let mut grouped: AHashMap<(String, String), StorageAccum> = AHashMap::new();
        for item in items {
            let r = row.label(item);
            let c = column.label(item);
            let accumulator = grouped
                .entry((r, c))
                .or_insert_with(|| StorageAccum {
                    bytes: 0,
                    count: 0,
                    inactive: InactiveBytes::default(),
                    inactive_complete: true,
                });
            accumulator.bytes += item.bytes;
            accumulator.count += 1;
            match &item.inactive_bytes {
                Some(values) => {
                    accumulator.inactive.at_least7d += values.at_least7d;
                    accumulator.inactive.at_least30d += values.at_least30d;
                    accumulator.inactive.at_least90d += values.at_least90d;
                    accumulator.inactive.at_least180d += values.at_least180d;
                    accumulator.inactive.unknown += values.unknown;
                }
                None => {
                    accumulator.inactive_complete = false;
                }
            }
        }
        let mut cells: Vec<StorageIntersection> = grouped
            .into_iter()
            .map(|((r, c), accumulator)| StorageIntersection {
                row: r,
                column: c,
                bytes: accumulator.bytes,
                count: accumulator.count,
                inactive_bytes: if accumulator.inactive_complete {
                    Some(accumulator.inactive)
                } else {
                    None
                },
            })
            .collect();
        cells.sort_by(|a, b| {
            if a.bytes == b.bytes {
                (a.row.as_str(), a.column.as_str()).cmp(&(b.row.as_str(), b.column.as_str()))
            } else {
                b.bytes.cmp(&a.bytes)
            }
        });
        cells.truncate(limit);
        GroupedStorage { row, column, cells }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessDimension {
    Owner,
    Workspace,
    Project,
    Entity,
    Role,
    Manager,
    Confidence,
}

impl ReportAxis for ProcessDimension {
    fn raw(&self) -> &'static str {
        match self {
            ProcessDimension::Owner => "owner",
            ProcessDimension::Workspace => "workspace",
            ProcessDimension::Project => "project",
            ProcessDimension::Entity => "entity",
            ProcessDimension::Role => "role",
            ProcessDimension::Manager => "manager",
            ProcessDimension::Confidence => "confidence",
        }
    }

    fn from_raw(raw: &str) -> Option<Self> {
        Some(match raw {
            "owner" => ProcessDimension::Owner,
            "workspace" => ProcessDimension::Workspace,
            "project" => ProcessDimension::Project,
            "entity" => ProcessDimension::Entity,
            "role" => ProcessDimension::Role,
            "manager" => ProcessDimension::Manager,
            "confidence" => ProcessDimension::Confidence,
            _ => return None,
        })
    }
}

impl ProcessDimension {
    pub const ALL: [ProcessDimension; 7] = [
        ProcessDimension::Owner,
        ProcessDimension::Workspace,
        ProcessDimension::Project,
        ProcessDimension::Entity,
        ProcessDimension::Role,
        ProcessDimension::Manager,
        ProcessDimension::Confidence,
    ];

    pub fn all() -> &'static [ProcessDimension] {
        &Self::ALL
    }

    pub fn pair(values: Option<&[String]>) -> Option<(Self, Self)> {
        <Self as ReportAxis>::pair(values)
    }

    pub fn title(&self) -> String {
        <Self as ReportAxis>::title(self)
    }

    pub fn label(&self, row: &RuntimeRow) -> String {
        let classification = row.classification.as_ref();
        match self {
            ProcessDimension::Owner => row.owner.clone(),
            ProcessDimension::Workspace => classification
                .and_then(|c| c.workspace.clone())
                .unwrap_or_else(|| "ワークスペース外".to_string()),
            ProcessDimension::Project => classification
                .filter(|c| c.entity == Entity::Project)
                .map(|_| row.owner.clone())
                .unwrap_or_else(|| "プロジェクト外".to_string()),
            ProcessDimension::Entity => classification
                .map(|c| c.entity.title().to_string())
                .unwrap_or_else(|| "未判定".to_string()),
            ProcessDimension::Role => row.role.clone(),
            ProcessDimension::Manager => classification
                .and_then(|c| c.manager.clone())
                .unwrap_or_else(|| "対象外・不明".to_string()),
            ProcessDimension::Confidence => classification
                .map(|c| c.confidence.as_str().to_string())
                .unwrap_or_else(|| "未判定".to_string()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessIntersection {
    pub row: String,
    pub column: String,
    #[serde(rename = "processCount")]
    pub process_count: usize,
    #[serde(rename = "footprintBytes")]
    pub footprint_bytes: u64,
    #[serde(rename = "cpuPercentOfMachine", skip_serializing_if = "Option::is_none")]
    pub cpu_percent_of_machine: Option<f64>,
    #[serde(rename = "cpuSampleCount")]
    pub cpu_sample_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupedProcesses {
    pub row: ProcessDimension,
    pub column: ProcessDimension,
    pub cells: Vec<ProcessIntersection>,
}

struct ProcessAccum {
    process_count: usize,
    footprint_bytes: u64,
    cpu_sum: f64,
    cpu_samples: usize,
}

impl GroupedProcesses {
    pub fn new(
        items: &[RuntimeRow],
        row: ProcessDimension,
        column: ProcessDimension,
        limit: usize,
        by_cpu: bool,
    ) -> Self {
        let mut grouped: AHashMap<(String, String), ProcessAccum> = AHashMap::new();
        for item in items {
            let r = row.label(item);
            let c = column.label(item);
            let accumulator = grouped.entry((r, c)).or_insert_with(|| ProcessAccum {
                process_count: 0,
                footprint_bytes: 0,
                cpu_sum: 0.0,
                cpu_samples: 0,
            });
            accumulator.process_count += 1;
            accumulator.footprint_bytes += item.memory;
            if let Some(cpu) = item.cpu {
                accumulator.cpu_sum += cpu;
                accumulator.cpu_samples += 1;
            }
        }
        let mut cells: Vec<ProcessIntersection> = grouped
            .into_iter()
            .map(|((r, c), accumulator)| ProcessIntersection {
                row: r,
                column: c,
                process_count: accumulator.process_count,
                footprint_bytes: accumulator.footprint_bytes,
                cpu_percent_of_machine: if accumulator.cpu_samples == 0 {
                    None
                } else {
                    Some(accumulator.cpu_sum)
                },
                cpu_sample_count: accumulator.cpu_samples,
            })
            .collect();
        cells.sort_by(|a, b| {
            if by_cpu && a.cpu_percent_of_machine != b.cpu_percent_of_machine {
                return a
                    .cpu_percent_of_machine
                    .unwrap_or(-1.0)
                    .partial_cmp(&b.cpu_percent_of_machine.unwrap_or(-1.0))
                    .map(|ordering| ordering.reverse())
                    .unwrap_or(std::cmp::Ordering::Equal);
            }
            if a.footprint_bytes == b.footprint_bytes {
                (a.row.as_str(), a.column.as_str()).cmp(&(b.row.as_str(), b.column.as_str()))
            } else {
                b.footprint_bytes.cmp(&a.footprint_bytes)
            }
        });
        cells.truncate(limit);
        GroupedProcesses { row, column, cells }
    }
}

