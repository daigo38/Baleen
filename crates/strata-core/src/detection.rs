use crate::actions::Activity;
use crate::analysis::{Advice, AdviceAction, RuleAction, RuleTrigger, SuggestedRule};
use crate::catalog::Catalog;
use crate::live::{LiveSample, Pressure, RuntimeRow, SamplePoint, Usage};
use crate::local::{key, number, LocalStore, GIB, MIB};
use crate::storage::{Cleanup, Kind, ScanResult, Settings, StorageItem};
use crate::Failure;
use ahash::{AHashMap, AHashSet};
use serde::{Deserialize, Serialize};

/// One owner × kind aggregate for a single day. Only cells of at least 1 MiB are kept.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CapacityCell {
    #[serde(rename = "o")]
    pub owner_key: String,
    #[serde(rename = "n")]
    pub owner: String,
    #[serde(rename = "k")]
    pub kind: String,
    #[serde(rename = "b")]
    pub bytes: u64,
    #[serde(rename = "d", default)]
    pub days: i64,
    #[serde(rename = "p", default)]
    pub partial: bool,
}

impl CapacityCell {
    pub fn new(
        owner_key: &str,
        owner: &str,
        kind: &str,
        bytes: u64,
        days: i64,
        partial: bool,
    ) -> Self {
        Self {
            owner_key: owner_key.to_string(),
            owner: owner.to_string(),
            kind: kind.to_string(),
            bytes,
            days,
            partial,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapacityDay {
    pub at: i64,
    pub scope: String,
    pub partial: bool,
    pub cells: Vec<CapacityCell>,
}

impl Default for CapacityDay {
    fn default() -> Self {
        Self {
            at: 0,
            scope: "test".to_string(),
            partial: false,
            cells: Vec::new(),
        }
    }
}

impl CapacityDay {
    pub fn new(at: i64, scope: &str, partial: bool, cells: Vec<CapacityCell>) -> Self {
        Self {
            at,
            scope: scope.to_string(),
            partial,
            cells,
        }
    }

    pub fn day(&self) -> i64 {
        self.at / 86400
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapacityGrowth {
    pub owner_key: String,
    pub owner: String,
    pub kind: String,
    pub from_bytes: u64,
    pub to_bytes: u64,
    pub delta: i64,
    pub from_at: i64,
    pub to_at: i64,
}

/// Daily snapshots of storage by owner and kind, kept to detect sustained growth.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapacityHistory {
    pub days: Vec<CapacityDay>,
}

struct CapacitySum {
    owner_key: String,
    owner: String,
    kind: String,
    bytes: u64,
    mask: u32,
    has_mask: bool,
    partial: bool,
}

impl CapacityHistory {
    pub const RETENTION_DAYS: i64 = 90;
    pub const WINDOW: i64 = 14 * 86400;
    pub const MINIMUM_SPAN: i64 = 3 * 86400;
    pub const MINIMUM_CELL_BYTES: u64 = MIB;

    pub fn new(mut days: Vec<CapacityDay>) -> Self {
        days.sort_by(|a, b| a.at.cmp(&b.at));
        Self { days }
    }

    pub fn scope(scan: &ScanResult) -> String {
        let mut roots = scan.roots.clone();
        roots.sort();
        let mut volumes: Vec<String> = scan.volumes.iter().map(|v| v.root.clone()).collect();
        volumes.sort();
        let custom = scan.custom_folders.clone().unwrap_or_default();
        let automatic = scan.automatic_folders.clone().unwrap_or_default();
        let version = vec![format!("v{}", scan.index_version.unwrap_or(0))];
        let parts = [roots, volumes, custom, automatic, version];
        let joined: Vec<String> = parts
            .iter()
            .map(|part| part.join("\u{1F}"))
            .collect();
        key(&joined.join("\u{1E}"))
    }

    pub fn snapshot(scan: &ScanResult) -> CapacityDay {
        let mut groups: AHashMap<String, CapacitySum> = AHashMap::new();
        for item in scan.items.iter().filter(|item| item.bytes > 0) {
            let owner_key = item
                .classification
                .as_ref()
                .map(|c| c.id.clone())
                .unwrap_or_else(|| format!("name:{}", item.owner));
            let k = format!("{owner_key}\u{0}{}", item.kind.as_str());
            let sum = groups.entry(k).or_insert_with(|| CapacitySum {
                owner_key: owner_key.clone(),
                owner: item.owner.clone(),
                kind: item.kind.as_str().to_string(),
                bytes: 0,
                mask: 0,
                has_mask: false,
                partial: false,
            });
            sum.bytes += item.bytes;
            sum.partial = sum.partial || item.partial || item.errors > 0;
            if let Some(mask) = item.day_mask {
                sum.mask |= mask;
                sum.has_mask = true;
            }
        }
        let mut cells: Vec<CapacityCell> = groups
            .into_values()
            .filter(|sum| sum.bytes >= Self::MINIMUM_CELL_BYTES)
            .map(|sum| CapacityCell {
                owner_key: sum.owner_key,
                owner: sum.owner,
                kind: sum.kind,
                bytes: sum.bytes,
                days: if sum.has_mask {
                    sum.mask.count_ones() as i64
                } else {
                    0
                },
                partial: sum.partial,
            })
            .collect();
        cells.sort_by(|a, b| {
            if a.bytes == b.bytes {
                if a.owner_key == b.owner_key {
                    a.kind.cmp(&b.kind)
                } else {
                    a.owner_key.cmp(&b.owner_key)
                }
            } else {
                b.bytes.cmp(&a.bytes)
            }
        });
        CapacityDay {
            at: scan.at,
            scope: Self::scope(scan),
            partial: !scan.unavailable.is_empty(),
            cells,
        }
    }

    pub fn record(&mut self, scan: &ScanResult) -> bool {
        let entry = Self::snapshot(scan);
        let before = self.days.clone();
        if let Some(index) = self.days.iter().position(|day| day.day() == entry.day()) {
            self.days[index] = entry.clone();
        } else {
            self.days.push(entry.clone());
        }
        self.days.sort_by(|a, b| a.at.cmp(&b.at));
        let cutoff = entry.day() - Self::RETENTION_DAYS;
        self.days.retain(|day| day.day() >= cutoff);
        self.days != before
    }

    /// Growth from a baseline snapshot (about 7 days back when available) to the latest non-partial snapshot.
    pub fn growth(&self, at: i64) -> Vec<CapacityGrowth> {
        let mut eligible: Vec<&CapacityDay> = self
            .days
            .iter()
            .filter(|day| !day.partial && day.at <= at + 300)
            .collect();
        eligible.sort_by(|a, b| a.at.cmp(&b.at));
        let Some(latest) = eligible.last().copied() else {
            return Vec::new();
        };
        if at - latest.at > 7 * 86400 {
            return Vec::new();
        }
        let candidates: Vec<&CapacityDay> = eligible
            .iter()
            .copied()
            .filter(|day| {
                day.scope == latest.scope
                    && day.at >= latest.at - Self::WINDOW
                    && day.at <= latest.at - Self::MINIMUM_SPAN
            })
            .collect();
        let target = latest.at - 7 * 86400;
        let Some(baseline) = candidates.into_iter().min_by(|a, b| {
            let da = (a.at - target).abs();
            let db = (b.at - target).abs();
            da.cmp(&db).then_with(|| a.at.cmp(&b.at))
        }) else {
            return Vec::new();
        };
        let mut old: AHashMap<String, (u64, bool)> = AHashMap::new();
        for cell in &baseline.cells {
            old.insert(
                format!("{}\u{0}{}", cell.owner_key, cell.kind),
                (cell.bytes, cell.partial),
            );
        }
        let mut output = Vec::new();
        for cell in &latest.cells {
            if cell.partial {
                continue;
            }
            let prior = old.get(&format!("{}\u{0}{}", cell.owner_key, cell.kind));
            if prior.map(|(_, partial)| *partial).unwrap_or(false) {
                continue;
            }
            let before = prior.map(|(bytes, _)| *bytes).unwrap_or(0);
            let delta = cell.bytes as i64 - before as i64;
            if delta <= 0 {
                continue;
            }
            output.push(CapacityGrowth {
                owner_key: cell.owner_key.clone(),
                owner: cell.owner.clone(),
                kind: cell.kind.clone(),
                from_bytes: before,
                to_bytes: cell.bytes,
                delta,
                from_at: baseline.at,
                to_at: latest.at,
            });
        }
        output.sort_by(|a, b| b.delta.cmp(&a.delta));
        output
    }
}

impl LocalStore {
    /// Record one snapshot for the scan's day. Saves only when the history changes.
    pub fn record_capacity(&self, scan: &ScanResult) -> Result<CapacityHistory, Failure> {
        let mut history: CapacityHistory = self.read("capacity")?.unwrap_or_default();
        if history.record(scan) {
            self.write(&history, "capacity")?;
        }
        Ok(history)
    }
}

fn median(values: &[u64]) -> u64 {
    if values.is_empty() {
        return 0;
    }
    let mut ordered = values.to_vec();
    ordered.sort_unstable();
    let count = ordered.len();
    ((ordered[count / 2] as u128 + ordered[(count - 1) / 2] as u128) / 2) as u64
}

fn span_label(seconds: i64) -> String {
    let minutes = ((seconds + 30) / 60).max(1);
    if minutes >= 60 {
        let remainder = minutes % 60;
        if remainder == 0 {
            format!("{}時間", minutes / 60)
        } else {
            format!("{}時間{}分", minutes / 60, remainder)
        }
    } else {
        format!("{minutes}分")
    }
}

fn is_bundle_identifier(value: &str) -> bool {
    let parts: Vec<&str> = value.split('.').collect();
    if parts.len() < 2 {
        return false;
    }
    parts.iter().all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    })
}

fn is_waste_kind(kind: &Kind) -> bool {
    [
        Kind::CACHES,
        Kind::BUILDS,
        Kind::LOGS,
        Kind::PNPM,
        Kind::NPM,
        Kind::YARN,
        Kind::BUN,
        Kind::NODE,
        Kind::PYTHON,
        Kind::PACKAGES,
        Kind::TOOLS,
        Kind::SIMULATORS,
        Kind::VIRTUAL,
        Kind::GIT,
        Kind::SUPPORT,
        Kind::APPLICATION,
        Kind::BACKUPS,
        Kind::MODELS,
    ]
    .iter()
    .any(|candidate| candidate == kind)
}

fn is_surge_kind(kind: &Kind) -> bool {
    is_waste_kind(kind) && *kind != Kind::APPLICATION
}

fn is_stale_hoard_kind(kind: &Kind) -> bool {
    [
        Kind::LOGS,
        Kind::CACHES,
        Kind::BUILDS,
        Kind::SIMULATORS,
        Kind::BACKUPS,
        Kind::ARCHIVES,
        Kind::PACKAGES,
        Kind::TOOLS,
        Kind::MODELS,
        Kind::VIRTUAL,
        Kind::SUPPORT,
    ]
    .iter()
    .any(|candidate| candidate == kind)
}

fn is_browser_cache(item: &StorageItem) -> bool {
    if item.kind != Kind::CACHES {
        return false;
    }
    let owner = item.owner.to_lowercase();
    [
        "google chrome",
        "safari",
        "firefox",
        "arc",
        "brave browser",
        "microsoft edge",
        "chromium",
        "vivaldi",
        "opera",
    ]
    .iter()
    .any(|browser| owner == *browser)
}

fn is_package_store_kind(kind: &Kind) -> bool {
    [
        Kind::PNPM,
        Kind::NPM,
        Kind::YARN,
        Kind::BUN,
        Kind::PYTHON,
        Kind::PACKAGES,
        Kind::TOOLS,
    ]
    .iter()
    .any(|candidate| candidate == kind)
}

fn is_package_store_owner(owner: &str) -> bool {
    let owner = owner.to_lowercase();
    matches!(
        owner.as_str(),
        "uv" | "npm"
            | "npm ストア"
            | "pnpm"
            | "pnpm ストア"
            | "yarn"
            | "bun"
            | "homebrew"
            | "pip"
            | "cargo"
    )
}

fn package_store_commands(items: &[&StorageItem]) -> Vec<&'static str> {
    let mut commands: Vec<&'static str> = Vec::new();
    for item in items {
        let owner = item.owner.to_lowercase();
        let command = if owner == "uv" {
            Some("uv cache prune")
        } else if owner == "pip" {
            Some("pip cache purge")
        } else if owner == "pnpm" || owner == "pnpm ストア" || item.kind == Kind::PNPM {
            Some("pnpm store prune")
        } else if owner == "npm" || owner == "npm ストア" || item.kind == Kind::NPM {
            Some("npm cache clean --force")
        } else if owner == "yarn" || item.kind == Kind::YARN {
            Some("yarn cache clean")
        } else if owner == "bun" || item.kind == Kind::BUN {
            Some("bun pm cache rm")
        } else if owner == "homebrew" {
            Some("brew cleanup")
        } else if owner == "cargo" {
            Some("cargo cache clean")
        } else if item.kind == Kind::PYTHON {
            Some("pip cache purge")
        } else {
            None
        };
        if let Some(command) = command {
            if !commands.contains(&command) {
                commands.push(command);
            }
        }
    }
    commands
}

fn growth_guidance(kind: &Kind) -> &'static str {
    match kind {
        k if k == &Kind::LOGS => {
            "ログの保存期間やローテーションを設定し、古いログを整理してください。"
        }
        k if k == &Kind::CACHES => {
            "キャッシュを生成しているアプリやツールの整理コマンドで、使っていない古いキャッシュを削除してください。"
        }
        k if k == &Kind::BUILDS => {
            "使っていない成果物は整理し、ビルド出力の保存期間を見直してください。"
        }
        k if k == &Kind::VIRTUAL => {
            "仮想マシンのディスク割り当てやスナップショットを確認してください。"
        }
        k if k == &Kind::SIMULATORS => {
            "起動できなくなった古い端末や7日以上未使用のランタイムを xcrun simctl で整理できます。"
        }
        k if k == &Kind::PNPM
            || k == &Kind::NPM
            || k == &Kind::YARN
            || k == &Kind::BUN
            || k == &Kind::NODE
            || k == &Kind::PYTHON
            || k == &Kind::PACKAGES =>
        {
            "使っていないプロジェクトの依存パッケージやキャッシュが残っていないか確認してください。"
        }
        k if k == &Kind::TOOLS => {
            "使っていない古いバージョンの開発ツールを整理してください。"
        }
        k if k == &Kind::MODELS => "使っていないローカルモデルを削除してください。",
        k if k == &Kind::SUPPORT => {
            "使っていないアプリデータの内容を確認し、不要なら整理してください。"
        }
        _ => "増加の内訳を確認し、不要なら整理するか、増加を監視するルールを作ってください。",
    }
}

