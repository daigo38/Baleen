use crate::analysis::{Advice, AdviceAction, PlanMetric};
use crate::i18n::{self, Locale};
use crate::live::LiveSample;
use crate::local::{key, number, GIB};
use crate::storage::{kind_display, Cleanup, Kind, StorageItem, Volume};
use ahash::AHashSet;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybookText {
    pub title: String,
    pub reason: String,
    pub next: String,
    #[serde(default)]
    pub tradeoff: Option<String>,
    #[serde(default)]
    pub source_label: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playbook {
    pub id: String,
    pub metric: String,
    #[serde(default)]
    pub owners: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub min_bytes: Option<u64>,
    #[serde(default)]
    pub min_memory_bytes: Option<u64>,
    pub title: String,
    pub reason: String,
    pub next: String,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub tradeoff: Option<String>,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub source_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub en: Option<PlaybookText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zh: Option<PlaybookText>,
}

fn localized(playbook: &Playbook, loc: Locale) -> Playbook {
    if loc == Locale::Ja {
        return playbook.clone();
    }
    let mut output = playbook.clone();
    let text = match loc {
        Locale::En => playbook.en.as_ref(),
        Locale::Zh => playbook.zh.as_ref(),
        Locale::Ja => None,
    };
    if let Some(text) = text {
        output.title = text.title.clone();
        output.reason = text.reason.clone();
        output.next = text.next.clone();
        if text.tradeoff.is_some() {
            output.tradeoff = text.tradeoff.clone();
        }
        if text.source_label.is_some() {
            output.source_label = text.source_label.clone();
        }
    }
    output
}

static RAW_PLAYBOOKS: OnceLock<Vec<Playbook>> = OnceLock::new();
static PLAYBOOKS_JA: OnceLock<Vec<Playbook>> = OnceLock::new();
static PLAYBOOKS_EN: OnceLock<Vec<Playbook>> = OnceLock::new();
static PLAYBOOKS_ZH: OnceLock<Vec<Playbook>> = OnceLock::new();

fn raw_playbooks() -> &'static [Playbook] {
    RAW_PLAYBOOKS.get_or_init(|| {
        serde_json::from_str(include_str!("playbooks.json")).expect("embedded playbooks.json is valid")
    })
}

pub fn playbooks() -> &'static [Playbook] {
    match i18n::locale() {
        Locale::Ja => PLAYBOOKS_JA.get_or_init(|| raw_playbooks().to_vec()),
        Locale::En => PLAYBOOKS_EN.get_or_init(|| {
            raw_playbooks()
                .iter()
                .map(|entry| localized(entry, Locale::En))
                .collect()
        }),
        Locale::Zh => PLAYBOOKS_ZH.get_or_init(|| {
            raw_playbooks()
                .iter()
                .map(|entry| localized(entry, Locale::Zh))
                .collect()
        }),
    }
}

fn constrained(live: &LiveSample) -> bool {
    live.total > 0 && (live.free <= live.total * 15 / 100 || live.free <= 50 * GIB)
}

fn free_percent(live: &LiveSample) -> f64 {
    if live.total == 0 {
        0.0
    } else {
        live.free as f64 * 100.0 / live.total as f64
    }
}

fn is_archive_kind(kind: &Kind) -> bool {
    [
        Kind::MEDIA,
        Kind::ARCHIVES,
        Kind::DOCUMENTS,
        Kind::BACKUPS,
    ]
    .iter()
    .any(|candidate| candidate == kind)
}

fn breakdown(entries: &[(String, u64)]) -> String {
    let mut sorted: Vec<(String, u64)> = entries.to_vec();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut seen: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for (label, bytes) in sorted {
        if bytes == 0 || seen.contains(&label) {
            continue;
        }
        seen.push(label.clone());
        parts.push(format!("{} {}", label, number(bytes)));
        if parts.len() == 3 {
            break;
        }
    }
    parts.join(i18n::pick(", ", "、", "、"))
}

