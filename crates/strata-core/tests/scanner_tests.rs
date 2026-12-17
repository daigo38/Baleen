use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use strata_core::*;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempCase {
    root: PathBuf,
    folder: PathBuf,
    #[allow(dead_code)]
    checkpoint: PathBuf,
}

impl TempCase {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "strata-rs-tests-{}-{nanos}-{n}",
            std::process::id()
        ));
        let folder = root.join("sandbox");
        let checkpoint = root.join("recycle");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&checkpoint).unwrap();
        let resolved = physical_directory(root.to_str().unwrap()).unwrap();
        let root = PathBuf::from(resolved);
        let folder = root.join("sandbox");
        let checkpoint = root.join("recycle");
        Self {
            root,
            folder,
            checkpoint,
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.folder.join(rel)
    }

    #[allow(dead_code)]
    fn file(&self, rel: &str, bytes: usize) -> PathBuf {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, vec![b'>'; bytes]).unwrap();
        path
    }

    fn scan(&self) -> ScanResult {
        let mut settings = Settings::default();
        settings.folders = vec![self.folder.to_string_lossy().into_owned()];
        let mut scanner = StorageScanner::with_home(&self.folder.to_string_lossy(), false, epoch());
        scanner
            .run(&settings, false, &mut |_| {})
            .unwrap()
    }
}

impl Drop for TempCase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn file_identity_round_trips_swift_json_shape() {
    let case = TempCase::new();
    let file = case.file("A/file.txt", 10);
    let id = FileIdentity::from_path(file.to_str().unwrap()).unwrap();
    assert!(id.is_regular);
    let json = serde_json::to_value(id).unwrap();
    assert_eq!(json["inode"], id.ino);
    assert_eq!(json["owner"], id.uid);
    assert_eq!(json["isDir"], false);
    assert_eq!(json["link"], false);
    assert!(json.get("device").is_some());
    assert!(json.get("isRegular").is_none());
    let decoded: FileIdentity = serde_json::from_value(json).unwrap();
    assert_eq!(decoded, id);
}

#[test]
fn file_kinds_match_reference_samples() {
    let case = TempCase::new();
    let samples: Vec<(&str, Kind)> = vec![
        ("Mixed/deep/run.EXE", Kind::EXECUTABLES),
        ("Mixed/deep/lib.dylib", Kind::LIBRARIES),
        ("Mixed/deep/helper.dll", Kind::LIBRARIES),
        ("Mixed/deep/lib.so.1.2", Kind::LIBRARIES),
        ("Mixed/deep/code.py", Kind::CODE),
        ("Mixed/deep/INDEX.tsx", Kind::CODE),
        ("Mixed/deep/README", Kind::DOCUMENTS),
        ("Mixed/deep/notes.Md", Kind::DOCUMENTS),
        ("Mixed/deep/library.sqlite", Kind::DATABASE),
        ("Mixed/deep/library.sqlite-wal", Kind::DATABASE),
        ("Mixed/deep/records.JSON", Kind::STRUCTURED),
        ("Mixed/deep/settings.ini", Kind::CONFIG),
        ("Mixed/deep/.gitignore", Kind::CONFIG),
        ("Mixed/deep/family.woff2", Kind::FONTS),
        ("Mixed/deep/cache.bin", Kind::BINARY),
        ("Mixed/deep/photo.avif", Kind::MEDIA),
        ("Mixed/deep/profile.zip", Kind::ARCHIVES),
        ("Mixed/deep/movie.mxf", Kind::MEDIA),
        ("Mixed/deep/output.log.2", Kind::LOGS),
        ("Mixed/deep/docs.backup", Kind::BACKUPS),
        ("Mixed/deep/weights.gguf", Kind::MODELS),
        ("Mixed/deep/blob", Kind::OTHER),
        ("Mixed/deep/x.unknownstrataformat", Kind::OTHER),
    ];
    for (name, _) in &samples {
        case.file(name, 6144);
    }
    let tool = case.file("Mixed/deep/tool", 6144);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _ = &tool;
    let scan = case.scan();
    assert_eq!(scan.index_version, Some(3));
    assert_eq!(scan.files, (samples.len() + 1) as u64);
    assert_eq!(
        scan.items.iter().map(|i| i.id.clone()).collect::<std::collections::HashSet<_>>().len(),
        scan.items.len()
    );
    assert_eq!(
        scan.items.iter().find(|i| i.kind == Kind::OTHER).unwrap().files,
        2
    );
    let expected: std::collections::HashMap<Kind, Vec<String>> = {
        let mut map: std::collections::HashMap<Kind, Vec<String>> =
            std::collections::HashMap::new();
        for (name, kind) in &samples {
            map.entry(kind.clone())
                .or_default()
                .push(leaf(name).to_string());
        }
        map.entry(Kind::EXECUTABLES).or_default().push("tool".into());
        map
    };
    let kinds: std::collections::HashSet<Kind> = scan.items.iter().map(|i| i.kind.clone()).collect();
    let expected_kinds: std::collections::HashSet<Kind> = expected.keys().cloned().collect();
    assert_eq!(kinds, expected_kinds);
    for item in &scan.items {
        assert!(item.cleanup.is_none());
        assert!(item.partial);
        let list = Inspector::inspect(item, &["deep".to_string()]).unwrap();
        let names: std::collections::HashSet<String> =
            list.rows.iter().map(|r| r.name.clone()).collect();
        let exp: std::collections::HashSet<String> =
            expected.get(&item.kind).cloned().unwrap_or_default().into_iter().collect();
        assert_eq!(names, exp, "kind {} rows", item.kind);
        assert_eq!(item.bytes, list.total);
        assert_eq!(Inspector::inspect(item, &[]).unwrap().total, item.bytes);
    }
}

