mod common;

use ahash::AHashSet;
use common::TempCase;
use std::collections::HashSet;
use std::fs;
use strata_core::*;

fn scan_profile(case: &TempCase, settings: Settings) -> ScanResult {
    let mut scanner =
        StorageScanner::with_home(&case.folder.to_string_lossy(), false, epoch());
    scanner.run(&settings, true, &mut |_| {}).unwrap()
}

fn default_profile(case: &TempCase) -> ScanResult {
    scan_profile(case, Settings::default())
}

#[test]
fn fresh_profile_without_developer_folders_and_unlisted_application() {
    let case = TempCase::new();
    let bundle_id = format!(
        "test.strata.Unknown{}",
        new_uuid().replace('-', "")
    );
    let path = "Applications/Photography/Glacier.app";
    let info = case.file(&format!("{path}/Contents/Info.plist"), 0);
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{bundle_id}</string>
<key>CFBundleName</key><string>Glacier</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleExecutable</key><string>Glacier</string>
</dict></plist>"#
    );
    fs::write(&info, plist).unwrap();
    case.file(&format!("{path}/Contents/MacOS/Glacier"), 6144);
    case.file(&format!("Library/Caches/{bundle_id}/some.cache"), 6144);
    case.file(&format!("Library/Application Support/{bundle_id}/some.db"), 6144);
    case.file("Library/Application Support/Glacier/another.db", 6144);
    case.file("Library/Application Support/Unrecognized/private", 6144);
    case.file(&format!("Library/Logs/{bundle_id}/debug.log"), 6144);
    case.file("Documents/personal.pdf", 6144);
    let result = default_profile(&case);
    assert_eq!(result.automatic_folders, Some(vec![]));
    assert!(result.unavailable.is_empty());
    assert_eq!(result.skipped, 0);
    assert_eq!(result.files, 6);
    let owners: HashSet<String> = result.items.iter().map(|item| item.owner.clone()).collect();
    assert_eq!(owners, ["Glacier".to_string()].into_iter().collect());
    let kinds: HashSet<Kind> = result.items.iter().map(|item| item.kind.clone()).collect();
    assert_eq!(
        kinds,
        [
            Kind::APPLICATION,
            Kind::CACHES,
            Kind::SUPPORT,
            Kind::LOGS
        ]
        .into_iter()
        .collect()
    );
    let ids: HashSet<String> = result
        .items
        .iter()
        .filter_map(|item| item.classification.as_ref().map(|c| c.id.clone()))
        .collect();
    assert_eq!(ids.len(), 1);
    assert!(result.items.iter().all(|item| {
        item.classification
            .as_ref()
            .map(|c| c.entity == Entity::Application)
            .unwrap_or(false)
            && item.cleanup.is_none()
    }));
    let index = RuntimeIndex::new(Some(&result));
    let bundle = format!("{}/{path}", case.folder.to_string_lossy());
    assert_eq!(index.application(&bundle).unwrap().owner, "Glacier");
    assert!(!result
        .items
        .iter()
        .any(|item| item.path.contains("Unrecognized") || item.path.contains("Documents")));
}

#[cfg(unix)]
#[test]
fn aliased_home_resolves_only_its_anchor_and_skips_links_inside() {
    use std::os::unix::fs::symlink;
    let case = TempCase::new();
    let alias = case.root_path("Home alias");
    symlink(&case.folder, &alias).unwrap();
    case.file("Repos/調査/Desk/package.json", 6144);
    case.file("Repos/調査/Desk/pnpm-lock.yaml", 6144);
    case.file("Repos/調査/Desk/node_modules/foo/lib.js", 6144);
    case.file("Documents/Private/photo.jpg", 6144);
    symlink(case.path("Documents"), case.path("Repos/任意")).unwrap();
    symlink(case.path("Repos"), case.path("Projects")).unwrap();
    let alias_string = alias.to_string_lossy().into_owned();
    assert_eq!(
        physical_directory(&alias_string),
        Some(case.folder.to_string_lossy().into_owned())
    );
    assert_eq!(
        physical_directory(&format!("{alias_string}/missing")),
        None
    );
    let mut scanner =
        StorageScanner::with_home(&alias_string, false, epoch());
    let result = scanner.run(&Settings::default(), true, &mut |_| {}).unwrap();
    assert_eq!(
        result.automatic_folders,
        Some(vec![format!("{}/Repos", case.folder.to_string_lossy())])
    );
    assert_eq!(result.files, 3);
    let owners: HashSet<String> = result.items.iter().map(|item| item.owner.clone()).collect();
    assert_eq!(owners, ["Desk".to_string()].into_iter().collect());
    assert!(result.links > 0);
}

