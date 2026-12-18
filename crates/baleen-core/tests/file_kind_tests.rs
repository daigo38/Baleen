mod common;

use common::TempCase;
use std::collections::{HashMap, HashSet};
use baleen_core::*;

#[test]
fn metadata_partitions_leave_only_unrecognized_files_and_are_not_cleanup_authority() {
    let case = TempCase::new();
    let samples: Vec<(&str, Kind)> = vec![
        ("run.EXE", Kind::EXECUTABLES),
        ("lib.dylib", Kind::LIBRARIES),
        ("helper.dll", Kind::LIBRARIES),
        ("lib.so.1.2", Kind::LIBRARIES),
        ("code.py", Kind::CODE),
        ("INDEX.tsx", Kind::CODE),
        ("README", Kind::DOCUMENTS),
        ("notes.Md", Kind::DOCUMENTS),
        ("library.sqlite", Kind::DATABASE),
        ("library.sqlite-wal", Kind::DATABASE),
        ("records.JSON", Kind::STRUCTURED),
        ("settings.ini", Kind::CONFIG),
        (".gitignore", Kind::CONFIG),
        ("family.woff2", Kind::FONTS),
        ("cache.bin", Kind::BINARY),
        ("photo.avif", Kind::MEDIA),
        ("profile.zip", Kind::ARCHIVES),
        ("movie.mxf", Kind::MEDIA),
        ("output.log.2", Kind::LOGS),
        ("docs.backup", Kind::BACKUPS),
        ("weights.gguf", Kind::MODELS),
        ("blob", Kind::OTHER),
        ("x.unknownbaleenformat", Kind::OTHER),
    ];
    for (name, _) in &samples {
        case.file(&format!("Mixed/deep/{name}"), 6144);
    }
    let executable = case.file("Mixed/deep/tool", 6144);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let _ = &executable;
    let scan = case.scan();
    assert_eq!(scan.index_version, Some(ScanResult::CURRENT_INDEX_VERSION));
    assert_eq!(scan.files, (samples.len() + 1) as u64);
    let unique: HashSet<String> = scan.items.iter().map(|item| item.id.clone()).collect();
    assert_eq!(unique.len(), scan.items.len());
    assert_eq!(
        scan.items
            .iter()
            .find(|item| item.kind == Kind::OTHER)
            .unwrap()
            .files,
        2
    );
    let mut expected: HashMap<Kind, Vec<String>> = HashMap::new();
    for (name, kind) in &samples {
        expected
            .entry(kind.clone())
            .or_default()
            .push(leaf(name).to_string());
    }
    expected
        .entry(Kind::EXECUTABLES)
        .or_default()
        .push("tool".to_string());
    let kinds: HashSet<Kind> = scan.items.iter().map(|item| item.kind.clone()).collect();
    assert_eq!(
        kinds,
        expected.keys().cloned().collect::<HashSet<Kind>>()
    );
    for item in &scan.items {
        assert!(item.cleanup.is_none());
        assert!(item.partial);
        let list = Inspector::inspect(item, &["deep".to_string()]).unwrap();
        let names: HashSet<String> = list.rows.iter().map(|row| row.name.clone()).collect();
        let want: HashSet<String> = expected
            .get(&item.kind)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .collect();
        assert_eq!(names, want);
        assert_eq!(item.bytes, list.total);
        assert_eq!(Inspector::inspect(item, &[]).unwrap().total, item.bytes);
    }
}

