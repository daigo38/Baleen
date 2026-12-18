mod common;

use common::{path_exists, TempCase};
use std::process::Command;
use std::time::{Duration, Instant};
use strata_core::platform::{is_background_priority, process_info};
use strata_core::*;

#[test]
fn real_finder_trash_and_restore_only_disposable_folder() {
    let case = TempCase::new();
    let name = format!("StrataFixture-{}", new_uuid());
    let item = case.setup_node(&name);
    let active = CleanupService::new();
    let moved = active.send(&item).unwrap();
    let record = moved.record.clone().expect("trash record");
    assert!(record
        .source
        .starts_with(&format!("{}/", case.root.to_string_lossy())));
    assert!(!path_exists(&record.source));
    assert_eq!(
        FileIdentity::from_path(&record.destination),
        item.identity
    );
    active.restore(&moved).unwrap();
    assert!(path_exists(&format!("{}/.pnpm/a/file.txt", record.source)));
    assert!(!path_exists(&record.destination));
}

#[test]
fn process_identity_and_priority_round_trip() {
    let mut task = Command::new("/bin/sleep").arg("60").spawn().unwrap();
    let pid = task.id() as i32;
    let process = process_info(pid).expect("process info");
    let mut row = RuntimeRow {
        pid,
        parent: process.ppid,
        start: process.start,
        name: "Strata Test".to_string(),
        owner: "Fixture".to_string(),
        role: "test".to_string(),
        memory: process.memory,
        cpu: None,
        app_path: None,
        project_name: None,
        adjustable: false,
        terminable: false,
        limited: false,
        classification: None,
    };
    assert!(ProcessPolicy::lower(&row, 30, None).is_err());
    row.adjustable = true;
    row.start += 1;
    assert!(ProcessPolicy::lower(&row, 30, None).is_err());
    row.start = process.start;
    assert_eq!(is_background_priority(pid).ok(), Some(false));
    let change = ProcessPolicy::lower(&row, 30, None).unwrap();
    assert!(change.active());
    assert_eq!(is_background_priority(pid).ok(), Some(true));
    assert!(ProcessPolicy::lower(&row, 30, None).is_err());
    ProcessPolicy::restore(&change).unwrap();
    assert!(!change.active());
    assert_eq!(is_background_priority(pid).ok(), Some(false));
    ProcessPolicy::restore(&change).unwrap();
    let _ = task.kill();
    let _ = task.wait();
}

#[test]
fn tracked_files_block_move() {
    let case = TempCase::new();
    let item = case.setup_node("App");
    let app_dir = case.path("App");
    for args in [
        vec!["init", "-q"],
        vec!["add", "--force", "node_modules/.pnpm/a/file.txt"],
    ] {
        let status = Command::new("/usr/bin/git")
            .arg("-C")
            .arg(&app_dir)
            .args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false"])
            .args(&args)
            .status()
            .unwrap();
        assert!(status.success());
    }
    let service = case.service();
    let reason = service.review(&[item.clone()]).lines[0].block.clone();
    assert!(reason.unwrap_or_default().contains("Git"));
    assert!(service.send(&item).is_err());
}

#[test]
fn inspector_does_not_traverse_symlink_or_parent() {
    let case = TempCase::new();
    let item = case.setup_node("App");
    #[cfg(unix)]
    {
        let link_path = format!("{}/outside", item.path);
        std::os::unix::fs::symlink(&case.root, &link_path).unwrap();
    }
    assert!(Inspector::resolve(&item, &["..".to_string()]).is_err());
    assert!(Inspector::resolve(&item, &[".pnpm/a".to_string()]).is_err());
    assert!(Inspector::resolve(&item, &["outside".to_string()]).is_err());
    let contents = Inspector::inspect(&item, &[]).unwrap();
    assert_eq!(
        contents.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        vec![".pnpm"]
    );
    assert_eq!(contents.total, item.bytes);
    let child = Inspector::inspect(&item, &[".pnpm".into(), "a".into()]).unwrap();
    assert_eq!(child.rows.first().unwrap().name, "file.txt");
    assert!(!child.rows[0].directory);
}