/// Macro/structural recommendations that are bigger than a single folder cleanup.
pub fn strategic_advice(items: &[StorageItem], live: Option<&LiveSample>, _volumes: &[Volume]) -> Vec<Advice> {
    let Some(live) = live else {
        return Vec::new();
    };
    if !constrained(live) {
        return Vec::new();
    }
    let mut output: Vec<Advice> = Vec::new();
    let percent = free_percent(live);

    let loc = i18n::locale();
    let archive: Vec<&StorageItem> = items.iter().filter(|item| is_archive_kind(&item.kind)).collect();
    let archive_total: u64 = archive.iter().map(|item| item.bytes).sum();
    if archive_total >= 15 * GIB {
        let mut by_kind: Vec<(String, u64)> = Vec::new();
        for item in &archive {
            let label = kind_display(item.kind.as_str(), loc);
            if let Some(entry) = by_kind.iter_mut().find(|entry| entry.0 == label) {
                entry.1 += item.bytes;
            } else {
                by_kind.push((label, item.bytes));
            }
        }
        let detail = breakdown(&by_kind);
        let mut advice = Advice::new(
            "strategy-cloud",
            AdviceAction::Inspect,
            i18n::pick(
                format!(
                    "Offload or optimize {} of media and archives to the cloud",
                    number(archive_total)
                ),
                format!("将 {} 不可删除的媒体和归档迁移到云端或进行优化", number(archive_total)),
                format!(
                    "消せないメディア・アーカイブ {} をクラウド退避・最適化する",
                    number(archive_total)
                ),
            ),
            i18n::pick(
                format!(
                    "Internal disk has {} free ({:.1}%), with {} of data that cannot simply be deleted ({}).",
                    number(live.free),
                    percent,
                    number(archive_total),
                    detail
                ),
                format!(
                    "内置磁盘剩余 {}（{:.1}%），有 {} 不可直接删除的数据（{}）。",
                    number(live.free),
                    percent,
                    number(archive_total),
                    detail
                ),
                format!(
                    "内蔵ディスクの空きは {}（{:.1}%）、消せないデータが {} あります（{}）。",
                    number(live.free),
                    percent,
                    number(archive_total),
                    detail
                ),
            ),
            i18n::pick(
                "Enable Optimize Mac Storage in iCloud or offload them to the cloud.",
                "请启用 iCloud 的“优化 Mac 储存空间”，或将数据迁移到云端。",
                "iCloud の「Mac のストレージを最適化」を有効にするか、クラウドへ退避してください。",
            ),
        );
        advice.item_ids = archive.iter().map(|item| item.id.clone()).collect();
        advice.bytes = Some(archive_total);
        advice.signal = Some("cloud-offload".to_string());
        advice.confidence = Some("中".to_string());
        advice.strategic = true;
        output.push(advice);
    }

    let dependencies: Vec<&StorageItem> = items
        .iter()
        .filter(|item| {
            item.cleanup == Some(Cleanup::Dependencies)
                && (item.kind == Kind::NODE || item.kind == Kind::NPM || item.kind == Kind::YARN)
        })
        .collect();
    let dependency_total: u64 = dependencies.iter().map(|item| item.bytes).sum();
    let owners: AHashSet<String> = dependencies
        .iter()
        .map(|item| item.owner.to_lowercase())
        .collect();
    if owners.len() >= 3 && dependency_total >= 3 * GIB {
        let mut advice = Advice::new(
            "strategy-shared-store",
            AdviceAction::Inspect,
            i18n::pick(
                format!(
                    "Reduce duplicated dependency packages {} across {} projects with the pnpm shared store",
                    number(dependency_total),
                    owners.len()
                ),
                format!(
                    "用 pnpm 共享存储减少分散在 {} 个项目中的依赖包 {}",
                    owners.len(),
                    number(dependency_total)
                ),
                format!(
                    "分散した依存パッケージ {}（{} プロジェクト）を pnpm 共有ストアで削減する",
                    number(dependency_total),
                    owners.len()
                ),
            ),
            i18n::pick(
                format!(
                    "node_modules in {} projects total {}, with the same packages duplicated.",
                    owners.len(),
                    number(dependency_total)
                ),
                format!(
                    "{} 个项目的 node_modules 等合计占用 {}，相同软件包存在重复。",
                    owners.len(),
                    number(dependency_total)
                ),
                format!(
                    "{} プロジェクトの node_modules などが合計 {} を占め、同じパッケージが重複しています。",
                    owners.len(),
                    number(dependency_total)
                ),
            ),
            i18n::pick(
                "Import existing lockfiles and switch to the pnpm shared store.",
                "导入现有的 lockfile，并切换到 pnpm 共享存储。",
                "既存の lockfile を取り込み、pnpm の共有ストアに切り替えます。",
            ),
        );
        advice.item_ids = dependencies.iter().map(|item| item.id.clone()).collect();
        advice.bytes = Some(dependency_total);
        advice.signal = Some("shared-store".to_string());
        advice.confidence = Some("中".to_string());
        advice.command = Some("corepack enable && pnpm import".to_string());
        advice.tradeoff = Some(
            i18n::pick(
                "Migration requires adjusting lockfiles or installation steps.",
                "迁移时需要调整 lockfile 或安装步骤。",
                "移行には lockfile やインストール手順の調整が必要です。",
            )
            .to_string(),
        );
        advice.source_url = Some("https://pnpm.io/motivation".to_string());
        advice.source_label = Some("pnpm".to_string());
        advice.strategic = true;
        output.push(advice);
    }

    output
}

