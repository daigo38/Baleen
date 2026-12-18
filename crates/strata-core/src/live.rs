use crate::app_request::is_user_app_path;
use crate::catalog::Catalog;
use crate::classification::{Classification, Confidence, Entity};
use crate::i18n;
use crate::local::{epoch, home, leaf, parent, safe_path, LocalStore, GIB, MIB};
use crate::runtime_index::RuntimeIndex;
use crate::storage::Volume;
use ahash::{AHashMap, AHashSet};
use serde::{Deserialize, Serialize};
use std::path::Path;
use strata_platform::{
    cpu_ticks, current_uid, memory_snapshot, process_clock, process_cwd, process_path,
    processes_raw, FileIdentity, ProcessRaw,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
    Unknown,
}

impl Pressure {
    pub fn label(&self) -> &'static str {
        match self {
            Pressure::Normal => i18n::pick("Normal", "正常", "正常"),
            Pressure::Warning => i18n::pick("Warning", "警告", "警告"),
            Pressure::Critical => i18n::pick("Critical", "危险", "危険"),
            Pressure::Unknown => i18n::pick("Unknown", "未知", "不明"),
        }
    }

    pub fn from_level(level: i32) -> Self {
        match level {
            1 => Pressure::Normal,
            2 => Pressure::Warning,
            4 => Pressure::Critical,
            _ => Pressure::Unknown,
        }
    }
}

