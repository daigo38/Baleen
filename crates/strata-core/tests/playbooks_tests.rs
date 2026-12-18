mod common;

use common::TempCase;
use strata_core::platform::WalkStats;
use strata_core::playbooks::{enrich_or_add_playbooks, playbooks, strategic_advice};
use strata_core::*;

const T: i64 = 1_800_000_000;

fn item(
    case: &TempCase,
    tag: &str,
    owner: &str,
    kind: Kind,
    bytes: u64,
    cleanup: Option<Cleanup>,
) -> StorageItem {
    let path = case.path(tag);
    let stats = WalkStats {
        bytes,
        logical: bytes,
        files: 1,
        accessed: T - 3600,
        modified: T - 3600,
        day_mask: 1,
        ..WalkStats::default()
    };
    let bucket = Bucket {
        owner: owner.to_string(),
        folder: case.folder.to_string_lossy().into_owned(),
        kind,
        path: path.to_string_lossy().into_owned(),
        name: tag.to_string(),
        device: 1,
        cleanup,
        partial: false,
        identity: FileIdentity::from_path(&case.folder.to_string_lossy()),
        source: None,
        ..Bucket::default()
    };
    StorageItem::from_bucket(&bucket, &stats, None)
}

fn row(
    owner: &str,
    memory: u64,
    cpu: Option<f64>,
    terminable: bool,
    adjustable: bool,
) -> RuntimeRow {
    RuntimeRow {
        pid: 100,
        parent: 2,
        start: 123,
        name: "Worker".to_string(),
        owner: owner.to_string(),
        role: "アプリ本体".to_string(),
        memory,
        cpu,
        app_path: None,
        project_name: None,
        adjustable,
        terminable,
        limited: false,
        classification: None,
    }
}

fn live_sample(total: u64, free: u64, rows: Vec<RuntimeRow>, pressure: Pressure) -> LiveSample {
    LiveSample {
        at: T,
        physical: 24 * GIB,
        used: 14 * GIB,
        wired: 3 * GIB,
        compressed: 4 * GIB,
        swap: 0,
        swap_out: 0,
        pressure,
        free,
        total,
        cpu: Some(10.0),
        cores: vec![10.0],
        rows,
        skipped: 0,
    }
}

fn make(
    items: &[StorageItem],
    live: Option<&LiveSample>,
    volumes: &[Volume],
) -> Vec<Advice> {
    Advice::make_with_volumes(
        items,
        live,
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
        volumes,
    )
}

#[test]
fn embedded_playbooks_parse_and_include_expected_entries() {
    let list = playbooks();
    assert_eq!(list.len(), 23);
    let mut ids = std::collections::HashSet::new();
    for playbook in list {
        assert!(!playbook.id.is_empty());
        assert!(ids.insert(playbook.id.clone()), "duplicate {}", playbook.id);
        assert!(
            ["storage", "memory", "cpu"].contains(&playbook.metric.as_str()),
            "unexpected metric {}",
            playbook.metric
        );
        assert!(!playbook.title.is_empty());
        assert!(!playbook.reason.is_empty());
        assert!(!playbook.next.is_empty());
        assert_ne!(playbook.min_bytes, Some(0));
        assert_ne!(playbook.min_memory_bytes, Some(0));
        assert!(playbook.min_bytes.is_some() || playbook.min_memory_bytes.is_some());
        if let Some(url) = &playbook.source_url {
            assert!(url.starts_with("https://"), "non-https source {url}");
            assert!(playbook.source_label.is_some());
        }
        assert!(!playbook.owners.is_empty() || !playbook.kinds.is_empty());
    }
    let simslim = list
        .iter()
        .find(|playbook| playbook.id == "playbook-simslim")
        .expect("simslim playbook");
    for text in [&simslim.reason, &simslim.next] {
        assert!(!text.contains("xcrun"));
        assert!(!text.contains("brew install"));
        assert!(!text.contains("simslim on"));
    }
    assert_eq!(
        simslim.command.as_deref(),
        Some("brew install mobai-app/tap/simslim && simslim on <udid>")
    );
    for expected in [
        "playbook-simslim",
        "playbook-docker-lightweight",
        "playbook-chrome-memory",
        "playbook-ai-models-offload",
        "playbook-electron-pwa",
        "playbook-homebrew-cleanup",
        "playbook-mise-prune",
        "playbook-xcode-storage",
        "playbook-vscode-cursor-memory",
        "playbook-vscode-cursor-storage",
        "playbook-android-gradle",
        "playbook-spotify-background",
        "playbook-figma-cache",
        "playbook-adobe-cc",
        "playbook-jetbrains-memory",
        "playbook-teams-zoom",
        "playbook-rust-cargo-sweep",
        "playbook-safari-memory",
    ] {
        assert!(ids.contains(expected), "missing playbook {expected}");
    }
}