#[test]
fn auto_discovery_and_explicit_scopes_drive_the_same_index() {
    let case = TempCase::new();
    case.file("Projects/Customer/Web/package.json", 6144);
    case.file("Projects/Customer/Web/pnpm-lock.yaml", 6144);
    case.file("Projects/Customer/Web/node_modules/entry", 6144);
    case.file("Projects/Customer/API/go.mod", 6144);
    case.file("Library/pnpm/store/v10/files/shared.bin", 6144);
    case.file("Data/lab/pyproject.toml", 6144);
    case.file("Data/lab/uv.lock", 6144);
    case.file("Data/lab/.venv/bin/tool", 6144);
    case.file("Workspace/.git/HEAD", 6144);
    case.file("Workspace/writing.docx", 6144);
    let result = default_profile(&case);
    let projects = format!("{}/Projects", case.folder.to_string_lossy());
    let workspace = format!("{}/Workspace", case.folder.to_string_lossy());
    assert_eq!(result.automatic_folders, Some(vec![projects.clone()]));
    let discovered = result.discovered_folders.clone().unwrap();
    assert!(discovered.contains(&projects));
    assert!(discovered.contains(&workspace));
    let owners: HashSet<String> = result.items.iter().map(|item| item.owner.clone()).collect();
    assert_eq!(
        owners,
        ["Web", "API", "pnpm ストア"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    let purposes: HashSet<String> = result
        .items
        .iter()
        .filter(|item| item.kind == Kind::PNPM)
        .filter_map(|item| item.classification.as_ref().map(|c| c.purpose.clone()))
        .collect();
    assert_eq!(
        purposes,
        ["依存パッケージ", "共有ストア"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    assert!(result
        .items
        .iter()
        .filter(|item| item.owner != "pnpm ストア")
        .all(|item| item
            .classification
            .as_ref()
            .and_then(|c| c.workspace.as_deref())
            == Some("Customer")));
    let mut settings = Settings::default();
    settings.automatic_selection = Some(vec![]);
    settings.folders = vec![format!("{}/Data", case.folder.to_string_lossy())];
    let custom = scan_profile(&case, settings);
    let custom_owners: HashSet<String> =
        custom.items.iter().map(|item| item.owner.clone()).collect();
    assert_eq!(
        custom_owners,
        ["lab", "pnpm ストア"]
            .into_iter()
            .map(String::from)
            .collect()
    );
    let current = RuntimeIndex::new(Some(&custom));
    assert!(current
        .project(&format!("{}/Projects/Customer/Web", case.folder.to_string_lossy()), None)
        .is_none());
    let venv_bin = format!(
        "{}/Data/lab/.venv/bin",
        case.folder.to_string_lossy()
    );
    let project = current.project(&venv_bin, None).expect("lab project");
    assert_eq!(project.owner, "lab");
    assert_eq!(project.source.manager.as_deref(), Some("uv"));
    assert_eq!(
        current
            .project(&format!("{}/Data/lab", case.folder.to_string_lossy()), Some("node"))
            .and_then(|m| m.source.manager),
        None
    );
    assert!(!LocalStore::user_root().contains("/Dev/"));
    assert_eq!(
        parent(&LocalStore::default().state()),
        LocalStore::user_root()
    );
}

#[test]
fn report_conserves_all_axes_and_identifies_active_owner_without_exposing_its_path() {
    let case = TempCase::new();
    case.file("Projects/Org/App/package.json", 6144);
    case.file("Projects/Org/App/pnpm-lock.yaml", 6144);
    case.file("Projects/Org/App/node_modules/entry", 6144);
    case.file("Projects/Org/App/test.log", 6144);
    case.file("Projects/Org/Web/Cargo.toml", 6144);
    case.file(".pnpm-store/v3/entry", 6144);
    let scan = default_profile(&case);
    let test = scan
        .items
        .iter()
        .find(|item| item.owner == "App" && item.kind == Kind::PNPM)
        .unwrap()
        .clone();
    let a = test.classification.clone().unwrap();
    let mut probe = SystemProbe::new();
    let mut live = probe.read_default();
    live.rows = vec![
        RuntimeRow {
            pid: 21,
            parent: 1,
            start: 42,
            name: "node".to_string(),
            owner: "App".to_string(),
            role: "Node.js".to_string(),
            memory: 120,
            cpu: Some(0.2),
            app_path: None,
            project_name: None,
            adjustable: false,
            terminable: false,
            limited: false,
            classification: Some(a.clone()),
        },
        RuntimeRow {
            pid: 22,
            parent: 21,
            start: 43,
            name: "worker".to_string(),
            owner: "App".to_string(),
            role: "Helper".to_string(),
            memory: 14,
            cpu: Some(0.3),
            app_path: None,
            project_name: None,
            adjustable: false,
            terminable: false,
            limited: false,
            classification: Some(a.clone()),
        },
    ];
    let sample = SamplePoint::from_live(&live);
    let workspace_id = a.workspace_id.clone().unwrap();
    let workspaces = sample.workspaces.as_ref().unwrap();
    assert_eq!(workspaces.get(&workspace_id).unwrap().memory, 134);
    assert_eq!(workspaces.get(&workspace_id).unwrap().cpu, Some(0.5));
    assert_eq!(
        sample.identities.as_ref().unwrap().get("App"),
        Some(&a.id)
    );
    let axes = StorageDimension::pair(Some(&[
        "workspace".to_string(),
        "manager".to_string(),
    ]));
    let report = Report::with_options(
        Some(&scan),
        &scan.items,
        &live,
        &Settings::default(),
        &Usage::default(),
        &evidence_for(&[], &[], epoch()),
        ReportOptions {
            limit: usize::MAX,
            axes,
            ..ReportOptions::default()
        },
    );
    for totals in [
        &report.owners,
        &report.kinds,
        &report.managers,
        &report.purposes,
        &report.volumes,
        &report.workspaces,
        &report.confidence,
    ] {
        assert_eq!(
            totals.iter().map(|entry| entry.bytes).sum::<u64>(),
            scan.total()
        );
    }
    let row = report
        .resources
        .iter()
        .find(|row| row.owner_id.as_deref() == Some(a.id.as_str()))
        .unwrap();
    assert_eq!(row.process_count, 2);
    assert_eq!(row.footprint_bytes, Some(134));
    assert_eq!(row.cpu_percent_of_machine, Some(0.5));
    assert_eq!(row.pids, vec![21, 22]);
    assert_eq!(
        report
            .resources
            .iter()
            .find(|row| row.owner == "Web")
            .unwrap()
            .footprint_bytes,
        None
    );
    assert_eq!(
        report
            .items
            .iter()
            .find(|entry| entry.id == test.id)
            .unwrap()
            .active_processes_for_owner,
        2
    );
    assert_eq!(
        report
            .grouped
            .as_ref()
            .unwrap()
            .cells
            .iter()
            .find(|cell| cell.row == "Org" && cell.column == "pnpm")
            .unwrap()
            .bytes,
        test.bytes
    );
    let raw = serde_json::to_string(&report)
        .unwrap()
        .replace("\\/", "/");
    assert!(!raw.contains(&case.folder.to_string_lossy().into_owned()));
    for key in [
        "\"format\":\"strata/2\"",
        "\"history24h\"",
        "\"processesNotRead\"",
        "\"selectedBytes\"",
        "\"topCPU\"",
        "\"measuredProcessesCPUPercent\"",
        "\"externalVolumeIncluded\"",
    ] {
        assert!(raw.contains(key), "missing report key {key}");
    }
    for left in StorageDimension::all() {
        for right in StorageDimension::all() {
            if left == right {
                continue;
            }
            let cross = GroupedStorage::new(&scan.items, *left, *right, usize::MAX);
            assert_eq!(
                cross.cells.iter().map(|cell| cell.bytes).sum::<u64>(),
                scan.total()
            );
            assert_eq!(
                cross.cells.iter().map(|cell| cell.count).sum::<usize>(),
                scan.items.len()
            );
        }
    }
}

#[test]
fn process_axes_match_live_selection_and_keep_missing_cpu_separate_from_idle() {
    let case = TempCase::new();
    case.file("Projects/Org/Web/package.json", 6144);
    case.file("Projects/Org/Web/pnpm-lock.yaml", 6144);
    case.file("Projects/Org/Web/node_modules/foo/index.js", 6144);
    let scan = default_profile(&case);
    let source = scan
        .items
        .iter()
        .find(|item| item.kind == Kind::PNPM)
        .unwrap()
        .classification
        .clone()
        .unwrap();
    let mut probe = SystemProbe::new();
    let mut sample = probe.read_default();
    sample.rows = vec![
        RuntimeRow {
            pid: 11,
            parent: 1,
            start: 42,
            name: "node".to_string(),
            owner: "Web".to_string(),
            role: "Node.js".to_string(),
            memory: 123,
            cpu: Some(4.6),
            app_path: None,
            project_name: None,
            adjustable: false,
            terminable: false,
            limited: false,
            classification: Some(source.clone()),
        },
        RuntimeRow {
            pid: 12,
            parent: 11,
            start: 43,
            name: "worker".to_string(),
            owner: "Web".to_string(),
            role: "ヘルパー".to_string(),
            memory: 67,
            cpu: None,
            app_path: None,
            project_name: None,
            adjustable: false,
            terminable: false,
            limited: false,
            classification: Some(source.clone()),
        },
        RuntimeRow {
            pid: 13,
            parent: 1,
            start: 44,
            name: "app".to_string(),
            owner: "App".to_string(),
            role: "アプリ本体".to_string(),
            memory: 40,
            cpu: Some(0.0),
            app_path: None,
            project_name: None,
            adjustable: false,
            terminable: false,
            limited: false,
            classification: Some(Classification::resource(
                Entity::Application,
                "test.app",
                "Test",
                Confidence::High,
            )),
        },
    ];
    assert!(
        ProcessDimension::pair(Some(&["role".to_string(), "role".to_string()])).is_none()
    );
    assert!(ProcessDimension::pair(Some(&[
        "owner".to_string(),
        "volume".to_string()
    ]))
    .is_none());
    assert!(StorageDimension::pair(Some(&[
        "role".to_string(),
        "workspace".to_string()
    ]))
    .is_none());
    for x in ProcessDimension::all() {
        for y in ProcessDimension::all() {
            if x == y {
                continue;
            }
            let group = GroupedProcesses::new(&sample.rows, *x, *y, usize::MAX, true);
            assert_eq!(
                group.cells.iter().map(|cell| cell.footprint_bytes).sum::<u64>(),
                230
            );
            assert_eq!(
                group.cells.iter().map(|cell| cell.process_count).sum::<usize>(),
                3
            );
            assert_eq!(
                group.cells.iter().map(|cell| cell.cpu_sample_count).sum::<usize>(),
                2
            );
            let cpu: f64 = group
                .cells
                .iter()
                .filter_map(|cell| cell.cpu_percent_of_machine)
                .sum();
            assert!((cpu - 4.6).abs() < 0.001);
        }
    }
    let tokens: AHashSet<String> = ["11-42", "12-43", "13-40"]
        .iter()
        .map(|value| value.to_string())
        .collect();
    let process_axes = ProcessDimension::pair(Some(&[
        "workspace".to_string(),
        "role".to_string(),
    ]));
    let report = Report::with_options(
        Some(&scan),
        &scan.items,
        &sample,
        &Settings::default(),
        &Usage::default(),
        &evidence_for(&[], &[], epoch()),
        ReportOptions {
            process_tokens: Some(tokens),
            metric: Some("cpu".to_string()),
            process_axes,
            ..ReportOptions::default()
        },
    );
    let series = report.process_selection.clone().unwrap();
    assert_eq!(series.requested_count, 3);
    assert_eq!(series.measured_count, 2);
    assert_eq!(series.footprint_bytes, 190);
    assert_eq!(series.grouped.cells.len(), 2);
    assert_eq!(series.grouped.cells.first().unwrap().column, "Node.js");
    assert_eq!(
        series.grouped.cells.first().unwrap().cpu_percent_of_machine,
        Some(4.6)
    );
    assert_eq!(
        series.grouped.cells.last().unwrap().cpu_percent_of_machine,
        None
    );
    assert_eq!(series.grouped.cells.last().unwrap().cpu_sample_count, 0);
    let text = report.text();
    assert!(text.contains("ワークスペース × プロセスの種類"));
    assert!(text.contains("Org × ヘルパー"));
}

#[test]
fn id_based_comparison_does_not_invent_growth_when_label_changes() {
    let case = TempCase::new();
    case.file("Projects/Team/site/package.json", 6144);
    let original = default_profile(&case);
    let mut prior = original.clone();
    prior.at -= 10;
    case.file("Projects/Personal/site/package.json", 6144);
    let mut updated = default_profile(&case);
    updated.compare_with(Some(&prior));
    let changes = updated.comparison.as_ref().unwrap().owners.clone();
    assert_eq!(changes.len(), 1);
    assert!(changes[0].label.contains("Personal"));
    assert_eq!(changes[0].before, 0);
}