fn stale_hoard_guidance(item: &StorageItem) -> &'static str {
    let owner = item.owner.to_lowercase();
    if owner.contains("mise") {
        return "mise prune で古いランタイムを削除できます。";
    }
    if owner.contains("docker") {
        return "docker system prune で使っていないイメージやコンテナを整理できます。";
    }
    if owner.contains("homebrew") {
        return "brew cleanup で古いダウンロードやキャッシュを整理できます。";
    }
    match &item.kind {
        k if k == &Kind::LOGS => {
            "ログの保存期間やローテーションを設定し、古いログを整理してください。"
        }
        k if k == &Kind::CACHES => {
            "使っていない古いキャッシュを、生成元のツールやアプリから整理してください。"
        }
        k if k == &Kind::BUILDS => {
            "使っていない古いビルド成果物を整理し、生成元の保存設定を確認してください。"
        }
        k if k == &Kind::SIMULATORS => {
            "使っていないシミュレータ端末や古いデータを整理してください。"
        }
        k if k == &Kind::PACKAGES => {
            "使っていないプロジェクトのパッケージが残っていないか確認してください。"
        }
        k if k == &Kind::ARCHIVES => {
            "不要な古いアーカイブやバックアップを確認し、保存先を見直してください。"
        }
        k if k == &Kind::BACKUPS => {
            "古いバックアップの保持期間を確認し、不要なものを整理してください。"
        }
        k if k == &Kind::TOOLS => "使っていない古いバージョンを整理してください。",
        k if k == &Kind::MODELS => "使っていないローカルモデルを整理してください。",
        k if k == &Kind::VIRTUAL => {
            "使っていない仮想マシンや古いスナップショットを整理してください。"
        }
        k if k == &Kind::SUPPORT => {
            "使っていないアプリデータの内容を確認し、不要なら整理してください。"
        }
        _ => "古いデータの内訳を確認し、保存期間や容量の上限を見直してください。",
    }
}