#[test]
fn editor_playbooks_do_not_match_xcode_opencode_or_t3_code() {
    let case = TempCase::new();
    let opencode = item(&case, "opencode-cache", "OpenCode", Kind::CACHES, 3 * GIB, None);
    let t3 = item(&case, "t3-code-cache", "T3 Code", Kind::CACHES, 3 * GIB, None);
    let mut storage = Vec::new();
    enrich_or_add_playbooks(&mut storage, &[opencode, t3], None);
    assert!(
        storage.is_empty(),
        "unrelated owners should not match editor storage playbooks: {storage:?}"
    );

    let xcode = item(&case, "xcode-derived", "Xcode", Kind::BUILDS, 6 * GIB, None);
    let mut xcode_storage = Vec::new();
    enrich_or_add_playbooks(&mut xcode_storage, &[xcode], None);
    let xcode_card = xcode_storage
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("playbook"))
        .expect("xcode storage playbook");
    assert_eq!(xcode_card.id, "playbook-xcode-storage");
    assert_eq!(
        xcode_card.source_url.as_deref(),
        Some("https://github.com/vashpan/xcode-dev-cleaner")
    );
    assert!(xcode_storage
        .iter()
        .all(|entry| !entry
            .source_url
            .as_deref()
            .unwrap_or_default()
            .contains("code.visualstudio.com")));

    let live = live_sample(
        500 * GIB,
        300 * GIB,
        vec![
            row("Xcode", 3 * GIB, Some(0.0), true, false),
            row("OpenCode", 3 * GIB, Some(0.0), true, false),
            row("T3 Code", 3 * GIB, Some(0.0), true, false),
        ],
        Pressure::Normal,
    );
    let mut memory = Vec::new();
    enrich_or_add_playbooks(&mut memory, &[], Some(&live));
    assert!(
        memory.is_empty(),
        "unrelated owners should not match editor memory playbooks: {memory:?}"
    );
}

