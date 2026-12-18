mod common;

use common::TempCase;
use strata_core::platform::WalkStats;
use strata_core::*;
use chrono::{Local, TimeZone};

const T: i64 = 1_800_000_000;

fn live(
    at: i64,
    pressure: Pressure,
    bytes: u64,
    free: u64,
    cpu: f64,
) -> LiveSample {
    let row = RuntimeRow {
        pid: 100,
        parent: 2,
        start: 123,
        name: "Worker".to_string(),
        owner: "Browser".to_string(),
        role: "GPU".to_string(),
        memory: bytes,
        cpu: Some(cpu / 2.0),
        app_path: None,
        project_name: None,
        adjustable: false,
        terminable: false,
        limited: false,
        classification: None,
    };
    LiveSample {
        at,
        physical: 24 * GIB,
        used: 14 * GIB,
        wired: 3 * GIB,
        compressed: 4 * GIB,
        swap: bytes,
        swap_out: 0,
        pressure,
        free,
        total: 512 * GIB,
        cpu: Some(cpu),
        cores: vec![cpu, cpu],
        rows: vec![row],
        skipped: 4,
    }
}

fn default_live(at: i64) -> LiveSample {
    live(at, Pressure::Normal, GIB, 20 * GIB, 32.0)
}

#[allow(clippy::too_many_arguments)]
fn synthetic_full(
    case: &TempCase,
    name: &str,
    bytes: u64,
    age: i64,
    modified: Option<i64>,
    cleanup: Option<Cleanup>,
    identity: Option<FileIdentity>,
    kind: Kind,
) -> StorageItem {
    let path = case.path(name);
    let accessed = T - age * 86400;
    let stats = WalkStats {
        bytes,
        logical: bytes,
        files: 2,
        accessed,
        modified: modified.unwrap_or(accessed),
        ..WalkStats::default()
    };
    let bucket = Bucket {
        owner: name.to_string(),
        folder: path.to_string_lossy().into_owned(),
        kind,
        path: path
            .join("node_modules")
            .to_string_lossy()
            .into_owned(),
        name: "node_modules".to_string(),
        device: 1,
        cleanup,
        partial: false,
        identity: identity.or_else(|| FileIdentity::from_path(&case.folder.to_string_lossy())),
        source: None,
        ..Bucket::default()
    };
    StorageItem::from_bucket(&bucket, &stats, None)
}

fn synthetic(case: &TempCase, name: &str) -> StorageItem {
    synthetic_full(
        case,
        name,
        2 * GIB,
        45,
        None,
        Some(Cleanup::Dependencies),
        None,
        Kind::PNPM,
    )
}

