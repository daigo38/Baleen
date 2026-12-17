use crate::actions::Activity;
use crate::app_request::AppRequest;
use crate::detection::{
    churn_advice, growth_advice, orphan_advice, runtime_advice, stale_hoard_advice, surge_advice,
    unused_app_advice, CapacityHistory,
};
use crate::live::{LiveSample, Pressure, RuntimeRow, SamplePoint, Usage};
use crate::local::{number, LocalStore, GIB, MIB};
use crate::storage::{Cleanup, Kind, Settings, StorageItem};
use crate::Failure;
use ahash::{AHashMap, AHashSet};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PressureEvidence {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_disk: Option<EvidenceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub swap: Option<EvidenceRange>,
    #[serde(default)]
    pub normal: i64,
    #[serde(default)]
    pub warning: i64,
    #[serde(default)]
    pub critical: i64,
    #[serde(default)]
    pub groups: Vec<PressureGroup>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PressureGroup {
    pub owner: String,
    pub peak: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_median: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning_median: Option<u64>,
    pub observations: i64,
    pub high_count: i64,
    pub peak_at: i64,
}

impl PressureGroup {
    pub fn difference(&self) -> Option<i64> {
        let normal = self.normal_median? as i64;
        let warning = self.warning_median? as i64;
        Some(warning - normal)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRange {
    pub first_at: i64,
    pub last_at: i64,
    pub samples: i64,
    pub first_bytes: u64,
    pub last_bytes: u64,
    pub minimum_bytes: u64,
    pub maximum_bytes: u64,
}

impl EvidenceRange {
    fn from_points<F>(points: &[&SamplePoint], value: F) -> Option<Self>
    where
        F: Fn(&SamplePoint) -> Option<u64>,
    {
        let series: Vec<(i64, u64)> = points
            .iter()
            .filter_map(|point| value(point).map(|bytes| (point.at, bytes)))
            .collect();
        let first = series.first().copied()?;
        let last = series.last().copied()?;
        let minimum = series.iter().map(|entry| entry.1).min().unwrap_or(first.1);
        let maximum = series.iter().map(|entry| entry.1).max().unwrap_or(first.1);
        Some(EvidenceRange {
            first_at: first.0,
            last_at: last.0,
            samples: series.len() as i64,
            first_bytes: first.1,
            last_bytes: last.1,
            minimum_bytes: minimum,
            maximum_bytes: maximum,
        })
    }
}

impl PressureEvidence {
    pub fn points(&self) -> i64 {
        self.normal + self.warning + self.critical
    }

    pub fn new(points: &[SamplePoint], source: &str, now: i64) -> Self {
        let mut recent: Vec<&SamplePoint> = points
            .iter()
            .filter(|point| point.at >= now - 86400 && point.at <= now)
            .collect();
        recent.sort_by(|a, b| a.at.cmp(&b.at));
        let mut normal = 0i64;
        let mut warning = 0i64;
        let mut critical = 0i64;
        let mut high: AHashMap<String, Vec<u64>> = AHashMap::new();
        let mut low: AHashMap<String, Vec<u64>> = AHashMap::new();
        let mut peak: AHashMap<String, (u64, i64)> = AHashMap::new();
        for point in &recent {
            match point.pressure {
                Pressure::Normal => normal += 1,
                Pressure::Warning => warning += 1,
                Pressure::Critical => critical += 1,
                Pressure::Unknown => continue,
            }
            for (owner, bytes) in &point.memory_top {
                if point.pressure == Pressure::Normal {
                    low.entry(owner.clone()).or_default().push(*bytes);
                } else {
                    high.entry(owner.clone()).or_default().push(*bytes);
                }
                let entry = peak.get(owner).copied();
                if entry.map(|(value, _)| value).unwrap_or(0) < *bytes {
                    peak.insert(owner.clone(), (*bytes, point.at));
                }
            }
        }
        fn median_option(values: &[u64]) -> Option<u64> {
            if values.len() < 3 {
                return None;
            }
            let mut ordered = values.to_vec();
            ordered.sort_unstable();
            let count = ordered.len();
            Some(
                ((ordered[count / 2] as u128 + ordered[(count - 1) / 2] as u128) / 2) as u64,
            )
        }
        let mut groups: Vec<PressureGroup> = Vec::new();
        for (owner, (bytes, time)) in peak {
            let normal_values = low.get(&owner).cloned().unwrap_or_default();
            let warning_values = high.get(&owner).cloned().unwrap_or_default();
            groups.push(PressureGroup {
                owner,
                peak: bytes,
                normal_median: median_option(&normal_values),
                warning_median: median_option(&warning_values),
                observations: (normal_values.len() + warning_values.len()) as i64,
                high_count: warning_values.len() as i64,
                peak_at: time,
            });
        }
        groups.sort_by(|a, b| {
            let left = a.difference().unwrap_or(0);
            let right = b.difference().unwrap_or(0);
            if left == right {
                b.peak.cmp(&a.peak)
            } else {
                right.cmp(&left)
            }
        });
        PressureEvidence {
            free_disk: EvidenceRange::from_points(&recent, |point| point.free),
            swap: EvidenceRange::from_points(&recent, |point| Some(point.swap)),
            normal,
            warning,
            critical,
            groups,
            source: source.to_string(),
        }
    }
}

pub fn evidence_for(
    history: &[SamplePoint],
    guard_points: &[SamplePoint],
    at: i64,
) -> PressureEvidence {
    let use_guard = guard_points.iter().any(|point| point.at > at - 86400);
    PressureEvidence::new(
        if use_guard { guard_points } else { history },
        if use_guard { "Memory Guard" } else { "Strata" },
        at,
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanMetric {
    Storage,
    Memory,
    Cpu,
}

impl PlanMetric {
    pub const ALL: [PlanMetric; 3] = [PlanMetric::Storage, PlanMetric::Memory, PlanMetric::Cpu];

    pub fn all() -> &'static [PlanMetric] {
        &Self::ALL
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            PlanMetric::Storage => "storage",
            PlanMetric::Memory => "memory",
            PlanMetric::Cpu => "cpu",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Some(match raw {
            "storage" => PlanMetric::Storage,
            "memory" => PlanMetric::Memory,
            "cpu" => PlanMetric::Cpu,
            _ => return None,
        })
    }

    pub fn label(&self) -> &'static str {
        match self {
            PlanMetric::Storage => "ストレージ",
            PlanMetric::Memory => "メモリ",
            PlanMetric::Cpu => "CPU",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AdviceAction {
    Storage,
    Inspect,
    Free,
    Memory,
    Cpu,
}

impl AdviceAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            AdviceAction::Storage => "storage",
            AdviceAction::Inspect => "inspect",
            AdviceAction::Free => "free",
            AdviceAction::Memory => "memory",
            AdviceAction::Cpu => "cpu",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Advice {
    pub id: String,
    #[serde(rename = "type")]
    pub action: AdviceAction,
    pub title: String,
    pub reason: String,
    pub next: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(rename = "itemIDs", default)]
    pub item_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<i32>,
    /// Named detection that produced this advice, when it is an anomaly or waste signal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<String>,
}

impl Advice {
    pub fn new(
        id: impl Into<String>,
        action: AdviceAction,
        title: impl Into<String>,
        reason: impl Into<String>,
        next: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            action,
            title: title.into(),
            reason: reason.into(),
            next: next.into(),
            owner: None,
            kind: None,
            item_ids: Vec::new(),
            bytes: None,
            pid: None,
            signal: None,
            confidence: None,
        }
    }

    pub fn plan(&self) -> PlanMetric {
        match self.action {
            AdviceAction::Storage | AdviceAction::Inspect | AdviceAction::Free => {
                PlanMetric::Storage
            }
            AdviceAction::Memory => PlanMetric::Memory,
            AdviceAction::Cpu => PlanMetric::Cpu,
        }
    }

    pub fn grouped(items: &[Advice]) -> AHashMap<String, Vec<Advice>> {
        let mut output: AHashMap<String, Vec<Advice>> = AHashMap::new();
        for metric in PlanMetric::all() {
            let list: Vec<Advice> = items
                .iter()
                .filter(|advice| advice.plan() == *metric)
                .cloned()
                .collect();
            output.insert(metric.as_str().to_string(), list);
        }
        output
    }

    #[allow(clippy::too_many_arguments)]
    pub fn make(
        items: &[StorageItem],
        live: Option<&LiveSample>,
        usage: &Usage,
        settings: &Settings,
        evidence: &PressureEvidence,
        events: &[Activity],
        at: i64,
        capacity: &CapacityHistory,
        samples: &[SamplePoint],
        previous_scan_at: Option<i64>,
    ) -> Vec<Advice> {
        let ignored: AHashSet<String> = settings.ignore.iter().cloned().collect();
        let running: AHashSet<String> = live
            .map(|sample| sample.rows.iter().map(|row| row.owner.clone()).collect())
            .unwrap_or_default();
        let active_ids: AHashSet<String> = live
            .map(|sample| {
                sample
                    .rows
                    .iter()
                    .filter_map(|row| {
                        row.classification
                            .as_ref()
                            .map(|classification| classification.id.clone())
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut result: Vec<Advice> = Vec::new();
        let age = settings.age;
        let (churn, churn_paths) = churn_advice(items, events, &ignored, at);
        // A cache that keeps returning benefits more from a retention rule than repeated cleanups.
        let mut previous: AHashMap<String, &Activity> = AHashMap::new();
        for event in events {
            if event.action != "trash" || event.failed || event.restored {
                continue;
            }
            let Some(receipt) = &event.record else {
                continue;
            };
            match previous.get(&receipt.source) {
                Some(existing) if existing.at >= event.at => {}
                _ => {
                    previous.insert(receipt.source.clone(), event);
                }
            }
        }
        let rebuilt: Vec<&StorageItem> = items
            .iter()
            .filter(|item| {
                let Some(last) = previous.get(&item.path) else {
                    return false;
                };
                let Some(prior) = &last.record else {
                    return false;
                };
                let Some(identity) = item.identity else {
                    return false;
                };
                if ignored.contains(&item.id)
                    || item.cleanup.is_none()
                    || prior.identity == identity
                    || item.modified.unwrap_or(0) < last.at
                {
                    return false;
                }
                item.bytes >= (100 * MIB).max(last.bytes.unwrap_or(0) / 2)
            })
            .collect();
        let returned: AHashSet<String> = rebuilt.iter().map(|item| item.id.clone()).collect();
        let eligible: Vec<&StorageItem> = items
            .iter()
            .filter(|item| {
                item.cleanup.is_some()
                    && item.bytes >= MIB
                    && !ignored.contains(&item.id)
                    && !returned.contains(&item.id)
                    && item.inactive(age, at)
                    && !running.contains(&item.owner)
                    && !active_ids.contains(
                        item.classification
                            .as_ref()
                            .map(|classification| classification.id.as_str())
                            .unwrap_or(""),
                    )
                    && usage.last.get(&item.owner).copied().unwrap_or(0) < at - age * 86400
                    && !LocalStore::protects(&item.path)
            })
            .collect();
        let mut by_kind: AHashMap<String, Vec<&StorageItem>> = AHashMap::new();
        for item in &eligible {
            by_kind
                .entry(item.kind.as_str().to_string())
                .or_default()
                .push(*item);
        }
        for (category, candidates) in &by_kind {
            let bytes: u64 = candidates.iter().map(|item| item.bytes).sum();
            let count = candidates.len();
            let name = if count == 1 {
                format!(
                    "{} の {}",
                    candidates[0].owner, candidates[0].name
                )
            } else {
                format!("{category} の {count} 件")
            };
            let action = candidates.first().and_then(|item| item.cleanup);
            let next = match action {
                Some(Cleanup::Dependencies) => {
                    "再開時に依存パッケージを入れ直します。使う予定のあるプロジェクトは残してください。"
                }
                Some(Cleanup::Cache) => {
                    "次回の利用時にキャッシュを作り直します。同じ種類の増加を監視できます。"
                }
                _ => "次回のビルドで再生成します。古い出力の増加をルールで監視できます。",
            };
            result.push(Advice {
                id: format!("clean-{category}"),
                action: AdviceAction::Storage,
                title: format!("{name} を整理"),
                reason: format!("ファイルの最終参照・更新から {age} 日以上経過しています。"),
                next: next.to_string(),
                owner: None,
                kind: Some(category.clone()),
                item_ids: candidates.iter().map(|item| item.id.clone()).collect(),
                bytes: Some(bytes),
                pid: None,
                signal: None,
                confidence: None,
            });
        }
        result.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
        let again = rebuilt
            .iter()
            .copied()
            .filter(|item| !churn_paths.contains(&item.path))
            .fold(None, |best: Option<&StorageItem>, item| match best {
                None => Some(item),
                Some(current) if item.bytes > current.bytes => Some(item),
                Some(current) => Some(current),
            });
        if let Some(again) = again {
            if let Some(event) = previous.get(&again.path) {
                    let days = ((at - event.at) / 86400).max(0);
                    let period = if days == 0 {
                        "24時間以内".to_string()
                    } else {
                        format!("{days}日")
                    };
                    let tip = if again.cleanup == Some(Cleanup::Dependencies) {
                        "使っている依存パッケージは残し、プロジェクト全体の増加を監視します。"
                    } else {
                        "定期的に使うデータは残し、保存期間や容量の上限を設定してください。"
                    };
                    result.push(Advice {
                        id: format!("again-{}", again.id),
                        action: AdviceAction::Inspect,
                        title: format!("{} の {} が再作成されています", again.owner, again.name),
                        reason: format!(
                            "前回の整理から{period}で、同じ場所に {} のデータがあります。",
                            number(again.bytes)
                        ),
                        next: tip.to_string(),
                        owner: Some(again.owner.clone()),
                        kind: Some(again.kind.as_str().to_string()),
                        item_ids: vec![again.id.clone()],
                        bytes: Some(again.bytes),
                        pid: None,
                        signal: None,
                        confidence: None,
                    });
            }
        }
        let mut seen_kinds: AHashSet<Kind> = AHashSet::new();
        let eligible_ids: AHashSet<String> = eligible.iter().map(|item| item.id.clone()).collect();
        let growth = growth_advice(
            items,
            live,
            usage,
            settings,
            capacity,
            &eligible_ids,
            at,
        );
        let growth_keys: AHashSet<String> = growth
            .iter()
            .map(|advice| {
                format!(
                    "{}\u{0}{}",
                    advice.owner.clone().unwrap_or_default(),
                    advice.kind.clone().unwrap_or_default()
                )
            })
            .collect();
        let surge: Vec<Advice> = surge_advice(
            items,
            settings,
            &eligible_ids,
            previous_scan_at,
            at,
        )
        .into_iter()
        .filter(|advice| {
            !growth_keys.contains(&format!(
                "{}\u{0}{}",
                advice.owner.clone().unwrap_or_default(),
                advice.kind.clone().unwrap_or_default()
            ))
        })
        .collect();
        let surge_ids: AHashSet<String> = surge
            .iter()
            .flat_map(|advice| advice.item_ids.iter().cloned())
            .collect();
        let churn_ids: AHashSet<String> = churn
            .iter()
            .flat_map(|advice| advice.item_ids.iter().cloned())
            .collect();
        let mut excluded_ids: AHashSet<String> = returned.clone();
        excluded_ids.extend(churn_ids.iter().cloned());
        excluded_ids.extend(surge_ids.iter().cloned());
        let stale_hoard = stale_hoard_advice(
            items,
            &ignored,
            &eligible_ids,
            &excluded_ids,
            at,
        );
        let mut surfaced_ids: AHashSet<String> = surge_ids.clone();
        surfaced_ids.extend(
            stale_hoard
                .iter()
                .flat_map(|advice| advice.item_ids.iter().cloned()),
        );
        let mut sorted_items: Vec<&StorageItem> = items.iter().collect();
        sorted_items.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        for heavy in sorted_items {
            if heavy.bytes < 3 * GIB
                || ignored.contains(&heavy.id)
                || returned.contains(&heavy.id)
                || surfaced_ids.contains(&heavy.id)
                || ![
                    Kind::BUILDS,
                    Kind::CACHES,
                    Kind::LOGS,
                    Kind::MEDIA,
                    Kind::ARCHIVES,
                    Kind::PACKAGES,
                    Kind::VIRTUAL,
                ]
                .iter()
                .any(|kind| kind == &heavy.kind)
                || eligible_ids.contains(&heavy.id)
                || !seen_kinds.insert(heavy.kind.clone())
            {
                continue;
            }
            let reason = if let Some(amounts) = &heavy.inactive_bytes {
                if amounts.at_least30d > 0 {
                    format!(
                        "全 {} のうち、30日以上参照も更新もないファイルは {} です。",
                        number(heavy.bytes),
                        number(amounts.at_least30d)
                    )
                } else {
                    "30日以上参照も更新もないファイルは見つかりません。容量だけで整理を決めず、利用状況を確認してください。"
                        .to_string()
                }
            } else {
                "ファイルの最終参照日と更新日を確認してください。".to_string()
            };
            let next = if heavy.kind == Kind::LOGS {
                "出力元にログの保存期間を設定し、このプロジェクトのログ容量を監視できます。"
            } else if heavy.kind == Kind::BUILDS {
                "作業中の成果物を残し、次回からビルド出力の増加を監視できます。"
            } else if heavy.kind == Kind::CACHES {
                "関連アプリのキャッシュ設定で上限を確認し、使用中のデータは残してください。"
            } else if heavy.kind == Kind::ARCHIVES || heavy.kind == Kind::MEDIA {
                "元データの有無を確認し、必要なファイルは別の保存先に保管してください。"
            } else {
                "内訳を確認し、増加を検知するルールを設定できます。"
            };
            result.push(Advice {
                id: format!("inspect-{}", heavy.id),
                action: AdviceAction::Inspect,
                title: format!("{} の {} を確認", heavy.owner, heavy.name),
                reason,
                next: next.to_string(),
                owner: Some(heavy.owner.clone()),
                kind: Some(heavy.kind.as_str().to_string()),
                item_ids: vec![heavy.id.clone()],
                bytes: Some(heavy.bytes),
                pid: None,
                signal: None,
                confidence: None,
            });
            if seen_kinds.len() == 2 {
                break;
            }
        }
        if let Some(live) = live {
            if live.total > 0 && live.free <= live.total / 20 {
                let mut reason = format!(
                    "内蔵ディスクの空きは {} で、総容量の5%以下です。",
                    number(live.free)
                );
                if let Some(range) = &evidence.free_disk {
                    if range.samples > 1 {
                        reason.push_str(&format!(
                            " 直近24時間の記録で最も少なかったときは {} でした。",
                            number(range.minimum_bytes)
                        ));
                    }
                }
                result.push(Advice::new(
                    "disk-free",
                    AdviceAction::Free,
                    "空き容量の低下を監視",
                    reason,
                    "スワップの推移と増えた項目を確認し、余裕があるうちに気づける通知を設定します。",
                ));
            }
        }
        result.extend(growth);
        result.extend(surge);
        result.extend(stale_hoard);
        result.extend(churn);
        result.extend(orphan_advice(items, live, usage, &ignored, at));
        result.extend(unused_app_advice(items, live, usage, &ignored, at));
        let historical = evidence
            .groups
            .first()
            .and_then(|group| group.difference().map(|diff| (group, diff)))
            .filter(|(_, diff)| *diff >= 256 * MIB as i64);
        if let Some((group, diff)) = historical {
            let action = if group.owner == "Simulator" {
                "検証が終わった端末を確認し、同時起動する端末を減らします。"
            } else if group.owner == "Google Chrome" {
                "タスクマネージャでメモリを多く使うタブを確認し、不要なタブを閉じます。"
            } else {
                "作業を保存し、今は使っていないプロセスの終了を検討してください。"
            };
            result.push(Advice {
                id: "pressure".to_string(),
                action: AdviceAction::Memory,
                title: format!("{} のメモリ使用量を確認", group.owner),
                reason: format!(
                    "過去24時間の警告・危険時は正常時より中央値が {} 高く、最大 {} でした。",
                    number(diff as u64),
                    number(group.peak)
                ),
                next: action.to_string(),
                owner: Some(group.owner.clone()),
                kind: None,
                item_ids: Vec::new(),
                bytes: None,
                pid: None,
                signal: None,
                confidence: None,
            });
        } else if let Some(live) = live {
            if matches!(live.pressure, Pressure::Warning | Pressure::Critical) {
                if let Some((key, value)) = live
                    .group_memory()
                    .into_iter()
                    .max_by(|a, b| a.1.cmp(&b.1))
                {
                    result.push(Advice {
                        id: "pressure".to_string(),
                        action: AdviceAction::Memory,
                        title: format!("{key} のメモリ使用量を確認"),
                        reason: format!(
                            "メモリプレッシャーが上がっています。現在の推定使用量は {} です。",
                            number(value)
                        ),
                        next: "重い処理の追加を待ち、不要なアプリを通常の手順で終了します。"
                            .to_string(),
                        owner: Some(key),
                        kind: None,
                        item_ids: Vec::new(),
                        bytes: None,
                        pid: None,
                        signal: None,
                        confidence: None,
                    });
                }
            }
        }
        let runtime = runtime_advice(items, live, usage, samples, at);
        let spike_owners: AHashSet<String> = runtime
            .iter()
            .filter(|advice| advice.signal.as_deref() == Some("pressure-spike"))
            .filter_map(|advice| advice.owner.clone())
            .collect();
        if !spike_owners.is_empty() {
            result.retain(|advice| {
                !(advice.id == "pressure"
                    && advice
                        .owner
                        .as_ref()
                        .map(|owner| spike_owners.contains(owner))
                        .unwrap_or(false))
            });
        }
        let existing: AHashSet<String> = result
            .iter()
            .map(|advice| {
                format!(
                    "{}|{}",
                    advice.action.as_str(),
                    advice.owner.clone().unwrap_or_default()
                )
            })
            .collect();
        result.extend(runtime.into_iter().filter(|advice| {
            !existing.contains(&format!(
                "{}|{}",
                advice.action.as_str(),
                advice.owner.clone().unwrap_or_default()
            ))
        }));
        if let Some(live) = live {
            let process = live
                .rows
                .iter()
                .filter(|row| row.adjustable && !row.limited)
                .fold(None, |best: Option<&RuntimeRow>, row| match best {
                    None => Some(row),
                    Some(current) => {
                        if row.cpu.unwrap_or(0.0) > current.cpu.unwrap_or(0.0) {
                            Some(row)
                        } else {
                            Some(current)
                        }
                    }
                });
            if let Some(process) = process {
                if let Some(cpu) = process.cpu {
                    if cpu >= 4.0
                        && !result.iter().any(|advice| {
                            advice.action == AdviceAction::Cpu
                                && advice.owner.as_deref() == Some(process.owner.as_str())
                        })
                    {
                        result.push(Advice {
                            id: "load".to_string(),
                            action: AdviceAction::Cpu,
                            title: format!("{} の負荷を確認", process.owner),
                            reason: format!(
                                "{} が直近の計測で CPU 全体の {:.1}% を使用しました。",
                                process.name, cpu
                            ),
                            next: "一時的な負荷か推移を確認し、バックグラウンド処理なら優先度を下げられます。"
                                .to_string(),
                            owner: Some(process.owner.clone()),
                            kind: None,
                            item_ids: Vec::new(),
                            bytes: None,
                            pid: Some(process.pid),
                            signal: None,
                            confidence: None,
                        });
                    }
                }
            }
        }
        result
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleTrigger {
    Storage,
    Free,
    MemoryFree,
    Pressure,
    Cpu,
    MemoryDelta,
    FreeDelta,
    StorageDelta,
    Schedule,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleKind {
    Daily,
    Interval,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleAction {
    #[default]
    Notify,
    Throttle,
    Quit,
    Trash,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub trigger: RuleTrigger,
    #[serde(default)]
    pub target: String,
    pub threshold: f64,
    #[serde(default)]
    pub seconds: i64,
    pub enabled: bool,
    #[serde(default)]
    pub action: RuleAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_kind: Option<ScheduleKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_hour: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_minute: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_minutes: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_owner: Option<String>,
    #[serde(
        default,
        rename = "actionOwnerID",
        skip_serializing_if = "Option::is_none"
    )]
    pub action_owner_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_min_age_days: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage_owner: Option<String>,
    #[serde(rename = "ownerID", skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<String>,
}

fn format_threshold(value: f64) -> String {
    let raw = if value.fract() == 0.0 && value.abs() < 1.0e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    };
    let (integer, fraction) = match raw.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (raw.as_str(), None),
    };
    let (sign, digits) = match integer.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", integer),
    };
    let mut grouped = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

fn baseline_sample(samples: &[SamplePoint], at: i64, window_secs: i64) -> Option<&SamplePoint> {
    let target = at - window_secs;
    let lower = target - 120;
    let upper = at - (window_secs / 2).max(60);
    samples
        .iter()
        .filter(|point| point.at >= lower && point.at <= upper)
        .min_by_key(|point| (point.at - target).abs())
}

fn daily_scheduled_at(rule: &Rule, at: i64) -> Option<i64> {
    use chrono::{Datelike, Local, TimeZone};
    let local = Local.timestamp_opt(at, 0).single()?;
    let hour = rule.schedule_hour? as u32;
    let minute = rule.schedule_minute? as u32;
    Local
        .with_ymd_and_hms(
            local.year(),
            local.month(),
            local.day(),
            hour,
            minute,
            0,
        )
        .single()
        .map(|value| value.timestamp())
}

pub fn initial_last_for_schedule(rule: &Rule, now: i64) -> Option<i64> {
    if rule.trigger != RuleTrigger::Schedule {
        return None;
    }
    match rule.schedule_kind {
        Some(ScheduleKind::Interval) => Some(now),
        Some(ScheduleKind::Daily) => {
            let scheduled_at = daily_scheduled_at(rule, now)?;
            if now >= scheduled_at {
                Some(now)
            } else {
                None
            }
        }
        None => None,
    }
}

impl Rule {
    pub fn new(
        id: impl Into<String>,
        trigger: RuleTrigger,
        target: impl Into<String>,
        threshold: f64,
        seconds: i64,
        enabled: bool,
        action: RuleAction,
    ) -> Self {
        Self {
            id: id.into(),
            trigger,
            target: target.into(),
            threshold,
            seconds,
            enabled,
            action,
            window_minutes: None,
            schedule_kind: None,
            schedule_hour: None,
            schedule_minute: None,
            interval_minutes: None,
            action_target: None,
            action_owner: None,
            action_owner_id: None,
            action_min_age_days: None,
            last: None,
            storage_owner: None,
            owner_id: None,
        }
    }

    pub fn matches_row(&self, row: &RuntimeRow) -> bool {
        match &self.owner_id {
            Some(id) => row
                .classification
                .as_ref()
                .map(|classification| &classification.id == id)
                .unwrap_or(false),
            None => row.owner == self.target,
        }
    }

    pub fn matches_item(&self, item: &StorageItem) -> bool {
        let same = match &self.owner_id {
            Some(id) => item
                .classification
                .as_ref()
                .map(|classification| &classification.id == id)
                .unwrap_or(false),
            None => self
                .storage_owner
                .as_ref()
                .map(|owner| item.owner == *owner)
                .unwrap_or(true),
        };
        same && (self.target.is_empty() || item.kind.as_str() == self.target)
    }

    pub fn effective_process_target(&self) -> Option<(&str, Option<&str>)> {
        if !matches!(self.action, RuleAction::Throttle | RuleAction::Quit) {
            return None;
        }
        if let Some(target) = self
            .action_target
            .as_deref()
            .filter(|target| !target.is_empty())
        {
            return Some((target, self.action_owner_id.as_deref()));
        }
        if matches!(self.trigger, RuleTrigger::Cpu | RuleTrigger::MemoryDelta)
            && !self.target.is_empty()
        {
            return Some((self.target.as_str(), self.owner_id.as_deref()));
        }
        None
    }

    pub fn matches_action_row(&self, row: &RuntimeRow) -> bool {
        let Some((target, owner_id)) = self.effective_process_target() else {
            return false;
        };
        match owner_id {
            Some(id) => row
                .classification
                .as_ref()
                .map(|classification| classification.id == id)
                .unwrap_or(false),
            None => row.owner == target,
        }
    }

    pub fn matches_action_item(&self, item: &StorageItem, now: i64) -> bool {
        if self.action != RuleAction::Trash {
            return false;
        }
        if item.cleanup.is_none() || item.partial || LocalStore::protects(&item.path) {
            return false;
        }
        let days = self.action_min_age_days.unwrap_or(0);
        if days > 0 && !item.inactive(days, now) {
            return false;
        }
        let action_owner = self
            .action_owner
            .as_deref()
            .filter(|owner| !owner.is_empty());
        let action_target = self
            .action_target
            .as_deref()
            .filter(|target| !target.is_empty());
        if self.action_owner_id.is_none()
            && action_owner.is_none()
            && action_target.is_none()
            && matches!(self.trigger, RuleTrigger::Storage | RuleTrigger::StorageDelta)
            && !self.matches_item(item)
        {
            return false;
        }
        let owner_matches = if let Some(id) = &self.action_owner_id {
            item.classification
                .as_ref()
                .map(|classification| &classification.id == id)
                .unwrap_or(false)
        } else if let Some(owner) = action_owner {
            item.owner == owner
        } else {
            true
        };
        if !owner_matches {
            return false;
        }
        if let Some(kind) = action_target {
            if item.kind.as_str() != kind {
                return false;
            }
        }
        true
    }

    pub fn needs_storage_scan(&self) -> bool {
        self.enabled
            && (matches!(self.trigger, RuleTrigger::Storage | RuleTrigger::StorageDelta)
                || self.action == RuleAction::Trash)
    }

    pub fn bind(
        &mut self,
        previous: Option<&Rule>,
        items: &[StorageItem],
        rows: &[RuntimeRow],
    ) -> Result<(), Failure> {
        self.bind_trigger(previous, items, rows)?;
        self.bind_action(previous, items, rows)
    }

    fn bind_trigger(
        &mut self,
        previous: Option<&Rule>,
        items: &[StorageItem],
        rows: &[RuntimeRow],
    ) -> Result<(), Failure> {
        let process_trigger = matches!(self.trigger, RuleTrigger::Cpu | RuleTrigger::MemoryDelta);
        let storage_trigger =
            matches!(self.trigger, RuleTrigger::Storage | RuleTrigger::StorageDelta);
        if !process_trigger && !storage_trigger {
            self.owner_id = None;
            return Ok(());
        }
        let name = if process_trigger {
            self.target.clone()
        } else {
            self.storage_owner.clone().unwrap_or_default()
        };
        if name.is_empty() {
            self.owner_id = None;
            return Ok(());
        }
        if let Some(previous) = previous {
            if previous.trigger == self.trigger {
                if let Some(prior_id) = &previous.owner_id {
                    let same = if process_trigger {
                        previous.target == name
                    } else {
                        previous.storage_owner.as_deref() == Some(name.as_str())
                    };
                    if same {
                        self.owner_id = Some(prior_id.clone());
                        return Ok(());
                    }
                }
            }
        }
        let ids: AHashSet<String> = if process_trigger {
            rows.iter()
                .filter(|row| row.owner == name)
                .filter_map(|row| {
                    row.classification
                        .as_ref()
                        .map(|classification| classification.id.clone())
                })
                .collect()
        } else {
            items
                .iter()
                .filter(|item| item.owner == name)
                .filter_map(|item| {
                    item.classification
                        .as_ref()
                        .map(|classification| classification.id.clone())
                })
                .collect()
        };
        if ids.len() > 1 {
            return Err(Failure::new(
                "対象を一意に識別できません。最新の一覧から選び直してください。",
            ));
        }
        self.owner_id = ids.into_iter().next();
        Ok(())
    }

    fn bind_action(
        &mut self,
        previous: Option<&Rule>,
        items: &[StorageItem],
        rows: &[RuntimeRow],
    ) -> Result<(), Failure> {
        match self.action {
            RuleAction::Notify => {
                self.action_owner_id = None;
                Ok(())
            }
            RuleAction::Trash => {
                let name = self.action_owner.clone().unwrap_or_default();
                if name.is_empty() {
                    self.action_owner_id = None;
                    return Ok(());
                }
                if let Some(previous) = previous {
                    if previous.action == RuleAction::Trash
                        && previous.action_owner.as_deref() == Some(name.as_str())
                    {
                        if let Some(prior_id) = &previous.action_owner_id {
                            self.action_owner_id = Some(prior_id.clone());
                            return Ok(());
                        }
                    }
                }
                let ids: AHashSet<String> = items
                    .iter()
                    .filter(|item| item.owner == name)
                    .filter_map(|item| {
                        item.classification
                            .as_ref()
                            .map(|classification| classification.id.clone())
                    })
                    .collect();
                if ids.len() > 1 {
                    return Err(Failure::new(
                        "対象を一意に識別できません。最新の一覧から選び直してください。",
                    ));
                }
                self.action_owner_id = ids.into_iter().next();
                Ok(())
            }
            RuleAction::Throttle | RuleAction::Quit => {
                let name = self.action_target.clone().unwrap_or_default();
                if name.is_empty() {
                    self.action_owner_id = None;
                    return Ok(());
                }
                if matches!(self.trigger, RuleTrigger::Cpu | RuleTrigger::MemoryDelta)
                    && self.target == name
                {
                    if let Some(id) = &self.owner_id {
                        self.action_owner_id = Some(id.clone());
                        return Ok(());
                    }
                }
                if let Some(previous) = previous {
                    if previous.action == self.action
                        && previous.action_target.as_deref() == Some(name.as_str())
                    {
                        if let Some(prior_id) = &previous.action_owner_id {
                            self.action_owner_id = Some(prior_id.clone());
                            return Ok(());
                        }
                    }
                }
                let ids: AHashSet<String> = rows
                    .iter()
                    .filter(|row| row.owner == name)
                    .filter_map(|row| {
                        row.classification
                            .as_ref()
                            .map(|classification| classification.id.clone())
                    })
                    .collect();
                if ids.len() > 1 {
                    return Err(Failure::new(
                        "対象を一意に識別できません。最新の一覧から選び直してください。",
                    ));
                }
                self.action_owner_id = ids.into_iter().next();
                Ok(())
            }
        }
    }

    fn storage_subject(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(owner) = &self.storage_owner {
            parts.push(owner.clone());
        }
        if !self.target.is_empty() {
            parts.push(self.target.clone());
        }
        if parts.is_empty() {
            "スキャン対象".to_string()
        } else {
            parts.join(" の ")
        }
    }

    pub fn trigger_summary(&self) -> String {
        match self.trigger {
            RuleTrigger::Storage => format!(
                "{} が {} GiB 以上",
                self.storage_subject(),
                format_threshold(self.threshold)
            ),
            RuleTrigger::Free => format!(
                "内蔵ディスクの空きが {} GiB 以下",
                format_threshold(self.threshold)
            ),
            RuleTrigger::MemoryFree => format!(
                "メモリの空きが {} GiB 以下で {} 秒継続",
                format_threshold(self.threshold),
                self.seconds
            ),
            RuleTrigger::Pressure => {
                format!("メモリの警告・危険が {} 秒継続", self.seconds)
            }
            RuleTrigger::Cpu => format!(
                "{} の CPU 使用率が {}% 以上で {} 秒継続",
                if self.target.is_empty() {
                    "全体"
                } else {
                    self.target.as_str()
                },
                format_threshold(self.threshold),
                self.seconds
            ),
            RuleTrigger::MemoryDelta => {
                let window = self.window_minutes.unwrap_or(0);
                let subject = if self.target.is_empty() {
                    "メモリ使用量".to_string()
                } else {
                    format!("{} のメモリ使用量", self.target)
                };
                format!(
                    "直近{}分で{}が {} GiB 以上増加",
                    window,
                    subject,
                    format_threshold(self.threshold)
                )
            }
            RuleTrigger::FreeDelta => format!(
                "直近{}分で内蔵ディスクの空きが {} GiB 以上減少",
                self.window_minutes.unwrap_or(0),
                format_threshold(self.threshold)
            ),
            RuleTrigger::StorageDelta => format!(
                "{} が前回のスキャンから {} GiB 以上増加",
                self.storage_subject(),
                format_threshold(self.threshold)
            ),
            RuleTrigger::Schedule => match self.schedule_kind {
                Some(ScheduleKind::Daily) => format!(
                    "毎日 {:02}:{:02}",
                    self.schedule_hour.unwrap_or(0),
                    self.schedule_minute.unwrap_or(0)
                ),
                Some(ScheduleKind::Interval) => {
                    format!("{} 分ごと", self.interval_minutes.unwrap_or(0))
                }
                None => "定刻".to_string(),
            },
        }
    }

    pub fn action_summary(&self) -> String {
        match self.action {
            RuleAction::Notify => "通知".to_string(),
            RuleAction::Throttle => match self.effective_process_target() {
                Some((target, _)) => format!("{} の優先度を下げる", target),
                None => "バックグラウンド優先度を下げる".to_string(),
            },
            RuleAction::Quit => match self.effective_process_target() {
                Some((target, _)) => format!("{} を終了", target),
                None => "対象アプリを終了".to_string(),
            },
            RuleAction::Trash => "対象の項目をゴミ箱へ移動".to_string(),
        }
    }

    pub fn title(&self) -> String {
        if self.action == RuleAction::Notify {
            self.trigger_summary()
        } else {
            format!("{} → {}", self.trigger_summary(), self.action_summary())
        }
    }

    pub fn valid(&self) -> bool {
        if !is_uuid(&self.id) || !self.threshold.is_finite() {
            return false;
        }
        if self.target.chars().count() >= 512 {
            return false;
        }
        if let Some(owner) = &self.storage_owner {
            if !matches!(self.trigger, RuleTrigger::Storage | RuleTrigger::StorageDelta)
                || owner.is_empty()
                || owner.chars().count() >= 512
            {
                return false;
            }
        }
        if let Some(target) = &self.action_target {
            if target.chars().count() >= 512 {
                return false;
            }
        }
        if let Some(owner) = &self.action_owner {
            if owner.chars().count() >= 512 {
                return false;
            }
        }
        if !(1..=86400).contains(&self.seconds) {
            return false;
        }
        match self.trigger {
            RuleTrigger::Pressure | RuleTrigger::Schedule => {
                if !(0.0..=1_000_000.0).contains(&self.threshold) {
                    return false;
                }
            }
            RuleTrigger::Cpu => {
                if self.threshold <= 0.0 || self.threshold > 100.0 {
                    return false;
                }
            }
            _ => {
                if self.threshold <= 0.0 || self.threshold > 1_000_000.0 {
                    return false;
                }
            }
        }
        match self.trigger {
            RuleTrigger::MemoryDelta | RuleTrigger::FreeDelta => {
                if !matches!(self.window_minutes, Some(1..=1440)) {
                    return false;
                }
            }
            RuleTrigger::Storage | RuleTrigger::StorageDelta => {
                if !self.target.is_empty() && Kind::from_raw(&self.target).is_none() {
                    return false;
                }
            }
            RuleTrigger::Schedule => {
                let ok = match self.schedule_kind {
                    Some(ScheduleKind::Daily) => {
                        matches!(self.schedule_hour, Some(0..=23))
                            && matches!(self.schedule_minute, Some(0..=59))
                    }
                    Some(ScheduleKind::Interval) => {
                        matches!(self.interval_minutes, Some(1..=10080))
                    }
                    None => false,
                };
                if !ok {
                    return false;
                }
            }
            _ => {}
        }
        if let Some(owner_id) = &self.owner_id {
            let allowed = match self.trigger {
                RuleTrigger::Storage | RuleTrigger::StorageDelta => self
                    .storage_owner
                    .as_deref()
                    .is_some_and(|owner| !owner.is_empty()),
                RuleTrigger::Cpu | RuleTrigger::MemoryDelta => !self.target.is_empty(),
                _ => false,
            };
            if !AppRequest::valid_id(owner_id) || !allowed {
                return false;
            }
        }
        if let Some(action_owner_id) = &self.action_owner_id {
            let allowed = match self.action {
                RuleAction::Trash => true,
                RuleAction::Throttle | RuleAction::Quit => self
                    .action_target
                    .as_deref()
                    .is_some_and(|target| !target.is_empty()),
                RuleAction::Notify => false,
            };
            if !AppRequest::valid_id(action_owner_id) || !allowed {
                return false;
            }
        }
        match self.action {
            RuleAction::Notify => {}
            RuleAction::Throttle | RuleAction::Quit => {
                if self.effective_process_target().is_none() {
                    return false;
                }
            }
            RuleAction::Trash => {
                if let Some(target) = &self.action_target {
                    if !target.is_empty() && Kind::from_raw(target).is_none() {
                        return false;
                    }
                }
                if let Some(days) = self.action_min_age_days {
                    if !(0..=3650).contains(&days) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

fn is_uuid(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if [8, 13, 18, 23].contains(&index) {
            if *byte != b'-' {
                return false;
            }
        } else if !byte.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

pub struct RuleEvaluator {
    start: AHashMap<String, i64>,
    previous: AHashMap<String, i64>,
    fired: AHashSet<String>,
    slots: AHashMap<String, i64>,
}

impl Default for RuleEvaluator {
    fn default() -> Self {
        Self::new()
    }
}

impl RuleEvaluator {
    pub fn new() -> Self {
        Self {
            start: AHashMap::new(),
            previous: AHashMap::new(),
            fired: AHashSet::new(),
            slots: AHashMap::new(),
        }
    }

    pub fn reset(&mut self, id: &str) {
        self.start.remove(id);
        self.previous.remove(id);
        self.fired.remove(id);
        self.slots.remove(id);
    }

    pub fn check(
        &mut self,
        rule: &Rule,
        sample: Option<&LiveSample>,
        items: Option<&[StorageItem]>,
        samples: &[SamplePoint],
        at: i64,
    ) -> Option<String> {
        if !rule.enabled || !rule.valid() {
            self.reset(&rule.id);
            return None;
        }
        if rule.trigger == RuleTrigger::Schedule {
            return self.check_schedule(rule, at);
        }
        let condition: bool;
        let value: String;
        match rule.trigger {
            RuleTrigger::Storage => {
                let Some(items) = items else {
                    return None;
                };
                let bytes: u64 = items
                    .iter()
                    .filter(|item| rule.matches_item(item))
                    .map(|item| item.bytes)
                    .sum();
                condition = bytes as f64 >= rule.threshold * GIB as f64;
                value = format!("対象の合計は {} です。", number(bytes));
            }
            RuleTrigger::Free => {
                let Some(sample) = sample else {
                    return None;
                };
                if sample.total == 0 {
                    return None;
                }
                condition = sample.free as f64 <= rule.threshold * GIB as f64;
                value = format!("空き容量は {} です。", number(sample.free));
            }
            RuleTrigger::MemoryFree => {
                let Some(sample) = sample else {
                    return None;
                };
                let remaining = sample.physical.saturating_sub(sample.used);
                condition = remaining as f64 <= rule.threshold * GIB as f64;
                value = format!("メモリの空きは {} です。", number(remaining));
            }
            RuleTrigger::Pressure => {
                let Some(sample) = sample else {
                    return None;
                };
                condition = matches!(sample.pressure, Pressure::Warning | Pressure::Critical);
                value = format!("現在のスワップは {} です。", number(sample.swap));
            }
            RuleTrigger::Cpu => {
                let Some(sample) = sample else {
                    return None;
                };
                let Some(total) = sample.cpu else {
                    return None;
                };
                let load = if rule.target.is_empty() {
                    total
                } else {
                    sample
                        .rows
                        .iter()
                        .filter(|row| rule.matches_row(row))
                        .map(|row| row.cpu.unwrap_or(0.0))
                        .sum()
                };
                condition = load >= rule.threshold;
                value = format!("現在の使用率は {:.1}% です。", load);
            }
            RuleTrigger::MemoryDelta => {
                let Some(sample) = sample else {
                    return None;
                };
                let Some(window) = rule.window_minutes else {
                    return None;
                };
                let Some(baseline) = baseline_sample(samples, at, window * 60) else {
                    return None;
                };
                let current: u64;
                let previous: u64;
                if rule.target.is_empty() {
                    current = sample.used;
                    let Some(entry) = baseline.memory else {
                        return None;
                    };
                    previous = entry;
                } else {
                    current = sample
                        .rows
                        .iter()
                        .filter(|row| rule.matches_row(row))
                        .map(|row| row.memory)
                        .sum();
                    previous = baseline.memory_top.get(&rule.target).copied().unwrap_or(0);
                }
                let growth = current.saturating_sub(previous);
                condition = growth as f64 >= rule.threshold * GIB as f64;
                value = format!(
                    "直近{}分でメモリ使用量が {} 増えました。",
                    window,
                    number(growth)
                );
            }
            RuleTrigger::FreeDelta => {
                let Some(sample) = sample else {
                    return None;
                };
                let Some(window) = rule.window_minutes else {
                    return None;
                };
                let Some(baseline) = baseline_sample(samples, at, window * 60) else {
                    return None;
                };
                let Some(previous) = baseline.free else {
                    return None;
                };
                let drop = previous.saturating_sub(sample.free);
                condition = drop as f64 >= rule.threshold * GIB as f64;
                value = format!(
                    "直近{}分で空き容量が {} 減りました。現在の空きは {} です。",
                    window,
                    number(drop),
                    number(sample.free)
                );
            }
            RuleTrigger::StorageDelta => {
                let Some(items) = items else {
                    return None;
                };
                let growth: u64 = items
                    .iter()
                    .filter(|item| rule.matches_item(item))
                    .map(|item| item.delta.unwrap_or(0).max(0) as u64)
                    .sum();
                condition = growth as f64 >= rule.threshold * GIB as f64;
                value = format!("前回のスキャンから {} 増えました。", number(growth));
            }
            RuleTrigger::Schedule => unreachable!(),
        }
        if self.evaluate(rule, condition, at) {
            Some(value)
        } else {
            None
        }
    }

    fn check_schedule(&mut self, rule: &Rule, at: i64) -> Option<String> {
        match rule.schedule_kind {
            Some(ScheduleKind::Daily) => {
                let scheduled_at = daily_scheduled_at(rule, at)?;
                let fresh_slot = self
                    .slots
                    .get(&rule.id)
                    .copied()
                    .map_or(true, |slot| slot < scheduled_at);
                if at >= scheduled_at
                    && rule.last.map_or(true, |last| last < scheduled_at)
                    && fresh_slot
                {
                    self.slots.insert(rule.id.clone(), scheduled_at);
                    Some(format!(
                        "予定時刻（{:02}:{:02}）になりました。",
                        rule.schedule_hour.unwrap_or(0),
                        rule.schedule_minute.unwrap_or(0)
                    ))
                } else {
                    None
                }
            }
            Some(ScheduleKind::Interval) => {
                let Some(interval) = rule.interval_minutes else {
                    return None;
                };
                let interval_secs = interval * 60;
                let since = match rule.last {
                    Some(last) => last,
                    None => *self.start.entry(rule.id.clone()).or_insert(at),
                };
                if at - since >= interval_secs {
                    self.start.remove(&rule.id);
                    Some(format!("{} 分ごとの予定時刻になりました。", interval))
                } else {
                    None
                }
            }
            None => None,
        }
    }

    fn evaluate(&mut self, rule: &Rule, condition: bool, at: i64) -> bool {
        let timed = matches!(
            rule.trigger,
            RuleTrigger::Cpu | RuleTrigger::Pressure | RuleTrigger::MemoryFree
        );
        if let Some(last) = self.previous.get(&rule.id).copied() {
            if timed && (at < last || at - last > 20) {
                self.reset(&rule.id);
            }
        }
        if !condition {
            self.reset(&rule.id);
            return false;
        }
        self.previous.insert(rule.id.clone(), at);
        let since = self.start.get(&rule.id).copied().unwrap_or(at);
        self.start.insert(rule.id.clone(), since);
        if timed && at - since < rule.seconds {
            return false;
        }
        if self.fired.contains(&rule.id) {
            return false;
        }
        if let Some(last) = rule.last {
            if at - last < 600 {
                return false;
            }
        }
        self.fired.insert(rule.id.clone());
        true
    }
}