#[test]
fn measurements_and_timebase() {
    let mut probe = SystemProbe::new();
    let start = probe.read_default();
    let began = Instant::now();
    while began.elapsed() < Duration::from_millis(150) {
        std::hint::black_box(std::process::id());
    }
    let current = probe.read_default();
    assert!(current.physical > 0);
    assert!(current.used > 0);
    assert!(current.used <= current.physical);
    assert!(start.cpu.is_none());
    let cpu = current.cpu.expect("cpu measured");
    assert!((0.0..=100.0).contains(&cpu));
    assert!(current.cores.iter().all(|value| (0.0..=100.0).contains(value)));
    let processors = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1);
    assert_eq!(current.cores.len(), processors);
    let me = current
        .rows
        .iter()
        .find(|row| row.pid == std::process::id() as i32)
        .expect("self row");
    let own_cpu = me.cpu.expect("self cpu");
    assert!(own_cpu > 0.0);
    assert!(own_cpu <= 100.0);
    assert!(!me.adjustable);
}

#[test]
fn purge_verifies_trash_location_and_unchanged_contents() {
    let case = TempCase::new();
    let active = CleanupService::new();
    let item = case.setup_node(&format!("Strata-disposable-{}", new_uuid()));
    let other = case.file("owned-sentinel", 6144);
    let service = case.service();
    let outside = service.send(&item).unwrap();
    assert!(active.purge_confirmed(&outside).is_err());
    service.restore(&outside).unwrap();
    let moved = active.send(&item).unwrap();
    let record = moved.record.clone().unwrap();
    let added = format!("{}/changed-fixture", record.destination);
    std::fs::write(&added, [0u8, 1, 2]).unwrap();
    assert!(active.purge_confirmed(&moved).is_err());
    assert!(path_exists(&added));
    active.restore(&moved).unwrap();
    let new_item = case
        .scan()
        .items
        .into_iter()
        .find(|candidate| candidate.id == item.id)
        .expect("rescanned item");
    let again = active.send(&new_item).unwrap();
    let r = again.record.clone().expect("receipt");
    assert!(r
        .source
        .starts_with(&format!("{}/", case.root.to_string_lossy())));
    let result = active.purge_confirmed(&again).unwrap();
    assert_eq!(result.action, "purge");
    assert!(other.exists());
    assert!(FileIdentity::from_path(&r.destination).is_none());
    assert!(active.purge_confirmed(&again).is_err());
}

#[test]
fn delete_action_permanently_removes_eligible_item_and_refuses_unsafe_paths() {
    let case = TempCase::new();
    let item = case.setup_node("App");
    let mut events: Vec<Activity> = Vec::new();
    let outcome = DeleteAction::new().delete_items(
        std::slice::from_ref(&item),
        |event| {
            events.push(event.clone());
            Ok(())
        },
    );
    assert_eq!(outcome.deleted_ids, vec![item.id.clone()]);
    assert_eq!(outcome.deleted_bytes, item.bytes);
    assert_eq!(outcome.failed, 0);
    assert!(!outcome.history_error);
    assert!(!path_exists(&item.path));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, "delete");
    assert!(!events[0].restored);
    assert!(events[0].purged);
    assert_eq!(events[0].bytes, Some(item.bytes));

    let case2 = TempCase::new();
    let keep = case2.setup_node("App");
    let mut no_cleanup = keep.clone();
    no_cleanup.cleanup = None;
    let mut refused: Vec<Activity> = Vec::new();
    let outcome = DeleteAction::new().delete_items(&[no_cleanup], |event| {
        refused.push(event.clone());
        Ok(())
    });
    assert!(outcome.deleted_ids.is_empty());
    assert_eq!(outcome.failed, 1);
    assert!(path_exists(&keep.path));
    assert_eq!(refused.len(), 1);
    assert!(refused[0].failed);
    assert_eq!(refused[0].action, "delete");

    let mut protected = keep.clone();
    protected.path = format!("{}/state/item", LocalStore::user_root());
    let outcome = DeleteAction::new().delete_items(&[protected], |_| Ok(()));
    assert!(outcome.deleted_ids.is_empty());
    assert_eq!(outcome.failed, 1);
    assert!(path_exists(&keep.path));
}

fn support_item(case: &TempCase, owner: &str) -> StorageItem {
    case.file(&format!("Library/Application Support/{owner}/data.bin"), 4096);
    case.default_profile()
        .items
        .into_iter()
        .find(|item| item.path.ends_with(&format!("/Library/Application Support/{owner}")))
        .expect("scanned non-cleanup directory")
}