fn is_core_system_app(owner: &str, apps: &[&StorageItem]) -> bool {
    let lower = owner.to_lowercase();
    if lower == "xcode" || lower.starts_with("com.apple.") {
        return true;
    }
    if apps
        .iter()
        .any(|item| item.path.starts_with("/System/"))
    {
        return true;
    }
    [
        "finder",
        "safari",
        "mail",
        "messages",
        "maps",
        "photos",
        "facetime",
        "calendar",
        "contacts",
        "reminders",
        "notes",
        "music",
        "tv",
        "podcasts",
        "app store",
        "system settings",
        "system preferences",
        "preview",
        "textedit",
        "terminal",
        "activity monitor",
        "calculator",
        "clock",
        "weather",
        "stocks",
        "books",
        "home",
        "shortcuts",
        "automator",
        "dictionary",
        "font book",
        "chess",
        "stickies",
        "mission control",
        "siri",
        "voice memos",
        "freeform",
        "journal",
        "games",
        "system information",
        "disk utility",
        "keychain access",
        "console",
        "migration assistant",
        "boot camp assistant",
        "photo booth",
        "time machine",
    ]
    .iter()
    .any(|name| lower == *name)
}

/// Advice for large re-downloadable package-manager caches, even when frequently used.
pub fn package_store_advice(
    items: &[StorageItem],
    ignored: &AHashSet<String>,
    excluded_ids: &AHashSet<String>,
) -> Vec<Advice> {
    let mut candidates: Vec<&StorageItem> = items
        .iter()
        .filter(|item| {
            item.cleanup == Some(Cleanup::Cache)
                && !ignored.contains(&item.id)
                && !excluded_ids.contains(&item.id)
                && !LocalStore::protects(&item.path)
                && item.bytes >= 100 * MIB
                && (is_package_store_kind(&item.kind) || is_package_store_owner(&item.owner))
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let total: u64 = candidates.iter().map(|item| item.bytes).sum();
    if total < 2 * GIB {
        return Vec::new();
    }
    let count = candidates.len();
    let primary = candidates[0];
    let title = if count == 1 {
        format!(
            "{} のパッケージキャッシュ {} を空ける",
            primary.owner,
            number(total)
        )
    } else {
        format!("パッケージキャッシュ {} を空ける（{} 件）", number(total), count)
    };
    let breakdown = candidates
        .iter()
        .take(3)
        .map(|item| format!("{} {}", item.owner, number(item.bytes)))
        .collect::<Vec<_>>()
        .join("、");
    let commands = package_store_commands(&candidates);
    let command_line = if commands.is_empty() {
        None
    } else {
        Some(commands.join(" && "))
    };
    let display_commands = if commands.is_empty() {
        "各ツールのキャッシュ整理コマンド".to_string()
    } else {
        commands.join("、")
    };
    vec![Advice {
        id: "package-store".to_string(),
        action: AdviceAction::Inspect,
        title,
        reason: format!(
            "内訳は {} です。頻繁に使われていても、再ダウンロードできるキャッシュは整理できます。",
            breakdown
        ),
        next: format!(
            "次回の利用時に再ダウンロードされます。{} で整理できます。",
            display_commands
        ),
        owner: None,
        kind: Some(primary.kind.as_str().to_string()),
        item_ids: candidates.iter().map(|item| item.id.clone()).collect(),
        bytes: Some(total),
        pid: None,
        signal: Some("package-store".to_string()),
        confidence: Some("中".to_string()),
        suggested_rule: Some(SuggestedRule {
            trigger: RuleTrigger::StorageDelta,
            target: primary.kind.as_str().to_string(),
            owner: None,
            action: RuleAction::Notify,
            label: "キャッシュ増加を監視".to_string(),
            threshold: Some(2.0),
            window_minutes: Some(1440),
            action_min_age_days: None,
        }),
        command: command_line,
        tradeoff: Some(
            "次回の利用時に再ダウンロードが発生し、通信量と時間が増える場合があります。"
                .to_string(),
        ),
        source_url: None,
        source_label: None,
        strategic: false,
    }]
}

/// Advice bundling simulator device/runtime storage.
pub fn simulator_advice(
    items: &[StorageItem],
    ignored: &AHashSet<String>,
    eligible_ids: &AHashSet<String>,
    excluded_ids: &AHashSet<String>,
) -> Vec<Advice> {
    let mut candidates: Vec<&StorageItem> = items
        .iter()
        .filter(|item| {
            item.kind == Kind::SIMULATORS
                && !ignored.contains(&item.id)
                && !eligible_ids.contains(&item.id)
                && !excluded_ids.contains(&item.id)
                && !LocalStore::protects(&item.path)
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    let total: u64 = candidates.iter().map(|item| item.bytes).sum();
    let inactive30: u64 = candidates
        .iter()
        .filter_map(|item| item.inactive_bytes.as_ref())
        .map(|values| values.at_least30d)
        .sum();
    if total < 4 * GIB || (candidates.len() < 2 && inactive30 < GIB) {
        return Vec::new();
    }
    let count = candidates.len();
    let title = if count == 1 {
        format!(
            "{} のシミュレータ {} を整理・軽量化する",
            candidates[0].owner,
            number(total)
        )
    } else {
        format!(
            "シミュレータ {} を整理・軽量化する（{} 件）",
            number(total),
            count
        )
    };
    let reason = if inactive30 > 0 {
        format!(
            "シミュレータのデータが合計 {} あり、うち {} は30日以上参照も更新もされていません。",
            number(total),
            number(inactive30)
        )
    } else {
        format!("シミュレータのデータが合計 {} あります。", number(total))
    };
    let threshold = (((total as f64 / GIB as f64) * 12.0).ceil() / 10.0).max(0.1);
    let simslim = total >= 8 * GIB;
    let next = if simslim {
        "xcrun simctl delete unavailable で起動できなくなった古い端末を削除し、xcrun simctl runtime delete --notUsedSinceDays 7 で7日以上使われていないランタイム本体を削除できます。端末を残したまま軽量化するなら simslim で背景サービスを抑えられます。"
    } else {
        "xcrun simctl delete unavailable で起動できなくなった古い端末を削除し、xcrun simctl runtime delete --notUsedSinceDays 7 で7日以上使われていないランタイム本体を削除できます。"
    };
    vec![Advice {
        id: "simulators".to_string(),
        action: AdviceAction::Inspect,
        title,
        reason,
        next: next.to_string(),
        owner: None,
        kind: Some(Kind::SIMULATORS.as_str().to_string()),
        item_ids: candidates.iter().map(|item| item.id.clone()).collect(),
        bytes: Some(total),
        pid: None,
        signal: Some("simulators".to_string()),
        confidence: Some("中".to_string()),
        suggested_rule: Some(SuggestedRule {
            trigger: RuleTrigger::Storage,
            target: Kind::SIMULATORS.as_str().to_string(),
            owner: None,
            action: RuleAction::Notify,
            label: "シミュレータ容量を監視".to_string(),
            threshold: Some(threshold),
            window_minutes: None,
            action_min_age_days: None,
        }),
        command: Some(
            "xcrun simctl delete unavailable && xcrun simctl runtime delete --notUsedSinceDays 7"
                .to_string(),
        ),
        tradeoff: if simslim {
            Some("simslim は Siri・Spotlight・写真解析などの背景サービスを止めるため、それらを使う検証時は解除してください。".to_string())
        } else {
            None
        },
        source_url: if simslim {
            Some("https://github.com/MobAI-App/simslim".to_string())
        } else {
            None
        },
        source_label: if simslim {
            Some("MobAI-App/simslim".to_string())
        } else {
            None
        },
        strategic: false,
    }]
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutoScanTrigger {
    StorageRule,
    Daily,
}

/// Decides whether Strata should start a scan automatically right now.
pub fn auto_scan_trigger(
    at: i64,
    scan_at: Option<i64>,
    last_scan_request: i64,
    has_storage_rule: bool,
    interval_minutes: i64,
) -> Option<AutoScanTrigger> {
    let since_scan_or_request = scan_at.unwrap_or(0).max(last_scan_request);
    if has_storage_rule && at - since_scan_or_request >= interval_minutes * 60 {
        return Some(AutoScanTrigger::StorageRule);
    }
    if let Some(scan_at) = scan_at {
        if at - scan_at >= 86400 && at - last_scan_request >= 3600 {
            return Some(AutoScanTrigger::Daily);
        }
    }
    None
}

fn max_by_keep_first<'a, T, F>(values: impl Iterator<Item = &'a T>, mut larger: F) -> Option<&'a T>
where
    F: FnMut(&T, &T) -> bool,
{
    let mut best: Option<&'a T> = None;
    for value in values {
        match best {
            None => best = Some(value),
            Some(current) => {
                if larger(value, current) {
                    best = Some(value);
                }
            }
        }
    }
    best
}

/// Advice for sustained growth from daily capacity snapshots.
#[allow(clippy::too_many_arguments)]
pub fn growth_advice(
    items: &[StorageItem],
    live: Option<&LiveSample>,
    usage: &Usage,
    settings: &Settings,
    history: &CapacityHistory,
    eligible_ids: &AHashSet<String>,
    at: i64,
) -> Vec<Advice> {
    let growths = history.growth(at);
    if growths.is_empty() {
        return Vec::new();
    }
    let ignored: AHashSet<&str> = settings.ignore.iter().map(String::as_str).collect();
    let running: AHashSet<&str> = live
        .map(|sample| sample.rows.iter().map(|row| row.owner.as_str()).collect())
        .unwrap_or_default();
    let mut app_last_use: AHashMap<&str, i64> = AHashMap::new();
    for item in items
        .iter()
        .filter(|item| item.kind == Kind::APPLICATION && item.path.ends_with(".app"))
    {
        if let Some(last) = item.last_use {
            let entry = app_last_use.entry(item.owner.as_str()).or_insert(0);
            if last > *entry {
                *entry = last;
            }
        }
    }
    let mut groups: AHashMap<String, Vec<&StorageItem>> = AHashMap::new();
    let mut by_owner_key: AHashMap<String, Vec<&StorageItem>> = AHashMap::new();
    for item in items {
        let owner_key = item.owner_key();
        groups
            .entry(format!("{owner_key}\u{0}{}", item.kind.as_str()))
            .or_default()
            .push(item);
        by_owner_key.entry(owner_key).or_default().push(item);
    }
    let mut output: Vec<Advice> = Vec::new();
    for growth in growths {
        let Some(kind) = Kind::from_raw(&growth.kind) else {
            continue;
        };
        if !is_waste_kind(&kind) {
            continue;
        }
        let k = format!("{}\u{0}{}", growth.owner_key, growth.kind);
        let Some(all) = groups.get(&k) else {
            continue;
        };
        if all.is_empty() {
            continue;
        }
        let cell_items: Vec<&StorageItem> = all
            .iter()
            .copied()
            .filter(|item| !ignored.contains(item.id.as_str()))
            .collect();
        if cell_items.is_empty()
            || cell_items
                .iter()
                .all(|item| eligible_ids.contains(&item.id))
        {
            continue;
        }
        let delta = growth.delta as u64;
        if delta < 512 * MIB {
            continue;
        }
        if growth.from_bytes != 0
            && (delta as u128) * 5 < growth.from_bytes as u128
            && delta < 2 * GIB
        {
            continue;
        }
        let owner = max_by_keep_first(cell_items.iter().copied(), |a, b| a.bytes > b.bytes)
            .map(|item| item.owner.clone())
            .unwrap_or_else(|| growth.owner.clone());
        if running.contains(owner.as_str()) || running.contains(growth.owner.as_str()) {
            continue;
        }
        if usage.activations(&owner, growth.from_at, growth.to_at) != 0 {
            continue;
        }
        let app_last = app_last_use.get(owner.as_str()).copied().unwrap_or(0);
        if app_last >= growth.from_at {
            continue;
        }
        let cell_ids: AHashSet<&str> = cell_items.iter().map(|item| item.id.as_str()).collect();
        let other_last = by_owner_key
            .get(&growth.owner_key)
            .map(|list| {
                list.iter()
                    .filter(|item| !cell_ids.contains(item.id.as_str()))
                    .filter_map(|item| item.last_activity())
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        if other_last >= growth.from_at {
            continue;
        }
        let last_used = (usage.last.get(&owner).copied().unwrap_or(0)).max(app_last).max(other_last);
        if last_used <= 0 || last_used >= growth.from_at {
            continue;
        }
        let span_days = ((growth.to_at - growth.from_at + 43200) / 86400).max(1);
        let idle_days = ((at - last_used) / 86400).max(0);
        let rate = number(delta / span_days as u64);
        let guidance = growth_guidance(&kind);
        let advice = Advice {
            id: format!("growth-{}", key(&format!("{}\u{0}{}", growth.owner_key, growth.kind))),
            action: AdviceAction::Inspect,
            title: format!(
                "{} の {} が使われないまま {} 増加",
                owner,
                growth.kind,
                number(delta)
            ),
            reason: format!(
                "直近{}日間で {} から {} に増えました（1日平均 +{}）。最終利用は{}日前です。",
                span_days,
                number(growth.from_bytes),
                number(growth.to_bytes),
                rate,
                idle_days
            ),
            next: guidance.to_string(),
            owner: Some(owner.clone()),
            kind: Some(growth.kind.clone()),
            item_ids: cell_items.iter().map(|item| item.id.clone()).collect(),
            bytes: Some(delta),
            pid: None,
            signal: Some("growth".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::StorageDelta,
                target: growth.kind.clone(),
                owner: Some(owner),
                action: RuleAction::Notify,
                label: "急増を監視".to_string(),
                threshold: None,
                window_minutes: None,
                action_min_age_days: None,
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        };
        output.push(advice);
    }
    output.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
    output.truncate(3);
    output
}

pub fn surge_advice(
    items: &[StorageItem],
    settings: &Settings,
    eligible_ids: &AHashSet<String>,
    previous_scan_at: Option<i64>,
    at: i64,
) -> Vec<Advice> {
    let ignored: AHashSet<&str> = settings.ignore.iter().map(String::as_str).collect();
    let mut output: Vec<Advice> = Vec::new();
    for item in items {
        if ignored.contains(item.id.as_str())
            || item.partial
            || item.errors != 0
            || eligible_ids.contains(&item.id)
            || LocalStore::protects(&item.path)
            || !is_surge_kind(&item.kind)
        {
            continue;
        }
        let Some(raw_delta) = item.delta else {
            continue;
        };
        if raw_delta <= 0 {
            continue;
        }
        let added = raw_delta as u64;
        if added < GIB {
            continue;
        }
        let before = if item.bytes > added {
            item.bytes - added
        } else {
            0
        };
        let half_before = before / 2 + before % 2;
        if !(before == 0 || added >= half_before || added >= 3 * GIB) {
            continue;
        }
        let reason = match previous_scan_at {
            Some(previous) if previous > 0 && previous < at => format!(
                "前回スキャンから約{}で {} から {} に増加しました（+{}）。",
                span_label(at - previous),
                number(before),
                number(item.bytes),
                number(added)
            ),
            _ => format!(
                "前回スキャン時点の {} から {} に増加しました（+{}）。",
                number(before),
                number(item.bytes),
                number(added)
            ),
        };
        output.push(Advice {
            id: format!("surge-{}", item.id),
            action: AdviceAction::Inspect,
            title: format!(
                "{} の {} が急増（+{}）",
                item.owner,
                item.name,
                number(added)
            ),
            reason,
            next: growth_guidance(&item.kind).to_string(),
            owner: Some(item.owner.clone()),
            kind: Some(item.kind.as_str().to_string()),
            item_ids: vec![item.id.clone()],
            bytes: Some(added),
            pid: None,
            signal: Some("surge".to_string()),
            confidence: Some(if added >= 3 * GIB { "高" } else { "中" }.to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::StorageDelta,
                target: item.kind.as_str().to_string(),
                owner: Some(item.owner.clone()),
                action: RuleAction::Notify,
                label: "急増を監視".to_string(),
                threshold: None,
                window_minutes: None,
                action_min_age_days: None,
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }
    output.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
    output.truncate(2);
    output
}

pub fn stale_hoard_advice(
    items: &[StorageItem],
    ignored: &AHashSet<String>,
    eligible_ids: &AHashSet<String>,
    excluded_ids: &AHashSet<String>,
    _at: i64,
) -> Vec<Advice> {
    let mut output: Vec<Advice> = Vec::new();
    for item in items {
        if ignored.contains(&item.id)
            || eligible_ids.contains(&item.id)
            || excluded_ids.contains(&item.id)
            || !is_stale_hoard_kind(&item.kind)
            || is_browser_cache(item)
            || item.bytes < 2 * GIB
        {
            continue;
        }
        let Some(inactive) = &item.inactive_bytes else {
            continue;
        };
        let stale = inactive.at_least30d;
        let mostly_stale =
            stale >= GIB && (stale as u128) * 10 >= (item.bytes as u128) * 8;
        let half_stale = stale >= 2 * GIB && (stale as u128) * 2 >= item.bytes as u128;
        let very_large_stale = stale >= 5 * GIB;
        if !(mostly_stale || half_stale || very_large_stale) {
            continue;
        }
        let percent = stale * 100 / item.bytes;
        let is_mise = item.owner.to_lowercase().contains("mise");
        let title = if is_mise {
            format!("{} の古いランタイム {} を整理する", item.owner, number(stale))
        } else {
            format!("{} の古いデータ {} を整理する", item.owner, number(stale))
        };
        let next = if is_mise {
            "mise prune で古いランタイムを削除できます。".to_string()
        } else {
            stale_hoard_guidance(item).to_string()
        };
        output.push(Advice {
            id: format!("stale-hoard-{}", item.id),
            action: AdviceAction::Inspect,
            title,
            reason: format!(
                "全 {} のうち {}%（{}）が30日以上参照も更新もされていません。",
                number(item.bytes),
                percent,
                number(stale)
            ),
            next,
            owner: Some(item.owner.clone()),
            kind: Some(item.kind.as_str().to_string()),
            item_ids: vec![item.id.clone()],
            bytes: Some(stale),
            pid: None,
            signal: Some("stale-hoard".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::StorageDelta,
                target: item.kind.as_str().to_string(),
                owner: Some(item.owner.clone()),
                action: RuleAction::Notify,
                label: "増加を監視".to_string(),
                threshold: None,
                window_minutes: None,
                action_min_age_days: None,
            }),
            command: if is_mise {
                Some("mise prune".to_string())
            } else {
                None
            },
            tradeoff: if is_mise {
                Some("不要なランタイムは再インストールが必要です。プロジェクトごとの .tool-versions を確認してから実行してください。".to_string())
            } else {
                None
            },
            source_url: if is_mise {
                Some("https://mise.jdx.dev/cli/prune.html".to_string())
            } else {
                None
            },
            source_label: if is_mise {
                Some("mise docs".to_string())
            } else {
                None
            },
            strategic: false,
        });
    }
    output.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
    output.truncate(2);
    output
}

pub fn churn_advice(
    items: &[StorageItem],
    events: &[Activity],
    ignored: &AHashSet<String>,
    at: i64,
) -> (Vec<Advice>, AHashSet<String>) {
    let window: i64 = 90 * 86400;
    let mut times: AHashMap<&str, Vec<i64>> = AHashMap::new();
    for event in events {
        if event.action != "trash" || event.failed || event.restored {
            continue;
        }
        let Some(record) = &event.record else {
            continue;
        };
        if event.at < at - window || event.at > at {
            continue;
        }
        times
            .entry(record.source.as_str())
            .or_default()
            .push(event.at);
    }
    let mut output: Vec<Advice> = Vec::new();
    let mut paths: AHashSet<String> = AHashSet::new();
    for item in items {
        if ignored.contains(&item.id) || item.bytes < 100 * MIB {
            continue;
        }
        let Some(list) = times.get(item.path.as_str()) else {
            continue;
        };
        if list.len() < 2 {
            continue;
        }
        paths.insert(item.path.clone());
        let earliest = list.iter().copied().min().unwrap_or(at);
        let days = ((at - earliest) / 86400).max(1);
        let guidance = match item.cleanup {
            Some(crate::storage::Cleanup::Build) | Some(crate::storage::Cleanup::Derived) => {
                "都度消すのではなく、成果物の保存期間や生成元の設定を見直してください。"
            }
            Some(crate::storage::Cleanup::Dependencies) => {
                "使うプロジェクトか確認し、容量の上限を設定するか監視ルールを作成してください。"
            }
            _ => "同じ場所が繰り返し作られるため、保存期間や容量の上限を設定するか、生成元の設定を見直してください。",
        };
        output.push(Advice {
            id: format!("churn-{}", item.id),
            action: AdviceAction::Inspect,
            title: format!("{} の {} が繰り返し再生成", item.owner, item.name),
            reason: format!(
                "過去{}日間に同じ場所を{}回整理しましたが、現在 {} が再び生成されています。",
                days,
                list.len(),
                number(item.bytes)
            ),
            next: guidance.to_string(),
            owner: Some(item.owner.clone()),
            kind: Some(item.kind.as_str().to_string()),
            item_ids: vec![item.id.clone()],
            bytes: Some(item.bytes),
            pid: None,
            signal: Some("churn".to_string()),
            confidence: Some("高".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::Schedule,
                target: item.kind.as_str().to_string(),
                owner: Some(item.owner.clone()),
                action: RuleAction::Trash,
                label: "定期整理ルールを作成".to_string(),
                threshold: None,
                window_minutes: None,
                action_min_age_days: Some(30),
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }
    output.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
    output.truncate(2);
    (output, paths)
}

pub fn orphan_advice(
    items: &[StorageItem],
    live: Option<&LiveSample>,
    usage: &Usage,
    ignored: &AHashSet<String>,
    at: i64,
) -> Vec<Advice> {
    let app_items: Vec<&StorageItem> = items
        .iter()
        .filter(|item| item.kind == Kind::APPLICATION && item.path.ends_with(".app"))
        .collect();
    let mut installed_owners: AHashSet<String> = AHashSet::new();
    let mut installed_ids: AHashSet<String> = AHashSet::new();
    let mut installed_bundle_ids: AHashSet<String> = AHashSet::new();
    for item in app_items {
        installed_owners.insert(item.owner.to_lowercase());
        installed_owners.insert(Catalog::app(&crate::local::leaf(&item.path)).to_lowercase());
        if let Some(classification) = &item.classification {
            installed_ids.insert(classification.id.clone());
            for evidence in &classification.evidence {
                if let Some(id) = evidence.strip_prefix("アプリの識別子 ") {
                    installed_bundle_ids.insert(id.to_string());
                }
            }
        }
    }
    let running: AHashSet<String> = live
        .map(|sample| {
            sample
                .rows
                .iter()
                .map(|row| row.owner.to_lowercase())
                .collect()
        })
        .unwrap_or_default();
    let inactive: i64 = 14 * 86400;
    struct Group<'a> {
        owner: String,
        items: Vec<&'a StorageItem>,
        bytes: u64,
        last: i64,
    }
    let mut groups: AHashMap<String, Group> = AHashMap::new();
    for item in items {
        if ignored.contains(&item.id) {
            continue;
        }
        if item.kind != Kind::SUPPORT && item.kind != Kind::CACHES && item.kind != Kind::LOGS {
            continue;
        }
        let Some(classification) = &item.classification else {
            continue;
        };
        let owner_lower = item.owner.to_lowercase();
        if installed_owners.contains(&owner_lower) || running.contains(&owner_lower) {
            continue;
        }
        if let Some(used) = usage.last.get(&item.owner) {
            if *used > at - inactive {
                continue;
            }
        }
        let orphan = if classification.entity == crate::classification::Entity::Application {
            !installed_ids.contains(&classification.id)
        } else if classification.entity == crate::classification::Entity::Tool
            && classification.confidence == crate::classification::Confidence::Medium
            && classification
                .evidence
                .iter()
                .any(|value| value == "既知の保存先名で判定")
        {
            true
        } else if classification.entity == crate::classification::Entity::Folder
            && classification.confidence == crate::classification::Confidence::Low
            && classification
                .evidence
                .iter()
                .any(|value| value == "保存先名のみ。アプリとの対応は未確認")
            && is_bundle_identifier(&item.owner)
        {
            !installed_bundle_ids.iter().any(|bundle| {
                item.owner == *bundle
                    || item.owner.starts_with(&format!("{bundle}."))
                    || bundle.starts_with(&format!("{}.", item.owner))
            })
        } else {
            false
        };
        if !orphan {
            continue;
        }
        let Some(activity) = item.last_activity() else {
            continue;
        };
        if at - activity < inactive {
            continue;
        }
        let group = groups.entry(owner_lower).or_insert_with(|| Group {
            owner: item.owner.clone(),
            items: Vec::new(),
            bytes: 0,
            last: activity,
        });
        group.items.push(item);
        group.bytes += item.bytes;
        group.last = group.last.max(activity);
    }
    let mut output: Vec<Advice> = Vec::new();
    for group in groups.into_values() {
        if group.bytes < 256 * MIB {
            continue;
        }
        let days = ((at - group.last) / 86400).max(1);
        let primary = max_by_keep_first(group.items.iter().copied(), |a, b| a.bytes > b.bytes);
        let mut sorted_items = group.items.clone();
        sorted_items.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        output.push(Advice {
            id: format!("orphan-{}", key(&group.owner)),
            action: AdviceAction::Inspect,
            title: format!(
                "削除済み {} の残骸 {} を整理する",
                group.owner,
                number(group.bytes)
            ),
            reason: format!(
                "対応するアプリ本体が見つからず、最後の利用から{}日以上経過しています。{} を占めています。",
                days,
                number(group.bytes)
            ),
            next: "使う予定がなければ、内容を確認して削除を検討してください。アプリを入れ直すと再利用できます。"
                .to_string(),
            owner: Some(group.owner),
            kind: primary.map(|item| item.kind.as_str().to_string()),
            item_ids: sorted_items.iter().map(|item| item.id.clone()).collect(),
            bytes: Some(group.bytes),
            pid: None,
            signal: Some("orphan".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: None,
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }
    output.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
    output.truncate(2);
    output
}

pub fn unused_app_advice(
    items: &[StorageItem],
    live: Option<&LiveSample>,
    usage: &Usage,
    ignored: &AHashSet<String>,
    at: i64,
) -> Vec<Advice> {
    let running: AHashSet<&str> = live
        .map(|sample| sample.rows.iter().map(|row| row.owner.as_str()).collect())
        .unwrap_or_default();
    let mut apps_by_owner: AHashMap<&str, Vec<&StorageItem>> = AHashMap::new();
    let mut owned_by_owner: AHashMap<&str, Vec<&StorageItem>> = AHashMap::new();
    for item in items {
        let keep = !ignored.contains(&item.id);
        if keep {
            owned_by_owner
                .entry(item.owner.as_str())
                .or_default()
                .push(item);
        }
        if keep && item.kind == Kind::APPLICATION && item.path.ends_with(".app") {
            apps_by_owner
                .entry(item.owner.as_str())
                .or_default()
                .push(item);
        }
    }
    let mut output: Vec<Advice> = Vec::new();
    let minimum_age: i64 = 60 * 86400;
    let minimum_bytes: u64 = GIB;
    let observed_days = usage
        .since
        .map(|since| ((at - since) / 86400).max(0))
        .unwrap_or(0);
    for (owner, apps) in apps_by_owner {
        if running.contains(owner) {
            continue;
        }
        let owned = owned_by_owner
            .get(owner)
            .cloned()
            .unwrap_or_default();
        let bytes: u64 = owned.iter().map(|item| item.bytes).sum();
        if bytes < minimum_bytes {
            continue;
        }
        let last_used = usage
            .last
            .get(owner)
            .copied()
            .unwrap_or(0)
            .max(apps.iter().filter_map(|item| item.last_use).max().unwrap_or(0));
        let mut sorted = owned;
        sorted.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        if last_used <= 0 {
            if is_core_system_app(owner, &apps) {
                continue;
            }
            let inactive90: u64 = sorted
                .iter()
                .filter_map(|item| item.inactive_bytes.as_ref())
                .map(|values| values.at_least90d)
                .sum();
            if bytes < minimum_bytes
                || (inactive90 as u128) * 10 < (bytes as u128) * 9
            {
                continue;
            }
            let percent = (inactive90 as u128 * 100 / bytes as u128).min(100);
            output.push(Advice {
                id: format!("unused-{}", key(owner)),
                action: AdviceAction::Inspect,
                title: format!("90日未使用の {}（{}）を整理する", owner, number(bytes)),
                reason: format!(
                    "最終利用の記録はありませんが、アプリと関連データ {} のうち {}% が90日以上参照・更新なしです。",
                    number(bytes),
                    percent
                ),
                next: "使う予定がなければ、アンインストールやデータの削除を検討してください。キャッシュだけを整理できる場合もあります。"
                    .to_string(),
                owner: Some(owner.to_string()),
                kind: None,
                item_ids: sorted.iter().map(|item| item.id.clone()).collect(),
                bytes: Some(bytes),
                pid: None,
                signal: Some("unused-app".to_string()),
                confidence: Some("中".to_string()),
                suggested_rule: None,
                command: None,
                tradeoff: None,
                source_url: None,
                source_label: None,
                strategic: false,
            });
            continue;
        }
        if at - last_used < minimum_age {
            continue;
        }
        let days = ((at - last_used) / 86400).max(1);
        let mut activity = String::new();
        if let Some(since) = usage.since {
            if observed_days >= 7 {
                let from = since.max(at - 30 * 86400);
                activity = format!(
                    "直近{}日の起動は {} 回です。",
                    observed_days.min(30),
                    usage.activations(owner, from, at)
                );
            }
        }
        output.push(Advice {
            id: format!("unused-{}", key(owner)),
            action: AdviceAction::Inspect,
            title: format!("{}日未使用の {}（{}）を整理する", days, owner, number(bytes)),
            reason: format!(
                "最終利用は{}日前で、アプリと関連データが {} あります。{}",
                days,
                number(bytes),
                activity
            ),
            next: "使う予定がなければ、アンインストールやデータの削除を検討してください。キャッシュだけを整理できる場合もあります。"
                .to_string(),
            owner: Some(owner.to_string()),
            kind: None,
            item_ids: sorted.iter().map(|item| item.id.clone()).collect(),
            bytes: Some(bytes),
            pid: None,
            signal: Some("unused-app".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: None,
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }
    output.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
    output.truncate(2);
    output
}

pub fn runtime_advice(
    items: &[StorageItem],
    live: Option<&LiveSample>,
    usage: &Usage,
    samples: &[SamplePoint],
    at: i64,
) -> Vec<Advice> {
    let Some(live) = live else {
        return Vec::new();
    };
    if samples.is_empty() {
        return Vec::new();
    }
    let mut recent: Vec<&SamplePoint> = samples
        .iter()
        .filter(|sample| {
            sample.at >= at - 86400 && sample.at <= at + 120 && sample.cpu.is_some()
        })
        .collect();
    recent.sort_by(|a, b| a.at.cmp(&b.at));
    if recent.len() < 2 {
        return Vec::new();
    }
    let excluded: AHashSet<&str> = [
        "macOS",
        "Strata",
        "Finder",
        "WindowServer",
        "Dock",
        "SystemUIServer",
        "ControlCenter",
        "loginwindow",
        "WindowManager",
    ]
    .into_iter()
    .collect();
    let mut app_last_use: AHashMap<&str, i64> = AHashMap::new();
    for item in items
        .iter()
        .filter(|item| item.kind == Kind::APPLICATION && item.path.ends_with(".app"))
    {
        if let Some(last) = item.last_use {
            let entry = app_last_use.entry(item.owner.as_str()).or_insert(0);
            if last > *entry {
                *entry = last;
            }
        }
    }
    let mut rows_by_owner: AHashMap<&str, Vec<&RuntimeRow>> = AHashMap::new();
    for row in &live.rows {
        rows_by_owner
            .entry(row.owner.as_str())
            .or_default()
            .push(row);
    }
    let live_owners: AHashSet<&str> = rows_by_owner.keys().copied().collect();
    let mut output: Vec<Advice> = Vec::new();

    struct Idle {
        owner: String,
        memory: u64,
        duration: i64,
        idle_gap: Option<i64>,
    }
    let mut idles: Vec<Idle> = Vec::new();
    for (owner, rows) in &rows_by_owner {
        if excluded.contains(owner) || !rows.iter().any(|row| row.terminable) {
            continue;
        }
        let current: u64 = rows.iter().map(|row| row.memory).sum();
        if current < 512 * MIB {
            continue;
        }
        let mut observed: Vec<(i64, u64, f64)> = Vec::new();
        for sample in &recent {
            if let Some(memory) = sample.memory_top.get(*owner) {
                observed.push((
                    sample.at,
                    *memory,
                    sample.cpu_top.get(*owner).copied().unwrap_or(0.0),
                ));
            }
        }
        let idle_samples: Vec<(i64, u64, f64)> = observed
            .iter()
            .copied()
            .filter(|entry| entry.1 >= 512 * MIB && entry.2 <= 1.0)
            .collect();
        if observed.len() < 10
            || idle_samples.len() < 10
            || idle_samples.len() * 4 < observed.len() * 3
        {
            continue;
        }
        let (Some(first), Some(last)) = (idle_samples.first(), idle_samples.last()) else {
            continue;
        };
        if last.0 - first.0 < 15 * 60 {
            continue;
        }
        let last_used = usage
            .last
            .get(*owner)
            .copied()
            .unwrap_or(0)
            .max(app_last_use.get(*owner).copied().unwrap_or(0));
        if last_used > first.0 || last_used > at - 15 * 60 {
            continue;
        }
        let memories: Vec<u64> = idle_samples.iter().map(|entry| entry.1).collect();
        idles.push(Idle {
            owner: (*owner).to_string(),
            memory: median(&memories),
            duration: last.0 - first.0 + 60,
            idle_gap: if last_used > 0 {
                Some(at - last_used)
            } else {
                None
            },
        });
    }
    idles.sort_by(|a, b| b.memory.cmp(&a.memory));
    for idle in idles.iter().take(2) {
        let gap = idle
            .idle_gap
            .map(|value| format!("最後に前面へ切り替えてから約{}経っています。", span_label(value)))
            .unwrap_or_else(|| "前面へ切り替えた記録はありません。".to_string());
        output.push(Advice {
            id: format!("idle-memory-{}", key(&idle.owner)),
            action: AdviceAction::Memory,
            title: format!("{} が使われないままメモリを保持", idle.owner),
            reason: format!(
                "過去24時間の計測で、CPU がほぼ0のまま {} を約{}保持しています。{}",
                number(idle.memory),
                span_label(idle.duration),
                gap
            ),
            next: "使う予定がなければ、通常終了してメモリを空けてください。".to_string(),
            owner: Some(idle.owner.clone()),
            kind: None,
            item_ids: Vec::new(),
            bytes: Some(idle.memory),
            pid: None,
            signal: Some("idle-memory".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::Pressure,
                target: String::new(),
                owner: Some(idle.owner.clone()),
                action: RuleAction::Quit,
                label: "圧迫時に自動終了".to_string(),
                threshold: None,
                window_minutes: None,
                action_min_age_days: None,
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }

    struct Leak {
        owner: String,
        m1: u64,
        m3: u64,
        gain: u64,
        span: i64,
        per_hour: u64,
    }
    let mut leaks: Vec<Leak> = Vec::new();
    for (owner, rows) in &rows_by_owner {
        if excluded.contains(owner) {
            continue;
        }
        let mut observed: Vec<(i64, u64)> = Vec::new();
        for sample in &recent {
            if let Some(memory) = sample.memory_top.get(*owner) {
                observed.push((sample.at, *memory));
            }
        }
        if observed.len() < 20 {
            continue;
        }
        let mut start = observed.len() - 1;
        while start > 0 && observed[start].0 - observed[start - 1].0 <= 600 {
            start -= 1;
        }
        let run = &observed[start..];
        if run.len() < 20 {
            continue;
        }
        let first = run[0];
        let last = run[run.len() - 1];
        if last.0 - first.0 < 7200 {
            continue;
        }
        let n = run.len();
        let q = n / 4;
        let m1_values: Vec<u64> = run[0..q].iter().map(|entry| entry.1).collect();
        let m2_values: Vec<u64> = run[q..n - q].iter().map(|entry| entry.1).collect();
        let m3_values: Vec<u64> = run[n - q..].iter().map(|entry| entry.1).collect();
        let m1 = median(&m1_values);
        let m2 = median(&m2_values);
        let m3 = median(&m3_values);
        let peak = run.iter().map(|entry| entry.1).max().unwrap_or(0);
        let current: u64 = rows.iter().map(|row| row.memory).sum();
        if m1 == 0 || m2 < m1 || m3 <= m2 {
            continue;
        }
        let gain = m3 - m1;
        if gain < 512 * MIB || (gain as u128) * 10 < (m1 as u128) * 3 {
            continue;
        }
        if (m3 as u128) * 100 < (peak as u128) * 85
            || (current as u128) * 100 < (peak as u128) * 80
        {
            continue;
        }
        let span = last.0 - first.0;
        let hours = span as f64 / 3600.0;
        let per_hour = (gain as f64 / hours) as u64;
        leaks.push(Leak {
            owner: (*owner).to_string(),
            m1,
            m3,
            gain,
            span,
            per_hour,
        });
    }
    leaks.sort_by(|a, b| b.gain.cmp(&a.gain));
    for leak in leaks.iter().take(2) {
        output.push(Advice {
            id: format!("memory-leak-{}", key(&leak.owner)),
            action: AdviceAction::Memory,
            title: format!("{} のメモリ使用量が増え続けています", leak.owner),
            reason: format!(
                "約{}で {} から {} へ増加（1時間あたり約 +{}）し、解放されていません。",
                span_label(leak.span),
                number(leak.m1),
                number(leak.m3),
                number(leak.per_hour)
            ),
            next: "作業を保存したうえでアプリの再起動や不要なタブ・処理の整理を検討してください。"
                .to_string(),
            owner: Some(leak.owner.clone()),
            kind: None,
            item_ids: Vec::new(),
            bytes: Some(leak.gain),
            pid: None,
            signal: Some("memory-leak".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::MemoryDelta,
                target: leak.owner.clone(),
                owner: None,
                action: RuleAction::Notify,
                label: "メモリ急増を監視".to_string(),
                threshold: Some(2.0),
                window_minutes: Some(30),
                action_min_age_days: None,
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }

    struct Spike {
        owner: String,
        hits: i64,
        max_gain: u64,
        peak: u64,
    }
    let mut spikes: AHashMap<String, Spike> = AHashMap::new();
    if recent.len() >= 2 {
        for index in 1..recent.len() {
            let previous = recent[index - 1];
            let current = recent[index];
            if previous.pressure != Pressure::Normal
                || (current.pressure != Pressure::Warning
                    && current.pressure != Pressure::Critical)
                || current.at < previous.at
                || current.at - previous.at > 180
            {
                continue;
            }
            let transition_at = current.at;
            let baseline_samples: Vec<&SamplePoint> = recent
                .iter()
                .copied()
                .filter(|sample| {
                    sample.pressure == Pressure::Normal
                        && sample.at >= transition_at - 1200
                        && sample.at <= transition_at - 60
                })
                .collect();
            let spike_samples: Vec<&SamplePoint> = recent
                .iter()
                .copied()
                .filter(|sample| {
                    (sample.pressure == Pressure::Warning
                        || sample.pressure == Pressure::Critical)
                        && sample.at >= transition_at
                        && sample.at <= transition_at + 180
                })
                .collect();
            let mut baseline: AHashMap<String, Vec<u64>> = AHashMap::new();
            for sample in baseline_samples {
                for (owner, memory) in &sample.memory_top {
                    if excluded.contains(owner.as_str()) {
                        continue;
                    }
                    baseline
                        .entry(owner.clone())
                        .or_default()
                        .push(*memory);
                }
            }
            let mut peaks: AHashMap<String, u64> = AHashMap::new();
            for sample in spike_samples {
                for (owner, memory) in &sample.memory_top {
                    if excluded.contains(owner.as_str()) {
                        continue;
                    }
                    let entry = peaks.entry(owner.clone()).or_insert(0);
                    if *memory > *entry {
                        *entry = *memory;
                    }
                }
            }
            for (owner, peak) in peaks {
                let Some(base) = baseline.get(&owner) else {
                    continue;
                };
                if base.is_empty() {
                    continue;
                }
                let middle = median(base);
                if peak <= middle {
                    continue;
                }
                let gain = peak - middle;
                if gain < 256 * MIB {
                    continue;
                }
                let entry = spikes.entry(owner.clone()).or_insert_with(|| Spike {
                    owner,
                    hits: 0,
                    max_gain: 0,
                    peak: 0,
                });
                entry.hits += 1;
                entry.max_gain = entry.max_gain.max(gain);
                entry.peak = entry.peak.max(peak);
            }
        }
    }
    let mut spike_list: Vec<Spike> = spikes.into_values().collect();
    spike_list.sort_by(|a, b| {
        if a.hits == b.hits {
            b.max_gain.cmp(&a.max_gain)
        } else {
            b.hits.cmp(&a.hits)
        }
    });
    if let Some(best) = spike_list.first() {
        output.push(Advice {
            id: format!("pressure-spike-{}", key(&best.owner)),
            action: AdviceAction::Memory,
            title: format!("{} がメモリ圧迫の直前に急増", best.owner),
            reason: format!(
                "過去24時間のメモリ警告・危険への移行直前に {} 増加しました（検知 {} 回、ピーク {}）。",
                number(best.max_gain),
                best.hits,
                number(best.peak)
            ),
            next: "圧迫の引き金になっている可能性があります。重い処理やタブ・端末の同時起動を見直してください。"
                .to_string(),
            owner: Some(best.owner.clone()),
            kind: None,
            item_ids: Vec::new(),
            bytes: Some(best.max_gain),
            pid: None,
            signal: Some("pressure-spike".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::MemoryDelta,
                target: best.owner.clone(),
                owner: None,
                action: RuleAction::Notify,
                label: "メモリ急増を監視".to_string(),
                threshold: Some(2.0),
                window_minutes: Some(30),
                action_min_age_days: None,
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
    }

    let mut high_by_owner: AHashMap<String, Vec<(i64, f64)>> = AHashMap::new();
    for sample in &recent {
        for (owner, value) in &sample.cpu_top {
            if *value < 5.0
                || excluded.contains(owner.as_str())
                || !live_owners.contains(owner.as_str())
            {
                continue;
            }
            if let Some(front) = &sample.front {
                if front == owner {
                    continue;
                }
            } else {
                let last = usage.last.get(owner).copied().unwrap_or(0);
                if last > 0 && sample.at >= last && sample.at - last < 3600 {
                    continue;
                }
                if last > sample.at {
                    continue;
                }
            }
            high_by_owner
                .entry(owner.clone())
                .or_default()
                .push((sample.at, *value));
        }
    }
    struct Run {
        owner: String,
        start: i64,
        end: i64,
        mean: f64,
        peak: f64,
    }
    let mut runs: Vec<Run> = Vec::new();
    for (owner, values) in high_by_owner {
        let mut sorted = values;
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut index = 0;
        while index < sorted.len() {
            let mut end = index;
            while end + 1 < sorted.len() && sorted[end + 1].0 - sorted[end].0 <= 150 {
                end += 1;
            }
            let slice = &sorted[index..=end];
            let Some(first) = slice.first() else {
                break;
            };
            let Some(last) = slice.last() else {
                break;
            };
            let duration = last.0 - first.0 + 60;
            if duration >= 15 * 60 {
                let mean =
                    slice.iter().map(|entry| entry.1).sum::<f64>() / slice.len() as f64;
                let peak = slice
                    .iter()
                    .map(|entry| entry.1)
                    .fold(f64::NEG_INFINITY, f64::max);
                runs.push(Run {
                    owner: owner.clone(),
                    start: first.0,
                    end: last.0,
                    mean,
                    peak,
                });
            }
            index = end + 1;
        }
    }
    runs.sort_by(|a, b| {
        let left = a.mean * (a.end - a.start + 60) as f64;
        let right = b.mean * (b.end - b.start + 60) as f64;
        right.partial_cmp(&left).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut seen: AHashSet<String> = AHashSet::new();
    let mut cpu_count = 0;
    for run in runs {
        if seen.contains(&run.owner) {
            continue;
        }
        let last_used = usage
            .last
            .get(&run.owner)
            .copied()
            .unwrap_or(0)
            .max(app_last_use.get(run.owner.as_str()).copied().unwrap_or(0));
        if last_used > run.start {
            continue;
        }
        seen.insert(run.owner.clone());
        let duration = run.end - run.start + 60;
        output.push(Advice {
            id: format!("background-cpu-{}", key(&run.owner)),
            action: AdviceAction::Cpu,
            title: format!("{} が背景で CPU を使い続けています", run.owner),
            reason: format!(
                "過去24時間で、前面での利用がないまま CPU 全体の平均 {:.1}% を約{}使用しました（最大 {:.1}%）。",
                run.mean,
                span_label(duration),
                run.peak
            ),
            next: "処理の内容を確認し、不要ならプロセスの終了や優先度の低下を検討してください。"
                .to_string(),
            owner: Some(run.owner.clone()),
            kind: None,
            item_ids: Vec::new(),
            bytes: None,
            pid: None,
            signal: Some("background-cpu".to_string()),
            confidence: Some("中".to_string()),
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::Cpu,
                target: run.owner,
                owner: None,
                action: RuleAction::Throttle,
                label: "高負荷を自動制限".to_string(),
                threshold: Some(5.0),
                window_minutes: None,
                action_min_age_days: None,
            }),
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
        });
        cpu_count += 1;
        if cpu_count == 2 {
            break;
        }
    }
    output
}