fn contains_owner_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack.match_indices(needle).any(|(start, _)| {
        let before = haystack[..start].chars().next_back();
        let after = haystack[start + needle.len()..].chars().next();
        !before.map(|c| c.is_alphanumeric()).unwrap_or(false)
            && !after.map(|c| c.is_alphanumeric()).unwrap_or(false)
    })
}

fn owner_matches(owner: &str, patterns: &[String]) -> bool {
    let lower = owner.to_lowercase();
    patterns.iter().any(|pattern| {
        let pattern = pattern.to_lowercase();
        if pattern.is_empty() {
            return false;
        }
        lower == pattern || contains_owner_token(&lower, &pattern)
    })
}

fn kind_matches(kind: &str, kinds: &[String]) -> bool {
    let lower = kind.to_lowercase();
    kinds.iter().any(|candidate| candidate.to_lowercase() == lower)
}

fn item_matches_playbook(item: &StorageItem, playbook: &Playbook) -> bool {
    owner_matches(&item.owner, &playbook.owners) || kind_matches(item.kind.as_str(), &playbook.kinds)
}

struct PlaybookMatch<'a> {
    playbook: &'a Playbook,
    items: Vec<&'a StorageItem>,
    total: u64,
}

fn plan_compatible(advice: &Advice, playbook: &Playbook) -> bool {
    match playbook.metric.as_str() {
        "storage" => advice.plan() == PlanMetric::Storage,
        "memory" => advice.plan() == PlanMetric::Memory,
        "cpu" => advice.plan() == PlanMetric::Cpu,
        _ => false,
    }
}

fn advice_matches(advice: &Advice, matched: &PlaybookMatch) -> bool {
    if advice.strategic {
        return false;
    }
    if let Some(owner) = &advice.owner {
        if owner_matches(owner, &matched.playbook.owners) {
            return true;
        }
    }
    if let Some(kind) = &advice.kind {
        if kind_matches(kind, &matched.playbook.kinds) {
            return true;
        }
    }
    false
}

fn apply_metadata(advice: &mut Advice, playbook: &Playbook) {
    if advice.command.is_none() && playbook.command.is_some() {
        advice.command = playbook.command.clone();
    }
    if advice.tradeoff.is_none() && playbook.tradeoff.is_some() {
        advice.tradeoff = playbook.tradeoff.clone();
    }
    if advice.source_url.is_none() && playbook.source_url.is_some() {
        advice.source_url = playbook.source_url.clone();
    }
    if advice.source_label.is_none() && playbook.source_label.is_some() {
        advice.source_label = playbook.source_label.clone();
    }
}

fn apply_playbook(advice: &mut Advice, playbook: &Playbook) {
    apply_metadata(advice, playbook);
    if advice.next.is_empty() && !playbook.next.is_empty() {
        advice.next = playbook.next.clone();
    }
}

fn action_for_metric(metric: &str, from_memory: bool) -> AdviceAction {
    if from_memory || metric == "memory" {
        AdviceAction::Memory
    } else if metric == "cpu" {
        AdviceAction::Cpu
    } else {
        AdviceAction::Inspect
    }
}