#[test]
fn manual_trash_allows_non_cleanup_directory_under_home_and_restores() {
    let case = TempCase::new_in_home();
    let item = support_item(&case, "Slack");
    assert!(item.cleanup.is_none());
    assert!(!item.partial);
    let service = case.service();
    let review = service.review(std::slice::from_ref(&item));
    assert!(review.can_proceed, "blocked: {:?}", review.lines[0].block);
    assert_eq!(
        review.lines[0].warning,
        "再生成されないデータです。必要な項目が含まれていないか確認してください。"
    );
    let moved = service.send(&item).unwrap();
    let record = moved.record.clone().expect("trash record");
    assert!(!path_exists(&item.path));
    assert_eq!(FileIdentity::from_path(&record.destination), item.identity);
    service.restore(&moved).unwrap();
    assert!(path_exists(&format!("{}/data.bin", item.path)));
}

#[test]
fn manual_trash_allows_non_cleanup_single_file_under_home_and_restores() {
    let case = TempCase::new_in_home();
    case.file("old-export.bin", 4096);
    let item = case
        .scan()
        .items
        .into_iter()
        .find(|item| item.path == case.path_string("old-export.bin"))
        .expect("scanned non-cleanup file");
    assert!(item.cleanup.is_none());
    assert_eq!(
        FileIdentity::from_path(&item.path).map(|identity| identity.is_dir),
        Some(false)
    );
    let service = case.service();
    let review = service.review(std::slice::from_ref(&item));
    assert!(review.can_proceed, "blocked: {:?}", review.lines[0].block);
    let moved = service.send(&item).unwrap();
    assert!(!path_exists(&item.path));
    service.restore(&moved).unwrap();
    assert!(path_exists(&item.path));
}

#[test]
fn review_blocks_protected_home_directories() {
    let case = TempCase::new_in_home();
    let base = support_item(&case, "Slack");
    assert!(base.cleanup.is_none());
    assert!(!base.partial);
    let service = case.service();
    let home = home();
    let protected = [
        format!("{home}/Desktop"),
        format!("{home}/Documents"),
        format!("{home}/Downloads"),
        format!("{home}/Library"),
        format!("{home}/Library/Application Support"),
        format!("{home}/Library/Application Support/Strata"),
        LocalStore::user_root(),
    ];
    for path in protected {
        let mut item = base.clone();
        item.path = path.clone();
        item.identity = FileIdentity::from_path(&path);
        let review = service.review(std::slice::from_ref(&item));
        assert!(!review.can_proceed, "protected path allowed: {path}");
        assert!(
            review.lines[0].block.is_some(),
            "missing block reason for {path}"
        );
    }
}

#[test]
fn delete_refuses_non_cleanup_item_allowed_by_manual_trash() {
    let case = TempCase::new_in_home();
    let item = support_item(&case, "Slack");
    assert!(item.cleanup.is_none());
    let service = case.service();
    assert!(service.review(std::slice::from_ref(&item)).can_proceed);
    assert!(service.delete(&item).is_err());
    assert!(path_exists(&item.path));
    let outcome = DeleteAction::new().delete_items(std::slice::from_ref(&item), |_| Ok(()));
    assert!(outcome.deleted_ids.is_empty());
    assert_eq!(outcome.failed, 1);
    assert!(path_exists(&item.path));
}

fn offload_destination(case: &TempCase) -> ExternalStorage {
    let path = case.root_path("external");
    std::fs::create_dir_all(&path).unwrap();
    ExternalStorage {
        id: "external-test".to_string(),
        name: "Test SSD".to_string(),
        kind: ExternalStorageKind::Ssd,
        path: path.to_string_lossy().into_owned(),
        provider: Some("ssd".to_string()),
        symlink: false,
    }
}