#[test]
fn pressure_evidence_excludes_gaps_and_reports_independent_free_disk_range() {
    let mut points = Vec::new();
    for index in 0..8i64 {
        let when = T - 60 * index;
        let used = (index as u64 + 1) * GIB;
        let free = (11 + index as u64) * GIB;
        let level = if index < 4 {
            Pressure::Normal
        } else {
            Pressure::Warning
        };
        points.push(SamplePoint::from_live(&live(when, level, used, free, 32.0)));
    }
    let outliers = vec![
        SamplePoint::from_live(&live(T + 1, Pressure::Critical, 40 * GIB, 20 * GIB, 32.0)),
        SamplePoint::from_live(&live(
            T - 86401,
            Pressure::Critical,
            42 * GIB,
            20 * GIB,
            32.0,
        )),
    ];
    let mut guarded = outliers;
    guarded.extend(points.clone());
    let evidence = evidence_for(&[], &guarded, T);
    assert_eq!(evidence.source, "Memory Guard");
    assert_eq!(evidence.normal, 4);
    assert_eq!(evidence.warning, 4);
    assert_eq!(evidence.critical, 0);
    let browser = evidence.groups.first().unwrap();
    assert_eq!(browser.normal_median, Some(5 * GIB / 2));
    assert_eq!(browser.warning_median, Some(13 * GIB / 2));
    assert_eq!(browser.difference(), Some(4 * GIB as i64));
    assert_eq!(evidence.free_disk.as_ref().unwrap().first_bytes, 18 * GIB);
    assert_eq!(evidence.free_disk.as_ref().unwrap().last_bytes, 11 * GIB);
    assert_eq!(evidence.swap.as_ref().unwrap().maximum_bytes, 8 * GIB);
    let sparse = evidence_for(&[points[0].clone(), points[6].clone()], &[], T);
    assert_eq!(sparse.source, "Strata");
    assert_eq!(sparse.groups.first().unwrap().normal_median, None);
    assert_eq!(sparse.groups.first().unwrap().difference(), None);
    let advice = Advice::make(
        &[],
        None,
        &Usage::default(),
        &Settings::default(),
        &evidence,
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    assert_eq!(advice.first().unwrap().owner.as_deref(), Some("Browser"));
}

#[test]
fn suggestions_require_inactivity_regeneration_and_absence_of_recent_or_running_apps() {
    let case = TempCase::new();
    let mut usage = Usage::default();
    usage.activate("Recent", T - 100);
    let mut settings = Settings::default();
    let ignored = synthetic(&case, "Ignored");
    settings.ignore = vec![ignored.id.clone()];
    let safe = synthetic(&case, "A");
    let ineligible = vec![
        synthetic(&case, "Recent"),
        synthetic_full(
            &case,
            "New",
            2 * GIB,
            29,
            None,
            Some(Cleanup::Dependencies),
            None,
            Kind::PNPM,
        ),
        synthetic(&case, "Browser"),
        synthetic_full(&case, "Protected", 2 * GIB, 45, None, None, None, Kind::PNPM),
        synthetic_full(
            &case,
            "Tiny",
            300,
            45,
            None,
            Some(Cleanup::Dependencies),
            None,
            Kind::PNPM,
        ),
        synthetic_full(
            &case,
            "Changed",
            2 * GIB,
            45,
            Some(T - 100),
            Some(Cleanup::Dependencies),
            None,
            Kind::PNPM,
        ),
        ignored,
    ];
    let evidence = evidence_for(&[], &[], T);
    let mut items = ineligible;
    items.push(safe.clone());
    let list = Advice::make(
        &items,
        Some(&default_live(T)),
        &usage,
        &settings,
        &evidence,
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let ids: Vec<String> = list.iter().flat_map(|a| a.item_ids.iter().cloned()).collect();
    assert_eq!(ids, vec![safe.id.clone()]);
    let workspace = list
        .iter()
        .find(|a| a.id == "clean-workspace")
        .expect("workspace cleanup");
    assert_eq!(workspace.bytes, Some(safe.bytes));
    settings.age = 60;
    assert!(Advice::make(
        &[safe],
        None,
        &usage,
        &settings,
        &evidence,
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    )
    .is_empty());
}

#[test]
fn reappearing_directory_is_reviewed_instead_of_automatically_recommending_another_cleanup() {
    let case = TempCase::new();
    let original = case.setup_node("A");
    let service = case.service();
    let mut event = service.send(&original).unwrap();
    case.file("A/node_modules/second", 6144);
    let id = FileIdentity::from_path(&original.path).unwrap();
    let current = synthetic_full(
        &case,
        "A",
        2 * GIB,
        45,
        Some(event.at + 1),
        Some(Cleanup::Dependencies),
        Some(id),
        Kind::PNPM,
    );
    assert_ne!(Some(id), original.identity);
    let time = event.at + 55 * 86400;
    let list = |events: &[Activity]| -> Vec<Advice> {
        let evidence = evidence_for(&[], &[], time);
        Advice::make(
            &[current.clone()],
            None,
            &Usage::default(),
            &Settings::default(),
            &evidence,
            events,
            time,
            &CapacityHistory::default(),
            &[],
            None,
        )
    };
    let first = list(&[event.clone()]);
    assert_eq!(first.first().unwrap().action, AdviceAction::Inspect);
    assert_eq!(first.first().unwrap().item_ids, vec![current.id.clone()]);
    event.restored = true;
    let restored = list(&[event]);
    assert!(!restored
        .first()
        .map(|a| a.id.starts_with("again-"))
        .unwrap_or(false));
}

#[test]
fn eligible_storage_is_bundled_by_cleanup_group_with_suggested_schedule_trash_rules() {
    let case = TempCase::new();
    let workspace_items = vec![
        synthetic_full(
            &case,
            "Alpha",
            3 * GIB,
            45,
            None,
            Some(Cleanup::Dependencies),
            None,
            Kind::PNPM,
        ),
        synthetic_full(
            &case,
            "Beta",
            2 * GIB,
            60,
            None,
            Some(Cleanup::Build),
            None,
            Kind::BUILDS,
        ),
        synthetic_full(
            &case,
            "Gamma",
            GIB,
            90,
            None,
            Some(Cleanup::Derived),
            None,
            Kind::BUILDS,
        ),
    ];
    let cache_items = vec![
        synthetic_full(
            &case,
            "CacheA",
            2 * GIB,
            45,
            None,
            Some(Cleanup::Cache),
            None,
            Kind::CACHES,
        ),
        synthetic_full(
            &case,
            "CacheB",
            GIB,
            45,
            None,
            Some(Cleanup::Cache),
            None,
            Kind::BUN,
        ),
    ];
    let mut items = workspace_items.clone();
    items.extend(cache_items.clone());
    let advice = Advice::make(
        &items,
        None,
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let workspace = advice
        .iter()
        .find(|a| a.id == "clean-workspace")
        .expect("workspace cleanup");
    assert_eq!(workspace.action, AdviceAction::Storage);
    assert_eq!(workspace.title, "休眠プロジェクトの依存・ビルド（3 件）を整理");
    assert_eq!(workspace.kind.as_deref(), Some(Kind::PNPM.as_str()));
    assert_eq!(workspace.bytes, Some(6 * GIB));
    assert_eq!(
        workspace.item_ids,
        vec![
            workspace_items[0].id.clone(),
            workspace_items[1].id.clone(),
            workspace_items[2].id.clone()
        ]
    );
    assert!(workspace.reason.contains("Alpha 3.0 GiB"));
    assert!(workspace.reason.contains("Beta 2.0 GiB"));
    assert!(workspace.reason.contains("Gamma 1.0 GiB"));
    let rule = workspace.suggested_rule.as_ref().expect("workspace rule");
    assert_eq!(rule.trigger, RuleTrigger::Schedule);
    assert_eq!(rule.action, RuleAction::Trash);
    assert_eq!(rule.action_min_age_days, Some(30));
    assert_eq!(rule.label, "古い成果物を定期整理");

    let cache = advice
        .iter()
        .find(|a| a.id == "clean-cache")
        .expect("cache cleanup");
    assert_eq!(cache.title, "再生成できる古いキャッシュ（2 件）を整理");
    assert_eq!(cache.kind.as_deref(), Some(Kind::CACHES.as_str()));
    assert_eq!(cache.bytes, Some(3 * GIB));
    assert_eq!(
        cache.item_ids,
        vec![cache_items[0].id.clone(), cache_items[1].id.clone()]
    );
    assert!(cache.reason.contains("CacheA 2.0 GiB"));
    assert!(cache.reason.contains("CacheB 1.0 GiB"));
    let rule = cache.suggested_rule.as_ref().expect("cache rule");
    assert_eq!(rule.trigger, RuleTrigger::Schedule);
    assert_eq!(rule.action, RuleAction::Trash);
    assert_eq!(rule.action_min_age_days, Some(30));
    assert_eq!(rule.label, "古いキャッシュを定期整理");

    let single = Advice::make(
        &[workspace_items[0].clone()],
        None,
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    assert_eq!(single[0].title, "Alpha の node_modules を整理");
    assert_eq!(
        single[0]
            .suggested_rule
            .as_ref()
            .unwrap()
            .action_min_age_days,
        Some(30)
    );
}

#[test]
fn package_store_covers_eligible_package_caches_and_removes_them_from_clean_cache() {
    let case = TempCase::new();
    let yarn = synthetic_full(
        &case,
        "Yarn",
        210 * MIB,
        45,
        None,
        Some(Cleanup::Cache),
        None,
        Kind::YARN,
    );
    let uv = synthetic_full(
        &case,
        "uv",
        3 * GIB,
        1,
        None,
        Some(Cleanup::Cache),
        None,
        Kind::PYTHON,
    );
    let old_cache = synthetic_full(
        &case,
        "OldCache",
        120 * MIB,
        45,
        None,
        Some(Cleanup::Cache),
        None,
        Kind::CACHES,
    );
    let advice = Advice::make(
        &[yarn.clone(), uv.clone(), old_cache.clone()],
        None,
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let packaged = advice
        .iter()
        .find(|a| a.signal.as_deref() == Some("package-store"))
        .expect("package store advice");
    assert_eq!(packaged.item_ids, vec![uv.id.clone(), yarn.id.clone()]);
    assert!(packaged
        .command
        .as_deref()
        .unwrap()
        .contains("yarn cache clean"));
    let clean_cache = advice
        .iter()
        .find(|a| a.id == "clean-cache")
        .expect("clean cache advice");
    assert_eq!(clean_cache.item_ids, vec![old_cache.id.clone()]);
    assert_eq!(clean_cache.bytes, Some(old_cache.bytes));
    assert!(!clean_cache.item_ids.contains(&yarn.id));
    assert!(!clean_cache.item_ids.contains(&uv.id));
}

#[test]
fn storage_advice_orders_strategic_then_urgent_then_impact() {
    let case = TempCase::new();
    let models = synthetic_full(&case, "Models", 20 * GIB, 1, None, None, None, Kind::MODELS);
    let media = synthetic_full(&case, "Media", 18 * GIB, 1, None, None, None, Kind::MEDIA);
    let sim_a = synthetic_full(&case, "SimA", 10 * GIB, 1, None, None, None, Kind::SIMULATORS);
    let sim_b = synthetic_full(&case, "SimB", 10 * GIB, 1, None, None, None, Kind::SIMULATORS);
    let uv = synthetic_full(
        &case,
        "uv",
        3 * GIB,
        1,
        None,
        Some(Cleanup::Cache),
        None,
        Kind::PYTHON,
    );
    let npm = synthetic_full(
        &case,
        "npm ストア",
        3 * GIB,
        1,
        None,
        Some(Cleanup::Cache),
        None,
        Kind::NPM,
    );
    let old_cache = synthetic_full(
        &case,
        "OldCache",
        210 * MIB,
        45,
        None,
        Some(Cleanup::Cache),
        None,
        Kind::CACHES,
    );
    let constrained = live(T, Pressure::Normal, GIB, 5 * GIB, 16.0);
    let advice = Advice::make(
        &[models, media, sim_a, sim_b, uv, npm, old_cache],
        Some(&constrained),
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let storage: Vec<&Advice> = advice
        .iter()
        .filter(|a| a.plan() == PlanMetric::Storage)
        .collect();
    let index = |id: &str| {
        storage
            .iter()
            .position(|a| a.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    assert!(
        storage.iter().all(|a| a.id != "strategy-offload"),
        "strategy-offload should not be emitted: {storage:?}"
    );
    assert!(index("strategy-cloud") < index("disk-free"));
    assert!(index("disk-free") < index("simulators"));
    assert!(index("simulators") < index("package-store"));
    assert!(index("package-store") < index("clean-cache"));
}

#[test]
fn disk_free_pressure_and_cpu_advice_attach_suggested_rules_and_runtime_context() {
    let case = TempCase::new();
    let low_free = live(T, Pressure::Normal, GIB, 5 * GIB, 16.0);
    let advice = Advice::make(
        &[],
        Some(&low_free),
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let free = advice
        .iter()
        .find(|a| a.id == "disk-free")
        .expect("disk free advice");
    let rule = free.suggested_rule.as_ref().unwrap();
    assert_eq!(rule.trigger, RuleTrigger::FreeDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.threshold, Some(5.0));
    assert_eq!(rule.window_minutes, Some(60));
    assert_eq!(rule.label, "空き容量の急減を監視");

    let mut pressured = live(T, Pressure::Warning, GIB, 20 * GIB, 16.0);
    pressured.rows[0].owner = "Browser".to_string();
    pressured.rows[0].memory = 2 * GIB;
    let mut second = pressured.rows[0].clone();
    second.pid = 101;
    second.memory = GIB;
    pressured.rows.push(second);
    let advice = Advice::make(
        &[synthetic(&case, "Unrelated")],
        Some(&pressured),
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let pressure = advice
        .iter()
        .find(|a| a.id == "pressure")
        .expect("pressure advice");
    assert!(pressure.reason.contains("2 プロセス"));
    assert!(pressure.reason.contains("3.0 GiB"));
    assert!(!pressure.next.contains("不要なタブを閉じます"));
    let rule = pressure.suggested_rule.as_ref().unwrap();
    assert_eq!(rule.trigger, RuleTrigger::MemoryDelta);
    assert_eq!(rule.action, RuleAction::Notify);
    assert_eq!(rule.target, "Browser");
    assert_eq!(rule.threshold, Some(2.0));
    assert_eq!(rule.window_minutes, Some(30));
    assert_eq!(rule.label, "メモリ急増を監視");

    let mut cpu_sample = live(T, Pressure::Normal, GIB, 20 * GIB, 16.0);
    cpu_sample.rows[0].adjustable = true;
    cpu_sample.rows[0].cpu = Some(8.0);
    let quiet = Advice::make(
        &[],
        Some(&cpu_sample),
        &Usage::default(),
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    assert!(!quiet.iter().any(|a| a.id == "load"));
    cpu_sample.rows[0].cpu = Some(12.0);
    let mut recent = Usage::default();
    recent.activate("Browser", T - 30);
    assert!(!Advice::make(
        &[],
        Some(&cpu_sample),
        &recent,
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    )
    .iter()
    .any(|a| a.id == "load"));
    let mut earlier = Usage::default();
    earlier.activate("Browser", T - 120);
    let measured = Advice::make(
        &[],
        Some(&cpu_sample),
        &earlier,
        &Settings::default(),
        &evidence_for(&[], &[], T),
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let load = measured
        .iter()
        .find(|a| a.id == "load")
        .expect("cpu load advice");
    let rule = load.suggested_rule.as_ref().unwrap();
    assert_eq!(rule.trigger, RuleTrigger::Cpu);
    assert_eq!(rule.action, RuleAction::Throttle);
    assert_eq!(rule.target, "Browser");
    assert_eq!(rule.threshold, Some(10.0));
    assert_eq!(rule.label, "高負荷を自動制限");
}

#[test]
fn concrete_runtime_memory_signals_are_ordered_before_generic_pressure() {
    let owner = "Leaky";
    let count = 25i64;
    let spacing = 480i64;
    let start = T - (count - 1) * spacing;
    let mut samples: Vec<SamplePoint> = Vec::new();
    for index in 0..count {
        let when = start + index * spacing;
        let memory = 2 * GIB + index as u64 * (2 * GIB / (count - 1) as u64);
        let mut sample = live(
            when,
            Pressure::Normal,
            2 * GIB,
            20 * GIB,
            16.0,
        );
        let mut row = sample.rows.remove(0);
        row.owner = owner.to_string();
        row.memory = memory;
        sample.rows.push(row);
        samples.push(SamplePoint::from_live(&sample));
    }
    let ev_points: Vec<SamplePoint> = (0..8)
        .map(|index| {
            let level = if index < 4 {
                Pressure::Normal
            } else {
                Pressure::Warning
            };
            let memory = if index < 4 { 3 * GIB } else { 6 * GIB };
            let mut sample = live(T - 60 * index as i64, level, 2 * GIB, 20 * GIB, 16.0);
            let mut row = sample.rows.remove(0);
            row.owner = "Browser".to_string();
            row.memory = memory;
            sample.rows.push(row);
            SamplePoint::from_live(&sample)
        })
        .collect();
    let evidence = PressureEvidence::new(&ev_points, "Strata", T);
    let current = live(T, Pressure::Normal, 2 * GIB, 20 * GIB, 16.0);
    let mut current_row = current.rows[0].clone();
    current_row.owner = owner.to_string();
    current_row.memory = 4 * GIB;
    let mut current = current;
    current.rows = vec![current_row];
    let advice = Advice::make(
        &[],
        Some(&current),
        &Usage::default(),
        &Settings::default(),
        &evidence,
        &[],
        T,
        &CapacityHistory::default(),
        &samples,
        None,
    );
    let memory: Vec<&Advice> = advice
        .iter()
        .filter(|a| a.plan() == PlanMetric::Memory)
        .collect();
    assert_eq!(memory.first().unwrap().signal.as_deref(), Some("memory-leak"));
    assert_eq!(memory.last().unwrap().id, "pressure");
    assert_eq!(memory.last().unwrap().owner.as_deref(), Some("Browser"));
}

#[test]
fn rule_must_remain_above_threshold_without_gaps_and_only_fires_once_per_episode() {
    let mut evaluator = RuleEvaluator::new();
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        "Browser",
        15.0,
        30,
        true,
        RuleAction::Throttle,
    );
    let check = |evaluator: &mut RuleEvaluator, rule: &Rule, elapsed: i64, load: f64| -> Option<String> {
        let sample = live(T + elapsed, Pressure::Normal, GIB, 20 * GIB, load);
        evaluator.check(rule, Some(&sample), None, &[], T + elapsed)
    };
    assert!(rule.valid());
    assert!(check(&mut evaluator, &rule, 0, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 10, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 45, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 60, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 75, 32.0).is_some());
    assert!(check(&mut evaluator, &rule, 85, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 95, 2.0).is_none());
    rule.last = Some(T + 75);
    assert!(check(&mut evaluator, &rule, 100, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 115, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 130, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 675, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 685, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 695, 32.0).is_none());
    assert!(check(&mut evaluator, &rule, 705, 32.0).is_some());
    rule.target = String::new();
    assert!(!rule.valid());
    rule.target = "Browser".to_string();
    rule.seconds = 0;
    assert!(!rule.valid());
    rule.seconds = 30;
    rule.action = RuleAction::Notify;
    rule.threshold = 101.0;
    assert!(!rule.valid());
}

#[test]
fn free_pressure_and_storage_rules_use_matching_inputs() {
    let case = TempCase::new();
    let mut evaluator = RuleEvaluator::new();
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        10,
        true,
        RuleAction::Notify,
    );
    assert!(evaluator
        .check(&rule, Some(&default_live(T)), None, &[], T)
        .is_some());
    assert!(evaluator
        .check(&rule, Some(&default_live(T + 1)), None, &[], T + 1)
        .is_none());
    evaluator.reset(&rule.id);
    rule.trigger = RuleTrigger::Pressure;
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T, Pressure::Warning, GIB, 20 * GIB, 32.0)),
            None,
            &[],
            T
        )
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T + 7, Pressure::Normal, GIB, 20 * GIB, 32.0)),
            None,
            &[],
            T + 7
        )
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T + 10, Pressure::Critical, GIB, 20 * GIB, 32.0)),
            None,
            &[],
            T + 10
        )
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T + 20, Pressure::Warning, GIB, 20 * GIB, 32.0)),
            None,
            &[],
            T + 20
        )
        .is_some());
    evaluator.reset(&rule.id);
    rule.trigger = RuleTrigger::Storage;
    rule.target = "pnpm".to_string();
    rule.threshold = 2.0;
    assert!(evaluator
        .check(&rule, Some(&default_live(T)), None, &[], T)
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            None,
            Some(&[synthetic_full(
                &case,
                "A",
                GIB,
                45,
                None,
                Some(Cleanup::Dependencies),
                None,
                Kind::PNPM
            )]),
            &[],
            T
        )
        .is_none());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic(&case, "A")]), &[], T)
        .is_some());
    evaluator.reset(&rule.id);
    rule.storage_owner = Some("App".to_string());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic(&case, "Other")]), &[], T)
        .is_none());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic(&case, "App")]), &[], T)
        .is_some());
    assert!(rule.title().contains("App の pnpm"));
    rule.target = "unknown".to_string();
    assert!(!rule.valid());
}

