use crate::analysis::{
    Advice, AdviceAction, PlanMetric, RuleAction, RuleTrigger, SuggestedRule,
};
use crate::live::LiveSample;
use crate::local::{key, number, GIB};
use crate::storage::{Cleanup, Kind, StorageItem, Volume};
use ahash::AHashSet;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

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
}

static PLAYBOOKS: OnceLock<Vec<Playbook>> = OnceLock::new();

pub fn playbooks() -> &'static [Playbook] {
    PLAYBOOKS.get_or_init(|| {
        serde_json::from_str(include_str!("playbooks.json")).expect("embedded playbooks.json is valid")
    })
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

fn is_portable_kind(kind: &Kind) -> bool {
    [
        Kind::MODELS,
        Kind::SIMULATORS,
        Kind::VIRTUAL,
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

fn portable_label(kind: &Kind) -> &'static str {
    if *kind == Kind::MODELS {
        "AIモデル"
    } else if *kind == Kind::SIMULATORS {
        "シミュレータ"
    } else if *kind == Kind::VIRTUAL {
        "仮想マシン"
    } else if *kind == Kind::PNPM || *kind == Kind::NPM || *kind == Kind::YARN || *kind == Kind::BUN {
        "パッケージキャッシュ"
    } else if *kind == Kind::PYTHON || *kind == Kind::PACKAGES {
        "パッケージ"
    } else if *kind == Kind::TOOLS {
        "開発ツール"
    } else {
        "その他"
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
    parts.join("、")
}

/// Macro/structural recommendations that are bigger than a single folder cleanup.
pub fn strategic_advice(items: &[StorageItem], live: Option<&LiveSample>, volumes: &[Volume]) -> Vec<Advice> {
    let Some(live) = live else {
        return Vec::new();
    };
    if !constrained(live) {
        return Vec::new();
    }
    let mut output: Vec<Advice> = Vec::new();
    let percent = free_percent(live);

    let portable: Vec<&StorageItem> = items.iter().filter(|item| is_portable_kind(&item.kind)).collect();
    let portable_total: u64 = portable.iter().map(|item| item.bytes).sum();
    if portable_total >= 15 * GIB {
        let mut by_kind: Vec<(String, u64)> = Vec::new();
        for item in &portable {
            let label = portable_label(&item.kind).to_string();
            if let Some(entry) = by_kind.iter_mut().find(|entry| entry.0 == label) {
                entry.1 += item.bytes;
            } else {
                by_kind.push((label, item.bytes));
            }
        }
        let detail = breakdown(&by_kind);
        let external = volumes.iter().find(|volume| volume.root != "/");
        let (title, reason, next) = match external {
            Some(volume) => {
                let name = if volume.name.is_empty() {
                    volume.root.clone()
                } else {
                    volume.name.clone()
                };
                (
                    format!(
                        "外付け SSD（{}）へ移動しやすいデータ {} を逃がす",
                        name,
                        number(portable_total)
                    ),
                    format!(
                        "内蔵ディスクの空きは {}（{:.1}%）。外付けボリューム「{}」が接続されているので、ポータブルなデータ {} を移せます。内訳は {} です。",
                        number(live.free),
                        percent,
                        name,
                        number(portable_total),
                        detail
                    ),
                    "外付け SSD に保存先を作り、OLLAMA_MODELS や HF_HOME、Docker/Colima のディスク、シミュレータの保存先を順に移します。".to_string(),
                )
            }
            None => (
                format!(
                    "外付け SSD やクラウドへ移動できるデータ {} を逃がす",
                    number(portable_total)
                ),
                format!(
                    "内蔵ディスクの空きは {}（{:.1}%）。外付け SSD やクラウドへ移しやすいデータが {} あります。内訳は {} です。",
                    number(live.free),
                    percent,
                    number(portable_total),
                    detail
                ),
                "外付け SSD を接続して保存先を移すか、クラウドへの退避を検討してください。まずはモデル・シミュレータ・仮想マシンの保存先から移せます。".to_string(),
            ),
        };
        let mut advice = Advice::new("strategy-offload", AdviceAction::Inspect, title, reason, next);
        advice.item_ids = portable.iter().map(|item| item.id.clone()).collect();
        advice.bytes = Some(portable_total);
        advice.signal = Some("offload".to_string());
        advice.confidence = Some("中".to_string());
        advice.strategic = true;
        advice.suggested_rule = Some(SuggestedRule {
            trigger: RuleTrigger::Free,
            target: String::new(),
            owner: None,
            action: RuleAction::Notify,
            label: "空き容量の低下を監視".to_string(),
            threshold: Some(30.0),
            window_minutes: None,
            action_min_age_days: None,
        });
        output.push(advice);
    }

    let archive: Vec<&StorageItem> = items.iter().filter(|item| is_archive_kind(&item.kind)).collect();
    let archive_total: u64 = archive.iter().map(|item| item.bytes).sum();
    if archive_total >= 15 * GIB {
        let mut by_kind: Vec<(String, u64)> = Vec::new();
        for item in &archive {
            let label = item.kind.as_str().to_string();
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
            format!(
                "消せないメディア・アーカイブ {} をクラウド退避・最適化する",
                number(archive_total)
            ),
            format!(
                "内蔵ディスクの空きは {}（{:.1}%）。消せないデータが {} あり、内訳は {} です。",
                number(live.free),
                percent,
                number(archive_total),
                detail
            ),
            "iCloud の「Mac のストレージを最適化」を有効にするか、クラウドストレージへアーカイブし、ローカルには必要なものだけを残します。",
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
            format!(
                "分散した依存パッケージ {}（{} プロジェクト）を pnpm 共有ストアで削減する",
                number(dependency_total),
                owners.len()
            ),
            format!(
                "{} プロジェクトの node_modules などが合計 {} を占めています。同じパッケージを何度も保存しているため、pnpm のコンテンツアドレス型共有ストアにまとめると重複を減らせます。",
                owners.len(),
                number(dependency_total)
            ),
            "corepack enable のあと pnpm import で既存の lockfile を取り込み、pnpm install に切り替えます。",
        );
        advice.item_ids = dependencies.iter().map(|item| item.id.clone()).collect();
        advice.bytes = Some(dependency_total);
        advice.signal = Some("shared-store".to_string());
        advice.confidence = Some("中".to_string());
        advice.command = Some("corepack enable && pnpm import".to_string());
        advice.tradeoff = Some("pnpm へ移行すると、lockfile やインストール手順の調整が必要です。".to_string());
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
    let already_linked =
        playbook.source_url.is_some() && advice.source_url == playbook.source_url;
    apply_metadata(advice, playbook);
    if !already_linked && !playbook.next.is_empty() && !advice.next.contains(&playbook.next) {
        if !advice.next.is_empty() {
            advice.next.push(' ');
        }
        advice.next.push_str(&playbook.next);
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
                        format!("対象のデータは合計 {} です。{}", number(matched.total), playbook.reason),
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
                    format!(
                        "{} が現在 {} を使用しています。{}",
                        owner,
                        number(*memory),
                        playbook.reason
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