#[test]
fn offload_service_moves_directory_and_file_and_journals_activity() {
    let case = TempCase::new_in_home();
    let destination = offload_destination(&case);
    let directory = support_item(&case, "Slack");
    assert!(directory.cleanup.is_none());

    let colliding = format!(
        "{}/Strata Offload/{}/{}",
        destination.path, directory.owner, directory.name
    );
    std::fs::create_dir_all(std::path::Path::new(&colliding).parent().unwrap()).unwrap();
    std::fs::write(&colliding, b"keep").unwrap();

    case.file("old-export.bin", 4096);
    let file = case
        .scan()
        .items
        .into_iter()
        .find(|item| item.path == case.path_string("old-export.bin"))
        .expect("scanned non-cleanup file");
    assert!(file.cleanup.is_none());

    let mut events: Vec<Activity> = Vec::new();
    let outcome = OffloadService::new().offload_items(
        &[directory.clone(), file.clone()],
        &destination,
        |event| {
            events.push(event.clone());
            Ok(())
        },
    );
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.failed, 0);
    assert_eq!(
        outcome.moved_ids,
        vec![directory.id.clone(), file.id.clone()]
    );
    assert_eq!(outcome.moved_bytes, directory.bytes + file.bytes);
    assert!(!outcome.history_error);

    assert!(!path_exists(&directory.path));
    let moved_dir = format!(
        "{}/Strata Offload/{}/{}-2",
        destination.path, directory.owner, directory.name
    );
    assert!(path_exists(&format!("{moved_dir}/data.bin")));
    assert_eq!(std::fs::read_to_string(&colliding).unwrap(), "keep");
    assert!(!path_exists(&file.path));
    let moved_file = format!(
        "{}/Strata Offload/{}/{}",
        destination.path, file.owner, file.name
    );
    assert!(path_exists(&moved_file));

    assert_eq!(events.len(), 2);
    for event in &events {
        assert_eq!(event.action, "offload");
        assert!(!event.failed);
        assert!(event.message.contains("Test SSD"));
        assert!(event.message.contains("退避しました"));
    }
    assert_eq!(events[0].bytes, Some(directory.bytes));
    assert_eq!(events[1].bytes, Some(file.bytes));
}

#[test]
fn offload_service_creates_symlinks_at_original_paths_when_enabled() {
    let case = TempCase::new_in_home();
    let mut destination = offload_destination(&case);
    destination.symlink = true;
    let directory = support_item(&case, "Slack");

    case.file("old-export.bin", 4096);
    let file = case
        .scan()
        .items
        .into_iter()
        .find(|item| item.path == case.path_string("old-export.bin"))
        .expect("scanned non-cleanup file");

    let mut events: Vec<Activity> = Vec::new();
    let outcome = OffloadService::new().offload_items(
        &[directory.clone(), file.clone()],
        &destination,
        |event| {
            events.push(event.clone());
            Ok(())
        },
    );
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.failed, 0);
    assert_eq!(
        outcome.moved_ids,
        vec![directory.id.clone(), file.id.clone()]
    );
    assert_eq!(events.len(), 2);
    for event in &events {
        assert!(
            event
                .message
                .ends_with("（元の場所にシンボリックリンクを作成）"),
            "{}",
            event.message
        );
    }

    let moved_dir = format!(
        "{}/Strata Offload/{}/{}",
        destination.path, directory.owner, directory.name
    );
    let moved_file = format!(
        "{}/Strata Offload/{}/{}",
        destination.path, file.owner, file.name
    );
    assert!(path_exists(&format!("{moved_dir}/data.bin")));
    assert!(path_exists(&moved_file));

    #[cfg(unix)]
    {
        for (original, target) in [(&directory.path, &moved_dir), (&file.path, &moved_file)] {
            let metadata = std::fs::symlink_metadata(original).expect("symlink exists");
            assert!(metadata.file_type().is_symlink());
            assert_eq!(
                std::fs::read_link(original).unwrap(),
                std::path::PathBuf::from(target)
            );
        }
        assert!(std::fs::read_to_string(format!("{}/data.bin", directory.path)).is_ok());
        assert!(!std::fs::read_to_string(&file.path).unwrap().is_empty());
    }

    let case2 = TempCase::new_in_home();
    let no_link_destination = offload_destination(&case2);
    assert!(!no_link_destination.symlink);
    let item = support_item(&case2, "Slack");
    let outcome = OffloadService::new().offload_items(
        std::slice::from_ref(&item),
        &no_link_destination,
        |_| Ok(()),
    );
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.failed, 0);
    assert!(
        std::fs::symlink_metadata(&item.path).is_err(),
        "no symlink should remain when disabled"
    );
}