#[test]
fn plan_groups_keep_storage_review_separate_from_eligible_cleanup() {
    let case = TempCase::new();
    let mut sample = live(T, Pressure::Warning, GIB, 5 * GIB, 32.0);
    sample.rows[0].adjustable = true;
    let clean = synthetic(&case, "Unused");
    let mut review = synthetic_full(
        &case,
        "Review",
        5 * GIB,
        45,
        None,
        None,
        None,
        Kind::BUILDS,
    );
    review.inactive_bytes = Some(InactiveBytes {
        at_least30d: 5 * GIB,
        ..InactiveBytes::default()
    });
    let evidence = evidence_for(&[], &[], T);
    let advice = Advice::make(
        &[clean.clone(), review],
        Some(&sample),
        &Usage::default(),
        &Settings::default(),
        &evidence,
        &[],
        T,
        &CapacityHistory::default(),
        &[],
        None,
    );
    let plans = Advice::grouped(&advice);
    let storage = plans.get("storage").unwrap();
    assert_eq!(
        storage.iter().map(|a| a.action).collect::<Vec<_>>(),
        vec![
            AdviceAction::Free,
            AdviceAction::Inspect,
            AdviceAction::Storage
        ]
    );
    let cleanup_ids: Vec<String> = storage
        .iter()
        .filter(|a| a.action == AdviceAction::Storage)
        .flat_map(|a| a.item_ids.iter().cloned())
        .collect();
    assert_eq!(cleanup_ids, vec![clean.id.clone()]);
    assert_eq!(
        plans
            .get("memory")
            .unwrap()
            .iter()
            .map(|a| a.action)
            .collect::<Vec<_>>(),
        vec![AdviceAction::Memory]
    );
    assert_eq!(
        plans
            .get("cpu")
            .unwrap()
            .iter()
            .map(|a| a.action)
            .collect::<Vec<_>>(),
        vec![AdviceAction::Cpu]
    );
    let total: usize = plans.values().map(|list| list.len()).sum();
    assert_eq!(total, advice.len());
    let keys: std::collections::HashSet<String> = Advice::grouped(&[]).keys().cloned().collect();
    assert_eq!(
        keys,
        ["storage", "memory", "cpu"]
            .into_iter()
            .map(String::from)
            .collect()
    );
}