#[test]
fn disambiguates_owners_with_shortest_parent() {
    let case = TempCase::new();
    case.file("Projects/Org/App/package.json", 100);
    case.file("Projects/Org/App/pnpm-lock.yaml", 100);
    case.file("Projects/Org/App/node_modules/entry", 2048);
    case.file("Projects/Other/App/package.json", 100);
    case.file("Projects/Other/App/pnpm-lock.yaml", 100);
    case.file("Projects/Other/App/node_modules/entry", 2048);
    let scan = case.scan();
    let pnpm_rows: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.kind == Kind::PNPM)
        .collect();
    assert_eq!(pnpm_rows.len(), 2);
    assert_eq!(pnpm_rows[0].files, 1);
    let owners: std::collections::HashSet<String> =
        pnpm_rows.iter().map(|i| i.owner.clone()).collect();
    assert!(owners.iter().any(|o| o.starts_with("App · ")));
    assert_eq!(owners.len(), 2);
    let workspaces: std::collections::HashSet<String> = scan
        .items
        .iter()
        .filter_map(|i| i.classification.as_ref().and_then(|c| c.workspace.clone()))
        .collect();
    assert!(workspaces.contains("Org"));
    assert!(workspaces.contains("Other"));
}

#[test]
fn test_dimensions_and_links_and_day_mask() {
    let case = TempCase::new();
    case.file("赤いプロジェクト/package.json", 6144);
    case.file("赤いプロジェクト/pnpm-lock.yaml", 6144);
    case.file("赤いプロジェクト/node_modules/.pnpm/a/file.txt", 6144);
    let one = case
        .scan()
        .items
        .into_iter()
        .find(|i| i.owner == "赤いプロジェクト" && i.kind == Kind::PNPM)
        .unwrap();
    assert_eq!(one.cleanup, Some(Cleanup::Dependencies));
    assert!(one.classification.as_ref().unwrap().purpose == "依存パッケージ");
    assert_eq!(one.classification.as_ref().unwrap().manager.as_deref(), Some("pnpm"));

    case.file("Another/package.json", 6144);
    case.file("Another/package-lock.json", 6144);
    let a = case.file("Another/node_modules/file.bin", 13584);
    let second = case.path("赤いプロジェクト/node_modules/shared.bin");
    fs::hard_link(&a, &second).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&case.folder, case.path("recursive")).unwrap();
    case.file("Another/public/movie.mp4", 6144);
    let result = case.scan();
    assert_eq!(result.files, 8);
    assert_eq!(result.links, 1);
    assert_eq!(result.skipped, 0);
    let linked = result.items.iter().filter(|i| i.shared > 0).count();
    assert_eq!(linked, 2);
    let media = result.items.iter().find(|i| i.kind == Kind::MEDIA).unwrap();
    assert!(result.items.iter().any(|i| i.kind == Kind::PNPM));
    assert!(result.items.iter().any(|i| i.kind == Kind::NPM));
    let st = strata_platform::lstat_info(a.to_str().unwrap()).unwrap();
    assert_eq!(result.total(), media.bytes * 6 + st.allocated);
    assert!(one.accessed.unwrap_or(0) > 0);
    assert_eq!(one.days, 1);
}