#[test]
fn new_community_playbooks_match_their_owners_and_commands() {
    let case = TempCase::new();
    let storage_cases = [
        ("Xcode", 6 * GIB, "playbook-xcode-storage", "xcode-dev-cleaner"),
        (
            "Cursor",
            3 * GIB,
            "playbook-vscode-cursor-storage",
            "code.visualstudio.com",
        ),
        (
            "Android Studio",
            4 * GIB,
            "playbook-android-gradle",
            "gradle.org",
        ),
        ("Figma", 3 * GIB, "playbook-figma-cache", "figma.com"),
        (
            "Cargo",
            5 * GIB,
            "playbook-rust-cargo-sweep",
            "cargo-sweep",
        ),
    ];
    for (owner, bytes, expected_id, source_part) in storage_cases {
        let storage_item = item(
            &case,
            &format!("storage-{}", expected_id),
            owner,
            Kind::CACHES,
            bytes,
            None,
        );
        let mut advice = Vec::new();
        enrich_or_add_playbooks(&mut advice, &[storage_item], None);
        let card = advice
            .iter()
            .find(|entry| entry.signal.as_deref() == Some("playbook"))
            .unwrap_or_else(|| panic!("{owner} should match {expected_id}"));
        assert_eq!(card.id, expected_id, "owner {owner}");
        assert!(
            card.source_url
                .as_deref()
                .unwrap_or_default()
                .contains(source_part),
            "owner {owner} source {:?}",
            card.source_url
        );
        if expected_id == "playbook-xcode-storage" {
            let command = card.command.as_deref().unwrap_or_default();
            assert!(command.contains("DerivedData"));
            assert!(command.contains("xcrun simctl delete unavailable"));
        }
        if expected_id == "playbook-vscode-cursor-storage" {
            assert!(card
                .command
                .as_deref()
                .unwrap_or_default()
                .contains("CachedData"));
        }
        if expected_id == "playbook-android-gradle" {
            assert!(card
                .command
                .as_deref()
                .unwrap_or_default()
                .contains("build-cache-"));
        }
        if expected_id == "playbook-figma-cache" {
            assert!(card
                .command
                .as_deref()
                .unwrap_or_default()
                .contains("com.figma.Desktop"));
        }
        if expected_id == "playbook-rust-cargo-sweep" {
            assert!(card
                .command
                .as_deref()
                .unwrap_or_default()
                .contains("--dry-run"));
        }
    }

    let memory_cases = [
        ("Cursor", 3 * GIB, "playbook-vscode-cursor-memory"),
        ("Spotify", 1280 * MIB, "playbook-spotify-background"),
        ("Adobe Photoshop 2024", 2 * GIB, "playbook-adobe-cc"),
        ("IntelliJ IDEA", 3 * GIB, "playbook-jetbrains-memory"),
        ("Microsoft Teams", 1800 * MIB, "playbook-teams-zoom"),
        ("Safari", 5 * GIB, "playbook-safari-memory"),
    ];
    for (owner, memory, expected_id) in memory_cases {
        let live = live_sample(
            500 * GIB,
            300 * GIB,
            vec![row(owner, memory, Some(1.0), true, false)],
            Pressure::Normal,
        );
        let mut advice = Vec::new();
        enrich_or_add_playbooks(&mut advice, &[], Some(&live));
        let card = advice
            .iter()
            .find(|entry| {
                entry.signal.as_deref() == Some("playbook")
                    && entry.owner.as_deref() == Some(owner)
            })
            .unwrap_or_else(|| panic!("{owner} should match {expected_id}"));
        assert!(
            card.id.starts_with(expected_id),
            "owner {owner} matched {} instead of {expected_id}",
            card.id
        );
        assert!(card.owner.as_deref() == Some(owner));
        if expected_id == "playbook-spotify-background" {
            assert!(card
                .command
                .as_deref()
                .unwrap_or_default()
                .contains("Spotify/Storage"));
        }
        if expected_id == "playbook-teams-zoom" {
            assert!(card
                .command
                .as_deref()
                .unwrap_or_default()
                .contains("Microsoft/Teams"));
        }
    }
}

#[test]
fn strategic_advice_skips_offload_card_and_keeps_cloud_shared_store_and_comfortable_suppression() {
    let case = TempCase::new();
    let models = item(
        &case,
        "models",
        "Ollama",
        Kind::MODELS,
        10 * GIB,
        None,
    );
    let vm = item(
        &case,
        "vm",
        "Docker",
        Kind::VIRTUAL,
        6 * GIB,
        None,
    );
    let media = item(&case, "media", "Photos", Kind::MEDIA, 10 * GIB, None);
    let archive = item(&case, "archive", "Backups", Kind::ARCHIVES, 6 * GIB, None);
    let proj_a = item(
        &case,
        "proj-a",
        "proj-a",
        Kind::NODE,
        1536 * MIB,
        Some(Cleanup::Dependencies),
    );
    let proj_b = item(
        &case,
        "proj-b",
        "proj-b",
        Kind::NODE,
        1536 * MIB,
        Some(Cleanup::Dependencies),
    );
    let proj_c = item(
        &case,
        "proj-c",
        "proj-c",
        Kind::NPM,
        1536 * MIB,
        Some(Cleanup::Dependencies),
    );
    let items = vec![models, vm, media, archive, proj_a, proj_b, proj_c];
    let live = live_sample(500 * GIB, 40 * GIB, vec![], Pressure::Normal);
    let volumes = vec![Volume {
        name: "SSD".to_string(),
        root: "/Volumes/SSD".to_string(),
        total: 1000 * GIB,
        free: 500 * GIB,
        device: 2,
    }];

    let advice = strategic_advice(&items, Some(&live), &volumes);
    assert!(
        advice.iter().all(|entry| entry.id != "strategy-offload"),
        "strategy-offload should not be emitted: {advice:?}"
    );
    assert!(advice
        .iter()
        .all(|entry| entry.signal.as_deref() != Some("offload")));
    let cloud = advice
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("cloud-offload"))
        .expect("cloud advice");
    assert!(cloud.strategic);
    assert_eq!(
        cloud.title,
        format!(
            "消せないメディア・アーカイブ {} をクラウド退避・最適化する",
            number(16 * GIB)
        )
    );
    assert_eq!(cloud.bytes, Some(16 * GIB));
    let store = advice
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("shared-store"))
        .expect("shared store advice");
    assert!(store.strategic);
    assert_eq!(store.bytes, Some(4608 * MIB));

    let comfortable = live_sample(500 * GIB, 100 * GIB, vec![], Pressure::Normal);
    assert!(strategic_advice(&items, Some(&comfortable), &volumes).is_empty());

    let combined = make(&items, Some(&live), &volumes);
    assert!(combined.iter().all(|advice| advice.id != "strategy-offload"));
    assert!(combined
        .iter()
        .any(|advice| advice.signal.as_deref() == Some("playbook")
            && advice.owner.as_deref() == Some("Ollama")));
}