#[test]
fn scoped_reports_only_include_suggestions_from_the_selected_plan() {
    let case = TempCase::new();
    let mut sample = live(T, Pressure::Warning, GIB, 5 * GIB, 32.0);
    sample.rows[0].adjustable = true;
    let history = evidence_for(&[], &[], T);
    let items = vec![synthetic(&case, "A")];
    let report = |plan: Option<PlanMetric>, displayed: Option<Vec<Advice>>| -> Report {
        let options = ReportOptions {
            plan,
            displayed_advice: displayed,
            ..ReportOptions::default()
        };
        Report::with_options(
            None,
            &items,
            &sample,
            &Settings::default(),
            &Usage::default(),
            &history,
            options,
        )
    };
    let all = report(None, None);
    let plans: std::collections::HashSet<&'static str> =
        all.advice.iter().map(|a| a.plan().as_str()).collect();
    assert_eq!(plans.len(), 3);
    for metric in PlanMetric::all() {
        let selected = report(Some(*metric), None);
        assert_eq!(selected.selected_bytes, all.selected_bytes);
        let expected: Vec<String> = all
            .advice
            .iter()
            .filter(|a| a.plan() == *metric)
            .map(|a| a.id.clone())
            .collect();
        let actual: Vec<String> = selected.advice.iter().map(|a| a.id.clone()).collect();
        assert_eq!(actual, expected);
        assert!(selected.text().contains(&format!("{}の提案", metric.label())));
        let encoded = serde_json::to_value(&selected).unwrap();
        assert_eq!(encoded["plan"], metric.as_str());
    }
    let none = report(Some(PlanMetric::Cpu), Some(Vec::new()));
    assert!(none.advice.is_empty());
    assert!(none.text().contains("現在、提案はありません"));
    let unscoped = serde_json::to_value(&all).unwrap();
    assert!(unscoped.get("plan").is_none());
}

