use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use baleen_core::*;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Case {
    root: PathBuf,
    folder: PathBuf,
}

impl Case {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "baleen-ref-tests-{}-{nanos}-{n}",
            std::process::id()
        ));
        let folder = root.join("sandbox");
        fs::create_dir_all(&folder).unwrap();
        let resolved = physical_directory(root.to_str().unwrap()).unwrap();
        let root = PathBuf::from(resolved);
        let folder = root.join("sandbox");
        Self { root, folder }
    }
    fn file(&self, rel: &str, size: usize) -> PathBuf {
        let path = self.folder.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, vec![b'>'; size]).unwrap();
        path
    }
    fn scan(&self) -> ScanResult {
        let mut settings = Settings::default();
        settings.folders = vec![self.folder.to_string_lossy().into_owned()];
        let mut scanner = StorageScanner::with_home(&self.folder.to_string_lossy(), false, epoch());
        scanner.run(&settings, false, &mut |_| {}).unwrap()
    }
    fn scan_with(&self, settings: &Settings) -> ScanResult {
        let mut scanner = StorageScanner::with_home(&self.folder.to_string_lossy(), false, epoch());
        scanner.run(settings, true, &mut |_| {}).unwrap()
    }
}

impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn drill_down_into_grouped_files_keeps_category_and_excludes_standalone_rows() {
    let case = Case::new();
    case.file("App/package.json", 6144);
    let log = case.file("App/output/current.log", 6144);
    case.file("App/output/movie.mov", 6144);
    case.file("App/logs/excluded.log", 6144);
    case.file("App/other/more.jsonl", 6144);
    case.file("App/output/readme", 6144);
    case.file("App/node_modules/package/in-package.log", 6144);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&log, case.folder.join("App/output/link.log")).unwrap();
    let _ = &log;
    let result = case.scan();
    let group = result
        .items
        .iter()
        .find(|i| i.kind == Kind::LOGS && i.partial)
        .expect("logs group");
    assert_eq!(group.files, 2);
    let listing = Inspector::inspect(group, &[]).unwrap();
    let names: std::collections::HashSet<String> =
        listing.rows.iter().map(|r| r.name.clone()).collect();
    assert_eq!(
        names,
        ["output", "other"].iter().map(|s| s.to_string()).collect()
    );
    assert_eq!(listing.total, group.bytes);
    let nested = Inspector::inspect(group, &["output".into()]).unwrap();
    assert_eq!(
        nested.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        vec!["current.log"]
    );
    let project = result
        .items
        .iter()
        .find(|i| i.kind == Kind::DOCUMENTS)
        .expect("documents grouped");
    assert_eq!(
        Inspector::inspect(project, &["output".into()])
            .unwrap()
            .rows
            .iter()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        vec!["readme"]
    );
    assert!(Inspector::resolve(group, &["..".into()]).is_err());
    assert!(Inspector::resolve(group, &["".into()]).is_err());
}

#[test]
fn cancellation_and_duplicate_roots() {
    let case = Case::new();
    case.file("Demo/.git/HEAD", 6144);
    let mut settings = Settings::default();
    let folder = case.folder.to_string_lossy().into_owned();
    settings.folders = vec![
        folder.clone(),
        folder.clone(),
        format!("{folder}/Demo"),
    ];
    let mut scanner = StorageScanner::with_home(&folder, false, epoch());
    let scan = scanner.run(&settings, false, &mut |_| {}).unwrap();
    assert_eq!(scan.items.len(), 1);
    let scanner = StorageScanner::with_home(&folder, false, epoch());
    scanner.cancel();
    let mut scanner = scanner;
    assert!(scanner.run(&settings, false, &mut |_| {}).is_err());
}