#[test]
fn cloud_provider_and_eviction_capability_detection() {
    let home = home();
    let icloud_root = format!("{home}/Library/Mobile Documents/com~apple~CloudDocs");
    let icloud = format!("{icloud_root}/Documents");
    assert_eq!(cloud_provider_for_path(&icloud), Some("icloud"));
    assert_eq!(cloud_provider_for_path(&icloud_root), Some("icloud"));
    assert!(supports_cloud_evict(&icloud));
    assert!(supports_cloud_evict(&icloud_root));

    let google = format!("{home}/Library/CloudStorage/GoogleDrive-example@example.com");
    assert_eq!(cloud_provider_for_path(&google), Some("google-drive"));
    assert!(supports_cloud_evict(&google));

    let onedrive = format!("{home}/Library/CloudStorage/OneDrive-Example");
    assert_eq!(cloud_provider_for_path(&onedrive), Some("onedrive"));
    assert!(supports_cloud_evict(&onedrive));

    let dropbox_cloud = format!("{home}/Library/CloudStorage/Dropbox");
    assert_eq!(cloud_provider_for_path(&dropbox_cloud), Some("dropbox"));
    assert!(supports_cloud_evict(&dropbox_cloud));

    let cloud_storage = format!("{home}/Library/CloudStorage");
    assert!(supports_cloud_evict(&cloud_storage));
    assert!(supports_cloud_evict(&format!("{cloud_storage}/")));
    assert_eq!(
        cloud_provider_for_path(&format!("{cloud_storage}/Box-Box")),
        Some("box")
    );
    assert_eq!(
        cloud_provider_for_path(&format!("{cloud_storage}/OtherProvider")),
        Some("cloud-storage")
    );

    let dropbox = format!("{home}/Dropbox");
    assert_eq!(cloud_provider_for_path(&dropbox), Some("dropbox"));
    assert_eq!(cloud_provider_for_path(&format!("{dropbox}/photos")), Some("dropbox"));
    assert!(!supports_cloud_evict(&dropbox));
    assert!(!supports_cloud_evict(&format!("{dropbox}/photos")));

    assert_eq!(cloud_provider_for_path("/Volumes/ExternalSSD"), None);
    assert!(!supports_cloud_evict("/Volumes/ExternalSSD"));
}

#[test]
fn offload_service_reports_cloud_sync_pending_without_fake_eviction() {
    let case = TempCase::new_in_home();
    let path = case.root_path("cloud");
    std::fs::create_dir_all(&path).unwrap();
    let destination = ExternalStorage {
        id: "cloud-test".to_string(),
        name: "Test Cloud".to_string(),
        kind: ExternalStorageKind::Cloud,
        path: path.to_string_lossy().into_owned(),
        provider: Some("dropbox".to_string()),
        symlink: false,
    };
    let item = support_item(&case, "Slack");
    let mut events: Vec<Activity> = Vec::new();
    let outcome = OffloadService::new().offload_items(
        std::slice::from_ref(&item),
        &destination,
        |event| {
            events.push(event.clone());
            Ok(())
        },
    );
    assert!(outcome.failures.is_empty(), "{:?}", outcome.failures);
    assert_eq!(outcome.failed, 0);
    assert_eq!(outcome.moved_ids, vec![item.id.clone()]);
    assert_eq!(outcome.evicted, 0);
    assert_eq!(outcome.pending_sync, 1);
    assert!(!path_exists(&item.path));
    let target = format!(
        "{}/Strata Offload/{}/{}",
        destination.path, item.owner, item.name
    );
    assert!(path_exists(&format!("{target}/data.bin")));
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].action, "offload");
    assert!(!events[0].failed);
    assert_eq!(
        events[0].message,
        format!(
            "Test Cloud に移動しました。同期アプリ側で「オンラインのみ」に設定すると内蔵 SSD の空きが増えます（{target}）"
        )
    );
}