#[test]
fn report_contains_exact_selected_totals_and_does_not_include_paths_by_default() {
    let case = TempCase::new();
    let _ = case.setup_node("App");
    case.file("App/movie.mp4", 6144);
    let scan = case.scan();
    let history = evidence_for(&[], &[], T);
    let mut usage = Usage::default();
    usage.activate("App", T - 10);
    let selected: Vec<StorageItem> = scan
        .items
        .iter()
        .filter(|item| item.kind == Kind::PNPM)
        .cloned()
        .collect();
    let report = Report::new(
        Some(&scan),
        &selected,
        &default_live(T),
        &Settings::default(),
        &usage,
        &history,
    );
    assert_eq!(report.selected_bytes, selected.first().unwrap().bytes);
    assert_eq!(report.selected_items, 1);
    assert_eq!(report.owners.first().unwrap().label, "App");
    assert_eq!(report.kinds.first().unwrap().label, "pnpm");
    assert_eq!(
        report.intersections.first().unwrap().bytes,
        selected.first().unwrap().bytes
    );
    assert_eq!(
        report
            .intersections
            .first()
            .unwrap()
            .activity
            .days_represented_by_file_atimes_30d,
        Some(1)
    );
    assert_eq!(
        report.kinds.first().unwrap().activity.latest_file_access,
        selected.first().unwrap().accessed
    );
    assert!(report.folders.first().unwrap().folder_id.is_some());
    assert_eq!(report.measured_processes_cpu_percent, Some(16.0));
    assert_eq!(report.cpu_percent_of_machine, Some(32.0));
    assert_eq!(
        report.items.first().unwrap().foreground_switches_30d,
        Some(1)
    );
    let value = serde_json::to_value(&report).unwrap();
    let entries = value["items"].as_array().unwrap();
    assert!(entries.first().unwrap().get("path").is_none());
    assert!(report.text().contains("pnpm"));
    let expanded = Report::with_options(
        Some(&scan),
        &selected,
        &default_live(T),
        &Settings::default(),
        &usage,
        &history,
        ReportOptions {
            paths: true,
            ..ReportOptions::default()
        },
    );
    assert_eq!(
        expanded.items.first().unwrap().path,
        selected.first().map(|item| compact(&item.path))
    );
}

#[test]
fn history_window_and_foreground_counts() {
    let mut usage = Usage::default();
    usage.activate("Editor", T - 31 * 86400);
    usage.activate("Maps", T - 368 * 86400);
    usage.activate("Editor", T - 600);
    usage.activate("Editor", T);
    assert_eq!(usage.counts().get("Editor").copied(), Some(2));
    assert!(usage.last.get("Maps").is_none());
    assert_eq!(usage.last.get("Editor").copied(), Some(T));
}


#[test]
fn memory_free_requires_sustained_shortage_and_resets() {
    let mut evaluator = RuleEvaluator::new();
    let rule = Rule::new(
        new_uuid(),
        RuleTrigger::MemoryFree,
        "",
        5.0,
        10,
        true,
        RuleAction::Notify,
    );
    assert!(rule.valid());
    let low = |at: i64, used: u64| {
        let mut sample = live(at, Pressure::Normal, GIB, 20 * GIB, 32.0);
        sample.used = used;
        sample
    };
    let shortage = low(T, 20 * GIB);
    assert!(evaluator.check(&rule, Some(&shortage), None, &[], T).is_none());
    assert!(evaluator
        .check(&rule, Some(&shortage), None, &[], T + 5)
        .is_none());
    assert!(evaluator
        .check(&rule, Some(&shortage), None, &[], T + 10)
        .is_some());
    assert!(evaluator
        .check(&rule, Some(&shortage), None, &[], T + 15)
        .is_none());
    let recovered = low(T + 16, 10 * GIB);
    assert!(evaluator
        .check(&rule, Some(&recovered), None, &[], T + 16)
        .is_none());
    let shortage_again = low(T + 20, 21 * GIB);
    assert!(evaluator
        .check(&rule, Some(&shortage_again), None, &[], T + 20)
        .is_none());
    assert!(evaluator
        .check(&rule, Some(&shortage_again), None, &[], T + 30)
        .is_some());
}

#[test]
fn memory_delta_uses_history_for_whole_machine_and_per_app() {
    let mut before = live(T, Pressure::Normal, GIB, 20 * GIB, 32.0);
    before.used = 10 * GIB;
    let after_at = T + 1200;
    let mut after = live(after_at, Pressure::Normal, GIB, 20 * GIB, 32.0);
    after.used = 12 * GIB;
    let points = vec![SamplePoint::from_live(&before)];

    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::MemoryDelta,
        "",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    rule.window_minutes = Some(20);
    assert!(rule.valid());
    let mut evaluator = RuleEvaluator::new();
    assert!(evaluator
        .check(&rule, Some(&after), None, &points, after_at)
        .is_some());

    let mut small = after.clone();
    small.used = 10 * GIB + 512 * MIB;
    let mut quiet = RuleEvaluator::new();
    assert!(quiet
        .check(&rule, Some(&small), None, &points, after_at)
        .is_none());

    let mut before_app = live(T, Pressure::Normal, GIB, 20 * GIB, 32.0);
    before_app.rows[0].memory = GIB;
    let app_points = vec![SamplePoint::from_live(&before_app)];
    let mut after_app = live(after_at, Pressure::Normal, GIB, 20 * GIB, 32.0);
    after_app.rows[0].memory = 3 * GIB;
    let mut app_rule = Rule::new(
        new_uuid(),
        RuleTrigger::MemoryDelta,
        "Browser",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    app_rule.window_minutes = Some(20);
    assert!(app_rule.valid());
    let mut app_evaluator = RuleEvaluator::new();
    assert!(app_evaluator
        .check(&app_rule, Some(&after_app), None, &app_points, after_at)
        .is_some());
}

#[test]
fn free_delta_detects_disk_free_drop_over_window() {
    let before = live(T, Pressure::Normal, GIB, 20 * GIB, 32.0);
    let points = vec![SamplePoint::from_live(&before)];
    let after_at = T + 3600;
    let after = live(after_at, Pressure::Normal, GIB, 17 * GIB, 32.0);
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::FreeDelta,
        "",
        2.0,
        1,
        true,
        RuleAction::Notify,
    );
    rule.window_minutes = Some(60);
    assert!(rule.valid());
    let mut evaluator = RuleEvaluator::new();
    assert!(evaluator
        .check(&rule, Some(&after), None, &points, after_at)
        .is_some());

    let small = live(after_at, Pressure::Normal, GIB, 20 * GIB - 512 * MIB, 32.0);
    let mut quiet = RuleEvaluator::new();
    assert!(quiet
        .check(&rule, Some(&small), None, &points, after_at)
        .is_none());
}