#[test]
fn fresh_profile_without_developer_folders_and_unlisted_application() {
    let case = Case::new();
    let bundle_id = "test.baleen.Unknown123";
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
    let result = case.scan_with(&Settings::default());
    assert_eq!(result.automatic_folders, Some(vec![]));
    assert!(result.unavailable.is_empty());
    assert_eq!(result.skipped, 0);
    assert_eq!(result.files, 6);
    let owners: std::collections::HashSet<String> =
        result.items.iter().map(|i| i.owner.clone()).collect();
    assert_eq!(owners, ["Glacier".to_string()].into_iter().collect());
    let kinds: std::collections::HashSet<Kind> =
        result.items.iter().map(|i| i.kind.clone()).collect();
    assert_eq!(
        kinds,
        [Kind::APPLICATION, Kind::CACHES, Kind::SUPPORT, Kind::LOGS]
            .into_iter()
            .collect()
    );
    let ids: std::collections::HashSet<String> = result
        .items
        .iter()
        .filter_map(|i| i.classification.as_ref().map(|c| c.id.clone()))
        .collect();
    assert_eq!(ids.len(), 1);
    for item in &result.items {
        let c = item.classification.as_ref().unwrap();
        assert_eq!(c.entity, Entity::Application);
        assert!(item.cleanup.is_none());
    }
    assert!(!result
        .items
        .iter()
        .any(|i| i.path.contains("Unrecognized") || i.path.contains("Documents")));
}

#[test]
fn auto_discovery_and_explicit_scopes_drive_the_same_index() {
    let case = Case::new();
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
    let result = case.scan_with(&Settings::default());
    let projects = format!("{}/Projects", case.folder.to_string_lossy());
    let workspace = format!("{}/Workspace", case.folder.to_string_lossy());
    assert_eq!(result.automatic_folders, Some(vec![projects.clone()]));
    let discovered = result.discovered_folders.unwrap();
    assert!(discovered.contains(&projects));
    assert!(discovered.contains(&workspace));
    let owners: std::collections::HashSet<String> =
        result.items.iter().map(|i| i.owner.clone()).collect();
    assert_eq!(
        owners,
        ["Web", "API", "pnpm ストア"]
            .into_iter()
            .map(|s| s.to_string())
            .collect()
    );
    let purposes: std::collections::HashSet<String> = result
        .items
        .iter()
        .filter(|i| i.kind == Kind::PNPM)
        .filter_map(|i| i.classification.as_ref().map(|c| c.purpose.clone()))
        .collect();
    assert_eq!(
        purposes,
        ["依存パッケージ", "共有ストア"]
            .into_iter()
            .map(|s| s.to_string())
            .collect()
    );
    for item in &result.items {
        if item.owner != "pnpm ストア" {
            assert_eq!(
                item.classification.as_ref().unwrap().workspace.as_deref(),
                Some("Customer")
            );
        }
    }
    let mut settings = Settings::default();
    settings.automatic_selection = Some(vec![]);
    settings.folders = vec![format!("{}/Data", case.folder.to_string_lossy())];
    let custom = case.scan_with(&settings);
    let owners: std::collections::HashSet<String> =
        custom.items.iter().map(|i| i.owner.clone()).collect();
    assert_eq!(
        owners,
        ["lab", "pnpm ストア"]
            .into_iter()
            .map(|s| s.to_string())
            .collect()
    );
}

#[test]
fn comparison_tracks_changes_and_scope() {
    let case = Case::new();
    case.file("A/package.json", 6144);
    case.file("A/work.log", 16384);
    case.file("A/image.png", 8192);
    let mut before = case.scan();
    before.at -= 10;
    fs::remove_file(case.folder.join("A/work.log")).unwrap();
    case.file("B/video.mp4", 65536);
    let mut current = case.scan();
    current.compare_with(Some(&before));
    let difference = current.comparison.as_ref().unwrap();
    let delta: i64 = current.total() as i64 - before.total() as i64;
    assert_eq!(difference.owners.iter().map(|c| c.delta).sum::<i64>(), delta);
    assert_eq!(difference.kinds.iter().map(|c| c.delta).sum::<i64>(), delta);
    assert!(difference
        .kinds
        .iter()
        .any(|c| c.label == "ログ" && c.delta < 0 && c.after == 0));
    assert_eq!(difference.owners.first().unwrap().label, "B");
    assert_eq!(
        current.items.first().unwrap().delta,
        Some(current.items.first().unwrap().bytes as i64)
    );
    assert!(!difference.different_scope);
    let mut separate = case.scan();
    separate.custom_folders = Some(vec!["/additional".into()]);
    separate.compare_with(Some(&before));
    assert!(separate.comparison.as_ref().unwrap().different_scope);
    assert!(separate.items.first().unwrap().delta.is_none());
}