#[test]
fn names_without_extensions_use_storage_context_without_authorizing_cleanup() {
    let case = TempCase::new();
    let samples: Vec<(&str, Kind)> = vec![
        ("Shared/Foo.framework/Versions/A/Resources/helper", Kind::RESOURCES),
        (
            "Shared/Foo.framework/Versions/A/_CodeSignature/CodeResources",
            Kind::METADATA,
        ),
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
    let mut expected: HashMap<Kind, usize> = HashMap::new();
    for (_, kind) in &samples {
        *expected.entry(kind.clone()).or_insert(0) += 1;
    }
    let kinds: HashSet<Kind> = scan.items.iter().map(|item| item.kind.clone()).collect();
    assert_eq!(kinds, expected.keys().cloned().collect::<HashSet<_>>());
    for item in &scan.items {
        assert!(item.cleanup.is_none());
        assert_eq!(item.files as usize, *expected.get(&item.kind).unwrap());
        assert_eq!(Inspector::inspect(item, &[]).unwrap().total, item.bytes);
    }
}

#[test]
fn standalone_files_project_sources_and_packages_stay_disjoint() {
    let case = TempCase::new();
    case.file("Space/package.json", 6144);
    case.file("Space/src/header.h", 6144);
    case.file("Space/src/manifest.json", 6144);
    case.file("Space/node_modules/lib/file.json", 6144);
    let big = case.file("Space/data/large.json", 110 * MIB as usize);
    let flat = case.file("tool", 6144);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&flat, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let scan = case.scan();
    assert_eq!(scan.files, 6);
    let flat_item = scan
        .items
        .iter()
        .find(|item| item.path == flat.to_string_lossy())
        .unwrap();
    assert_eq!(flat_item.kind, Kind::EXECUTABLES);
    let project: Vec<&StorageItem> = scan
        .items
        .iter()
        .filter(|item| item.owner == "Space")
        .collect();
    assert_eq!(
        project
            .iter()
            .find(|item| item.kind == Kind::SOURCES)
            .unwrap()
            .files,
        1
    );
    assert_eq!(project.iter().filter(|i| i.kind == Kind::NODE).count(), 1);
    assert_eq!(project.iter().filter(|i| i.kind == Kind::CODE).count(), 1);
    let structured: Vec<&&StorageItem> = project
        .iter()
        .filter(|item| item.kind == Kind::STRUCTURED)
        .collect();
    assert_eq!(structured.len(), 2);
    let individual = project
        .iter()
        .find(|item| item.path == big.to_string_lossy())
        .unwrap();
    assert!(!individual.partial);
    let group = project
        .iter()
        .find(|item| item.kind == Kind::STRUCTURED && item.partial)
        .unwrap();
    assert_eq!(
        Inspector::inspect(group, &[])
            .unwrap()
            .rows
            .iter()
            .map(|row| row.name.as_str())
            .collect::<Vec<_>>(),
        vec!["src"]
    );
    assert!(project.iter().all(|item| {
        item.classification
            .as_ref()
            .and_then(|c| c.category.as_deref())
            == Some("JavaScript 系")
    }));
}

#[test]
fn unfamiliar_file_formats_remain_separate_and_round_trip_as_strings() {
    let case = TempCase::new();
    for name in [
        "first.xyztest",
        "another.XYZTEST",
        "odd.b8c",
        "unknown",
        "data.1200",
        "data.fa329b56",
    ] {
        case.file(&format!("Mixed/{name}"), 6144);
    }
    let result = case.scan();
    let format = result
        .items
        .iter()
        .find(|item| item.kind.as_str() == "XYZTEST 形式")
        .unwrap();
    assert_eq!(
        format.classification.as_ref().unwrap().purpose,
        "用途未判定"
    );
    assert!(format.cleanup.is_none());
    assert_eq!(format.files, 2);
    assert_eq!(Inspector::inspect(format, &[]).unwrap().rows.len(), 2);
    assert_eq!(
        result
            .items
            .iter()
            .find(|item| item.kind == Kind::OTHER)
            .unwrap()
            .files,
        3
    );
    assert_eq!(
        result
            .items
            .iter()
            .find(|item| item.kind.as_str() == "B8C 形式")
            .unwrap()
            .files,
        1
    );
    let encoded = serde_json::to_string(&result).unwrap();
    let decoded: ScanResult = serde_json::from_str(&encoded).unwrap();
    assert_eq!(
        decoded.items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>(),
        result.items.iter().map(|i| i.kind.clone()).collect::<Vec<_>>()
    );
    assert_eq!(serde_json::to_string(&Kind::PNPM).unwrap(), "\"pnpm\"");
    assert!(Kind::from_raw("<x> 形式").is_none());
    assert!(Kind::from_raw("unknown").is_none());
}

#[test]
fn declared_app_category_follows_bundle_across_renames_and_matching_support_data() {
    let mut index = ApplicationIndex::new();
    let app = index.add(
        "/Applications/Example.app",
        Some("org.example.test"),
        Some("public.app-category.developer-tools"),
    );
    assert_eq!(app.source.category.as_deref(), Some("開発"));
    assert_eq!(
        index
            .find("org.example.test")
            .unwrap()
            .source
            .category
            .as_deref(),
        Some("開発")
    );
    assert_eq!(index.find("Example").unwrap().source.id, app.source.id);
    assert!(index
        .add("/Applications/Unknown.app", None, Some("unknown"))
        .source
        .category
        .is_none());
}