/// Enrich matching advice with verified recipes and emit high-impact playbook cards
/// when no advice covers that owner or metric yet.
pub fn enrich_or_add_playbooks(advice: &mut Vec<Advice>, items: &[StorageItem], live: Option<&LiveSample>) {
    let playbooks = playbooks();
    let matches: Vec<PlaybookMatch> = playbooks
        .iter()
        .map(|playbook| {
            let matched: Vec<&StorageItem> = items
                .iter()
                .filter(|item| item_matches_playbook(item, playbook))
                .collect();
            let total = matched.iter().map(|item| item.bytes).sum();
            PlaybookMatch {
                playbook,
                items: matched,
                total,
            }
        })
        .collect();

    for advice in advice.iter_mut() {
        for matched in &matches {
            if !plan_compatible(advice, matched.playbook) {
                continue;
            }
            if !advice_matches(advice, matched) {
                continue;
            }
            apply_playbook(advice, matched.playbook);
        }
    }

    let memory_by_owner: Vec<(String, u64)> = live
        .map(|sample| {
            let mut list: Vec<(String, u64)> = sample.group_memory().into_iter().collect();
            list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            list
        })
        .unwrap_or_default();
    let mut emitted: AHashSet<String> = AHashSet::new();

    for matched in &matches {
        let playbook = matched.playbook;
        if let Some(min) = playbook.min_bytes {
            if matched.total >= min && !matched.items.is_empty() {
                let covered = advice
                    .iter()
                    .any(|entry| entry.plan() == PlanMetric::Storage && advice_matches(entry, matched));
                if !covered {
                    let first_owner = matched.items.first().map(|item| item.owner.clone());
                    let same_owner = first_owner
                        .as_ref()
                        .map(|owner| matched.items.iter().all(|item| &item.owner == owner))
                        .unwrap_or(false);
                    let owner = if same_owner { first_owner } else { None };
                    let kind = playbook
                        .kinds
                        .first()
                        .cloned()
                        .or_else(|| matched.items.first().map(|item| item.kind.as_str().to_string()));
                    let dedupe = format!(
                        "storage:{}",
                        owner
                            .clone()
                            .or_else(|| kind.clone())
                            .unwrap_or_else(|| playbook.id.clone())
                    );
                    if !emitted.insert(dedupe) {
                        continue;
                    }
                    let mut entry = Advice::new(
                        playbook.id.clone(),
                        action_for_metric(&playbook.metric, false),
                        playbook.title.clone(),
                        i18n::pick(
                            format!("Total {}. {}", number(matched.total), playbook.reason),
                            format!("合计 {}。{}", number(matched.total), playbook.reason),
                            format!("合計 {}。{}", number(matched.total), playbook.reason),
                        ),
                        playbook.next.clone(),
                    );
                    entry.owner = owner;
                    entry.kind = kind;
                    entry.item_ids = matched.items.iter().map(|item| item.id.clone()).collect();
                    entry.bytes = Some(matched.total);
                    entry.signal = Some("playbook".to_string());
                    entry.confidence = Some("中".to_string());
                    apply_metadata(&mut entry, playbook);
                    advice.push(entry);
                }
            }
        }
        if let Some(min) = playbook.min_memory_bytes {
            if playbook.owners.is_empty() {
                continue;
            }
            for (owner, memory) in &memory_by_owner {
                if *memory < min || !owner_matches(owner, &playbook.owners) {
                    continue;
                }
                let covered = advice.iter().any(|entry| {
                    entry.plan() == PlanMetric::Memory
                        && entry
                            .owner
                            .as_deref()
                            .map(|value| value.eq_ignore_ascii_case(owner))
                            .unwrap_or(false)
                });
                if covered {
                    continue;
                }
                let dedupe = format!("memory:{}", owner.to_lowercase());
                if !emitted.insert(dedupe) {
                    continue;
                }
                let mut entry = Advice::new(
                    format!("{}-{}", playbook.id, key(owner)),
                    action_for_metric(&playbook.metric, true),
                    playbook.title.clone(),
                    i18n::pick(
                        format!(
                            "{} is using {}. {}",
                            owner,
                            number(*memory),
                            playbook.reason
                        ),
                        format!(
                            "{} 正在使用 {}。{}",
                            owner,
                            number(*memory),
                            playbook.reason
                        ),
                        format!(
                            "{} が {} を使用中。{}",
                            owner,
                            number(*memory),
                            playbook.reason
                        ),
                    ),
                    playbook.next.clone(),
                );
                entry.owner = Some(owner.clone());
                entry.bytes = Some(*memory);
                entry.signal = Some("playbook".to_string());
                entry.confidence = Some("中".to_string());
                apply_metadata(&mut entry, playbook);
                advice.push(entry);
            }
        }
    }
}