impl From<i32> for Pressure {
    fn from(level: i32) -> Self {
        Self::from_level(level)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeRow {
    pub pid: i32,
    pub parent: i32,
    pub start: u64,
    pub name: String,
    pub owner: String,
    pub role: String,
    pub memory: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    pub adjustable: bool,
    #[serde(default)]
    pub terminable: bool,
    #[serde(default)]
    pub limited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
}

impl RuntimeRow {
    pub fn token(&self) -> String {
        format!("{}-{}", self.pid, self.start)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSample {
    pub at: i64,
    pub physical: u64,
    pub used: u64,
    pub wired: u64,
    pub compressed: u64,
    pub swap: u64,
    pub swap_out: u64,
    pub pressure: Pressure,
    pub free: u64,
    pub total: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f64>,
    pub cores: Vec<f64>,
    pub rows: Vec<RuntimeRow>,
    pub skipped: i32,
}

impl LiveSample {
    pub fn group_memory(&self) -> AHashMap<String, u64> {
        let mut result: AHashMap<String, u64> = AHashMap::new();
        for row in &self.rows {
            *result.entry(row.owner.clone()).or_insert(0) += row.memory;
        }
        result
    }

    pub fn group_cpu(&self) -> AHashMap<String, f64> {
        let mut result: AHashMap<String, f64> = AHashMap::new();
        for row in &self.rows {
            *result.entry(row.owner.clone()).or_insert(0.0) += row.cpu.unwrap_or(0.0);
        }
        result
    }
}

const RUNTIME_NAMES: &[&str] = &[
    "node",
    "bun",
    "deno",
    "python",
    "python3",
    "Python",
    "ruby",
    "go",
    "java",
    "cargo",
    "rustc",
    "swift",
    "swift-frontend",
    "xcodebuild",
    "esbuild",
    "tsx",
    "uv",
    "codex",
    "claude",
];

#[derive(Clone)]
struct CachedProcess {
    path: String,
    index_signature: u64,
    row: RuntimeRow,
}

pub struct SystemProbe {
    previous: AHashMap<i32, (u64, u64)>,
    ticks: Vec<strata_platform::CpuTicks>,
    clock: u64,
    metadata: AHashMap<(i32, u64), CachedProcess>,
}

impl Default for SystemProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemProbe {
    pub fn new() -> Self {
        Self {
            previous: AHashMap::new(),
            ticks: Vec::new(),
            clock: 0,
            metadata: AHashMap::new(),
        }
    }

    pub fn is_runtime(name: &str) -> bool {
        RUNTIME_NAMES.contains(&name) || name.starts_with("python3.")
    }

    pub fn chip() -> String {
        strata_platform::computer_info().chip
    }

    fn change(old: &strata_platform::CpuTicks, new: &strata_platform::CpuTicks) -> (f64, f64) {
        let work = new.busy.wrapping_sub(old.busy) as f64;
        let idle = new.idle.wrapping_sub(old.idle) as f64;
        (work, work + idle)
    }

    fn describe(
        process: &ProcessRaw,
        path: &str,
        cpu: Option<f64>,
        index: &RuntimeIndex,
    ) -> RuntimeRow {
        let name = leaf(path);
        let bundle = path
            .find(".app/")
            .map(|offset| path[..offset + 4].to_string());
        let user = process.uid == current_uid();
        let tool = Self::is_runtime(&name);
        let system = path.starts_with("/System/")
            || path.starts_with("/usr/libexec/")
            || path.starts_with("/usr/sbin/")
            || path.starts_with("/sbin/");
        let application = bundle
            .as_ref()
            .and_then(|value| index.application(value));
        let mut owner = application
            .as_ref()
            .map(|value| value.owner.clone())
            .or_else(|| {
                bundle
                    .as_ref()
                    .map(|value| Catalog::app(&leaf(value)))
            })
            .unwrap_or_else(|| Catalog::app(&name));
        let mut role = i18n::pick("Background", "后台", "バックグラウンド").to_string();
        let mut origin = match &application {
            Some(value) => value.source.clone(),
            None => match &bundle {
                Some(value) => Classification::resource(
                    Entity::Application,
                    value,
                    i18n::pick(
                        "Executable inside an app",
                        "应用内的可执行文件",
                        "アプリ内の実行ファイル",
                    ),
                    Confidence::High,
                ),
                None => Classification::resource(
                    Entity::Process,
                    &name,
                    i18n::pick(
                        "Executable name only; owner unverified",
                        "仅有可执行文件名，尚未确认所属",
                        "実行ファイル名のみ。所属は未確認",
                    ),
                    Confidence::Low,
                ),
            },
        };
        let mut dev = None;
        if path.contains("/CoreSimulator/")
            || ["SimRenderServer", "SimMetalHost", "Simulator"].contains(&name.as_str())
        {
            owner = "Simulator".to_string();
            role = if name == "Simulator" {
                i18n::pick("Application", "应用程序", "アプリ本体")
            } else {
                i18n::pick("Virtual device", "虚拟设备", "仮想端末")
            }
            .to_string();
            origin = Classification::resource(
                Entity::Tool,
                &owner,
                i18n::pick(
                    "Simulator location and name",
                    "模拟器的运行位置与名称",
                    "シミュレータの実行場所・名称",
                ),
                Confidence::High,
            );
        } else if path.contains("/ms-playwright/") {
            owner = "Playwright".to_string();
            role = if name.contains("Renderer") {
                i18n::pick("Renderer", "渲染器", "レンダラー")
            } else {
                i18n::pick("Browser", "浏览器", "ブラウザ")
            }
            .to_string();
            origin = Classification::resource(
                Entity::Tool,
                &owner,
                i18n::pick(
                    "Playwright browser location",
                    "Playwright 浏览器保存位置",
                    "Playwright のブラウザ保存先",
                ),
                Confidence::High,
            );
        } else if name == "krunkit" || name.starts_with("qemu-system") {
            owner = if name == "krunkit" {
                "Podman"
            } else {
                "QEMU"
            }
            .to_string();
            role = i18n::pick("Virtual machine", "虚拟机", "仮想マシン").to_string();
            origin = Classification::resource(
                Entity::Tool,
                &owner,
                i18n::pick(
                    "Virtual machine executable name",
                    "虚拟机可执行文件名",
                    "仮想マシンの実行ファイル名",
                ),
                Confidence::Medium,
            );
        } else if bundle.is_some() {
            if application.is_some() {
                origin.evidence.push(
                    i18n::pick(
                        "Executable inside an app",
                        "应用内的可执行文件",
                        "アプリ内の実行ファイル",
                    )
                    .to_string(),
                );
            }
            role = if name.contains("Renderer") || name.contains("WebContent") {
                i18n::pick("Renderer", "渲染器", "レンダラー")
            } else if name.contains("GPU") {
                "GPU"
            } else if name.contains("Helper")
                || name.contains("crashpad")
                || path.contains(".xpc/")
            {
                i18n::pick("Helper", "辅助程序", "ヘルパー")
            } else {
                i18n::pick("Application", "应用程序", "アプリ本体")
            }
            .to_string();
        } else if system || !user {
            owner = "macOS".to_string();
            role = i18n::pick("System", "系统", "システム").to_string();
            origin = Classification::resource(
                Entity::System,
                "macOS",
                i18n::pick(
                    "System location or another user's process",
                    "系统位置或其他用户的进程",
                    "システムの保存場所または別ユーザーの処理",
                ),
                Confidence::High,
            );
        } else {
            if tool {
                role = if name == "node" {
                    "Node.js".to_string()
                } else if name.to_lowercase().starts_with("python") {
                    "Python".to_string()
                } else {
                    Catalog::app(&name)
                };
            }
            if let Some(cwd) = process_cwd(process.pid) {
                dev = index.project(&cwd, Some(&name));
            }
            if let Some(matched) = &dev {
                owner = matched.owner.clone();
                origin = matched.source.clone();
                origin.evidence.push(
                    i18n::pick(
                        "Nearest project containing the working folder",
                        "包含工作文件夹的最近项目",
                        "作業フォルダを含む最も近いプロジェクト",
                    )
                    .to_string(),
                );
                if !tool {
                    origin.confidence = Confidence::Medium;
                }
            }
        }
        owner = index.unique(&owner, &origin);
        origin.purpose = role.clone();
        let installed = bundle
            .as_ref()
            .map(|value| is_user_app_path(value))
            .unwrap_or(false);
        let adjustable = user
            && !system
            && process.pid > 1
            && process.pid != std::process::id() as i32
            && !["macOS", "Strata", "Finder", "Dock", "WindowServer", "Simulator"]
                .contains(&owner.as_str())
            && (installed
                || (tool && dev.as_ref().map(|value| !value.protected).unwrap_or(false)));
        RuntimeRow {
            pid: process.pid,
            parent: process.ppid,
            start: process.start,
            name,
            owner,
            role,
            memory: process.memory,
            cpu,
            app_path: bundle,
            project_name: dev.map(|value| value.owner),
            adjustable,
            terminable: false,
            limited: false,
            classification: Some(origin),
        }
    }

    pub fn read(&mut self, index: &RuntimeIndex) -> LiveSample {
        let ram = memory_snapshot();
        let drive = Volume::new(&home());
        let current = cpu_ticks();
        let n = current.len();
        let mut load: Option<f64> = None;
        let mut cores: Vec<f64> = Vec::new();
        if self.ticks.len() == n && n > 0 {
            let mut work = 0.0;
            let mut total = 0.0;
            for i in 0..n {
                let (used, t) = Self::change(&self.ticks[i], &current[i]);
                cores.push(if t == 0.0 {
                    0.0
                } else {
                    (1000.0 * used / t).round() / 10.0
                });
                work += used;
                total += t;
            }
            if total > 0.0 {
                load = Some((1000.0 * work / total).round() / 10.0);
            }
        }
        self.ticks = current;
        let mut rows: Vec<RuntimeRow> = Vec::new();
        let mut user_pids: AHashSet<i32> = AHashSet::new();
        let mut samples: AHashMap<i32, (u64, u64)> = AHashMap::new();
        let now = process_clock();
        let duration = now.saturating_sub(self.clock);
        let (processes, raw_skipped) = processes_raw();
        let mut skipped = raw_skipped;
        let current_uid_value = current_uid();
        let index_signature = index.signature();
        let mut next_metadata: AHashMap<(i32, u64), CachedProcess> = AHashMap::new();
        for process in processes {
            let mut usage: Option<f64> = None;
            if let Some((old_start, old_time)) = self.previous.get(&process.pid) {
                if *old_start == process.start
                    && duration > 0
                    && n > 0
                    && *old_time <= process.time
                {
                    let percent = 100.0 * (process.time - *old_time) as f64
                        / duration as f64
                        / n as f64;
                    usage = Some((percent * 1000.0).round().min(100_000.0) / 1000.0);
                }
            }
            let key = (process.pid, process.start);
            let cached = self.metadata.get(&key).cloned();
            let (path, mut row) = match cached {
                Some(entry) if entry.index_signature == index_signature => {
                    let mut row = entry.row;
                    row.memory = process.memory;
                    row.cpu = usage;
                    (entry.path, row)
                }
                Some(entry) => {
                    let row = Self::describe(&process, &entry.path, usage, index);
                    (entry.path, row)
                }
                None => match process_path(process.pid) {
                    Some(path) => {
                        let row = Self::describe(&process, &path, usage, index);
                        (path, row)
                    }
                    None => {
                        skipped += 1;
                        continue;
                    }
                },
            };
            if process.uid == current_uid_value {
                user_pids.insert(process.pid);
            }
            samples.insert(process.pid, (process.start, process.time));
            next_metadata.insert(
                key,
                CachedProcess {
                    path,
                    index_signature,
                    row: row.clone(),
                },
            );
            row.terminable = false;
            row.limited = false;
            rows.push(row);
        }
        RuntimeIndex::inherit_parents(&mut rows, &user_pids);
        self.clock = now;
        self.previous = samples;
        self.metadata = next_metadata;
        rows.sort_by(|a, b| b.memory.cmp(&a.memory));
        LiveSample {
            at: epoch(),
            physical: ram.physical,
            used: ram.used,
            wired: ram.wired,
            compressed: ram.compressed,
            swap: ram.swap,
            swap_out: ram.swap_out,
            pressure: Pressure::from_level(ram.pressure),
            free: drive.as_ref().map(|v| v.free).unwrap_or(0),
            total: drive.as_ref().map(|v| v.total).unwrap_or(0),
            cpu: load,
            cores,
            rows,
            skipped,
        }
    }

    pub fn read_default(&mut self) -> LiveSample {
        self.read(&RuntimeIndex::default())
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsagePoint {
    #[serde(default)]
    pub memory: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SamplePoint {
    pub at: i64,
    pub pressure: Pressure,
    pub swap: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f64>,
    #[serde(default)]
    pub memory_top: AHashMap<String, u64>,
    #[serde(default)]
    pub cpu_top: AHashMap<String, f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identities: Option<AHashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspaces: Option<AHashMap<String, UsagePoint>>,
    /// Foreground app owner at this sample, when the measurement observed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front: Option<String>,
}

impl SamplePoint {
    pub fn from_live(sample: &LiveSample) -> Self {
        let mut memory_by_owner: AHashMap<String, u64> = AHashMap::new();
        let mut cpu_by_owner: AHashMap<String, f64> = AHashMap::new();
        for row in &sample.rows {
            *memory_by_owner.entry(row.owner.clone()).or_insert(0) += row.memory;
            *cpu_by_owner.entry(row.owner.clone()).or_insert(0.0) += row.cpu.unwrap_or(0.0);
        }
        let mut memory_sorted: Vec<(String, u64)> = memory_by_owner.into_iter().collect();
        memory_sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let memory_top: AHashMap<String, u64> =
            memory_sorted.into_iter().take(24).collect();
        let mut cpu_sorted: Vec<(String, f64)> = cpu_by_owner
            .into_iter()
            .filter(|(_, value)| *value >= 0.01)
            .collect();
        cpu_sorted.sort_by(|a, b| {
            b.1.partial_cmp(&a.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.0.cmp(&b.0))
        });
        let cpu_top: AHashMap<String, f64> = cpu_sorted.into_iter().take(24).collect();
        let labels: AHashSet<&String> = memory_top.keys().chain(cpu_top.keys()).collect();
        let mut ids: AHashMap<String, String> = AHashMap::new();
        let mut groups: AHashMap<String, UsagePoint> = AHashMap::new();
        for row in &sample.rows {
            let Some(classification) = &row.classification else {
                continue;
            };
            if labels.contains(&row.owner) {
                ids.insert(row.owner.clone(), classification.id.clone());
            }
            let Some(group) = &classification.workspace_id else {
                continue;
            };
            let usage = groups.entry(group.clone()).or_default();
            usage.memory += row.memory;
            if let Some(cpu) = row.cpu {
                usage.cpu = Some(usage.cpu.unwrap_or(0.0) + cpu);
            }
        }
        SamplePoint {
            at: sample.at,
            pressure: sample.pressure,
            swap: sample.swap,
            free: Some(sample.free),
            memory: Some(sample.used),
            cpu: sample.cpu,
            memory_top,
            cpu_top,
            identities: Some(ids),
            workspaces: Some(groups),
            front: None,
        }
    }

    fn historical(at: i64, pressure: Pressure, swap: u64, free: Option<u64>) -> Self {
        SamplePoint {
            at,
            pressure,
            swap,
            free,
            memory: None,
            cpu: None,
            memory_top: AHashMap::new(),
            cpu_top: AHashMap::new(),
            identities: None,
            workspaces: None,
            front: None,
        }
    }

    pub fn guard_directory() -> Option<String> {
        let checkout = LocalStore::checkout()?;
        let base = parent(&checkout);
        let dir = format!("{base}/memory-guard/logs");
        let identity = FileIdentity::from_path(&dir)?;
        if !identity.is_dir || !safe_path(&dir) {
            return None;
        }
        Some(dir)
    }

    pub fn guard_history(dir: Option<&str>, now: i64) -> Vec<SamplePoint> {
        let directory = match dir {
            Some(value) => value.to_string(),
            None => match Self::guard_directory() {
                Some(value) => value,
                None => return Vec::new(),
            },
        };
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return Vec::new();
        };
        let mut files: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("app-") && Path::new(&name).extension().and_then(|e| e.to_str()) == Some("jsonl") {
                    Some(entry.path().to_string_lossy().into_owned())
                } else {
                    None
                }
            })
            .collect();
        files.sort_by(|a, b| b.cmp(a));
        files.truncate(3);
        let mut points: Vec<SamplePoint> = Vec::new();
        for file in files {
            let is_link = FileIdentity::from_path(&file)
                .map(|identity| identity.is_link)
                .unwrap_or(true);
            if is_link {
                continue;
            }
            let Ok(data) = std::fs::read(&file) else {
                continue;
            };
            for line in data.split(|byte| *byte == 10) {
                let Ok(row) = serde_json::from_slice::<GuardRow>(line) else {
                    continue;
                };
                if row.message != "Memory sample" {
                    continue;
                }
                let Ok(time) = chrono::DateTime::parse_from_rfc3339(&row.ts) else {
                    continue;
                };
                let t = time.timestamp();
                if t < now - 86400 * 2 || t > now {
                    continue;
                }
                let free = row.free_gi_b.map(|g| {
                    (g.max(0.0) * GIB as f64) as u64
                });
                let mut snapshot = SamplePoint::historical(
                    t,
                    row.pressure,
                    row.swap_mib * MIB,
                    free,
                );
                for (key, value) in row.groups_mib {
                    *snapshot
                        .memory_top
                        .entry(Catalog::app(&key))
                        .or_insert(0) += value * MIB;
                }
                points.push(snapshot);
            }
        }
        points.sort_by(|a, b| a.at.cmp(&b.at));
        points
    }
}

impl From<&LiveSample> for SamplePoint {
    fn from(sample: &LiveSample) -> Self {
        SamplePoint::from_live(sample)
    }
}

#[derive(Deserialize)]
struct GuardRow {
    ts: String,
    message: String,
    pressure: Pressure,
    #[serde(rename = "swapMiB")]
    swap_mib: u64,
    #[serde(rename = "freeGiB")]
    free_gi_b: Option<f64>,
    #[serde(rename = "groupsMiB", default)]
    groups_mib: AHashMap<String, u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub by_day: AHashMap<String, AHashMap<String, i64>>,
    pub last: AHashMap<String, i64>,
    /// When Strata started observing foreground activations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
}

impl Usage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn activate(&mut self, app: &str, at: i64) {
        if self.since.is_none() {
            self.since = Some(at);
        }
        let day = (at / 86400).to_string();
        *self
            .by_day
            .entry(day)
            .or_default()
            .entry(app.to_string())
            .or_insert(0) += 1;
        self.last.insert(app.to_string(), at);
        self.trim(at);
    }

    pub fn activations(&self, app: &str, from: i64, to: i64) -> i64 {
        let first = from / 86400;
        let last = to / 86400;
        let mut total = 0;
        for (day, apps) in &self.by_day {
            let Ok(day) = day.parse::<i64>() else {
                continue;
            };
            if day < first || day > last {
                continue;
            }
            total += apps.get(app).copied().unwrap_or(0);
        }
        total
    }

    pub fn trim(&mut self, at: i64) {
        let cutoff = at / 86400 - 30;
        self.by_day
            .retain(|day, _| day.parse::<i64>().unwrap_or(0) > cutoff);
        self.last.retain(|_, value| *value > at - 365 * 86400);
    }

    pub fn counts(&self) -> AHashMap<String, i64> {
        let mut output: AHashMap<String, i64> = AHashMap::new();
        for apps in self.by_day.values() {
            for (app, count) in apps {
                *output.entry(app.clone()).or_insert(0) += *count;
            }
        }
        output
    }
}
