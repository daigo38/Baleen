mod common;

use common::TempCase;
use strata_core::platform::WalkStats;
use strata_core::*;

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
    assert_eq!(list.first().unwrap().bytes, Some(safe.bytes));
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
fn rule_must_remain_above_threshold_without_gaps_and_only_fires_once_per_episode() {
    let mut evaluator = RuleEvaluator::new();
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        "Browser",
        15.0,
        30,
        true,
        true,
    );
    let check = |evaluator: &mut RuleEvaluator, rule: &Rule, elapsed: i64, load: f64| -> Option<String> {
        let sample = live(T + elapsed, Pressure::Normal, GIB, 20 * GIB, load);
        evaluator.check(rule, Some(&sample), None, T + elapsed)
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
    rule.seconds = 2;
    assert!(!rule.valid());
    rule.throttle = false;
    rule.threshold = 101.0;
    assert!(!rule.valid());
}

#[test]
fn free_pressure_and_storage_rules_use_matching_inputs() {
    let case = TempCase::new();
    let mut evaluator = RuleEvaluator::new();
    let mut rule = Rule::new(new_uuid(), RuleTrigger::Free, "", 20.0, 10, true, false);
    assert!(evaluator
        .check(&rule, Some(&default_live(T)), None, T)
        .is_some());
    assert!(evaluator
        .check(&rule, Some(&default_live(T + 1)), None, T + 1)
        .is_none());
    evaluator.reset(&rule.id);
    rule.trigger = RuleTrigger::Pressure;
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T, Pressure::Warning, GIB, 20 * GIB, 32.0)),
            None,
            T
        )
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T + 7, Pressure::Normal, GIB, 20 * GIB, 32.0)),
            None,
            T + 7
        )
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T + 10, Pressure::Critical, GIB, 20 * GIB, 32.0)),
            None,
            T + 10
        )
        .is_none());
    assert!(evaluator
        .check(
            &rule,
            Some(&live(T + 20, Pressure::Warning, GIB, 20 * GIB, 32.0)),
            None,
            T + 20
        )
        .is_some());
    evaluator.reset(&rule.id);
    rule.trigger = RuleTrigger::Storage;
    rule.target = "pnpm".to_string();
    rule.threshold = 2.0;
    assert!(evaluator.check(&rule, Some(&default_live(T)), None, T).is_none());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic_full(&case, "A", GIB, 45, None, Some(Cleanup::Dependencies), None, Kind::PNPM)]), T)
        .is_none());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic(&case, "A")]), T)
        .is_some());
    evaluator.reset(&rule.id);
    rule.storage_owner = Some("App".to_string());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic(&case, "Other")]), T)
        .is_none());
    assert!(evaluator
        .check(&rule, None, Some(&[synthetic(&case, "App")]), T)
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
    let review = synthetic_full(
        &case,
        "Review",
        5 * GIB,
        45,
        None,
        None,
        None,
        Kind::BUILDS,
    );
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
            AdviceAction::Storage,
            AdviceAction::Inspect,
            AdviceAction::Free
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