#[test]
fn storage_delta_sums_positive_item_deltas() {
    let case = TempCase::new();
    let mut first = synthetic(&case, "A");
    first.delta = Some(GIB as i64);
    let mut second = synthetic(&case, "B");
    second.delta = Some(GIB as i64);
    let mut shrink = synthetic(&case, "C");
    shrink.delta = Some(-(5 * GIB as i64));
    let items = vec![first, second, shrink];
    let rule = Rule::new(
        new_uuid(),
        RuleTrigger::StorageDelta,
        "pnpm",
        2.0,
        1,
        true,
        RuleAction::Notify,
    );
    assert!(rule.valid());
    let mut evaluator = RuleEvaluator::new();
    assert!(evaluator
        .check(&rule, None, Some(&items), &[], T)
        .is_some());

    let mut higher = rule.clone();
    higher.threshold = 3.0;
    let mut quiet = RuleEvaluator::new();
    assert!(quiet
        .check(&higher, None, Some(&items), &[], T)
        .is_none());
}

#[test]
fn schedule_rules_fire_daily_and_interval() {
    let scheduled = Local
        .with_ymd_and_hms(2026, 1, 15, 9, 30, 0)
        .single()
        .unwrap()
        .timestamp();
    let mut daily = Rule::new(
        new_uuid(),
        RuleTrigger::Schedule,
        "",
        0.0,
        1,
        true,
        RuleAction::Notify,
    );
    daily.schedule_kind = Some(ScheduleKind::Daily);
    daily.schedule_hour = Some(9);
    daily.schedule_minute = Some(30);
    assert!(daily.valid());
    assert_eq!(initial_last_for_schedule(&daily, scheduled - 1), None);
    assert_eq!(
        initial_last_for_schedule(&daily, scheduled),
        Some(scheduled)
    );
    let mut evaluator = RuleEvaluator::new();
    assert!(evaluator
        .check(&daily, None, None, &[], scheduled - 1)
        .is_none());
    let first = evaluator
        .check(&daily, None, None, &[], scheduled)
        .unwrap();
    assert!(first.contains("09:30"));
    assert!(evaluator
        .check(&daily, None, None, &[], scheduled + 30)
        .is_none());
    let mut fired = daily.clone();
    fired.last = Some(scheduled);
    assert!(evaluator
        .check(&fired, None, None, &[], scheduled + 30)
        .is_none());
    let next = Local
        .with_ymd_and_hms(2026, 1, 16, 9, 30, 0)
        .single()
        .unwrap()
        .timestamp();
    assert!(evaluator
        .check(&fired, None, None, &[], next)
        .is_some());

    let late = initial_last_for_schedule(&daily, scheduled + 60);
    assert_eq!(late, Some(scheduled + 60));
    let mut skipped = daily.clone();
    skipped.last = late;
    let mut late_evaluator = RuleEvaluator::new();
    assert!(late_evaluator
        .check(&skipped, None, None, &[], scheduled + 120)
        .is_none());
    assert!(late_evaluator
        .check(&skipped, None, None, &[], next)
        .is_some());

    daily.schedule_hour = Some(24);
    assert!(!daily.valid());
    daily.schedule_hour = Some(9);
    daily.schedule_minute = Some(60);
    assert!(!daily.valid());
    daily.schedule_minute = Some(30);
    daily.schedule_kind = None;
    assert!(!daily.valid());

    let mut interval = Rule::new(
        new_uuid(),
        RuleTrigger::Schedule,
        "",
        0.0,
        1,
        true,
        RuleAction::Notify,
    );
    interval.schedule_kind = Some(ScheduleKind::Interval);
    interval.interval_minutes = Some(10);
    assert!(interval.valid());
    assert_eq!(initial_last_for_schedule(&interval, T), Some(T));
    let mut interval_evaluator = RuleEvaluator::new();
    assert!(interval_evaluator
        .check(&interval, None, None, &[], T)
        .is_none());
    assert!(interval_evaluator
        .check(&interval, None, None, &[], T + 599)
        .is_none());
    assert!(interval_evaluator
        .check(&interval, None, None, &[], T + 600)
        .is_some());
    assert!(interval_evaluator
        .check(&interval, None, None, &[], T + 601)
        .is_none());
    let mut with_last = interval.clone();
    with_last.last = Some(T + 600);
    let mut last_evaluator = RuleEvaluator::new();
    assert!(last_evaluator
        .check(&with_last, None, None, &[], T + 1199)
        .is_none());
    assert!(last_evaluator
        .check(&with_last, None, None, &[], T + 1200)
        .is_some());
    interval.interval_minutes = Some(0);
    assert!(!interval.valid());
    interval.interval_minutes = Some(10081);
    assert!(!interval.valid());
}