#[test]
fn day_mask_uses_distinct_local_days() {
    let case = TempCase::new();
    let anchor = chrono::Local::now().date_naive();
    let midnight = <chrono::Local as chrono::TimeZone>::from_local_datetime(&chrono::Local, &anchor.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .unwrap();
    let now = midnight.timestamp() + 3600 * 14;
    let days = [0i64, 0, 3, 29, 30, 40];
    for (i, day) in days.iter().enumerate() {
        let p = case.file(&format!("ages/entry-{i}"), 4096);
        let stamp = now - day * 86400;
        #[cfg(unix)]
        {
            use std::ffi::CString;
            let c = CString::new(p.to_str().unwrap()).unwrap();
            let mut tv: [libc::timeval; 2] = [
                libc::timeval {
                    tv_sec: stamp as libc::time_t,
                    tv_usec: 0,
                },
                libc::timeval {
                    tv_sec: stamp as libc::time_t,
                    tv_usec: 0,
                },
            ];
            assert_eq!(unsafe { libc::utimes(c.as_ptr(), tv.as_mut_ptr()) }, 0);
        }
        let _ = (&p, &stamp);
    }
    let mut settings = Settings::default();
    settings.folders = vec![case.folder.to_string_lossy().into_owned()];
    let mut scanner =
        StorageScanner::with_home(&case.folder.to_string_lossy(), false, now);
    let result = scanner.run(&settings, false, &mut |_| {}).unwrap();
    let item = result.items.first().unwrap();
    assert_eq!(item.files, 6);
    assert_eq!(item.recent, 4);
    assert_eq!(item.days, 3);
    assert_eq!(item.day_mask, Some(1 | (1 << 3) | (1 << 29)));
    assert_eq!(item.accessed, Some(now));
}

#[test]
fn file_ages_count_both_old_atime_and_mtime() {
    let case = TempCase::new();
    let reference = epoch();
    let rows = [(12i64, 12i64), (46, 70), (97, 121), (90, 2), (9, 210), (184, 186)];
    for (i, (at, mt)) in rows.iter().enumerate() {
        let p = case.file(&format!("Workspace/Files/{i}.bin"), 6144);
        #[cfg(unix)]
        {
            use std::ffi::CString;
            let c = CString::new(p.to_str().unwrap()).unwrap();
            let mut tv: [libc::timeval; 2] = [
                libc::timeval {
                    tv_sec: (reference - at * 86400) as libc::time_t,
                    tv_usec: 0,
                },
                libc::timeval {
                    tv_sec: (reference - mt * 86400) as libc::time_t,
                    tv_usec: 0,
                },
            ];
            assert_eq!(unsafe { libc::utimes(c.as_ptr(), tv.as_mut_ptr()) }, 0);
        }
        let _ = (&p, &at, &mt, &reference);
    }
    let result = case.scan();
    let selected = result.items.first().unwrap();
    let unit = selected.bytes / 6;
    assert!(unit > 0);
    let data = InactiveBytes::sum(&result.items).unwrap();
    assert_eq!(data.at_least7d, unit * 5);
    assert_eq!(data.at_least30d, unit * 3);
    assert_eq!(data.at_least90d, unit * 2);
    assert_eq!(data.at_least180d, unit);
    assert_eq!(data.unknown, 0);
    let details = Inspector::inspect(selected, &[]).unwrap();
    assert_eq!(details.rows.first().unwrap().inactive_bytes.at_least30d, unit * 3);
}

#[test]
fn standalone_files_projects_and_packages_stay_disjoint() {
    let case = TempCase::new();
    case.file("Space/package.json", 6144);
    case.file("Space/src/header.h", 6144);
    case.file("Space/src/manifest.json", 6144);
    case.file("Space/node_modules/lib/file.json", 6144);
    case.file("Space/data/large.json", 110 * 1024 * 1024);
    let flat = case.file("tool", 6144);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&flat, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let scan = case.scan();
    assert_eq!(scan.files, 6);
    let flat_item = scan.items.iter().find(|i| i.path == flat.to_string_lossy()).unwrap();
    assert_eq!(flat_item.kind, Kind::EXECUTABLES);
    let project: Vec<_> = scan.items.iter().filter(|i| i.owner == "Space").collect();
    let sources = project.iter().find(|i| i.kind == Kind::SOURCES).unwrap();
    assert_eq!(sources.files, 1);
    assert_eq!(project.iter().filter(|i| i.kind == Kind::NODE).count(), 1);
    assert_eq!(project.iter().filter(|i| i.kind == Kind::CODE).count(), 1);
    let structured: Vec<_> = project.iter().filter(|i| i.kind == Kind::STRUCTURED).collect();
    assert_eq!(structured.len(), 2);
    let big_path = case.path("Space/data/large.json").to_string_lossy().into_owned();
    let individual = project.iter().find(|i| i.path == big_path).unwrap();
    assert!(!individual.partial);
    let group = project
        .iter()
        .find(|i| i.kind == Kind::STRUCTURED && i.partial)
        .unwrap();
    let list = Inspector::inspect(group, &[]).unwrap();
    assert_eq!(list.rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), vec!["src"]);
    assert!(project.iter().all(|i| i.classification.as_ref().unwrap().category.as_deref() == Some("JavaScript 系")));
}

