use crate::actions::Activity;
use crate::app_request::AppRequest;
use crate::detection::{
    churn_advice, growth_advice, orphan_advice, package_store_advice, runtime_advice,
    simulator_advice, stale_hoard_advice, surge_advice, unused_app_advice, CapacityHistory,
};
use crate::live::{LiveSample, Pressure, RuntimeRow, SamplePoint, Usage};
use crate::local::{number, LocalStore, GIB, MIB};
use crate::storage::{Cleanup, Kind, Settings, StorageItem, Volume};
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestedRule {
    pub trigger: RuleTrigger,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub action: RuleAction,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_min_age_days: Option<i64>,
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
    #[serde(rename = "suggestedRule", skip_serializing_if = "Option::is_none")]
    pub suggested_rule: Option<SuggestedRule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tradeoff: Option<String>,
    #[serde(rename = "sourceUrl", skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(rename = "sourceLabel", skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub strategic: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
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
            suggested_rule: None,
            command: None,
            tradeoff: None,
            source_url: None,
            source_label: None,
            strategic: false,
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
        Self::make_with_volumes(
            items,
            live,
            usage,
            settings,
            evidence,
            events,
            at,
            capacity,
            samples,
            previous_scan_at,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn make_with_volumes(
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
        volumes: &[Volume],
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
        let again = rebuilt
            .iter()
            .copied()
            .filter(|item| !churn_paths.contains(&item.path))
            .fold(None, |best: Option<&StorageItem>, item| match best {
                None => Some(item),
                Some(current) if item.bytes > current.bytes => Some(item),
                Some(current) => Some(current),
            });
        let mut inspect_advice: Vec<Advice> = Vec::new();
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
                inspect_advice.push(Advice {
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
                    suggested_rule: None,
                    command: None,
                    tradeoff: None,
                    source_url: None,
                    source_label: None,
                    strategic: false,
                });
            }
        }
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
        let growth_ids: AHashSet<String> = growth
            .iter()
            .flat_map(|advice| advice.item_ids.iter().cloned())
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
        excluded_ids.extend(growth_ids.iter().cloned());
        excluded_ids.extend(churn_ids.iter().cloned());
        excluded_ids.extend(surge_ids.iter().cloned());
        let package_store = package_store_advice(items, &ignored, &excluded_ids);
        let package_ids: AHashSet<String> = package_store
            .iter()
            .flat_map(|advice| advice.item_ids.iter().cloned())
            .collect();
        excluded_ids.extend(package_ids.iter().cloned());
        let mut storage_advice: Vec<Advice> = Vec::new();
        let mut groups: AHashMap<&'static str, Vec<&StorageItem>> = AHashMap::new();
        for item in &eligible {
            if package_ids.contains(&item.id) {
                continue;
            }
            let group = match item.cleanup {
                Some(Cleanup::Cache) => "cache",
                Some(Cleanup::Dependencies) | Some(Cleanup::Build) | Some(Cleanup::Derived) => {
                    "workspace"
                }
                None => continue,
            };
            groups.entry(group).or_default().push(*item);
        }
        for (group, mut candidates) in groups {
            candidates.sort_by(|a, b| b.bytes.cmp(&a.bytes));
            let primary = candidates[0];
            let bytes: u64 = candidates.iter().map(|item| item.bytes).sum();
            let count = candidates.len();
            let (id, title, next, label) = if group == "workspace" {
                let title = if count == 1 {
                    format!("{} の {} を整理", primary.owner, primary.name)
                } else {
                    format!("休眠プロジェクトの依存・ビルド（{count} 件）を整理")
                };
                let next = match primary.cleanup {
                    Some(Cleanup::Dependencies) => {
                        "再開時に依存パッケージを入れ直します。使う予定のあるプロジェクトは残してください。"
                    }
                    _ => "次回のビルドで再生成します。古い出力の増加をルールで監視できます。",
                };
                (
                    "clean-workspace".to_string(),
                    title,
                    next.to_string(),
                    "古い成果物を定期整理",
                )
            } else {
                let title = if count == 1 {
                    format!("{} の {} を整理", primary.owner, primary.name)
                } else {
                    format!("再生成できる古いキャッシュ（{count} 件）を整理")
                };
                (
                    "clean-cache".to_string(),
                    title,
                    "次回の利用時にキャッシュを作り直します。同じ種類の増加を監視できます。"
                        .to_string(),
                    "古いキャッシュを定期整理",
                )
            };
            let mut reason = format!("ファイルの最終参照・更新から {age} 日以上経過しています。");
            if count > 1 {
                let top = candidates
                    .iter()
                    .take(3)
                    .map(|item| format!("{} {}", item.owner, number(item.bytes)))
                    .collect::<Vec<_>>()
                    .join("、");
                reason.push_str(&format!("主な内訳は {top} です。"));
            }
            storage_advice.push(Advice {
                id,
                action: AdviceAction::Storage,
                title,
                reason,
                next,
                owner: None,
                kind: Some(primary.kind.as_str().to_string()),
                item_ids: candidates.iter().map(|item| item.id.clone()).collect(),
                bytes: Some(bytes),
                pid: None,
                signal: None,
                confidence: None,
                suggested_rule: Some(SuggestedRule {
                    trigger: RuleTrigger::Schedule,
                    target: String::new(),
                    owner: None,
                    action: RuleAction::Trash,
                    label: label.to_string(),
                    threshold: None,
                    window_minutes: None,
                    action_min_age_days: Some(age),
                }),
                command: None,
                tradeoff: None,
                source_url: None,
                source_label: None,
                strategic: false,
            });
        }
        storage_advice.sort_by(|a, b| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)));
        let simulators = simulator_advice(items, &ignored, &eligible_ids, &excluded_ids);
        let simulator_ids: AHashSet<String> = simulators
            .iter()
            .flat_map(|advice| advice.item_ids.iter().cloned())
            .collect();
        excluded_ids.extend(simulator_ids.iter().cloned());
        let stale_hoard =
            stale_hoard_advice(items, &ignored, &eligible_ids, &excluded_ids, at);
        inspect_advice.extend(growth);
        inspect_advice.extend(surge);
        inspect_advice.extend(package_store);
        inspect_advice.extend(simulators);
        inspect_advice.extend(stale_hoard);
        inspect_advice.extend(churn);
        inspect_advice.extend(orphan_advice(items, live, usage, &ignored, at));
        inspect_advice.extend(unused_app_advice(items, live, usage, &ignored, at));
        inspect_advice.sort_by(|a, b| {
            storage_priority(a)
                .cmp(&storage_priority(b))
                .then_with(|| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)))
        });
        let mut free_advice: Vec<Advice> = Vec::new();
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
                let mut advice = Advice::new(
                    "disk-free",
                    AdviceAction::Free,
                    "空き容量を回復し、スナップショットと急減を確認する",
                    reason,
                    "ローカルスナップショットと増えた項目を確認し、余裕があるうちに気づける通知を設定します。",
                );
                advice.command = Some("tmutil listlocalsnapshots /".to_string());
                advice.suggested_rule = Some(SuggestedRule {
                    trigger: RuleTrigger::FreeDelta,
                    target: String::new(),
                    owner: None,
                    action: RuleAction::Notify,
                    label: "空き容量の急減を監視".to_string(),
                    threshold: Some(5.0),
                    window_minutes: Some(60),
                    action_min_age_days: None,
                });
                free_advice.push(advice);
            }
        }
        let runtime = runtime_advice(items, live, usage, samples, at);
        let runtime_memory_owners: AHashSet<String> = runtime
            .iter()
            .filter(|advice| advice.action == AdviceAction::Memory)
            .filter_map(|advice| advice.owner.clone())
            .collect();
        let mut memory_advice: Vec<Advice> = runtime
            .iter()
            .filter(|advice| advice.action == AdviceAction::Memory)
            .cloned()
            .collect();
        if let Some(pressure) = pressure_advice(live, evidence, &runtime_memory_owners) {
            memory_advice.push(pressure);
        }
        let mut cpu_advice: Vec<Advice> = runtime
            .into_iter()
            .filter(|advice| advice.action == AdviceAction::Cpu)
            .collect();
        if let Some(live) = live {
            let process = live
                .rows
                .iter()
                .filter(|row| {
                    row.adjustable
                        && !row.limited
                        && usage.last.get(&row.owner).copied().unwrap_or(0) < at - 60
                })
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
                    if cpu >= 10.0
                        && !cpu_advice.iter().any(|advice| {
                            advice.owner.as_deref() == Some(process.owner.as_str())
                        })
                    {
                        cpu_advice.push(Advice {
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
                            suggested_rule: Some(SuggestedRule {
                                trigger: RuleTrigger::Cpu,
                                target: process.owner.clone(),
                                owner: None,
                                action: RuleAction::Throttle,
                                label: "高負荷を自動制限".to_string(),
                                threshold: Some(10.0),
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
                }
            }
        }
        let mut result = Vec::new();
        result.extend(storage_advice);
        result.extend(inspect_advice);
        result.extend(crate::playbooks::strategic_advice(items, live, volumes));
        result.extend(free_advice);
        result.extend(memory_advice);
        result.extend(cpu_advice);
        crate::playbooks::enrich_or_add_playbooks(&mut result, items, live);
        let (mut storage, other): (Vec<Advice>, Vec<Advice>) = result
            .into_iter()
            .partition(|advice| advice.plan() == PlanMetric::Storage);
        storage.sort_by(storage_order);
        storage.extend(other);
        storage
    }
}

fn storage_priority(advice: &Advice) -> u8 {
    if advice.id == "disk-free"
        || matches!(
            advice.signal.as_deref(),
            Some("churn") | Some("surge") | Some("growth")
        )
    {
        0
    } else {
        1
    }
}

fn storage_order(a: &Advice, b: &Advice) -> std::cmp::Ordering {
    match (a.strategic, b.strategic) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0)),
        (false, false) => storage_priority(a)
            .cmp(&storage_priority(b))
            .then_with(|| b.bytes.unwrap_or(0).cmp(&a.bytes.unwrap_or(0))),
    }
}