#[test]
fn offload_service_refuses_protected_paths_and_moving_into_itself() {
    let case = TempCase::new_in_home();
    let destination = offload_destination(&case);
    let base = support_item(&case, "Slack");
    let home = home();
    let protected_paths = [format!("{home}/Downloads"), LocalStore::user_root()];
    for path in protected_paths {
        let mut protected = base.clone();
        protected.path = path.clone();
        protected.identity = FileIdentity::from_path(&path);
        let mut events: Vec<Activity> = Vec::new();
        let outcome = OffloadService::new().offload_items(
            std::slice::from_ref(&protected),
            &destination,
            |event| {
                events.push(event.clone());
                Ok(())
            },
        );
        assert!(
            outcome.moved_ids.is_empty(),
            "protected path moved: {path}"
        );
        assert_eq!(outcome.failed, 1);
        assert_eq!(outcome.failures.len(), 1);
        assert_eq!(events.len(), 1);
        assert!(events[0].failed);
        assert_eq!(events[0].action, "offload");
    }

    let into_self = ExternalStorage {
        id: "self".to_string(),
        name: "Self".to_string(),
        kind: ExternalStorageKind::Ssd,
        path: base.path.clone(),
        provider: Some("ssd".to_string()),
        symlink: false,
    };
    let outcome = OffloadService::new().offload_items(
        std::slice::from_ref(&base),
        &into_self,
        |_| Ok(()),
    );
    assert!(outcome.moved_ids.is_empty());
    assert_eq!(outcome.failed, 1);
    assert!(path_exists(&base.path));

    let nested = format!("{}/nested", base.path);
    std::fs::create_dir_all(&nested).unwrap();
    let nested_destination = ExternalStorage {
        path: nested,
        ..into_self
    };
    let outcome = OffloadService::new().offload_items(
        std::slice::from_ref(&base),
        &nested_destination,
        |_| Ok(()),
    );
    assert!(outcome.moved_ids.is_empty());
    assert_eq!(outcome.failed, 1);
    assert!(path_exists(&base.path));
}

#[test]
fn navigation_routes_allow_only_known_views_and_exact_ids() {
    let id = "7e".repeat(10);
    let mut paths: Vec<AppRequest> = vec![
        AppRequest::Review(vec![id.clone()]),
        AppRequest::Process(728, 90_071_234),
        AppRequest::Item(id.clone()),
    ];
    for metric in PlanMetric::all() {
        paths.push(AppRequest::Plan(*metric));
    }
    for request in &paths {
        let url = request.url().expect("valid url");
        assert_eq!(AppRequest::parse(&url).as_ref(), Some(request));
    }
    let invalid = [
        format!("trash/{id}"),
        format!("purge/{id}"),
        "quit/728/90071234".to_string(),
        format!("review/{id}?delete=true"),
        format!("review/{id},{id}"),
        "plan/".to_string(),
        "plan/inspect".to_string(),
        "plan/cpu/quit".to_string(),
        "plan/memory?apply=true".to_string(),
        "review/not-an-id".to_string(),
        "process/0/1".to_string(),
        "process/9/0".to_string(),
        "process/9/1234/lower".to_string(),
        format!("item/{id}/other"),
        format!("item/{id}%0A"),
        format!("item/{id}#move"),
    ];
    for route in invalid {
        let url = format!("strata-local://{route}");
        assert!(AppRequest::parse(&url).is_none(), "route {route}");
    }
    assert!(AppRequest::Item("../work".to_string()).url().is_none());
}

#[test]
fn receipt_failure_immediately_restores_without_overwriting() {
    let case = TempCase::new();
    let item = case.setup_node("App");
    let service = case.service();
    let mut destination: Option<String> = None;
    let result = service.send_with_journal(&item, |event| {
        destination = event
            .record
            .as_ref()
            .map(|record| record.destination.clone());
        assert!(FileIdentity::from_path(&item.path).is_none());
        Err(Failure::new("Test journal error"))
    });
    assert!(result.is_err());
    let destination = destination.expect("destination recorded");
    assert!(FileIdentity::from_path(&destination).is_none());
    assert_eq!(FileIdentity::from_path(&item.path), item.identity);
    assert!(path_exists(&format!("{}/.pnpm/a/file.txt", item.path)));
}

