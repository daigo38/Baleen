use crate::actions::Activity;
use crate::app_request::AppRequest;
use crate::detection::{
    churn_advice, growth_advice, orphan_advice, package_store_advice, runtime_advice,
    simulator_advice, stale_hoard_advice, surge_advice, unused_app_advice, CapacityHistory,
};
use crate::i18n;
use crate::live::{LiveSample, Pressure, RuntimeRow, SamplePoint, Usage};
use crate::local::{number, LocalStore, GIB, MIB};
use crate::storage::{kind_display, Cleanup, Kind, Settings, StorageItem, Volume};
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
        if use_guard { "Memory Guard" } else { "Baleen" },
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
            PlanMetric::Storage => i18n::pick("Storage", "存储", "ストレージ"),
            PlanMetric::Memory => i18n::pick("Memory", "内存", "メモリ"),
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
                    i18n::pick("within 24 hours", "24 小时内", "24時間以内").to_string()
                } else {
                    i18n::pick(
                        format!("{days} days"),
                        format!("{days} 天"),
                        format!("{days}日"),
                    )
                };
                let tip = if again.cleanup == Some(Cleanup::Dependencies) {
                    i18n::pick(
                        "Keep the dependencies you need and watch for growth.",
                        "保留仍需使用的依赖包，并监控其增长。",
                        "使う依存パッケージは残し、増加を監視します。",
                    )
                } else {
                    i18n::pick(
                        "Keep the data you need and set a retention period or size limit.",
                        "保留仍需使用的数据，并设置保存期限或容量上限。",
                        "使うデータは残し、保存期間や容量の上限を設定してください。",
                    )
                };
                inspect_advice.push(Advice {
                    id: format!("again-{}", again.id),
                    action: AdviceAction::Inspect,
                    title: i18n::pick(
                        format!("{} in {} keeps being recreated", again.name, again.owner),
                        format!("{} 的 {} 又被重新生成", again.owner, again.name),
                        format!("{} の {} が再作成されています", again.owner, again.name),
                    ),
                    reason: i18n::pick(
                        format!(
                            "{} of data is back in the same place {} after the last cleanup.",
                            number(again.bytes),
                            period
                        ),
                        format!(
                            "上次清理 {} 后，同一位置又出现了 {} 的数据。",
                            period,
                            number(again.bytes)
                        ),
                        format!(
                            "前回の整理から{period}で、同じ場所に {} のデータがあります。",
                            number(again.bytes)
                        ),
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
                    i18n::pick(
                        format!("Clean up {} in {}", primary.name, primary.owner),
                        format!("整理 {} 的 {}", primary.owner, primary.name),
                        format!("{} の {} を整理", primary.owner, primary.name),
                    )
                } else {
                    i18n::pick(
                        format!("Clean up dependencies and builds in dormant projects ({count} items)"),
                        format!("整理休眠项目的依赖和构建产物（{count} 项）"),
                        format!("休眠プロジェクトの依存・ビルド（{count} 件）を整理"),
                    )
                };
                let next = match primary.cleanup {
                    Some(Cleanup::Dependencies) => i18n::pick(
                        "Dependencies must be reinstalled when you resume a project; keep projects you still use.",
                        "恢复项目时需要重新安装依赖包，请保留仍在使用的项目。",
                        "再開時に依存パッケージを入れ直すため、使うプロジェクトは残してください。",
                    ),
                    _ => i18n::pick(
                        "Regenerated on the next build.",
                        "下次构建时会重新生成。",
                        "次回のビルドで再生成します。",
                    ),
                };
                (
                    "clean-workspace".to_string(),
                    title,
                    next.to_string(),
                    i18n::pick(
                        "Clean old artifacts regularly",
                        "定期清理旧产物",
                        "古い成果物を定期整理",
                    ),
                )
            } else {
                let title = if count == 1 {
                    i18n::pick(
                        format!("Clean up {} in {}", primary.name, primary.owner),
                        format!("整理 {} 的 {}", primary.owner, primary.name),
                        format!("{} の {} を整理", primary.owner, primary.name),
                    )
                } else {
                    i18n::pick(
                        format!("Clean up regenerable old caches ({count} items)"),
                        format!("整理可重新生成的旧缓存（{count} 项）"),
                        format!("再生成できる古いキャッシュ（{count} 件）を整理"),
                    )
                };
                (
                    "clean-cache".to_string(),
                    title,
                    i18n::pick(
                        "Recreated on next use.",
                        "下次使用时会重新生成。",
                        "次回の利用時に再作成されます。",
                    )
                    .to_string(),
                    i18n::pick(
                        "Clean old caches regularly",
                        "定期清理旧缓存",
                        "古いキャッシュを定期整理",
                    ),
                )
            };
            let mut reason = i18n::pick(
                format!("Files have not been accessed or modified for {age}+ days."),
                format!("文件的最后访问或更新已超过 {age} 天。"),
                format!("ファイルの最終参照・更新から {age} 日以上経過しています。"),
            );
            if count > 1 {
                let top = candidates
                    .iter()
                    .take(3)
                    .map(|item| format!("{} {}", item.owner, number(item.bytes)))
                    .collect::<Vec<_>>()
                    .join(i18n::pick(", ", "、", "、"));
                reason.push_str(&i18n::pick(
                    format!(" Main items: {top}."),
                    format!("主要明细：{top}。"),
                    format!("主な内訳は {top} です。"),
                ));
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
                let mut reason = i18n::pick(
                    format!(
                        "Internal disk has {} free, which is 5% or less of its total capacity.",
                        number(live.free)
                    ),
                    format!(
                        "内置磁盘剩余 {}，低于总容量的 5%。",
                        number(live.free)
                    ),
                    format!(
                        "内蔵ディスクの空きは {} で、総容量の5%以下です。",
                        number(live.free)
                    ),
                );
                if let Some(range) = &evidence.free_disk {
                    if range.samples > 1 {
                        reason.push_str(&i18n::pick(
                            format!(
                                " The 24-hour minimum is {}.",
                                number(range.minimum_bytes)
                            ),
                            format!("24 小时最小值为 {}。", number(range.minimum_bytes)),
                            format!(" 24時間の最小は {} です。", number(range.minimum_bytes)),
                        ));
                    }
                }
                let mut advice = Advice::new(
                    "disk-free",
                    AdviceAction::Free,
                    i18n::pick(
                        "Recover free space and check snapshots and sudden drops",
                        "恢复可用空间，并检查快照和骤减情况",
                        "空き容量を回復し、スナップショットと急減を確認する",
                    ),
                    reason,
                    i18n::pick(
                        "Check local snapshots and newly grown items, and watch for sudden drops in free space.",
                        "检查本地快照和新增项目，并监控可用空间骤减。",
                        "ローカルスナップショットと増えた項目を確認し、空き容量の急減を監視します。",
                    ),
                );
                advice.command = Some("tmutil listlocalsnapshots /".to_string());
                advice.suggested_rule = Some(SuggestedRule {
                    trigger: RuleTrigger::FreeDelta,
                    target: String::new(),
                    owner: None,
                    action: RuleAction::Notify,
                    label: i18n::pick(
                        "Watch for sudden drops in free space",
                        "监控可用空间骤减",
                        "空き容量の急減を監視",
                    )
                    .to_string(),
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
                            title: i18n::pick(
                                format!("Check load from {}", process.owner),
                                format!("检查 {} 的负载", process.owner),
                                format!("{} の負荷を確認", process.owner),
                            ),
                            reason: i18n::pick(
                                format!(
                                    "CPU usage of {} was {:.1}% in the latest measurement.",
                                    process.name, cpu
                                ),
                                format!(
                                    "{} 的 CPU 使用率在最近一次测量中为 {:.1}%。",
                                    process.name, cpu
                                ),
                                format!(
                                    "{} の CPU 使用率は直近の計測で {:.1}% です。",
                                    process.name, cpu
                                ),
                            ),
                            next: i18n::pick(
                                "If the load continues, you can lower its priority.",
                                "如果负载持续，可以降低其优先级。",
                                "負荷が続く場合は優先度を下げられます。",
                            )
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
                                label: i18n::pick(
                                    "Limit high load automatically",
                                    "自动限制高负载",
                                    "高負荷を自動制限",
                                )
                                .to_string(),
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
            i18n::pick(
                "Shut down unused devices and reduce how many run at once.",
                "请关闭不用的设备，减少同时启动的数量。",
                "不要な端末を終了し、同時起動を減らしてください。",
            )
        } else if owner == "Google Chrome" {
            i18n::pick(
                "Use the task manager to check heavy tabs and extensions.",
                "请在任务管理器中检查占用较高的标签页和扩展程序。",
                "タスクマネージャーで重いタブや拡張機能を確認してください。",
            )
        } else {
            i18n::pick(
                "Save your work and quit unnecessary processes.",
                "请保存工作，并结束不需要的进程。",
                "作業を保存し、不要なプロセスは終了してください。",
            )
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
            i18n::pick(
                format!(
                    " {} processes are using {}.",
                    rows.len(),
                    number(footprint)
                ),
                format!(" {} 个进程正在使用 {}。", rows.len(), number(footprint)),
                format!(
                    " {} プロセスが {} を使用しています。",
                    rows.len(),
                    number(footprint)
                ),
            )
        };
        let owner = group.owner.clone();
        return Some(Advice {
            id: "pressure".to_string(),
            action: AdviceAction::Memory,
            title: i18n::pick(
                format!("Check memory use of {}", owner),
                format!("检查 {} 的内存占用", owner),
                format!("{} のメモリ使用量を確認", owner),
            ),
            reason: i18n::pick(
                format!(
                    "The median during warning/critical is {} higher than normal, peaking at {}.{}",
                    number(diff as u64),
                    number(group.peak),
                    context
                ),
                format!(
                    "警告/危险时的中位数比正常时高 {}，峰值为 {}。{}",
                    number(diff as u64),
                    number(group.peak),
                    context
                ),
                format!(
                    "警告・危険時の中央値は正常時より {} 高く、最大 {} です。{}",
                    number(diff as u64),
                    number(group.peak),
                    context
                ),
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
                label: i18n::pick(
                    "Watch for memory spikes",
                    "监控内存激增",
                    "メモリ急増を監視",
                )
                .to_string(),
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
        i18n::pick(
            format!(
                " {} processes are using {}.",
                rows.len(),
                number(footprint)
            ),
            format!(" {} 个进程正在使用 {}。", rows.len(), number(footprint)),
            format!(
                " {} プロセスが {} を使用しています。",
                rows.len(),
                number(footprint)
            ),
        )
    };
    Some(Advice {
        id: "pressure".to_string(),
        action: AdviceAction::Memory,
        title: i18n::pick(
            format!("Check memory use of {}", owner),
            format!("检查 {} 的内存占用", owner),
            format!("{} のメモリ使用量を確認", owner),
        ),
        reason: i18n::pick(
            format!(
                "Memory pressure is increasing; the estimated current usage is {}.{}",
                number(value),
                context
            ),
            format!("内存压力正在增大，当前估计占用 {}。{}", number(value), context),
            format!(
                "メモリの圧迫が強まり、現在の推定使用量は {} です。{}",
                number(value),
                context
            ),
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
            label: i18n::pick(
                "Watch for memory spikes",
                "监控内存激增",
                "メモリ急増を監視",
            )
            .to_string(),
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
            return Err(Failure::new(i18n::pick(
                "Could not identify the target uniquely. Select it again from the latest list.",
                "无法唯一确定目标，请从最新列表重新选择。",
                "対象を一意に識別できません。最新の一覧から選び直してください。",
            )));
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
        let loc = i18n::locale();
        let mut parts: Vec<String> = Vec::new();
        if let Some(owner) = &self.storage_owner {
            parts.push(owner.clone());
        }
        if !self.target.is_empty() {
            parts.push(kind_display(&self.target, loc));
        }
        if parts.is_empty() {
            loc.pick("Scan scope", "扫描范围", "スキャン対象").to_string()
        } else {
            match loc {
                crate::i18n::Locale::En => parts.join(" / "),
                crate::i18n::Locale::Zh => parts.join(" 的 "),
                crate::i18n::Locale::Ja => parts.join(" の "),
            }
        }
    }

    pub fn trigger_summary(&self) -> String {
        match self.trigger {
            RuleTrigger::Storage => i18n::pick(
                format!(
                    "{} is at least {} GiB",
                    self.storage_subject(),
                    format_threshold(self.threshold)
                ),
                format!(
                    "{} 达到 {} GiB 以上",
                    self.storage_subject(),
                    format_threshold(self.threshold)
                ),
                format!(
                    "{} が {} GiB 以上",
                    self.storage_subject(),
                    format_threshold(self.threshold)
                ),
            ),
            RuleTrigger::Free => i18n::pick(
                format!(
                    "Internal disk free space is {} GiB or less",
                    format_threshold(self.threshold)
                ),
                format!(
                    "内置磁盘可用空间不超过 {} GiB",
                    format_threshold(self.threshold)
                ),
                format!(
                    "内蔵ディスクの空きが {} GiB 以下",
                    format_threshold(self.threshold)
                ),
            ),
            RuleTrigger::MemoryFree => i18n::pick(
                format!(
                    "Free memory is {} GiB or less for {} seconds",
                    format_threshold(self.threshold),
                    self.seconds
                ),
                format!(
                    "可用内存不超过 {} GiB 持续 {} 秒",
                    format_threshold(self.threshold),
                    self.seconds
                ),
                format!(
                    "メモリの空きが {} GiB 以下で {} 秒継続",
                    format_threshold(self.threshold),
                    self.seconds
                ),
            ),
            RuleTrigger::Pressure => i18n::pick(
                format!("Memory warning/critical for {} seconds", self.seconds),
                format!("内存警告或危险状态持续 {} 秒", self.seconds),
                format!("メモリの警告・危険が {} 秒継続", self.seconds),
            ),
            RuleTrigger::Cpu => {
                let subject = if self.target.is_empty() {
                    i18n::pick("Overall", "整体", "全体")
                } else {
                    self.target.as_str()
                };
                i18n::pick(
                    format!(
                        "CPU usage of {} is {}% or more for {} seconds",
                        subject,
                        format_threshold(self.threshold),
                        self.seconds
                    ),
                    format!(
                        "{} 的 CPU 使用率不低于 {}% 持续 {} 秒",
                        subject,
                        format_threshold(self.threshold),
                        self.seconds
                    ),
                    format!(
                        "{} の CPU 使用率が {}% 以上で {} 秒継続",
                        subject,
                        format_threshold(self.threshold),
                        self.seconds
                    ),
                )
            }
            RuleTrigger::MemoryDelta => {
                let window = self.window_minutes.unwrap_or(0);
                let subject = if self.target.is_empty() {
                    i18n::pick("memory use", "内存使用量", "メモリ使用量").to_string()
                } else {
                    i18n::pick(
                        format!("{}'s memory use", self.target),
                        format!("{} 的内存使用量", self.target),
                        format!("{} のメモリ使用量", self.target),
                    )
                };
                i18n::pick(
                    format!(
                        "{} grows by {} GiB or more in the last {} minutes",
                        subject,
                        format_threshold(self.threshold),
                        window
                    ),
                    format!(
                        "最近 {} 分钟内 {} 增加 {} GiB 以上",
                        window,
                        subject,
                        format_threshold(self.threshold)
                    ),
                    format!(
                        "直近{}分で{}が {} GiB 以上増加",
                        window,
                        subject,
                        format_threshold(self.threshold)
                    ),
                )
            }
            RuleTrigger::FreeDelta => i18n::pick(
                format!(
                    "Internal disk free space drops by {} GiB or more in the last {} minutes",
                    format_threshold(self.threshold),
                    self.window_minutes.unwrap_or(0)
                ),
                format!(
                    "最近 {} 分钟内内置磁盘可用空间减少 {} GiB 以上",
                    self.window_minutes.unwrap_or(0),
                    format_threshold(self.threshold)
                ),
                format!(
                    "直近{}分で内蔵ディスクの空きが {} GiB 以上減少",
                    self.window_minutes.unwrap_or(0),
                    format_threshold(self.threshold)
                ),
            ),
            RuleTrigger::StorageDelta => i18n::pick(
                format!(
                    "{} grows by {} GiB or more since the previous scan",
                    self.storage_subject(),
                    format_threshold(self.threshold)
                ),
                format!(
                    "{} 较上次扫描增加 {} GiB 以上",
                    self.storage_subject(),
                    format_threshold(self.threshold)
                ),
                format!(
                    "{} が前回のスキャンから {} GiB 以上増加",
                    self.storage_subject(),
                    format_threshold(self.threshold)
                ),
            ),
            RuleTrigger::Schedule => match self.schedule_kind {
                Some(ScheduleKind::Daily) => i18n::pick(
                    format!(
                        "Daily at {:02}:{:02}",
                        self.schedule_hour.unwrap_or(0),
                        self.schedule_minute.unwrap_or(0)
                    ),
                    format!(
                        "每天 {:02}:{:02}",
                        self.schedule_hour.unwrap_or(0),
                        self.schedule_minute.unwrap_or(0)
                    ),
                    format!(
                        "毎日 {:02}:{:02}",
                        self.schedule_hour.unwrap_or(0),
                        self.schedule_minute.unwrap_or(0)
                    ),
                ),
                Some(ScheduleKind::Interval) => i18n::pick(
                    format!("Every {} minutes", self.interval_minutes.unwrap_or(0)),
                    format!("每 {} 分钟", self.interval_minutes.unwrap_or(0)),
                    format!("{} 分ごと", self.interval_minutes.unwrap_or(0)),
                ),
                None => i18n::pick("Scheduled", "定时", "定刻").to_string(),
            },
        }
    }

    pub fn action_summary(&self) -> String {
        match self.action {
            RuleAction::Notify => i18n::pick("Notify", "通知", "通知").to_string(),
            RuleAction::Throttle => match self.effective_process_target() {
                Some((target, _)) => i18n::pick(
                    format!("Lower priority of {}", target),
                    format!("降低 {} 的优先级", target),
                    format!("{} の優先度を下げる", target),
                ),
                None => i18n::pick(
                    "Lower background priority",
                    "降低后台优先级",
                    "バックグラウンド優先度を下げる",
                )
                .to_string(),
            },
            RuleAction::Quit => match self.effective_process_target() {
                Some((target, _)) => i18n::pick(
                    format!("Quit {}", target),
                    format!("退出 {}", target),
                    format!("{} を終了", target),
                ),
                None => i18n::pick(
                    "Quit the target app",
                    "退出目标应用",
                    "対象アプリを終了",
                )
                .to_string(),
            },
            RuleAction::Trash => i18n::pick(
                "Move target items to the Trash",
                "将目标项目移到废纸篓",
                "対象の項目をゴミ箱へ移動",
            )
            .to_string(),
            RuleAction::Delete => i18n::pick(
                "Permanently delete target items",
                "永久删除目标项目",
                "対象の項目を完全に削除",
            )
            .to_string(),
            RuleAction::Command => i18n::pick("Run code", "运行代码", "コードを実行").to_string(),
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
            ("BALEEN_RULE_ID", self.id.clone()),
            ("BALEEN_RULE_TITLE", self.title()),
            ("BALEEN_TRIGGER", self.trigger.key().to_string()),
            ("BALEEN_MESSAGE", message.to_string()),
            ("BALEEN_TARGET", target.to_string()),
            ("BALEEN_OWNER", owner.to_string()),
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
                value = i18n::pick(
                    format!("Total for the target is {}.", number(bytes)),
                    format!("目标合计为 {}。", number(bytes)),
                    format!("対象の合計は {} です。", number(bytes)),
                );
            }
            RuleTrigger::Free => {
                let Some(sample) = sample else {
                    return None;
                };
                if sample.total == 0 {
                    return None;
                }
                condition = sample.free as f64 <= rule.threshold * GIB as f64;
                value = i18n::pick(
                    format!("Free space is {}.", number(sample.free)),
                    format!("可用空间为 {}。", number(sample.free)),
                    format!("空き容量は {} です。", number(sample.free)),
                );
            }
            RuleTrigger::MemoryFree => {
                let Some(sample) = sample else {
                    return None;
                };
                let remaining = sample.physical.saturating_sub(sample.used);
                condition = remaining as f64 <= rule.threshold * GIB as f64;
                value = i18n::pick(
                    format!("Free memory is {}.", number(remaining)),
                    format!("可用内存为 {}。", number(remaining)),
                    format!("メモリの空きは {} です。", number(remaining)),
                );
            }
            RuleTrigger::Pressure => {
                let Some(sample) = sample else {
                    return None;
                };
                condition = matches!(sample.pressure, Pressure::Warning | Pressure::Critical);
                value = i18n::pick(
                    format!("Current swap is {}.", number(sample.swap)),
                    format!("当前交换区为 {}。", number(sample.swap)),
                    format!("現在のスワップは {} です。", number(sample.swap)),
                );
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
                value = i18n::pick(
                    format!("Current usage is {:.1}%.", load),
                    format!("当前使用率为 {:.1}%。", load),
                    format!("現在の使用率は {:.1}% です。", load),
                );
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
                value = i18n::pick(
                    format!(
                        "Memory use grew by {} in the last {} minutes.",
                        number(growth),
                        window
                    ),
                    format!("最近 {} 分钟内内存使用量增加了 {}。", window, number(growth)),
                    format!(
                        "直近{}分でメモリ使用量が {} 増えました。",
                        window,
                        number(growth)
                    ),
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
                value = i18n::pick(
                    format!(
                        "Free space dropped by {} in the last {} minutes. Current free space is {}.",
                        number(drop),
                        window,
                        number(sample.free)
                    ),
                    format!(
                        "最近 {} 分钟内可用空间减少了 {}。当前可用空间为 {}。",
                        window,
                        number(drop),
                        number(sample.free)
                    ),
                    format!(
                        "直近{}分で空き容量が {} 減りました。現在の空きは {} です。",
                        window,
                        number(drop),
                        number(sample.free)
                    ),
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
                value = i18n::pick(
                    format!("Grew by {} since the previous scan.", number(growth)),
                    format!("较上次扫描增加了 {}。", number(growth)),
                    format!("前回のスキャンから {} 増えました。", number(growth)),
                );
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
                    Some(i18n::pick(
                        format!(
                            "Scheduled time ({:02}:{:02}) has been reached.",
                            rule.schedule_hour.unwrap_or(0),
                            rule.schedule_minute.unwrap_or(0)
                        ),
                        format!(
                            "已到预定时间（{:02}:{:02}）。",
                            rule.schedule_hour.unwrap_or(0),
                            rule.schedule_minute.unwrap_or(0)
                        ),
                        format!(
                            "予定時刻（{:02}:{:02}）になりました。",
                            rule.schedule_hour.unwrap_or(0),
                            rule.schedule_minute.unwrap_or(0)
                        ),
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
                    Some(i18n::pick(
                        format!("{} minutes have passed; scheduled time reached.", interval),
                        format!("已到每 {} 分钟的预定时间。", interval),
                        format!("{} 分ごとの予定時刻になりました。", interval),
                    ))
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