#[test]
fn unfamiliar_formats_round_trip() {
    let case = TempCase::new();
    for name in ["first.xyztest", "another.XYZTEST", "odd.b8c", "unknown", "data.1200", "data.fa329b56"] {
        case.file(&format!("Mixed/{name}"), 6144);
    }
    let result = case.scan();
    let format = result.items.iter().find(|i| i.kind.as_str() == "XYZTEST 形式").unwrap();
    assert_eq!(format.classification.as_ref().unwrap().purpose, "用途未判定");
    assert!(format.cleanup.is_none());
    assert_eq!(format.files, 2);
    assert_eq!(Inspector::inspect(format, &[]).unwrap().rows.len(), 2);
    assert_eq!(result.items.iter().find(|i| i.kind == Kind::OTHER).unwrap().files, 3);
    assert!(result.items.iter().any(|i| i.kind.as_str() == "B8C 形式"));
    let encoded = serde_json::to_string(&result).unwrap();
    let decoded: ScanResult = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>(), result.items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>());
    assert_eq!(serde_json::to_string(&Kind::PNPM).unwrap(), "\"pnpm\"");
    assert!(serde_json::from_str::<Kind>("\"<x> 形式\"").is_err());
    assert!(serde_json::from_str::<Kind>("\"unknown\"").is_err());
}

#[test]
fn app_category_follows_bundle() {
    let mut index = ApplicationIndex::new();
    let app = index.add(
        "/Applications/Example.app",
        Some("org.example.test"),
        Some("public.app-category.developer-tools"),
    );
    assert_eq!(app.source.category.as_deref(), Some("開発"));
    assert_eq!(index.find("org.example.test").unwrap().source.category.as_deref(), Some("開発"));
    assert_eq!(index.find("Example").unwrap().source.id, app.source.id);
    let unknown = index.add("/Applications/Unknown.app", None, Some("unknown"));
    assert!(unknown.source.category.is_none());
}

#[test]
fn nested_git_project_and_target_cleanup() {
    let case = TempCase::new();
    case.file("Rust/Cargo.toml", 100);
    case.file("Rust/CACHEDIR.TAG", 100);
    case.file("Rust/target/artifact", 6144);
    let first = case.scan();
    let target = first.items.iter().find(|i| i.kind == Kind::BUILDS).unwrap();
    assert!(target.cleanup.is_none());
    case.file("Rust/target/CACHEDIR.TAG", 100);
    let second = case.scan();
    let target = second.items.iter().find(|i| i.kind == Kind::BUILDS).unwrap();
    assert_eq!(target.cleanup, Some(Cleanup::Build));
}