#[test]
fn rule_actions_validate_resolve_targets_and_match_rows_and_items() {
    assert_eq!(RuleAction::default(), RuleAction::Notify);

    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::MemoryDelta,
        "",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    rule.window_minutes = Some(30);
    assert!(rule.valid());
    rule.action = RuleAction::Throttle;
    assert!(!rule.valid());
    assert_eq!(rule.effective_process_target(), None);
    rule.action_target = Some("Worker".to_string());
    assert!(rule.valid());
    assert_eq!(rule.effective_process_target(), Some(("Worker", None)));
    rule.action_owner_id = Some("0123456789abcdef0123".to_string());
    assert!(rule.valid());
    assert_eq!(
        rule.effective_process_target(),
        Some(("Worker", Some("0123456789abcdef0123")))
    );
    rule.action_target = None;
    rule.action_owner_id = None;
    rule.target = "Browser".to_string();
    assert_eq!(
        rule.effective_process_target(),
        Some(("Browser", None))
    );
    rule.action = RuleAction::Quit;
    assert!(rule.valid());
    rule.trigger = RuleTrigger::Free;
    rule.target = "Browser".to_string();
    assert!(!rule.valid());
    rule.action_target = Some("Browser".to_string());
    assert!(rule.valid());
    rule.action_target = None;
    rule.trigger = RuleTrigger::Cpu;
    rule.target = "Browser".to_string();
    rule.threshold = 4.0;
    rule.seconds = 60;
    rule.action = RuleAction::Quit;
    assert!(rule.valid());
    let title = rule.title();
    assert!(title.contains("Browser"));
    assert!(title.contains('→'));
    assert!(title.contains("終了"));
    rule.action = RuleAction::Notify;
    assert!(!rule.title().contains('→'));

    let mut trash = Rule::new(
        new_uuid(),
        RuleTrigger::Storage,
        "",
        2.0,
        1,
        true,
        RuleAction::Trash,
    );
    assert!(trash.valid());
    trash.action_target = Some("unknown".to_string());
    assert!(!trash.valid());
    trash.action_target = Some("pnpm".to_string());
    assert!(trash.valid());
    trash.action_min_age_days = Some(3651);
    assert!(!trash.valid());
    trash.action_min_age_days = Some(-1);
    assert!(!trash.valid());
    trash.action_min_age_days = Some(3650);
    assert!(trash.valid());

    let mut row = live(T, Pressure::Normal, GIB, 20 * GIB, 32.0)
        .rows
        .remove(0);
    row.owner = "Worker".to_string();
    let classification =
        Classification::resource_high(Entity::Application, "one", "test");
    row.classification = Some(classification.clone());
    let mut process_rule = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        1,
        true,
        RuleAction::Throttle,
    );
    process_rule.action_target = Some("Worker".to_string());
    assert!(process_rule.matches_action_row(&row));
    let mut other = row.clone();
    other.owner = "Other".to_string();
    assert!(!process_rule.matches_action_row(&other));
    process_rule.action_target = Some("Other".to_string());
    assert!(process_rule.matches_action_row(&other));
    process_rule.action_target = Some("Worker".to_string());
    process_rule.action_owner_id = Some(classification.id.clone());
    assert!(process_rule.matches_action_row(&row));
    assert!(process_rule.matches_action_row(&other));
    let notify = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        "Worker",
        4.0,
        60,
        true,
        RuleAction::Notify,
    );
    assert!(!notify.matches_action_row(&row));

    let case = TempCase::new();
    let app = synthetic(&case, "App");
    let mut item_rule = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        1,
        true,
        RuleAction::Trash,
    );
    item_rule.action_owner = Some("App".to_string());
    item_rule.action_target = Some("pnpm".to_string());
    item_rule.action_min_age_days = Some(30);
    assert!(item_rule.matches_action_item(&app, T));
    item_rule.action_min_age_days = Some(60);
    assert!(!item_rule.matches_action_item(&app, T));
    item_rule.action_min_age_days = Some(30);
    item_rule.action_target = Some("キャッシュ".to_string());
    assert!(!item_rule.matches_action_item(&app, T));
    item_rule.action_target = Some("pnpm".to_string());
    item_rule.action_owner = Some("Other".to_string());
    assert!(!item_rule.matches_action_item(&app, T));
    item_rule.action_owner = Some("App".to_string());
    let no_cleanup =
        synthetic_full(&case, "App", 2 * GIB, 45, None, None, None, Kind::PNPM);
    assert!(!item_rule.matches_action_item(&no_cleanup, T));
    let mut partial = app.clone();
    partial.partial = true;
    assert!(!item_rule.matches_action_item(&partial, T));
    let mut protected = app.clone();
    protected.path = format!("{}/state/item", LocalStore::user_root());
    assert!(!item_rule.matches_action_item(&protected, T));

    let mut classified = app.clone();
    classified.owner = "Display".to_string();
    let project =
        Classification::resource_high(Entity::Project, "/tmp/app", "test");
    classified.classification = Some(project.clone());
    let mut by_id = item_rule.clone();
    by_id.action_owner = Some("Different".to_string());
    by_id.action_owner_id = Some(project.id.clone());
    assert!(by_id.matches_action_item(&classified, T));

    let mut inherited = Rule::new(
        new_uuid(),
        RuleTrigger::Storage,
        "pnpm",
        1.0,
        1,
        true,
        RuleAction::Trash,
    );
    inherited.storage_owner = Some("App".to_string());
    assert!(inherited.matches_action_item(&app, T));
    assert!(!inherited.matches_action_item(&synthetic(&case, "Other"), T));

    let mut notify_item = item_rule.clone();
    notify_item.action = RuleAction::Notify;
    assert!(!notify_item.matches_action_item(&app, T));

    let mut scan = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        1,
        true,
        RuleAction::Notify,
    );
    assert!(!scan.needs_storage_scan());
    scan.action = RuleAction::Trash;
    assert!(scan.needs_storage_scan());
    scan.enabled = false;
    assert!(!scan.needs_storage_scan());
    scan.enabled = true;
    scan.action = RuleAction::Notify;
    scan.trigger = RuleTrigger::Storage;
    assert!(scan.needs_storage_scan());
    scan.trigger = RuleTrigger::StorageDelta;
    assert!(scan.needs_storage_scan());
}

#[test]
fn delete_rule_action_validates_scans_binds_and_round_trips_json() {
    let case = TempCase::new();
    let app = synthetic(&case, "App");
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::Storage,
        "",
        2.0,
        1,
        true,
        RuleAction::Delete,
    );
    assert!(rule.valid());
    assert!(rule.needs_storage_scan());
    assert_eq!(rule.action_summary(), "対象の項目を完全に削除");
    assert!(rule.title().contains("完全に削除"));
    rule.action_target = Some("unknown".to_string());
    assert!(!rule.valid());
    rule.action_target = Some("pnpm".to_string());
    assert!(rule.valid());
    rule.action_min_age_days = Some(3651);
    assert!(!rule.valid());
    rule.action_min_age_days = Some(-1);
    assert!(!rule.valid());
    rule.action_min_age_days = Some(30);
    assert!(rule.valid());
    rule.action_owner_id = Some("0123456789abcdef0123".to_string());
    assert!(rule.valid());
    rule.action_owner_id = None;
    assert!(rule.matches_action_item(&app, T));
    rule.action_min_age_days = Some(60);
    assert!(!rule.matches_action_item(&app, T));
    rule.action_min_age_days = Some(30);
    let no_cleanup =
        synthetic_full(&case, "App", 2 * GIB, 45, None, None, None, Kind::PNPM);
    assert!(!rule.matches_action_item(&no_cleanup, T));

    let mut bound = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        1,
        true,
        RuleAction::Delete,
    );
    let item_class =
        Classification::resource_high(Entity::Project, "/tmp/app", "test");
    let mut classified = app.clone();
    classified.classification = Some(item_class.clone());
    bound.action_owner = Some("App".to_string());
    bound.bind(None, &[classified], &[]).unwrap();
    assert_eq!(bound.action_owner_id, Some(item_class.id.clone()));

    let mut encoded_rule = Rule::new(
        new_uuid(),
        RuleTrigger::Storage,
        "pnpm",
        1.0,
        1,
        true,
        RuleAction::Delete,
    );
    encoded_rule.action_min_age_days = Some(14);
    let value = serde_json::to_value(&encoded_rule).unwrap();
    assert_eq!(value["action"], "delete");
    let back: Rule = serde_json::from_value(value).unwrap();
    assert_eq!(back, encoded_rule);

    let mut notify_scan = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        1,
        true,
        RuleAction::Notify,
    );
    assert!(!notify_scan.needs_storage_scan());
    notify_scan.action = RuleAction::Delete;
    assert!(notify_scan.needs_storage_scan());
    notify_scan.enabled = false;
    assert!(!notify_scan.needs_storage_scan());
}