#[test]
fn automation_script_runs_shell_envs_shebang_and_reports_failures() {
    assert!(run_automation_script("   ", &[], 5).is_err());
    let envs = [("STRATA_RULE_TITLE", "テスト"), ("STRATA_MESSAGE", "hello")];
    let output = run_automation_script(
        "printf '%s|%s' \"$STRATA_RULE_TITLE\" \"$STRATA_MESSAGE\"",
        &envs,
        5,
    )
    .unwrap();
    assert_eq!(output, "テスト|hello");

    let python = run_automation_script(
        "#!/usr/bin/env python3\nimport os\nprint(os.environ.get('STRATA_RULE_TITLE', '') + ':' + os.environ.get('STRATA_MESSAGE', ''))",
        &envs,
        15,
    )
    .unwrap();
    assert_eq!(python, "テスト:hello");

    let shell = run_automation_script(
        "#!/bin/sh\necho \"$STRATA_RULE_TITLE\"",
        &envs,
        5,
    )
    .unwrap();
    assert_eq!(shell, "テスト");

    let error = run_automation_script("echo broken >&2; exit 7", &[], 5).unwrap_err();
    assert!(error.message.contains("7"));
    assert!(error.message.contains("broken"));

    let started = Instant::now();
    let timeout = run_automation_script("sleep 5; echo never", &[], 1).unwrap_err();
    assert!(timeout.message.contains("タイムアウト"));
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn parse_simctl_devices_formats_runtimes_filters_and_sorts() {
    let json = r#"{
      "devices": {
        "com.apple.CoreSimulator.SimRuntime.iOS-26-2": [
          {
            "lastBootedAt": "2026-12-01T10:00:00Z",
            "dataPathSize": 1073741824,
            "dataPath": "/Users/example/Library/Developer/CoreSimulator/Devices/11111111-1111-4111-8111-111111111111/data",
            "logPath": "/Users/example/Library/Logs/CoreSimulator/11111111-1111-4111-8111-111111111111",
            "udid": "11111111-1111-4111-8111-111111111111",
            "isAvailable": true,
            "deviceTypeIdentifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro",
            "state": "Shutdown",
            "name": "iPhone 17 Pro"
          },
          {
            "dataPathSize": 0,
            "udid": "22222222-2222-4222-8222-222222222222",
            "isAvailable": true,
            "state": "Shutdown",
            "name": "Empty Available"
          },
          {
            "dataPathSize": 0,
            "udid": "33333333-3333-4333-8333-333333333333",
            "isAvailable": false,
            "state": "Shutdown",
            "name": "Broken Unavailable"
          }
        ],
        "com.apple.CoreSimulator.SimRuntime.watchOS-11-0": [
          {
            "dataPathSize": 2147483648,
            "udid": "44444444-4444-4444-8444-444444444444",
            "isAvailable": true,
            "state": "Booted",
            "name": "Apple Watch Series 11"
          },
          {
            "dataPathSize": 2147483648,
            "udid": "55555555-5555-4555-8555-555555555555",
            "isAvailable": true,
            "state": "Shutdown",
            "name": "Apple Watch SE"
          }
        ]
      }
    }"#;
    let devices = parse_simctl_devices(json).expect("parse devices");
    assert_eq!(
        devices
            .iter()
            .map(|device| (device.name.as_str(), device.runtime.as_str(), device.bytes))
            .collect::<Vec<_>>(),
        vec![
            ("Apple Watch SE", "watchOS 11.0", 2_147_483_648),
            ("Apple Watch Series 11", "watchOS 11.0", 2_147_483_648),
            ("iPhone 17 Pro", "iOS 26.2", 1_073_741_824),
            ("Broken Unavailable", "iOS 26.2", 0),
        ]
    );
    assert_eq!(devices[0].available, true);
    assert_eq!(devices[0].state, "Shutdown");
    assert_eq!(devices[1].state, "Booted");
    assert_eq!(devices[3].available, false);
    assert_eq!(
        devices[2].udid,
        "11111111-1111-4111-8111-111111111111".to_string()
    );
    assert!(parse_simctl_devices("not json").is_err());
}

#[test]
fn valid_simulator_udid_accepts_uuid_and_rejects_injection() {
    assert!(valid_simulator_udid(
        "A1B2C3D4-E5F6-4789-8ABC-DEF012345678"
    ));
    assert!(valid_simulator_udid(
        "a1b2c3d4-e5f6-4789-8abc-def012345678"
    ));
    for invalid in [
        "",
        "not-a-udid",
        "11111111-1111-4111-8111-111111111111 ",
        "11111111-1111-4111-8111-11111111111",
        "11111111-1111-4111-8111-1111111111111",
        "11111111-1111-4111-8111-11111111111g",
        "11111111_1111-4111-8111-111111111111",
        "11111111-1111-4111-8111-111111111111; rm -rf /",
        "11111111-1111-4111-8111-111111111111\n",
        "$(echo pwned)",
    ] {
        assert!(!valid_simulator_udid(invalid), "accepted {invalid:?}");
    }
    assert!(erase_simulator("bad udid; rm -rf /", "Test", 0, false).is_err());
    assert!(delete_simulator("$(whoami)", "Test", 0, true).is_err());
}
