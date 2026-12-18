mod common;

use common::TempCase;
use baleen_core::platform::WalkStats;
use baleen_core::*;

const T: i64 = 1_800_000_000;

fn app_source(bundle: &str) -> Classification {
    Classification::resource(
        Entity::Application,
        bundle,
        &format!("アプリの識別子 {bundle}"),
        Confidence::High,
    )
}

#[allow(clippy::too_many_arguments)]
fn item(
    case: &TempCase,
    owner: &str,
    kind: Kind,
    bytes: u64,
    path: Option<String>,
    name: Option<String>,
    cleanup: Option<Cleanup>,
    source: Option<Classification>,
    accessed: Option<i64>,
    modified: Option<i64>,
    last_use: Option<i64>,
    partial: bool,
    errors: u32,
    idle30: u64,
) -> StorageItem {
    let kind_label = kind.as_str().to_string();
    let target = path.unwrap_or_else(|| {
        case.path(&format!("{owner}-{}", kind_label))
            .to_string_lossy()
            .into_owned()
    });
    let label = name.unwrap_or(kind_label);
    let stats = WalkStats {
        bytes,
        logical: bytes,
        files: 1,
        accessed: accessed.unwrap_or(T - 40 * 86400),
        modified: modified.unwrap_or(T - 40 * 86400),
        day_mask: 1,
        errors,
        idle_30: idle30,
        ..WalkStats::default()
    };
    let bucket = Bucket {
        owner: owner.to_string(),
        folder: case.folder.to_string_lossy().into_owned(),
        kind,
        path: target,
        name: label,
        device: 1,
        cleanup,
        partial,
        identity: FileIdentity::from_path(&case.folder.to_string_lossy()),
        source,
        ..Bucket::default()
    };
    let mut value = StorageItem::from_bucket(&bucket, &stats, None);
    value.last_use = last_use;
    value
}

fn default_item(
    case: &TempCase,
    owner: &str,
    kind: Kind,
    bytes: u64,
    cleanup: Option<Cleanup>,
    source: Option<Classification>,
) -> StorageItem {
    item(
        case,
        owner,
        kind,
        bytes,
        None,
        None,
        cleanup,
        source,
        None,
        None,
        None,
        false,
        0,
        0,
    )
}

fn row(
    owner: &str,
    memory: u64,
    cpu: Option<f64>,
    terminable: bool,
    adjustable: bool,
    classification: Option<Classification>,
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
        classification,
    }
}

