use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use baleen_core::*;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_root() -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "baleen-store-tests-{}-{nanos}-{n}",
        std::process::id()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn store_acquires_exclusive_lock_and_round_trips_json() {
    let root = temp_root();
    let a = LocalStore::new(root.to_string_lossy());
    let b = LocalStore::new(root.to_string_lossy());
    a.prepare().unwrap();

    let lease = a.acquire_scan().unwrap();
    assert!(matches!(b.acquire_scan(), Err(Failure { .. })));
    a.write(&Settings::default(), "settings").unwrap();
    let result = ScanResult {
        at: 100,
        elapsed: 0,
        items: vec![],
        volumes: vec![],
        files: 0,
        skipped: 0,
        links: 0,
        roots: vec![],
        unavailable: vec![],
        previous: None,
        comparison: None,
        custom_folders: Some(vec![]),
        automatic_folders: Some(vec![]),
        discovered_folders: None,
        linked_folders: None,
        index_version: Some(3),
    };
    a.write(&result, "scan").unwrap();
    let first = a.scan_version().unwrap();
    assert_eq!(Some(first), b.scan_version());
    a.write(&result, "scan").unwrap();
    assert_ne!(first, a.scan_version().unwrap());
    drop(lease);
    let next = b.acquire_scan().unwrap();
    assert!(a.acquire_scan().is_err());
    let saved: Option<ScanResult> = b.read("scan").unwrap();
    assert_eq!(saved.unwrap().at, 100);
    let settings: Option<Settings> = b.read("settings").unwrap();
    let settings = settings.unwrap();
    assert!(settings.pins.is_none());
    assert_eq!(settings.interval, 60);
    let mut custom = Settings::default();
    custom.pins = Some(vec![]);
    a.write(&custom, "settings").unwrap();
    assert_eq!(b.read::<Settings>("settings").unwrap().unwrap().pins, Some(vec![]));
    fs::write(format!("{}/state/settings.json", root.to_string_lossy()), b"invalid").unwrap();
    assert!(b.read::<Settings>("settings").is_err());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let attrs = fs::metadata(format!("{}/state", root.to_string_lossy())).unwrap();
        assert_eq!(attrs.permissions().mode() & 0o777, 0o700);
        let attrs = fs::metadata(format!("{}/state/settings.json", root.to_string_lossy())).unwrap();
        assert_eq!(attrs.permissions().mode() & 0o777, 0o600);
    }
    drop(next);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn logs_are_local_and_rotation_only_removes_owned_expired_files() {
    let root = temp_root();
    let store = LocalStore::new(root.to_string_lossy());
    store.prepare().unwrap();
    let logs = PathBuf::from(store.logs());
    let expired = logs.join("app-2025-01-01.jsonl");
    let retained = logs.join("error-2025-01-01.jsonl");
    let unrelated = logs.join("app-unrelated.jsonl");
    for f in [&expired, &retained, &unrelated] {
        fs::write(f, b"log").unwrap();
        let time = std::time::SystemTime::now() - std::time::Duration::from_secs(120_000);
        let file = fs::OpenOptions::new().write(true).open(f).unwrap();
        file.set_modified(time).unwrap();
    }
    let mut values = serde_json::Map::new();
    values.insert("count".into(), serde_json::json!(3));
    store.log("Example", "error", values);
    store.rotate();
    assert!(!expired.exists());
    assert!(retained.exists());
    assert!(unrelated.exists());
    let names: Vec<String> = fs::read_dir(&logs)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 4);
    for name in &names {
        if name == "error-2025-01-01.jsonl" || name == "app-unrelated.jsonl" {
            continue;
        }
        let content = fs::read_to_string(logs.join(name)).unwrap();
        let row: serde_json::Value = serde_json::from_str(content.trim()).unwrap();
        assert_eq!(row["service"], "baleen");
        assert_eq!(row["level"], "error");
        assert_eq!(row["count"], 3);
        assert!(row["ts"].as_str().unwrap().contains('T'));
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn path_helpers_match_string_semantics() {
    assert_eq!(leaf("/"), "/");
    assert_eq!(leaf("/a/b/"), "b");
    assert_eq!(parent("/a/b"), "/a");
    assert_eq!(parent("/a"), "/");
    assert_eq!(parent("/"), "/");
    assert!(subpath("/a/b", "/a"));
    assert!(!subpath("/ab", "/a"));
    assert!(subpath("/a", "/"));
    assert_eq!(number(1024), "1 KiB");
    assert_eq!(number(1024 * 1024), "1.0 MiB");
    assert_eq!(sha256_key("").len(), 20);
}

#[test]
fn load_existing_swift_scan_state_when_present() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../state/scan.json");
    if !path.exists() {
        return;
    }
    let raw = fs::read(&path).unwrap();
    // Read the full file only if it is small enough for tests; the real one is a few MB.
    let result: ScanResult = serde_json::from_slice(&raw).unwrap();
    assert!(!result.items.is_empty());
    assert!(result.at > 0);
    for item in &result.items {
        assert!(item.bytes > 0 || item.shared > 0);
        if let Some(identity) = item.identity {
            assert!(identity.uid > 0 || identity.is_dir || !identity.is_regular);
        }
    }
}