#[test]
fn bind_supports_new_triggers_and_actions_without_requiring_running_targets() {
    let case = TempCase::new();
    let mut item = synthetic(&case, "App");
    let item_class =
        Classification::resource_high(Entity::Project, "/tmp/app", "test");
    item.classification = Some(item_class.clone());
    let mut row = live(T, Pressure::Normal, GIB, 20 * GIB, 32.0)
        .rows
        .remove(0);
    row.owner = "App".to_string();
    let row_class =
        Classification::resource_high(Entity::Application, "app", "test");
    row.classification = Some(row_class.clone());

    let mut cpu = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        "App",
        4.0,
        60,
        true,
        RuleAction::Throttle,
    );
    cpu.action_target = Some("App".to_string());
    cpu.bind(None, &[], &[row.clone()]).unwrap();
    assert_eq!(cpu.owner_id, Some(row_class.id.clone()));
    assert_eq!(cpu.action_owner_id, Some(row_class.id.clone()));
    assert!(cpu.valid());

    let mut trash = Rule::new(
        new_uuid(),
        RuleTrigger::Free,
        "",
        20.0,
        1,
        true,
        RuleAction::Trash,
    );
    trash.action_owner = Some("App".to_string());
    trash.bind(None, &[item.clone()], &[]).unwrap();
    assert_eq!(trash.action_owner_id, Some(item_class.id.clone()));

    let mut missing = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        "Missing",
        4.0,
        60,
        true,
        RuleAction::Quit,
    );
    missing.action_target = Some("MissingAction".to_string());
    missing.bind(None, &[], &[]).unwrap();
    assert_eq!(missing.owner_id, None);
    assert_eq!(missing.action_owner_id, None);

    let mut previous = missing.clone();
    previous.owner_id = Some("0123456789abcdef0123".to_string());
    previous.action_owner_id = Some("ffffffffffffffffffff".to_string());
    let mut updated = previous.clone();
    updated.bind(Some(&previous), &[], &[]).unwrap();
    assert_eq!(updated.owner_id, previous.owner_id);
    assert_eq!(updated.action_owner_id, previous.action_owner_id);

    let mut row2 = row.clone();
    row2.classification =
        Some(Classification::resource_high(Entity::Application, "other", "test"));
    let mut ambiguous = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        "App",
        4.0,
        60,
        true,
        RuleAction::Notify,
    );
    let error = ambiguous
        .bind(None, &[], &[row.clone(), row2])
        .unwrap_err();
    assert!(error.message.contains("一意"));

    let mut storage = Rule::new(
        new_uuid(),
        RuleTrigger::StorageDelta,
        "pnpm",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    storage.storage_owner = Some("App".to_string());
    storage.bind(None, &[item.clone()], &[]).unwrap();
    assert_eq!(storage.owner_id, Some(item_class.id.clone()));

    let mut memory = Rule::new(
        new_uuid(),
        RuleTrigger::MemoryDelta,
        "App",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    memory.window_minutes = Some(30);
    memory.bind(None, &[], &[row.clone()]).unwrap();
    assert_eq!(memory.owner_id, Some(row_class.id.clone()));
}

#[test]
fn rule_action_json_round_trip_and_legacy_defaults() {
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::MemoryDelta,
        "Browser",
        2.5,
        30,
        true,
        RuleAction::Trash,
    );
    rule.window_minutes = Some(45);
    rule.action_target = Some("pnpm".to_string());
    rule.action_owner = Some("App".to_string());
    rule.action_owner_id = Some("0123456789abcdef0123".to_string());
    rule.action_min_age_days = Some(10);
    rule.last = Some(T);
    let value = serde_json::to_value(&rule).unwrap();
    assert_eq!(value["action"], "trash");
    assert_eq!(value["windowMinutes"], 45);
    assert_eq!(value["actionTarget"], "pnpm");
    assert_eq!(value["actionOwner"], "App");
    assert_eq!(value["actionOwnerID"], "0123456789abcdef0123");
    assert_eq!(value["actionMinAgeDays"], 10);
    assert!(value.get("scheduleKind").is_none());
    let back: Rule = serde_json::from_value(value).unwrap();
    assert_eq!(back, rule);

    let legacy = serde_json::json!({
        "id": new_uuid(),
        "trigger": "cpu",
        "target": "Browser",
        "threshold": 15.0,
        "seconds": 30,
        "enabled": true,
        "last": T,
    });
    let decoded: Rule = serde_json::from_value(legacy).unwrap();
    assert_eq!(decoded.action, RuleAction::Notify);
    let encoded = serde_json::to_value(&decoded).unwrap();
    assert_eq!(encoded["action"], "notify");
    assert!(encoded.get("windowMinutes").is_none());
    assert!(encoded.get("scheduleKind").is_none());

    let mut daily = Rule::new(
        new_uuid(),
        RuleTrigger::Schedule,
        "",
        0.0,
        1,
        true,
        RuleAction::Notify,
    );
    daily.schedule_kind = Some(ScheduleKind::Daily);
    daily.schedule_hour = Some(7);
    daily.schedule_minute = Some(5);
    daily.interval_minutes = None;
    let encoded = serde_json::to_value(&daily).unwrap();
    assert_eq!(encoded["trigger"], "schedule");
    assert_eq!(encoded["scheduleKind"], "daily");
    assert_eq!(encoded["scheduleHour"], 7);
    assert_eq!(encoded["scheduleMinute"], 5);
    assert_eq!(encoded["action"], "notify");
}

#[test]
fn command_action_validates_script_and_round_trips_json() {
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::Schedule,
        "",
        0.0,
        1,
        true,
        RuleAction::Command,
    );
    rule.schedule_kind = Some(ScheduleKind::Daily);
    rule.schedule_hour = Some(1);
    rule.schedule_minute = Some(0);
    assert!(!rule.valid());
    rule.action_command = Some("   \n ".to_string());
    assert!(!rule.valid());
    rule.action_command = Some("#!/bin/sh\necho ok".to_string());
    assert!(rule.valid());
    assert_eq!(rule.action_summary(), "コードを実行");
    assert!(rule.title().contains("コードを実行"));
    rule.action_owner_id = Some("0123456789abcdef0123".to_string());
    assert!(!rule.valid());
    rule.action_owner_id = None;
    rule.action_command = Some(format!("#!{}", "a".repeat(16384)));
    assert!(!rule.valid());
    rule.action_command = Some("#!/usr/bin/env python3\nprint('ok')".to_string());
    let value = serde_json::to_value(&rule).unwrap();
    assert_eq!(value["action"], "command");
    assert_eq!(value["actionCommand"], "#!/usr/bin/env python3\nprint('ok')");
    let decoded: Rule = serde_json::from_value(value).unwrap();
    assert_eq!(decoded, rule);

    let legacy = serde_json::json!({
        "id": new_uuid(),
        "trigger": "schedule",
        "threshold": 0.0,
        "seconds": 1,
        "enabled": true,
        "action": "command",
        "scheduleKind": "daily",
        "scheduleHour": 1,
        "scheduleMinute": 0,
    });
    let decoded: Rule = serde_json::from_value(legacy).unwrap();
    assert_eq!(decoded.action_command, None);
    assert!(!decoded.valid());
}