#[test]
fn strategic_cloud_offload_and_shared_pnpm_store_trigger_when_large() {
    let case = TempCase::new();
    let media = item(&case, "media", "Photos", Kind::MEDIA, 10 * GIB, None);
    let archive = item(&case, "archive", "Backups", Kind::ARCHIVES, 6 * GIB, None);
    let live = live_sample(500 * GIB, 30 * GIB, vec![], Pressure::Normal);
    let advice = strategic_advice(&[media, archive], Some(&live), &[]);
    let cloud = advice
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("cloud-offload"))
        .expect("cloud advice");
    assert!(cloud.strategic);
    assert_eq!(
        cloud.title,
        format!(
            "消せないメディア・アーカイブ {} をクラウド退避・最適化する",
            number(16 * GIB)
        )
    );
    assert!(cloud.next.contains("iCloud"));
    assert!(cloud.next.contains("ストレージを最適化"));
    assert_eq!(cloud.bytes, Some(16 * GIB));

    let a = item(
        &case,
        "proj-a",
        "proj-a",
        Kind::NODE,
        1536 * MIB,
        Some(Cleanup::Dependencies),
    );
    let b = item(
        &case,
        "proj-b",
        "proj-b",
        Kind::NODE,
        1536 * MIB,
        Some(Cleanup::Dependencies),
    );
    let c = item(
        &case,
        "proj-c",
        "proj-c",
        Kind::NPM,
        1536 * MIB,
        Some(Cleanup::Dependencies),
    );
    let total = 4608 * MIB;
    let shared = strategic_advice(&[a, b, c], Some(&live), &[]);
    let store = shared
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("shared-store"))
        .expect("shared store advice");
    assert!(store.strategic);
    assert_eq!(
        store.title,
        format!(
            "分散した依存パッケージ {}（3 プロジェクト）を pnpm 共有ストアで削減する",
            number(total)
        )
    );
    assert_eq!(
        store.command.as_deref(),
        Some("corepack enable && pnpm import")
    );
    assert_eq!(store.source_url.as_deref(), Some("https://pnpm.io/motivation"));
    assert_eq!(store.source_label.as_deref(), Some("pnpm"));
}