fn pressure_advice(
    live: Option<&LiveSample>,
    evidence: &PressureEvidence,
    skipped_owners: &AHashSet<String>,
) -> Option<Advice> {
    let rows_for = |owner: &str| -> Vec<&RuntimeRow> {
        live.map(|sample| {
            sample
                .rows
                .iter()
                .filter(|row| row.owner == owner)
                .collect()
        })
        .unwrap_or_default()
    };
    let guidance = |owner: &str| -> &'static str {
        if owner == "Simulator" {
            "検証が終わった端末を確認し、同時起動する端末を減らします。"
        } else if owner == "Google Chrome" {
            "Chrome のタスクマネージャで重いタブや拡張機能を確認し、不要なものだけ閉じます。"
        } else {
            "作業を保存し、使っていないプロセスの終了を検討してください。"
        }
    };
    let historical = evidence
        .groups
        .first()
        .and_then(|group| group.difference().map(|diff| (group, diff)))
        .filter(|(_, diff)| *diff >= 256 * MIB as i64);
    if let Some((group, diff)) = historical {
        if skipped_owners.contains(&group.owner) {
            return None;
        }
        let rows = rows_for(&group.owner);
        let context = if rows.is_empty() {
            String::new()
        } else {
            let footprint: u64 = rows.iter().map(|row| row.memory).sum();
            format!(
                " 現在 {} プロセスが {} を使用しています。",
                rows.len(),
                number(footprint)
            )
        };
        let owner = group.owner.clone();
        return Some(Advice {
            id: "pressure".to_string(),
            action: AdviceAction::Memory,
            title: format!("{} のメモリ使用量を確認", owner),
            reason: format!(
                "過去24時間の警告・危険時は正常時より中央値が {} 高く、最大 {} でした。{}",
                number(diff as u64),
                number(group.peak),
                context
            ),
            next: guidance(&owner).to_string(),
            owner: Some(owner.clone()),
            kind: None,
            item_ids: Vec::new(),
            bytes: None,
            pid: None,
            signal: None,
            confidence: None,
            suggested_rule: Some(SuggestedRule {
                trigger: RuleTrigger::MemoryDelta,
                target: owner,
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
    let live = live?;
    if !matches!(live.pressure, Pressure::Warning | Pressure::Critical) {
        return None;
    }
    let (owner, value) = live
        .group_memory()
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1))?;
    if skipped_owners.contains(&owner) {
        return None;
    }
    let rows = rows_for(&owner);
    let context = if rows.is_empty() {
        String::new()
    } else {
        let footprint: u64 = rows.iter().map(|row| row.memory).sum();
        format!(
            " 現在 {} プロセスが {} を使用しています。",
            rows.len(),
            number(footprint)
        )
    };
    Some(Advice {
        id: "pressure".to_string(),
        action: AdviceAction::Memory,
        title: format!("{} のメモリ使用量を確認", owner),
        reason: format!(
            "メモリプレッシャーが上がっています。現在の推定使用量は {} です。{}",
            number(value),
            context
        ),
        next: guidance(&owner).to_string(),
        owner: Some(owner.clone()),
        kind: None,
        item_ids: Vec::new(),
        bytes: None,
        pid: None,
        signal: None,
        confidence: None,
        suggested_rule: Some(SuggestedRule {
            trigger: RuleTrigger::MemoryDelta,
            target: owner,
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
    })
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
    Delete,
    Command,
}

impl RuleTrigger {
    pub fn key(&self) -> &'static str {
        match self {
            RuleTrigger::Storage => "storage",
            RuleTrigger::Free => "free",
            RuleTrigger::MemoryFree => "memoryFree",
            RuleTrigger::Pressure => "pressure",
            RuleTrigger::Cpu => "cpu",
            RuleTrigger::MemoryDelta => "memoryDelta",
            RuleTrigger::FreeDelta => "freeDelta",
            RuleTrigger::StorageDelta => "storageDelta",
            RuleTrigger::Schedule => "schedule",
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_command: Option<String>,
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
            action_command: None,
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
        if !matches!(self.action, RuleAction::Trash | RuleAction::Delete) {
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
                || matches!(self.action, RuleAction::Trash | RuleAction::Delete))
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
            RuleAction::Notify | RuleAction::Command => {
                self.action_owner_id = None;
                Ok(())
            }
            RuleAction::Trash | RuleAction::Delete => {
                let name = self.action_owner.clone().unwrap_or_default();
                if name.is_empty() {
                    self.action_owner_id = None;
                    return Ok(());
                }
                if let Some(previous) = previous {
                    if previous.action == self.action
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
            RuleAction::Delete => "対象の項目を完全に削除".to_string(),
            RuleAction::Command => "コードを実行".to_string(),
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
                RuleAction::Trash | RuleAction::Delete => true,
                RuleAction::Throttle | RuleAction::Quit => self
                    .action_target
                    .as_deref()
                    .is_some_and(|target| !target.is_empty()),
                RuleAction::Notify | RuleAction::Command => false,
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
            RuleAction::Trash | RuleAction::Delete => {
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
            RuleAction::Command => {
                let ok = self
                    .action_command
                    .as_deref()
                    .is_some_and(|script| !script.trim().is_empty() && script.chars().count() <= 16384);
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    /// Environment variables passed to a command automation script.
    pub fn automation_env(&self, message: &str) -> Vec<(&'static str, String)> {
        let target = self
            .action_target
            .as_deref()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                if self.target.is_empty() {
                    None
                } else {
                    Some(self.target.as_str())
                }
            })
            .or_else(|| self.storage_owner.as_deref())
            .unwrap_or("");
        let owner = self
            .action_owner
            .as_deref()
            .filter(|value| !value.is_empty())
            .or_else(|| self.storage_owner.as_deref())
            .unwrap_or("");
        vec![
            ("STRATA_RULE_ID", self.id.clone()),
            ("STRATA_RULE_TITLE", self.title()),
            ("STRATA_TRIGGER", self.trigger.key().to_string()),
            ("STRATA_MESSAGE", message.to_string()),
            ("STRATA_TARGET", target.to_string()),
            ("STRATA_OWNER", owner.to_string()),
        ]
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