#[test]
fn context_names_avoid_extension_cleanup_without_extensionless_metadata() {
    let case = Case::new();
    let samples: Vec<(&str, Kind)> = vec![
        ("Shared/Foo.framework/Versions/A/Resources/helper", Kind::RESOURCES),
        ("Shared/Foo.framework/Versions/A/_CodeSignature/CodeResources", Kind::METADATA),
        ("Shared/.DS_Store", Kind::METADATA),
        ("Shared/.gitkeep", Kind::METADATA),
        ("Shared/Docker.raw", Kind::VIRTUAL),
        ("Shared/lib/site-packages/a/DATA", Kind::PACKAGES),
        ("Shared/Default/History", Kind::DATABASE),
        ("Shared/Default/Preferences", Kind::CONFIG),
        ("Shared/Default/Network/Cookies", Kind::DATABASE),
        ("Shared/Default/GPUCache/index", Kind::CACHES),
        ("Shared/Default/GPUCache/data_1", Kind::CACHES),
        ("Shared/Local Storage/leveldb/CURRENT", Kind::DATABASE),
        ("Shared/Local Storage/leveldb/LOG", Kind::LOGS),
        ("Shared/db/LOCK", Kind::DATABASE),
        ("Shared/db/CURRENT", Kind::DATABASE),
        ("Shared/db/MANIFEST-0007", Kind::DATABASE),
        ("Shared/GPUCache/notes", Kind::OTHER),
        ("Shared/notes/Default/History", Kind::OTHER),
        ("Shared/notes/History", Kind::OTHER),
        ("Shared/notes/index", Kind::OTHER),
        ("Shared/notes/LOG", Kind::OTHER),
        ("Shared/notes/LOCK", Kind::OTHER),
        ("Shared/CodeResources", Kind::OTHER),
        ("Shared/notes/data_1", Kind::OTHER),
    ];
    for (name, _) in &samples {
        case.file(name, 6144);
    }
    let scan = case.scan();
    assert_eq!(scan.files, samples.len() as u64);
    let mut expected: std::collections::HashMap<Kind, usize> = std::collections::HashMap::new();
    for (_, kind) in &samples {
        *expected.entry(kind.clone()).or_insert(0) += 1;
    }
    let actual_kinds: std::collections::HashSet<Kind> =
        scan.items.iter().map(|i| i.kind.clone()).collect();
    assert_eq!(
        actual_kinds,
        expected.keys().cloned().collect::<std::collections::HashSet<_>>()
    );
    for item in &scan.items {
        assert!(item.cleanup.is_none());
        assert_eq!(item.files, *expected.get(&item.kind).unwrap() as u64);
        assert_eq!(Inspector::inspect(item, &[]).unwrap().total, item.bytes);
    }
}

#[test]
fn labels_use_shortest_distinguishing_parent_and_app_special_case() {
    let sources = vec![
        LabelSource { id: "a1".into(), name: "Shared".into(), path: "/x/one/Shared".into(), entity: Entity::Folder },
        LabelSource { id: "a2".into(), name: "Shared".into(), path: "/x/two/Shared".into(), entity: Entity::Folder },
        LabelSource { id: "a3".into(), name: "App".into(), path: "/Applications/App.app".into(), entity: Entity::Application },
        LabelSource { id: "a4".into(), name: "App".into(), path: "/Applications/Other.app".into(), entity: Entity::Folder },
    ];
    let labels = Labels::make(&sources);
    assert_eq!(labels["a1"], "Shared · one");
    assert_eq!(labels["a2"], "Shared · two");
    assert_eq!(labels["a3"], "App");
    assert!(labels["a4"].starts_with("App · "));
}