#[test]
fn simslim_playbook_enriches_simulators_and_adds_missing_simulator_memory_advice() {
    let case = TempCase::new();
    let first = item(
        &case,
        "sim-a",
        "Simulator",
        Kind::SIMULATORS,
        5 * GIB,
        None,
    );
    let second = item(
        &case,
        "sim-b",
        "Simulator",
        Kind::SIMULATORS,
        4 * GIB,
        None,
    );
    let advice = make(&[first, second], None, &[]);
    let simulators = advice
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("simulators"))
        .expect("simulator advice");
    assert!(simulators.title.contains("シミュレータ"));
    assert_eq!(
        simulators.command.as_deref(),
        Some("xcrun simctl delete unavailable && xcrun simctl runtime delete --notUsedSinceDays 7")
    );
    assert_eq!(
        simulators.source_url.as_deref(),
        Some("https://github.com/MobAI-App/simslim")
    );
    assert_eq!(simulators.source_label.as_deref(), Some("MobAI-App/simslim"));
    assert!(simulators
        .tradeoff
        .as_deref()
        .unwrap_or_default()
        .contains("Siri"));
    for text in [&simulators.reason, &simulators.next] {
        assert!(!text.contains("xcrun"));
        assert!(!text.contains("brew install"));
        assert!(!text.contains("simslim on"));
    }
    assert!(simulators.next.contains("simslim での軽量化"));
    assert!(advice
        .iter()
        .filter(|entry| entry.signal.as_deref() == Some("playbook"))
        .all(|entry| entry.plan() != PlanMetric::Storage));

    let live = live_sample(
        500 * GIB,
        40 * GIB,
        vec![row("Simulator", 3 * GIB, Some(0.0), true, false)],
        Pressure::Normal,
    );
    let memory = make(&[], Some(&live), &[]);
    let playbook: Vec<&Advice> = memory
        .iter()
        .filter(|entry| {
            entry.signal.as_deref() == Some("playbook")
                && entry.owner.as_deref() == Some("Simulator")
        })
        .collect();
    assert_eq!(playbook.len(), 1);
    assert_eq!(playbook[0].action, AdviceAction::Memory);
    assert!(playbook[0]
        .command
        .as_deref()
        .unwrap_or_default()
        .contains("simslim"));
    assert_eq!(
        playbook[0].source_url.as_deref(),
        Some("https://github.com/MobAI-App/simslim")
    );
    assert!(playbook[0]
        .tradeoff
        .as_deref()
        .unwrap_or_default()
        .contains("Siri"));
    for text in [&playbook[0].reason, &playbook[0].next] {
        assert!(!text.contains("xcrun"));
        assert!(!text.contains("brew install"));
        assert!(!text.contains("simslim on"));
    }
    assert!(playbook[0].next.contains("simslim"));
}

#[test]
fn apply_playbook_keeps_existing_advice_next_and_fills_only_empty_next() {
    let mut existing = vec![Advice::new(
        "simulators",
        AdviceAction::Inspect,
        "シミュレータを整理",
        "既存の理由",
        "既存の手順です。",
    )];
    existing[0].kind = Some(Kind::SIMULATORS.as_str().to_string());
    enrich_or_add_playbooks(&mut existing, &[], None);
    assert_eq!(existing[0].next, "既存の手順です。");
    assert_eq!(
        existing[0].command.as_deref(),
        Some("brew install mobai-app/tap/simslim && simslim on <udid>")
    );
    assert!(existing[0].tradeoff.is_some());
    assert_eq!(
        existing[0].source_url.as_deref(),
        Some("https://github.com/MobAI-App/simslim")
    );

    let mut empty = vec![Advice::new(
        "simulators",
        AdviceAction::Inspect,
        "シミュレータを整理",
        "既存の理由",
        "",
    )];
    empty[0].kind = Some(Kind::SIMULATORS.as_str().to_string());
    enrich_or_add_playbooks(&mut empty, &[], None);
    let simslim = playbooks()
        .iter()
        .find(|playbook| playbook.id == "playbook-simslim")
        .expect("simslim playbook");
    assert_eq!(empty[0].next, simslim.next);
}