fn live(at: i64, rows: Vec<RuntimeRow>, pressure: Pressure, free: u64) -> LiveSample {
    LiveSample {
        at,
        physical: 24 * GIB,
        used: 14 * GIB,
        wired: 3 * GIB,
        compressed: 4 * GIB,
        swap: 0,
        swap_out: 0,
        pressure,
        free,
        total: 512 * GIB,
        cpu: Some(10.0),
        cores: vec![10.0],
        rows,
        skipped: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn make_full(
    items: &[StorageItem],
    live: Option<&LiveSample>,
    usage: &Usage,
    capacity: &CapacityHistory,
    samples: &[SamplePoint],
    events: &[Activity],
    evidence: Option<PressureEvidence>,
    previous_scan_at: Option<i64>,
    at: i64,
) -> Vec<Advice> {
    let ev = evidence.unwrap_or_else(|| evidence_for(&[], &[], at));
    Advice::make(
        items,
        live,
        usage,
        &Settings::default(),
        &ev,
        events,
        at,
        capacity,
        samples,
        previous_scan_at,
    )
}

fn make(items: &[StorageItem]) -> Vec<Advice> {
    make_full(
        items,
        None,
        &Usage::default(),
        &CapacityHistory::default(),
        &[],
        &[],
        None,
        None,
        T,
    )
}

fn sample_live(value: &LiveSample) -> SamplePoint {
    SamplePoint::from_live(value)
}

#[test]
fn capacity_history_keeps_one_row_per_owner_and_kind_per_day_and_prunes_old_days() {
    let case = TempCase::new();
    case.file("A/cache.bin", 2 * 1024 * 1024);
    let mut scan = case.scan();
    scan.at = T;
    let mut history = CapacityHistory::default();
    assert!(history.record(&scan));
    assert_eq!(history.days.len(), 1);
    assert_eq!(history.days[0].at, T);
    let cell = history.days[0].cells.first().unwrap();
    assert_eq!(cell.bytes, scan.total());
    assert_eq!(cell.days, 1);
    assert!(!history.record(&scan));
    scan.at = T + 3600;
    assert!(history.record(&scan));
    assert_eq!(history.days.len(), 1);
    history = CapacityHistory::new(vec![CapacityDay::new(
        T - 100 * 86400,
        "test",
        false,
        vec![],
    )]);
    scan.at = T;
    assert!(history.record(&scan));
    assert_eq!(
        history.days.iter().map(|day| day.at).collect::<Vec<_>>(),
        vec![T]
    );
}

#[test]
fn growth_advice_fires_only_for_unused_cell_growth() {
    let case = TempCase::new();
    let source = app_source("com.example.slow");
    let cache = default_item(&case, "SlowApp", Kind::CACHES, 3 * GIB, None, Some(source));
    let owner_key = cache.owner_key();
    let kind = Kind::CACHES.as_str().to_string();
    let old = CapacityDay::new(
        T - 10 * 86400,
        "test",
        false,
        vec![CapacityCell::new(&owner_key, "SlowApp", &kind, GIB, 2, false)],
    );
    let latest = CapacityDay::new(
        T,
        "test",
        false,
        vec![CapacityCell::new(
            &owner_key,
            "SlowApp",
            &kind,
            3 * GIB,
            2,
            false,
        )],
    );
    let mut usage = Usage::default();
    usage.last.insert("SlowApp".to_string(), T - 40 * 86400);
    let history = CapacityHistory::new(vec![old.clone(), latest.clone()]);
    let advice = make_full(
        &[cache.clone()],
        None,
        &usage,
        &history,
        &[],
        &[],
        None,
        None,
        T,
    );
    let growth = advice.iter().find(|a| a.signal.as_deref() == Some("growth"));
    let growth = growth.expect("growth advice");
    assert_eq!(growth.action, AdviceAction::Inspect);
    assert_eq!(growth.owner.as_deref(), Some("SlowApp"));
    assert_eq!(growth.kind.as_deref(), Some(kind.as_str()));
    assert_eq!(growth.bytes, Some(2 * GIB));
    assert_eq!(growth.item_ids, vec![cache.id.clone()]);
    assert!(growth.title.contains("2.0 GiB"));
    let rule = growth.suggested_rule.as_ref().expect("growth rule");
    assert_eq!(rule.trigger, RuleTrigger::StorageDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, kind);
    assert_eq!(rule.owner.as_deref(), Some("SlowApp"));
    assert_eq!(rule.label, "急増を監視");

    let mut used = usage.clone();
    used.last.insert("SlowApp".to_string(), T - 2 * 86400);
    assert!(make_full(&[cache.clone()], None, &used, &history, &[], &[], None, None, T)
        .iter()
        .find(|a| a.signal.as_deref() == Some("growth"))
        .is_none());

    let running = live(
        T,
        vec![row("SlowApp", GIB, Some(0.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    assert!(
        make_full(&[cache.clone()], Some(&running), &usage, &history, &[], &[], None, None, T)
            .iter()
            .find(|a| a.signal.as_deref() == Some("growth"))
            .is_none()
    );

    let small = CapacityDay::new(
        T,
        "test",
        false,
        vec![CapacityCell::new(
            &owner_key,
            "SlowApp",
            &kind,
            GIB + 200 * MIB,
            2,
            false,
        )],
    );
    assert!(
        make_full(&[cache.clone()], None, &usage, &CapacityHistory::new(vec![old.clone(), small]), &[], &[], None, None, T)
            .iter()
            .find(|a| a.signal.as_deref() == Some("growth"))
            .is_none()
    );

    let partial = CapacityDay::new(
        T,
        "test",
        true,
        vec![CapacityCell::new(&owner_key, "SlowApp", &kind, 3 * GIB, 2, false)],
    );
    assert!(
        make_full(&[cache.clone()], None, &usage, &CapacityHistory::new(vec![old.clone(), partial]), &[], &[], None, None, T)
            .iter()
            .find(|a| a.signal.as_deref() == Some("growth"))
            .is_none()
    );

    let changed_scope = CapacityDay::new(
        T,
        "other",
        false,
        vec![CapacityCell::new(&owner_key, "SlowApp", &kind, 3 * GIB, 2, false)],
    );
    assert!(
        make_full(&[cache], None, &usage, &CapacityHistory::new(vec![old, changed_scope]), &[], &[], None, None, T)
            .iter()
            .find(|a| a.signal.as_deref() == Some("growth"))
            .is_none()
    );
}

#[test]
fn repeated_regeneration_replaces_single_regrowth_advice() {
    let case = TempCase::new();
    let path = case.path_string("A/node_modules");
    let current = item(
        &case,
        "A",
        Kind::PNPM,
        2 * GIB,
        Some(path.clone()),
        Some("node_modules".to_string()),
        Some(Cleanup::Dependencies),
        None,
        None,
        Some(T - 2 * 86400),
        None,
        false,
        0,
        0,
    );
    let identity = FileIdentity::from_path(&case.folder.to_string_lossy()).unwrap();
    let record = TrashRecord {
        source: path.clone(),
        destination: "/tmp/trash".to_string(),
        identity,
        parent_id: identity,
        stamp: current.stamp.clone(),
        files: current.files,
    };
    let mut events = vec![
        Activity::new(
            "trash",
            "A · node_modules",
            "ゴミ箱に移動しました。",
            Some(2 * GIB),
            Some(record.clone()),
            false,
            T - 20 * 86400,
        ),
        Activity::new(
            "trash",
            "A · node_modules",
            "ゴミ箱に移動しました。",
            Some(2 * GIB),
            Some(record.clone()),
            false,
            T - 3 * 86400,
        ),
    ];
    let advice = make_full(
        &[current.clone()],
        None,
        &Usage::default(),
        &CapacityHistory::default(),
        &[],
        &events,
        None,
        None,
        T,
    );
    let churn = advice.iter().find(|a| a.signal.as_deref() == Some("churn"));
    let churn = churn.expect("churn advice");
    assert_eq!(churn.action, AdviceAction::Inspect);
    assert_eq!(churn.confidence.as_deref(), Some("高"));
    assert!(churn.title.contains("繰り返し再生成"));
    let rule = churn.suggested_rule.as_ref().expect("churn rule");
    assert_eq!(rule.trigger, RuleTrigger::Schedule);
    assert_eq!(rule.action, RuleAction::Trash);
    assert_eq!(rule.action_min_age_days, Some(30));
    assert_eq!(rule.label, "定期整理ルールを作成");
    assert!(!advice.iter().any(|a| a.id.starts_with("again-")));

    let mut only_restored = events.clone();
    only_restored[1].restored = true;
    let restored_advice = make_full(
        &[current],
        None,
        &Usage::default(),
        &CapacityHistory::default(),
        &[],
        &only_restored,
        None,
        None,
        T,
    );
    assert!(restored_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("churn"))
        .is_none());
    events.clear();
}

#[test]
fn orphan_advice_finds_stale_app_data_whose_app_is_not_installed() {
    let case = TempCase::new();
    let installed_source = app_source("com.test.installed");
    let installed_app = item(
        &case,
        "Installed",
        Kind::APPLICATION,
        400 * MIB,
        Some(case.path_string("Installed.app")),
        None,
        None,
        Some(installed_source.clone()),
        None,
        None,
        None,
        false,
        0,
        0,
    );
    let installed_data = default_item(
        &case,
        "Installed",
        Kind::SUPPORT,
        400 * MIB,
        None,
        Some(installed_source),
    );
    let tool_source = Classification::resource(
        Entity::Tool,
        "Gone",
        "既知の保存先名で判定",
        Confidence::Medium,
    );
    let gone = default_item(&case, "Gone", Kind::SUPPORT, 400 * MIB, None, Some(tool_source));
    let recent_source = Classification::resource(
        Entity::Tool,
        "RecentGone",
        "既知の保存先名で判定",
        Confidence::Medium,
    );
    let recent = item(
        &case,
        "RecentGone",
        Kind::SUPPORT,
        400 * MIB,
        None,
        None,
        None,
        Some(recent_source),
        Some(T - 2 * 86400),
        Some(T - 2 * 86400),
        None,
        false,
        0,
        0,
    );
    let running_source = Classification::resource(
        Entity::Tool,
        "RunningGone",
        "既知の保存先名で判定",
        Confidence::Medium,
    );
    let running = default_item(
        &case,
        "RunningGone",
        Kind::SUPPORT,
        400 * MIB,
        None,
        Some(running_source),
    );
    let small_source = Classification::resource(
        Entity::Tool,
        "SmallGone",
        "既知の保存先名で判定",
        Confidence::Medium,
    );
    let small = default_item(
        &case,
        "SmallGone",
        Kind::SUPPORT,
        200 * MIB,
        None,
        Some(small_source),
    );
    let sample = live(
        T,
        vec![row("RunningGone", 100 * MIB, Some(0.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    let advice = make_full(
        &[installed_app, installed_data, gone.clone(), recent, running, small],
        Some(&sample),
        &Usage::default(),
        &CapacityHistory::default(),
        &[],
        &[],
        None,
        None,
        T,
    );
    let orphans: Vec<&Advice> = advice
        .iter()
        .filter(|a| a.signal.as_deref() == Some("orphan"))
        .collect();
    assert_eq!(
        orphans.iter().map(|a| a.owner.as_deref().unwrap()).collect::<Vec<_>>(),
        vec!["Gone"]
    );
    assert_eq!(orphans[0].action, AdviceAction::Inspect);
    assert_eq!(orphans[0].item_ids, vec![gone.id.clone()]);
    assert_eq!(orphans[0].bytes, Some(400 * MIB));

    let mut used = Usage::default();
    used.activate("Gone", T - 86400);
    assert!(make_full(
        &[gone],
        None,
        &used,
        &CapacityHistory::default(),
        &[],
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("orphan"))
    .is_none());
}

#[test]
fn unused_app_advice_uses_last_use_and_observed_switches() {
    let case = TempCase::new();
    let app = item(
        &case,
        "OldApp",
        Kind::APPLICATION,
        2 * GIB,
        Some(case.path_string("OldApp.app")),
        None,
        None,
        Some(app_source("com.test.oldapp")),
        None,
        None,
        Some(T - 90 * 86400),
        false,
        0,
        0,
    );
    let advice = make(&[app.clone()]);
    let unused = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("unused-app"))
        .expect("unused advice");
    assert_eq!(unused.action, AdviceAction::Inspect);
    assert_eq!(unused.owner.as_deref(), Some("OldApp"));
    assert_eq!(unused.bytes, Some(2 * GIB));
    assert!(unused.title.contains("90日未使用の OldApp"));

    let recent_app = item(
        &case,
        "OldApp",
        Kind::APPLICATION,
        2 * GIB,
        Some(case.path_string("OldApp.app")),
        None,
        None,
        Some(app_source("com.test.oldapp")),
        None,
        None,
        Some(T - 10 * 86400),
        false,
        0,
        0,
    );
    assert!(make(&[recent_app])
        .iter()
        .find(|a| a.signal.as_deref() == Some("unused-app"))
        .is_none());

    let running = live(
        T,
        vec![row("OldApp", GIB, Some(0.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    assert!(make_full(
        &[app.clone()],
        Some(&running),
        &Usage::default(),
        &CapacityHistory::default(),
        &[],
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("unused-app"))
    .is_none());

    let small = item(
        &case,
        "SmallApp",
        Kind::APPLICATION,
        500 * MIB,
        Some(case.path_string("SmallApp.app")),
        None,
        None,
        Some(app_source("com.test.small")),
        None,
        None,
        Some(T - 90 * 86400),
        false,
        0,
        0,
    );
    assert!(make(&[small])
        .iter()
        .find(|a| a.signal.as_deref() == Some("unused-app"))
        .is_none());
}

#[test]
fn idle_memory_advice_needs_low_cpu_and_no_recent_activation() {
    let owner = "IdleApp";
    let history: Vec<SamplePoint> = (0..25)
        .map(|offset| {
            let sample = live(
                T - (24 - offset) * 60,
                vec![row(owner, 2 * GIB, Some(0.2), true, false, None)],
                Pressure::Normal,
                20 * GIB,
            );
            sample_live(&sample)
        })
        .collect();
    let current = live(
        T,
        vec![row(owner, 2 * GIB, Some(0.2), true, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    let advice = make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &history,
        &[],
        None,
        None,
        T,
    );
    let idle = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("idle-memory"))
        .expect("idle advice");
    assert_eq!(idle.action, AdviceAction::Memory);
    assert_eq!(idle.owner.as_deref(), Some(owner));
    assert_eq!(idle.bytes, Some(2 * GIB));
    assert!(idle.title.contains("メモリを保持"));
    let rule = idle.suggested_rule.as_ref().expect("idle rule");
    assert_eq!(rule.trigger, RuleTrigger::Pressure);
    assert_eq!(rule.action, RuleAction::Quit);
    assert_eq!(rule.owner.as_deref(), Some(owner));
    assert_eq!(rule.label, "圧迫時に自動終了");

    let mut recent_usage = Usage::default();
    recent_usage.activate(owner, T - 5 * 60);
    assert!(make_full(
        &[],
        Some(&current),
        &recent_usage,
        &CapacityHistory::default(),
        &history,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("idle-memory"))
    .is_none());

    let busy: Vec<SamplePoint> = (0..25)
        .map(|offset| {
            let sample = live(
                T - (24 - offset) * 60,
                vec![row(owner, 2 * GIB, Some(12.0), true, false, None)],
                Pressure::Normal,
                20 * GIB,
            );
            sample_live(&sample)
        })
        .collect();
    assert!(make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &busy,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("idle-memory"))
    .is_none());
}

#[test]
fn sustained_background_cpu_advice_needs_a_stretch_and_ignores_foreground_use() {
    let owner = "Busy";
    let build_history = || -> Vec<SamplePoint> {
        (0..20)
            .map(|offset| {
                let sample = live(
                    T - (19 - offset) * 60,
                    vec![row(owner, 400 * MIB, Some(12.0), false, false, None)],
                    Pressure::Normal,
                    20 * GIB,
                );
                sample_live(&sample)
            })
            .collect()
    };
    let history = build_history();
    let current = live(
        T,
        vec![row(owner, 400 * MIB, Some(12.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    let advice = make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &history,
        &[],
        None,
        None,
        T,
    );
    let load = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("background-cpu"))
        .expect("background cpu advice");
    assert_eq!(load.action, AdviceAction::Cpu);
    assert_eq!(load.owner.as_deref(), Some(owner));
    assert!(load.reason.contains("12.0%"));
    let rule = load.suggested_rule.as_ref().expect("background cpu rule");
    assert_eq!(rule.trigger, RuleTrigger::Cpu);
    assert_eq!(rule.action, RuleAction::Throttle);
    assert_eq!(rule.target, owner);
    assert_eq!(rule.threshold, Some(5.0));
    assert_eq!(rule.label, "高負荷を自動制限");

    let mut foreground = history.clone();
    for sample in foreground.iter_mut() {
        sample.front = Some(owner.to_string());
    }
    assert!(make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &foreground,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("background-cpu"))
    .is_none());

    let mut recent_usage = Usage::default();
    recent_usage.activate(owner, T);
    assert!(make_full(
        &[],
        Some(&current),
        &recent_usage,
        &CapacityHistory::default(),
        &history,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("background-cpu"))
    .is_none());

    let brief = history[..6].to_vec();
    assert!(make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &brief,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("background-cpu"))
    .is_none());
}

#[test]
fn capacity_snapshot_marks_cells_and_days_partial_only_for_unavailable_roots() {
    let case = TempCase::new();
    let partial_cache = item(
        &case,
        "AppA",
        Kind::CACHES,
        2 * GIB,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        true,
        0,
        0,
    );
    let error_logs = item(
        &case,
        "AppB",
        Kind::LOGS,
        2 * GIB,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        1,
        0,
    );
    let clean = default_item(&case, "AppC", Kind::CACHES, 2 * GIB, None, None);
    let mut scan = case.scan();
    scan.at = T;
    scan.items = vec![partial_cache, error_logs, clean];
    scan.skipped = 5;
    scan.unavailable = vec![];
    let day = CapacityHistory::snapshot(&scan);
    assert!(!day.partial);
    let cells: std::collections::HashMap<String, CapacityCell> = day
        .cells
        .iter()
        .map(|cell| (format!("{}|{}", cell.owner, cell.kind), cell.clone()))
        .collect();
    assert_eq!(
        cells
            .get(&format!("AppA|{}", Kind::CACHES.as_str()))
            .unwrap()
            .partial,
        true
    );
    assert_eq!(
        cells
            .get(&format!("AppB|{}", Kind::LOGS.as_str()))
            .unwrap()
            .partial,
        true
    );
    assert_eq!(
        cells
            .get(&format!("AppC|{}", Kind::CACHES.as_str()))
            .unwrap()
            .partial,
        false
    );
    scan.unavailable = vec!["/Volumes/Missing".to_string()];
    assert!(CapacityHistory::snapshot(&scan).partial);
}

#[test]
fn capacity_cell_decodes_legacy_json_without_partial_flag() {
    let legacy = r#"{"o":"owner","n":"App","k":"キャッシュ","b":1073741824,"d":3}"#;
    let cell: CapacityCell = serde_json::from_str(legacy).unwrap();
    assert!(!cell.partial);
    assert_eq!(cell.bytes, GIB);
    assert_eq!(cell.days, 3);
    let mut marked = cell;
    marked.partial = true;
    let data = serde_json::to_value(&marked).unwrap();
    let decoded: CapacityCell = serde_json::from_value(data.clone()).unwrap();
    assert!(decoded.partial);
    assert_eq!(data["p"], true);
    assert_eq!(data["o"], "owner");
}

#[test]
fn growth_compares_clean_cells_even_when_other_cells_are_partial() {
    let clean_key = "app-clean";
    let old = CapacityDay::new(
        T - 10 * 86400,
        "test",
        false,
        vec![
            CapacityCell::new(clean_key, "Clean", Kind::CACHES.as_str(), GIB, 0, false),
            CapacityCell::new("other", "Other", Kind::CACHES.as_str(), GIB, 0, false),
        ],
    );
    let latest = CapacityDay::new(
        T,
        "test",
        false,
        vec![
            CapacityCell::new(clean_key, "Clean", Kind::CACHES.as_str(), 4 * GIB, 0, false),
            CapacityCell::new("other", "Other", Kind::CACHES.as_str(), 4 * GIB, 0, true),
        ],
    );
    let growth = CapacityHistory::new(vec![old, latest]).growth(T);
    assert_eq!(
        growth.iter().map(|g| g.owner_key.as_str()).collect::<Vec<_>>(),
        vec![clean_key]
    );

    let partial_baseline = CapacityDay::new(
        T - 10 * 86400,
        "test",
        false,
        vec![CapacityCell::new(
            clean_key,
            "Clean",
            Kind::CACHES.as_str(),
            GIB,
            0,
            true,
        )],
    );
    let latest_only = CapacityDay::new(
        T,
        "test",
        false,
        vec![CapacityCell::new(
            clean_key,
            "Clean",
            Kind::CACHES.as_str(),
            4 * GIB,
            0,
            false,
        )],
    );
    assert!(CapacityHistory::new(vec![partial_baseline, latest_only])
        .growth(T)
        .is_empty());
}

#[test]
fn surge_detects_active_running_app_folder_growth() {
    let case = TempCase::new();
    let mut cache = default_item(&case, "Active", Kind::CACHES, 3 * GIB, None, None);
    cache.delta = Some(2 * GIB as i64);
    let mut usage = Usage::default();
    usage.activate("Active", T - 60);
    let running = live(
        T,
        vec![row("Active", GIB, Some(1.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    let advice = make_full(
        &[cache.clone()],
        Some(&running),
        &usage,
        &CapacityHistory::default(),
        &[],
        &[],
        None,
        Some(T - 3600),
        T,
    );
    let surge = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("surge"))
        .expect("surge advice");
    assert_eq!(surge.id, format!("surge-{}", cache.id));
    assert_eq!(surge.action, AdviceAction::Inspect);
    assert_eq!(surge.owner.as_deref(), Some("Active"));
    assert_eq!(surge.kind.as_deref(), Some(Kind::CACHES.as_str()));
    assert_eq!(surge.item_ids, vec![cache.id.clone()]);
    assert_eq!(surge.bytes, Some(2 * GIB));
    assert_eq!(surge.confidence.as_deref(), Some("中"));
    assert!(surge.title.contains("急増"));
    assert!(surge.reason.contains("1.0 GiB"));
    assert!(surge.reason.contains("3.0 GiB"));
    assert!(surge.reason.contains("1時間"));
    assert!(!surge.next.contains("キャッシュ設定で上限を確認"));
    assert!(surge.next.contains("キャッシュ"));
    assert!(!surge.next.contains("整理コマンド"));
    let rule = surge.suggested_rule.as_ref().expect("surge rule");
    assert_eq!(rule.trigger, RuleTrigger::StorageDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, Kind::CACHES.as_str());
    assert_eq!(rule.owner.as_deref(), Some("Active"));
    assert_eq!(rule.label, "急増を監視");
    assert!(!advice.iter().any(|a| a.id == format!("inspect-{}", cache.id)));
}

#[test]
fn surge_respects_thresholds_and_exclusions() {
    let case = TempCase::new();
    let surge_for = |owner: &str,
                     kind: Kind,
                     bytes: u64,
                     delta: i64,
                     partial: bool,
                     errors: u32,
                     cleanup: Option<Cleanup>|
     -> Option<Advice> {
        let item = item(
            &case,
            owner,
            kind,
            bytes,
            None,
            None,
            cleanup,
            None,
            None,
            None,
            None,
            partial,
            errors,
            0,
        );
        let mut value = item;
        value.delta = Some(delta);
        let ev = evidence_for(&[], &[], T);
        Advice::make(
            &[value],
            None,
            &Usage::default(),
            &Settings::default(),
            &ev,
            &[],
            T,
            &CapacityHistory::default(),
            &[],
            None,
        )
        .into_iter()
        .find(|a| a.signal.as_deref() == Some("surge"))
    };
    assert_eq!(
        surge_for("Big", Kind::CACHES, GIB, GIB as i64, false, 0, None)
            .and_then(|a| a.confidence)
            .as_deref(),
        Some("中")
    );
    assert!(surge_for("Big", Kind::CACHES, 512 * MIB, (512 * MIB) as i64, false, 0, None).is_none());
    assert!(surge_for("Big", Kind::CACHES, 5 * GIB, GIB as i64, false, 0, None).is_none());
    assert_eq!(
        surge_for("Big", Kind::CACHES, 13 * GIB, (3 * GIB) as i64, false, 0, None)
            .and_then(|a| a.confidence)
            .as_deref(),
        Some("高")
    );
    assert!(surge_for("Big", Kind::CACHES, 5 * GIB, (2 * GIB) as i64, true, 0, None).is_none());
    assert!(surge_for("Big", Kind::CACHES, 5 * GIB, (2 * GIB) as i64, false, 2, None).is_none());
    assert!(surge_for(
        "App",
        Kind::APPLICATION,
        5 * GIB,
        (4 * GIB) as i64,
        false,
        0,
        None
    )
    .is_none());

    let mut ignored = default_item(&case, "Ignored", Kind::CACHES, 5 * GIB, None, None);
    ignored.delta = Some((2 * GIB) as i64);
    let mut settings = Settings::default();
    settings.ignore = vec![ignored.id.clone()];
    let ev = evidence_for(&[], &[], T);
    let ignored_advice = Advice::make(
        &[ignored],
        None,
        &Usage::default(),
        &settings,
        &ev,
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    assert!(ignored_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("surge"))
        .is_none());

    assert!(surge_for(
        "Old",
        Kind::PNPM,
        5 * GIB,
        (2 * GIB) as i64,
        false,
        0,
        Some(Cleanup::Dependencies)
    )
    .is_none());
}

#[test]
fn surge_emits_at_most_two_largest_and_generic_heavy_items_are_not_inspected() {
    let case = TempCase::new();
    let item_with_delta = |owner: &str, added: u64| -> StorageItem {
        let mut value = default_item(&case, owner, Kind::CACHES, added + GIB, None, None);
        value.delta = Some(added as i64);
        value
    };
    let first = item_with_delta("One", 4 * GIB);
    let second = item_with_delta("Two", 3 * GIB);
    let third = item_with_delta("Three", 2 * GIB);
    let advice = make(&[third, first, second]);
    let surges: Vec<&Advice> = advice
        .iter()
        .filter(|a| a.signal.as_deref() == Some("surge"))
        .collect();
    assert_eq!(
        surges.iter().map(|a| a.owner.as_deref().unwrap()).collect::<Vec<_>>(),
        vec!["One", "Two"]
    );
    for surge in surges {
        for id in &surge.item_ids {
            assert!(!advice.iter().any(|a| a.id == format!("inspect-{id}")));
        }
    }
    let large = default_item(&case, "Large", Kind::CACHES, 5 * GIB, None, None);
    let other = make(&[large.clone()]);
    assert!(!other
        .iter()
        .any(|a| a.id == format!("inspect-{}", large.id)));
    assert!(!other.iter().any(|a| a.action == AdviceAction::Inspect));
}

#[test]
fn surge_does_not_duplicate_growth_for_same_owner_and_kind() {
    let case = TempCase::new();
    let mut cache = default_item(&case, "SlowApp", Kind::CACHES, 3 * GIB, None, None);
    cache.delta = Some((2 * GIB) as i64);
    let owner_key = cache.owner_key();
    let old = CapacityDay::new(
        T - 10 * 86400,
        "test",
        false,
        vec![CapacityCell::new(
            &owner_key,
            "SlowApp",
            Kind::CACHES.as_str(),
            GIB,
            2,
            false,
        )],
    );
    let latest = CapacityDay::new(
        T,
        "test",
        false,
        vec![CapacityCell::new(
            &owner_key,
            "SlowApp",
            Kind::CACHES.as_str(),
            3 * GIB,
            2,
            false,
        )],
    );
    let mut usage = Usage::default();
    usage.last.insert("SlowApp".to_string(), T - 40 * 86400);
    let advice = make_full(
        &[cache],
        None,
        &usage,
        &CapacityHistory::new(vec![old, latest]),
        &[],
        &[],
        None,
        None,
        T,
    );
    let matching: Vec<&Advice> = advice
        .iter()
        .filter(|a| {
            a.owner.as_deref() == Some("SlowApp")
                && a.kind.as_deref() == Some(Kind::CACHES.as_str())
                && matches!(a.signal.as_deref(), Some("growth") | Some("surge"))
        })
        .collect();
    assert_eq!(matching.len(), 1);
    assert_eq!(matching[0].signal.as_deref(), Some("growth"));
}

#[test]
fn stale_hoard_detects_mostly_untouched_large_folder() {
    let case = TempCase::new();
    let stale = item(
        &case,
        "LogApp",
        Kind::LOGS,
        5 * GIB,
        None,
        None,
        None,
        None,
        None,
        Some(T - 2 * 86400),
        None,
        false,
        0,
        4 * GIB,
    );
    let advice = make(&[stale.clone()]);
    let hoard = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .expect("stale hoard");
    assert_eq!(hoard.id, format!("stale-hoard-{}", stale.id));
    assert_eq!(hoard.action, AdviceAction::Inspect);
    assert_eq!(hoard.owner.as_deref(), Some("LogApp"));
    assert_eq!(hoard.kind.as_deref(), Some(Kind::LOGS.as_str()));
    assert_eq!(hoard.item_ids, vec![stale.id.clone()]);
    assert_eq!(hoard.bytes, Some(4 * GIB));
    assert_eq!(hoard.confidence.as_deref(), Some("中"));
    assert!(hoard.title.contains("古いデータ"));
    assert!(hoard.title.contains("4.0 GiB"));
    assert!(hoard.reason.contains("80%"));
    assert!(hoard.reason.contains("4.0 GiB"));
    assert!(!advice.iter().any(|a| a.id == format!("inspect-{}", stale.id)));

    let below = item(
        &case,
        "LogB",
        Kind::LOGS,
        5 * GIB,
        None,
        None,
        None,
        None,
        None,
        Some(T - 2 * 86400),
        None,
        false,
        0,
        2 * GIB - MIB,
    );
    assert!(make(&[below])
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .is_none());

    let small = item(
        &case,
        "LogC",
        Kind::LOGS,
        1536 * MIB,
        None,
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        1400 * MIB,
    );
    assert!(make(&[small])
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .is_none());

    let eligible_stale = item(
        &case,
        "Eligible",
        Kind::LOGS,
        5 * GIB,
        None,
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 40 * 86400),
        Some(T - 40 * 86400),
        None,
        false,
        0,
        4 * GIB,
    );
    assert!(make(&[eligible_stale])
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .is_none());

    let mut surged = item(
        &case,
        "Cache",
        Kind::CACHES,
        6 * GIB,
        None,
        None,
        None,
        None,
        None,
        Some(T - 2 * 86400),
        None,
        false,
        0,
        5 * GIB,
    );
    surged.delta = Some((4 * GIB) as i64);
    let surged_advice = make(&[surged]);
    assert!(surged_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("surge"))
        .is_some());
    assert!(surged_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .is_none());
}

#[test]
fn memory_leak_detects_sustained_monotonic_increase() {
    let owner = "Leaky";
    let count = 25i64;
    let spacing = 480i64;
    let start = T - (count - 1) * spacing;
    let mut samples: Vec<SamplePoint> = Vec::new();
    for index in 0..count {
        let when = start + index * spacing;
        let memory = 2 * GIB + index as u64 * (2 * GIB / (count - 1) as u64);
        let sample = live(
            when,
            vec![row(owner, memory, Some(2.0), false, false, None)],
            Pressure::Normal,
            20 * GIB,
        );
        samples.push(sample_live(&sample));
    }
    let current_memory = samples
        .last()
        .and_then(|sample| sample.memory_top.get(owner).copied())
        .unwrap_or(0);
    let current = live(
        T,
        vec![row(owner, current_memory, Some(2.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    let advice = make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &samples,
        &[],
        None,
        None,
        T,
    );
    let leak = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("memory-leak"))
        .expect("memory leak advice");
    assert_eq!(leak.id, format!("memory-leak-{}", sha256_key(owner)));
    assert_eq!(leak.action, AdviceAction::Memory);
    assert_eq!(leak.owner.as_deref(), Some(owner));
    assert_eq!(leak.confidence.as_deref(), Some("中"));
    assert!(leak.bytes.unwrap_or(0) >= 512 * MIB);
    assert!(leak.title.contains("メモリ使用量が増え続けています"));
    assert!(leak.reason.contains("1時間あたり約"));
    assert!(leak.reason.contains("解放されていません"));
    let rule = leak.suggested_rule.as_ref().expect("leak rule");
    assert_eq!(rule.trigger, RuleTrigger::MemoryDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, owner);
    assert_eq!(rule.threshold, Some(2.0));
    assert_eq!(rule.window_minutes, Some(30));
    assert_eq!(rule.label, "メモリ急増を監視");
}

#[test]
fn memory_leak_ignores_spike_then_release() {
    let owner = "Spiky";
    let count = 25i64;
    let spacing = 480i64;
    let start = T - (count - 1) * spacing;
    let mut samples: Vec<SamplePoint> = Vec::new();
    for index in 0..count {
        let when = start + index * spacing;
        let memory: u64 = if (12..19).contains(&index) { 8 * GIB } else { 2 * GIB };
        let sample = live(
            when,
            vec![row(owner, memory, Some(2.0), false, false, None)],
            Pressure::Normal,
            20 * GIB,
        );
        samples.push(sample_live(&sample));
    }
    let current = live(
        T,
        vec![row(owner, 2 * GIB, Some(2.0), false, false, None)],
        Pressure::Normal,
        20 * GIB,
    );
    assert!(make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &samples,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("memory-leak"))
    .is_none());
}

#[test]
fn pressure_spike_detects_jump_before_warning_and_replaces_pressure_advice() {
    let owner = "Spiky";
    let point = |when: i64, pressure: Pressure, memory: u64| -> SamplePoint {
        let sample = live(
            when,
            vec![row(owner, memory, Some(2.0), false, false, None)],
            pressure,
            20 * GIB,
        );
        sample_live(&sample)
    };
    let transition = T - 600;
    let samples = vec![
        point(transition - 600, Pressure::Normal, 2 * GIB),
        point(transition - 300, Pressure::Normal, 2 * GIB),
        point(transition - 60, Pressure::Normal, 2 * GIB),
        point(transition, Pressure::Warning, 5 * GIB),
        point(transition + 60, Pressure::Warning, 5 * GIB + 512 * MIB),
    ];
    let current = live(
        T,
        vec![row(owner, 5 * GIB, Some(2.0), false, false, None)],
        Pressure::Warning,
        20 * GIB,
    );
    let evidence = PressureEvidence::new(&samples, "Baleen", T);
    assert_eq!(evidence.groups.first().unwrap().owner, owner);
    let advice = make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &samples,
        &[],
        Some(evidence),
        None,
        T,
    );
    let spike = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("pressure-spike"))
        .expect("pressure spike");
    assert_eq!(spike.id, format!("pressure-spike-{}", sha256_key(owner)));
    assert_eq!(spike.action, AdviceAction::Memory);
    assert_eq!(spike.owner.as_deref(), Some(owner));
    assert_eq!(spike.bytes, Some(3 * GIB + 512 * MIB));
    assert_eq!(spike.confidence.as_deref(), Some("中"));
    assert!(spike.title.contains("メモリ圧迫の直前に急増"));
    assert!(spike.reason.contains("検知 1 回"));
    let rule = spike.suggested_rule.as_ref().expect("spike rule");
    assert_eq!(rule.trigger, RuleTrigger::MemoryDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, owner);
    assert_eq!(rule.threshold, Some(2.0));
    assert_eq!(rule.window_minutes, Some(30));
    assert_eq!(rule.label, "メモリ急増を監視");
    assert!(!advice.iter().any(|a| a.id == "pressure"));
}

#[test]
fn pressure_spike_ignores_flat_high_usage_and_small_jump() {
    let owner = "Flat";
    let point = |when: i64, pressure: Pressure, memory: u64| -> SamplePoint {
        let sample = live(
            when,
            vec![row(owner, memory, Some(2.0), false, false, None)],
            pressure,
            20 * GIB,
        );
        sample_live(&sample)
    };
    let flat: Vec<SamplePoint> = (0..6)
        .map(|index| point(T - (6 - index) * 60, Pressure::Warning, 4 * GIB))
        .collect();
    let current = live(
        T,
        vec![row(owner, 4 * GIB, Some(2.0), false, false, None)],
        Pressure::Warning,
        20 * GIB,
    );
    assert!(make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &flat,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("pressure-spike"))
    .is_none());

    let small_jump = vec![
        point(T - 300, Pressure::Normal, 4 * GIB),
        point(T - 180, Pressure::Normal, 4 * GIB),
        point(T - 60, Pressure::Normal, 4 * GIB),
        point(T, Pressure::Warning, 4 * GIB),
        point(T + 60, Pressure::Warning, 4 * GIB + 100 * MIB),
    ];
    assert!(make_full(
        &[],
        Some(&current),
        &Usage::default(),
        &CapacityHistory::default(),
        &small_jump,
        &[],
        None,
        None,
        T
    )
    .iter()
    .find(|a| a.signal.as_deref() == Some("pressure-spike"))
    .is_none());
}

#[test]
fn auto_scan_trigger_handles_daily_and_storage_rule() {
    assert_eq!(
        auto_scan_trigger(T, Some(T - 86400), T - 3600, false, 60),
        Some(AutoScanTrigger::Daily)
    );
    assert_eq!(
        auto_scan_trigger(T, Some(T - 86399), T - 3600, false, 60),
        None
    );
    assert_eq!(
        auto_scan_trigger(T, Some(T - 86400), T - 3599, false, 60),
        None
    );
    assert_eq!(auto_scan_trigger(T, None, 0, false, 60), None);
    assert_eq!(
        auto_scan_trigger(T, Some(T - 7200), T - 3600, true, 30),
        Some(AutoScanTrigger::StorageRule)
    );
}

#[test]
fn capacity_history_round_trips_short_json_keys() {
    let cell = CapacityCell::new("owner", "App", "キャッシュ", GIB, 3, false);
    let value = serde_json::to_value(&cell).unwrap();
    assert_eq!(value["o"], "owner");
    assert_eq!(value["n"], "App");
    assert_eq!(value["k"], "キャッシュ");
    assert_eq!(value["b"], GIB);
    assert_eq!(value["d"], 3);
    assert_eq!(value["p"], false);
}

#[test]
fn package_store_bundles_frequently_used_global_caches_with_commands_and_monitoring_rule() {
    let case = TempCase::new();
    let uv = item(
        &case,
        "uv",
        Kind::PYTHON,
        2560 * MIB,
        None,
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 3600),
        Some(T - 3600),
        None,
        false,
        0,
        0,
    );
    let npm = item(
        &case,
        "npm ストア",
        Kind::NPM,
        1900 * MIB,
        None,
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 3600),
        Some(T - 3600),
        None,
        false,
        0,
        0,
    );
    let bun = item(
        &case,
        "Bun",
        Kind::BUN,
        300 * MIB,
        None,
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 3600),
        Some(T - 3600),
        None,
        false,
        0,
        0,
    );
    let yarn_small = item(
        &case,
        "Yarn",
        Kind::YARN,
        200 * MIB,
        None,
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 3600),
        Some(T - 3600),
        None,
        false,
        0,
        0,
    );
    let uv_data = item(
        &case,
        "uv",
        Kind::PYTHON,
        2 * GIB,
        Some(case.path_string("uv-data")),
        Some("data".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        0,
    );
    let advice = make(&[yarn_small.clone(), npm.clone(), uv_data, bun.clone(), uv.clone()]);
    let packaged = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("package-store"))
        .expect("package store advice");
    assert_eq!(packaged.id, "package-store");
    assert_eq!(packaged.action, AdviceAction::Inspect);
    assert_eq!(
        packaged.item_ids,
        vec![uv.id.clone(), npm.id.clone(), bun.id.clone(), yarn_small.id.clone()]
    );
    assert_eq!(packaged.bytes, Some(4960 * MIB));
    assert_eq!(packaged.kind.as_deref(), Some(Kind::PYTHON.as_str()));
    assert_eq!(
        packaged.title,
        format!("パッケージキャッシュ {} を空ける（4 件）", number(4960 * MIB))
    );
    assert_eq!(
        packaged.command.as_deref(),
        Some("uv cache prune && npm cache clean --force && bun pm cache rm && yarn cache clean")
    );
    assert!(packaged.reason.contains("uv 2.5 GiB"));
    assert!(packaged.reason.contains("npm ストア 1.9 GiB"));
    assert!(!packaged.next.contains("uv cache prune"));
    assert!(!packaged.next.contains("npm cache clean --force"));
    assert!(!packaged.next.contains("bun pm cache rm"));
    assert!(!packaged.next.contains("yarn cache clean"));
    assert!(packaged.next.contains("再ダウンロード"));
    assert!(packaged.tradeoff.is_none());
    let rule = packaged.suggested_rule.as_ref().expect("package store rule");
    assert_eq!(rule.trigger, RuleTrigger::StorageDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, Kind::PYTHON.as_str());
    assert_eq!(rule.owner, None);
    assert_eq!(rule.threshold, Some(2.0));
    assert_eq!(rule.window_minutes, Some(1440));
    assert_eq!(rule.label, "キャッシュ増加を監視");

    let single = item(
        &case,
        "npm ストア",
        Kind::NPM,
        3 * GIB,
        Some(case.path_string("npm-single")),
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 3600),
        Some(T - 3600),
        None,
        false,
        0,
        0,
    );
    let single_advice = make(&[single]);
    let packaged = single_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("package-store"))
        .expect("single package store");
    assert!(packaged.title.contains("npm ストア"));
    assert!(!packaged.title.contains("件"));

    let below = item(
        &case,
        "uv",
        Kind::PYTHON,
        1536 * MIB,
        Some(case.path_string("uv-small")),
        None,
        Some(Cleanup::Cache),
        None,
        Some(T - 3600),
        Some(T - 3600),
        None,
        false,
        0,
        0,
    );
    assert!(make(&[below])
        .iter()
        .all(|a| a.signal.as_deref() != Some("package-store")));
}

#[test]
fn simulator_advice_bundles_devices_and_skips_stale_hoard_duplicates() {
    let case = TempCase::new();
    let first = item(
        &case,
        "Simulator",
        Kind::SIMULATORS,
        3 * GIB,
        Some(case.path_string("sim-a")),
        Some("端末 A".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        2560 * MIB,
    );
    let second = item(
        &case,
        "Simulator",
        Kind::SIMULATORS,
        2 * GIB,
        Some(case.path_string("sim-b")),
        Some("端末 B".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        0,
    );
    let advice = make(&[second.clone(), first.clone()]);
    let simulators = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("simulators"))
        .expect("simulator advice");
    assert_eq!(simulators.id, "simulators");
    assert_eq!(simulators.action, AdviceAction::Inspect);
    assert_eq!(
        simulators.item_ids,
        vec![first.id.clone(), second.id.clone()]
    );
    assert_eq!(simulators.bytes, Some(5 * GIB));
    assert_eq!(
        simulators.title,
        format!("シミュレータ {} を整理・軽量化する（2 件）", number(5 * GIB))
    );
    assert_eq!(
        simulators.command.as_deref(),
        Some("xcrun simctl delete unavailable && xcrun simctl runtime delete --notUsedSinceDays 7")
    );
    assert_eq!(
        simulators.source_url.as_deref(),
        Some("https://github.com/MobAI-App/simslim")
    );
    assert!(simulators.next.contains("不要な端末"));
    assert!(!simulators.next.contains("xcrun"));
    assert!(!simulators.next.contains("brew install"));
    assert!(!simulators.next.contains("simslim on"));
    assert!(!simulators.reason.contains("xcrun"));
    assert!(!simulators.reason.contains("brew install"));
    assert!(!simulators.reason.contains("simslim on"));
    assert!(simulators.reason.contains(&number(5 * GIB)));
    assert!(simulators.reason.contains(&number(2560 * MIB)));
    let rule = simulators.suggested_rule.as_ref().expect("simulator rule");
    assert_eq!(rule.trigger, RuleTrigger::Storage);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, Kind::SIMULATORS.as_str());
    assert_eq!(rule.threshold, Some(6.0));
    assert_eq!(rule.label, "シミュレータ容量を監視");
    assert!(!advice
        .iter()
        .any(|a| a.signal.as_deref() == Some("stale-hoard")));

    let single_quiet = item(
        &case,
        "Simulator",
        Kind::SIMULATORS,
        5 * GIB,
        Some(case.path_string("sim-c")),
        Some("端末 C".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        0,
    );
    assert!(make(&[single_quiet])
        .iter()
        .all(|a| a.signal.as_deref() != Some("simulators")));
    let single_stale = item(
        &case,
        "Simulator",
        Kind::SIMULATORS,
        5 * GIB,
        Some(case.path_string("sim-d")),
        Some("端末 D".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        GIB,
    );
    let single_advice = make(&[single_stale]);
    let simulators = single_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("simulators"))
        .expect("single simulator advice");
    assert!(simulators.title.contains("Simulator"));
    assert!(!simulators.title.contains("件"));
}

#[test]
fn stale_hoard_expands_tool_kinds_and_skips_browser_caches() {
    let case = TempCase::new();
    let chrome = item(
        &case,
        "Google Chrome",
        Kind::CACHES,
        5 * GIB,
        Some(case.path_string("chrome-cache")),
        Some("Chrome キャッシュ".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        4 * GIB,
    );
    let chrome_advice = make(&[chrome]);
    assert!(chrome_advice.iter().all(|a| a.action != AdviceAction::Inspect));

    let mise = item(
        &case,
        "mise",
        Kind::TOOLS,
        9 * GIB,
        Some(case.path_string("mise-installs")),
        Some("installs".to_string()),
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        5 * GIB,
    );
    let advice = make(&[mise]);
    let hoard = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .expect("mise stale hoard");
    assert!(!hoard.next.contains("mise prune"));
    assert!(hoard.next.contains("ランタイム"));
    assert_eq!(hoard.command.as_deref(), Some("mise prune"));
    let rule = hoard.suggested_rule.as_ref().expect("stale hoard rule");
    assert_eq!(rule.trigger, RuleTrigger::StorageDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, Kind::TOOLS.as_str());
    assert_eq!(rule.owner.as_deref(), Some("mise"));
    assert_eq!(rule.label, "増加を監視");

    let docker = item(
        &case,
        "Docker",
        Kind::CACHES,
        4 * GIB,
        Some(case.path_string("docker-cache")),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        3 * GIB,
    );
    let docker_advice = make(&[docker]);
    let hoard = docker_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .expect("docker stale hoard");
    assert!(!hoard.next.contains("docker system prune"));
    assert!(hoard.next.contains("コンテナ"));
    assert_eq!(hoard.command.as_deref(), Some("docker system prune"));

    let model = item(
        &case,
        "Ollama",
        Kind::MODELS,
        4 * GIB,
        Some(case.path_string("ollama-models")),
        None,
        None,
        None,
        None,
        None,
        None,
        false,
        0,
        3 * GIB,
    );
    let model_advice = make(&[model]);
    assert!(model_advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("stale-hoard"))
        .unwrap()
        .next
        .contains("ローカルモデル"));

    for (owner, kind) in [
        ("Rust", Kind::TOOLS),
        ("Podman", Kind::VIRTUAL),
        ("SomeApp", Kind::SUPPORT),
    ] {
        let value = item(
            &case,
            owner,
            kind,
            4 * GIB,
            Some(case.path_string(&format!("{owner}-data"))),
            None,
            None,
            None,
            None,
            None,
            None,
            false,
            0,
            3 * GIB,
        );
        let advice = make(&[value]);
        assert!(
            advice
                .iter()
                .any(|a| a.signal.as_deref() == Some("stale-hoard")),
            "{owner} should produce stale-hoard"
        );
    }
}

#[test]
fn unused_app_fallback_uses_90_day_inactivity_and_skips_system_apps() {
    let case = TempCase::new();
    let app = |owner: &str, file: &str, bytes: u64, idle90: u64| -> StorageItem {
        let mut value = item(
            &case,
            owner,
            Kind::APPLICATION,
            bytes,
            Some(case.path_string(file)),
            None,
            None,
            Some(app_source(&format!("com.test.{owner}"))),
            None,
            None,
            None,
            false,
            0,
            0,
        );
        value.inactive_bytes = Some(InactiveBytes {
            at_least90d: idle90,
            ..InactiveBytes::default()
        });
        value
    };
    let old = app("OldApp", "OldApp.app", 2 * GIB, 2 * GIB);
    let advice = make(&[old]);
    let unused = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("unused-app"))
        .expect("unused fallback");
    assert_eq!(unused.owner.as_deref(), Some("OldApp"));
    assert!(unused.title.contains("90日未使用の OldApp"));
    assert!(unused.reason.contains("90日以上参照・更新なし"));

    let partial = app("PartialApp", "PartialApp.app", 2 * GIB, GIB);
    assert!(make(&[partial])
        .iter()
        .all(|a| a.signal.as_deref() != Some("unused-app")));
    let small = app("SmallApp", "SmallApp.app", 500 * MIB, 500 * MIB);
    assert!(make(&[small])
        .iter()
        .all(|a| a.signal.as_deref() != Some("unused-app")));
    let xcode = app("Xcode", "Xcode.app", 4 * GIB, 4 * GIB);
    assert!(make(&[xcode])
        .iter()
        .all(|a| a.signal.as_deref() != Some("unused-app")));
    let safari = app("Safari", "Safari.app", 2 * GIB, 2 * GIB);
    assert!(make(&[safari])
        .iter()
        .all(|a| a.signal.as_deref() != Some("unused-app")));
    let mut system = app("Custom", "Custom.app", 2 * GIB, 2 * GIB);
    system.path = format!("/System/Applications/{}/Custom.app", "Custom");
    system.id = sha256_key(&format!("{}\0{}\0{}", system.path, system.kind.as_str(), system.owner));
    assert!(make(&[system])
        .iter()
        .all(|a| a.signal.as_deref() != Some("unused-app")));
}

#[test]
fn suggested_rule_serializes_camel_case_fields() {
    let case = TempCase::new();
    let cache = default_item(&case, "SlowApp", Kind::CACHES, 3 * GIB, None, None);
    let owner_key = cache.owner_key();
    let kind = Kind::CACHES.as_str().to_string();
    let old = CapacityDay::new(
        T - 10 * 86400,
        "test",
        false,
        vec![CapacityCell::new(&owner_key, "SlowApp", &kind, GIB, 2, false)],
    );
    let latest = CapacityDay::new(
        T,
        "test",
        false,
        vec![CapacityCell::new(&owner_key, "SlowApp", &kind, 3 * GIB, 2, false)],
    );
    let mut usage = Usage::default();
    usage.last.insert("SlowApp".to_string(), T - 40 * 86400);
    let advice = make_full(
        &[cache],
        None,
        &usage,
        &CapacityHistory::new(vec![old, latest]),
        &[],
        &[],
        None,
        None,
        T,
    );
    let growth = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("growth"))
        .expect("growth advice");
    let value = serde_json::to_value(growth).unwrap();
    let rule = &value["suggestedRule"];
    assert_eq!(rule["trigger"], "storageDelta");
    assert_eq!(rule["target"], kind);
    assert_eq!(rule["owner"], "SlowApp");
    assert_eq!(rule["action"], "notify");
    assert_eq!(rule["label"], "急増を監視");
    assert!(rule.get("threshold").is_none());
    assert!(rule.get("windowMinutes").is_none());
    assert!(rule.get("actionMinAgeDays").is_none());
}