#[test]
fn docker_and_ai_model_playbooks_emit_storage_and_memory_advice() {
    let case = TempCase::new();
    let live = live_sample(
        500 * GIB,
        40 * GIB,
        vec![row("Docker Desktop", 2560 * MIB, Some(2.0), false, true)],
        Pressure::Normal,
    );
    let docker_memory = make(&[], Some(&live), &[]);
    let docker: Vec<&Advice> = docker_memory
        .iter()
        .filter(|entry| entry.signal.as_deref() == Some("playbook"))
        .collect();
    assert_eq!(docker.len(), 1);
    assert_eq!(docker[0].action, AdviceAction::Memory);
    assert_eq!(docker[0].owner.as_deref(), Some("Docker Desktop"));
    assert_eq!(docker[0].command.as_deref(), Some("docker system prune"));
    assert_eq!(docker[0].source_label.as_deref(), Some("abiosoft/colima"));
    assert!(docker[0]
        .next
        .contains("OrbStack") || docker[0].next.contains("Colima"));
    assert!(docker[0]
        .tradeoff
        .as_deref()
        .unwrap_or_default()
        .contains("再作成"));

    let docker_cache = item(&case, "docker-cache", "Docker", Kind::CACHES, 12 * GIB, None);
    let docker_storage = make(&[docker_cache], None, &[]);
    let docker_playbook = docker_storage
        .iter()
        .find(|entry| entry.signal.as_deref() == Some("playbook"))
        .expect("docker storage playbook");
    assert_eq!(docker_playbook.action, AdviceAction::Inspect);
    assert_eq!(
        docker_playbook.command.as_deref(),
        Some("docker system prune")
    );

    let models = item(&case, "ollama-models", "Ollama", Kind::MODELS, 11 * GIB, None);
    let calm = live_sample(500 * GIB, 40 * GIB, vec![], Pressure::Normal);
    let model_advice = make(&[models], Some(&calm), &[]);
    let playbook: Vec<&Advice> = model_advice
        .iter()
        .filter(|entry| entry.signal.as_deref() == Some("playbook"))
        .collect();
    assert_eq!(playbook.len(), 1);
    assert_eq!(playbook[0].action, AdviceAction::Inspect);
    assert_eq!(playbook[0].owner.as_deref(), Some("Ollama"));
    assert_eq!(playbook[0].kind.as_deref(), Some(Kind::MODELS.as_str()));
    let command = playbook[0].command.as_deref().unwrap_or_default();
    assert!(command.contains("OLLAMA_MODELS"));
    assert!(command.contains("HF_HOME"));
    assert!(playbook[0]
        .tradeoff
        .as_deref()
        .unwrap_or_default()
        .contains("外付け SSD"));
    assert!(playbook[0]
        .source_url
        .as_deref()
        .unwrap_or_default()
        .contains("ollama"));
}

#[test]
fn chrome_pressure_advice_is_enriched_with_memory_saver_tips_without_duplicates() {
    let live = live_sample(
        500 * GIB,
        40 * GIB,
        vec![row("Google Chrome", 7 * GIB, Some(4.0), true, false)],
        Pressure::Warning,
    );
    let advice = make(&[], Some(&live), &[]);
    let pressure = advice
        .iter()
        .find(|entry| entry.owner.as_deref() == Some("Google Chrome"))
        .expect("chrome pressure advice");
    assert_eq!(pressure.action, AdviceAction::Memory);
    assert!(pressure
        .tradeoff
        .as_deref()
        .unwrap_or_default()
        .contains("休止"));
    assert_eq!(
        pressure.source_url.as_deref(),
        Some("https://support.google.com/chrome/answer/12929150")
    );
    assert_eq!(pressure.source_label.as_deref(), Some("Google Chrome ヘルプ"));
    assert!(pressure.next.contains("タスクマネージャー"));
    assert!(!pressure.next.contains("chrome://settings/performance"));
    assert!(!pressure.next.contains("Shift+Esc"));
    assert!(!advice.iter().any(|entry| {
        entry.signal.as_deref() == Some("playbook")
            && entry.owner.as_deref() == Some("Google Chrome")
    }));

    let calm = live_sample(
        500 * GIB,
        300 * GIB,
        vec![row("Google Chrome", 7 * GIB, Some(0.0), true, false)],
        Pressure::Normal,
    );
    let standalone = make(&[], Some(&calm), &[]);
    let card = standalone
        .iter()
        .find(|entry| {
            entry.signal.as_deref() == Some("playbook")
                && entry.owner.as_deref() == Some("Google Chrome")
        })
        .expect("standalone chrome playbook");
    assert!(card.next.contains("chrome://settings/performance"));
    assert!(card.next.contains("Shift+Esc"));
}
