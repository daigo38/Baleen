mod common;

use common::TempCase;
use std::collections::HashSet;
use std::process::{Child, Command};
use baleen_core::*;

struct Children(Vec<Child>);
impl Drop for Children {
    fn drop(&mut self) {
        for child in &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn roots(case: &TempCase, names: &[&str]) -> ScanResult {
    let mut settings = Settings::default();
    settings.folders = names
        .iter()
        .map(|name| case.path_string(name))
        .collect();
    let mut scanner =
        StorageScanner::with_home(&case.folder.to_string_lossy(), false, epoch());
    scanner.run(&settings, false, &mut |_| {}).unwrap()
}

#[test]
fn nested_project_boundary_does_not_depend_on_chosen_parent() {
    let case = TempCase::new();
    case.create_node_project("Projects/Customer/Web", Some("pnpm-lock.yaml"));
    case.create_node_project("Projects/Customer/API", Some("pnpm-lock.yaml"));
    case.file("Projects/Customer/summary.log", 6144);
    case.file("Projects/Customer/Web/a.log", 6144);
    let result = roots(&case, &["Projects"]);
    let projects: Vec<&StorageItem> = result
        .items
        .iter()
        .filter(|item| item.kind == Kind::PNPM)
        .collect();
    let owners: HashSet<&str> = projects.iter().map(|item| item.owner.as_str()).collect();
    assert_eq!(owners, ["Web", "API"].into_iter().collect());
    let direct_scan = roots(&case, &["Projects/Customer"]);
    let direct: Vec<&StorageItem> = direct_scan
        .items
        .iter()
        .filter(|item| item.kind == Kind::PNPM)
        .collect();
    let first_ids: HashSet<String> = projects.iter().map(|item| item.id.clone()).collect();
    let direct_ids: HashSet<String> = direct.iter().map(|item| item.id.clone()).collect();
    assert_eq!(first_ids, direct_ids);
    let logs = result
        .items
        .iter()
        .find(|item| item.kind == Kind::LOGS && item.owner == "Customer")
        .expect("customer logs");
    assert_eq!(logs.files, 1);
    let inspected = Inspector::inspect(logs, &[]).unwrap();
    assert_eq!(
        inspected.rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        vec!["summary.log"]
    );
}

#[test]
fn same_names_stay_separate_when_both_folders_are_selected() {
    let case = TempCase::new();
    case.create_node_project("Work/site", Some("pnpm-lock.yaml"));
    case.create_node_project("Personal/site", Some("pnpm-lock.yaml"));
    let result = roots(&case, &["Work", "Personal"]);
    let selected: Vec<&StorageItem> = result
        .items
        .iter()
        .filter(|item| item.kind == Kind::PNPM)
        .collect();
    let owners: HashSet<&str> = selected.iter().map(|item| item.owner.as_str()).collect();
    let folders: HashSet<&str> = selected.iter().map(|item| item.folder.as_str()).collect();
    assert_eq!(owners.len(), 2);
    assert_eq!(folders.len(), 2);
    let ids: HashSet<String> = selected.iter().map(|item| item.id.clone()).collect();
    let reversed: HashSet<String> = roots(&case, &["Personal", "Work"])
        .items
        .into_iter()
        .filter(|item| item.kind == Kind::PNPM)
        .map(|item| item.id)
        .collect();
    assert_eq!(ids, reversed);
}

#[test]
fn workspace_lock_gives_attribution_but_never_cleanup_authority() {
    let case = TempCase::new();
    case.file("Mono/pnpm-lock.yaml", 6144);
    case.file("Mono/pnpm-workspace.yaml", 6144);
    case.file("Mono/package.json", 6144);
    case.create_node_project("Mono/packages/mobile", None);
    case.create_node_project("Mono/packages/other", Some("yarn.lock"));
    let result = case.scan();
    let mobile = result
        .items
        .iter()
        .find(|item| item.path.ends_with("mobile/node_modules"))
        .expect("mobile node_modules");
    assert_eq!(mobile.kind, Kind::PNPM);
    assert_eq!(mobile.owner, "mobile");
    assert_eq!(mobile.cleanup, None);
    assert!(result
        .items
        .iter()
        .any(|item| item.owner == "other" && item.kind == Kind::YARN));
}

#[test]
fn unrelated_repository_and_conflicting_locks_do_not_inherit() {
    let case = TempCase::new();
    case.file("Kit/pnpm-lock.yaml", 6144);
    case.create_node_project("Kit/Child", None);
    case.file("Kit/Child/.git/HEAD", 6144);
    case.create_node_project("Kit/Two", Some("pnpm-lock.yaml"));
    case.file("Kit/Two/bun.lock", 6144);
    case.file("Kit/Two/node_modules/.pnpm/data", 6144);
    let result: Vec<StorageItem> = case
        .scan()
        .items
        .into_iter()
        .filter(|item| item.path.ends_with("/node_modules"))
        .collect();
    assert_eq!(result.len(), 2);
    assert!(result.iter().all(|item| item.cleanup.is_none()));
    assert!(result
        .iter()
        .any(|item| item.path.ends_with("/Child/node_modules") && item.kind == Kind::NODE));
}

#[test]
fn repository_named_like_generated_data_is_always_protected() {
    let case = TempCase::new();
    case.create_node_project("Site", Some("pnpm-lock.yaml"));
    let prior = case
        .scan()
        .items
        .into_iter()
        .find(|item| item.cleanup == Some(Cleanup::Dependencies))
        .expect("cleanup item");
    case.file("Site/node_modules/.git/HEAD", 6144);
    case.file("Site/node_modules/src/important.ts", 6144);
    case.file("Site/build/.hg/branch", 6144);
    case.file("Site/build/notes.md", 6144);
    case.file("Site/.next/.svn/entries", 6144);
    case.file("Site/.next/source.ts", 6144);
    assert!(!case.service().review(&[prior]).can_proceed);
    let current = case.scan();
    assert!(current.items.iter().all(|item| item.cleanup.is_none()));
    for owner in ["node_modules", "build", ".next"] {
        assert!(current.items.iter().any(|item| {
            item.owner == owner
                && item
                    .classification
                    .as_ref()
                    .map(|c| c.entity == Entity::Project)
                    .unwrap_or(false)
        }));
    }
}

#[test]
fn directories_with_manifest_names_cannot_authorize_cleanup() {
    let case = TempCase::new();
    case.file("Random/Package.swift/note", 6144);
    case.file("Random/.build/archive", 6144);
    case.file("Random/package.json/retain", 6144);
    case.file("Random/.next/backup", 6144);
    case.file("Random/pnpm-workspace.yaml/draft", 6144);
    let current = case.scan();
    assert!(!current.items.iter().any(|item| {
        item.cleanup.is_some()
            || item
                .classification
                .as_ref()
                .map(|c| c.entity == Entity::Project)
                .unwrap_or(false)
    }));
}

#[test]
fn two_live_processes_with_same_name_use_closest_indexed_project() {
    let case = TempCase::new();
    case.create_node_project("Personal/site", Some("pnpm-lock.yaml"));
    case.create_node_project("Work/site", Some("pnpm-lock.yaml"));
    case.file("Work/site/web/lib/data.log", 6144);
    case.create_node_project("Work/site/web", Some("pnpm-lock.yaml"));
    let scan = roots(&case, &["Personal", "Work"]);
    let index = RuntimeIndex::new(Some(&scan));
    let bin = case.root_path("node");
    std::fs::copy("/bin/sleep", &bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let paths = ["Work/site", "Personal/site", "Work/site/web/lib"];
    let mut children = Children(Vec::new());
    for path in paths {
        let child = Command::new(&bin)
            .arg("90")
            .current_dir(case.path(path))
            .spawn()
            .unwrap();
        children.0.push(child);
    }
    let mut probe = SystemProbe::new();
    let snapshot = probe.read(&index);
    let rows: Vec<RuntimeRow> = children
        .0
        .iter()
        .map(|child| {
            snapshot
                .rows
                .iter()
                .find(|row| row.pid == child.id() as i32)
                .cloned()
                .expect("row for child")
        })
        .collect();
    let owners: HashSet<&str> = rows.iter().map(|row| row.owner.as_str()).collect();
    assert_eq!(owners.len(), 3);
    let ids: HashSet<&str> = rows
        .iter()
        .filter_map(|row| row.classification.as_ref().map(|c| c.id.as_str()))
        .collect();
    assert_eq!(ids.len(), 3);
    for (i, row) in rows.iter().enumerate() {
        let path = if i == 2 { "Work/site/web" } else { paths[i] };
        let folder = format!("{}/{path}", case.folder.to_string_lossy());
        let item = scan
            .items
            .iter()
            .find(|item| item.folder == folder && item.kind == Kind::PNPM)
            .unwrap_or_else(|| panic!("pnpm item for {path}"));
        assert_eq!(item.owner, row.owner);
        assert_eq!(
            item.classification.as_ref().map(|c| c.id.as_str()),
            row.classification.as_ref().map(|c| c.id.as_str())
        );
        assert_eq!(row.project_name.as_deref(), Some(row.owner.as_str()));
        assert_eq!(
            row.classification
                .as_ref()
                .and_then(|c| c.workspace_id.clone()),
            item.classification
                .as_ref()
                .and_then(|c| c.workspace_id.clone())
        );
        assert_eq!(
            row.classification.as_ref().and_then(|c| c.manager.as_deref()),
            Some("pnpm")
        );
        assert_eq!(
            row.classification.as_ref().map(|c| c.confidence),
            Some(Confidence::High)
        );
        assert!(row.adjustable);
    }
    let instance = rows.first().unwrap().clone();
    let mut cpu = Rule::new(
        new_uuid(),
        RuleTrigger::Cpu,
        instance.owner.clone(),
        4.0,
        60,
        true,
        RuleAction::Throttle,
    );
    cpu.bind(None, &scan.items, &rows).unwrap();
    assert!(cpu.matches_row(&instance));
    let mut changed = rows[1].clone();
    changed.owner = instance.owner.clone();
    assert!(!cpu.matches_row(&changed));
    let mut alternate = instance.clone();
    alternate.owner = "site".to_string();
    assert!(cpu.matches_row(&alternate));
    let mut storage = Rule::new(
        new_uuid(),
        RuleTrigger::Storage,
        "pnpm",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    storage.storage_owner = Some(instance.owner.clone());
    storage.bind(None, &scan.items, &[]).unwrap();
    assert_eq!(storage.owner_id, cpu.owner_id);
    assert_eq!(
        scan.items.iter().filter(|item| storage.matches_item(item)).count(),
        1
    );
}

#[test]
fn identity_does_not_change_when_another_site_is_added() {
    let case = TempCase::new();
    case.create_node_project("West/Site", Some("pnpm-lock.yaml"));
    case.create_node_project("East/Site", Some("pnpm-lock.yaml"));
    let one = roots(&case, &["West"]);
    let both = roots(&case, &["East", "West"]);
    let first = one
        .items
        .iter()
        .find(|item| item.kind == Kind::PNPM)
        .unwrap()
        .clone();
    let second = both
        .items
        .iter()
        .find(|item| item.path == first.path)
        .unwrap()
        .clone();
    assert_eq!(
        first.classification.as_ref().map(|c| c.id.clone()),
        second.classification.as_ref().map(|c| c.id.clone())
    );
    assert_eq!(first.id, second.id);
    assert_ne!(first.owner, second.owner);
    let mut rule = Rule::new(
        new_uuid(),
        RuleTrigger::Storage,
        "pnpm",
        1.0,
        1,
        true,
        RuleAction::Notify,
    );
    rule.storage_owner = Some(first.owner.clone());
    rule.bind(None, &one.items, &[]).unwrap();
    let matching: Vec<String> = both
        .items
        .iter()
        .filter(|item| rule.matches_item(item))
        .map(|item| item.path.clone())
        .collect();
    assert_eq!(matching, vec![first.path.clone()]);
}

#[test]
fn mixed_language_project_uses_artifact_and_executable_instead_of_one_lock_for_all_files() {
    let case = TempCase::new();
    case.create_node_project("Mixed", Some("pnpm-lock.yaml"));
    case.file("Mixed/pyproject.toml", 6144);
    case.file("Mixed/uv.lock", 6144);
    case.file("Mixed/.venv/bin/tool", 6144);
    case.file("Mixed/Package.swift", 6144);
    case.file("Mixed/.build/debug/executable", 6144);
    case.file("Mixed/dist/app.js", 6144);
    case.file("Mixed/vendor/docs/file", 6144);
    let scan = case.scan();
    let managers: std::collections::HashMap<String, String> = scan
        .items
        .iter()
        .filter_map(|item| {
            item.classification
                .as_ref()
                .and_then(|c| c.manager.clone())
                .map(|manager| (leaf(&item.path), manager))
        })
        .collect();
    assert_eq!(
        managers,
        [
            (".venv".to_string(), "uv".to_string()),
            ("node_modules".to_string(), "pnpm".to_string()),
            (".build".to_string(), "SwiftPM".to_string()),
        ]
        .into_iter()
        .collect()
    );
    let index = RuntimeIndex::new(Some(&scan));
    let path = case.path_string("Mixed");
    assert_eq!(
        index
            .project(&path, None)
            .and_then(|m| m.source.manager.clone()),
        None
    );
    assert_eq!(
        index
            .project(&path, Some("swift"))
            .and_then(|m| m.source.manager.clone()),
        Some("SwiftPM".to_string())
    );
    assert_eq!(
        index
            .project(&path, Some("python3.12"))
            .and_then(|m| m.source.manager.clone()),
        Some("uv".to_string())
    );
    assert_eq!(
        index
            .project(&path, Some("node"))
            .and_then(|m| m.source.manager.clone()),
        Some("pnpm".to_string())
    );
    assert_eq!(
        index
            .project(&path, Some("helper"))
            .and_then(|m| m.source.manager.clone()),
        None
    );
    case.file("Mixed/poetry.lock", 6144);
    let revised = roots(&case, &["Mixed"]);
    let venv = revised
        .items
        .iter()
        .find(|item| item.path.ends_with("/.venv"))
        .unwrap();
    assert_eq!(
        venv.classification.as_ref().and_then(|c| c.manager.clone()),
        None
    );
}

#[test]
fn unknown_helper_may_inherit_evidence_but_never_authority() {
    let case = TempCase::new();
    case.create_node_project("Work/Tool", Some("pnpm-lock.yaml"));
    let result = roots(&case, &["Work"]);
    let source = result
        .items
        .first()
        .unwrap()
        .classification
        .clone()
        .unwrap();
    let owner = RuntimeRow {
        pid: 99,
        parent: 1,
        start: 1,
        name: "node".to_string(),
        owner: "Tool".to_string(),
        role: "Node.js".to_string(),
        memory: 1,
        cpu: None,
        app_path: None,
        project_name: Some("Tool".to_string()),
        adjustable: true,
        terminable: false,
        limited: false,
        classification: Some(source.clone()),
    };
    let helper = RuntimeRow {
        pid: 100,
        parent: 99,
        start: 2,
        name: "worker".to_string(),
        owner: "worker".to_string(),
        role: "バックグラウンド".to_string(),
        memory: 1,
        cpu: None,
        app_path: None,
        project_name: None,
        adjustable: false,
        terminable: false,
        limited: false,
        classification: Some(Classification::resource(
            Entity::Process,
            "worker",
            "不明",
            Confidence::High,
        )),
    };
    let user_pids: ahash::AHashSet<i32> = [99, 100].into_iter().collect();
    let mut rows = vec![owner.clone(), helper.clone()];
    RuntimeIndex::inherit_parents(&mut rows, &user_pids);
    assert_eq!(
        rows[1].classification.as_ref().map(|c| c.id.clone()),
        Some(source.id.clone())
    );
    assert_eq!(
        rows[1].classification.as_ref().map(|c| c.confidence),
        Some(Confidence::Medium)
    );
    assert!(!rows[1].adjustable);
    let mut changed = helper;
    changed.start = 0;
    let mut rows = vec![owner, changed];
    RuntimeIndex::inherit_parents(&mut rows, &user_pids);
    assert_eq!(rows[1].owner, "worker");
}

#[test]
fn bundle_identity_is_discovered_without_name_table_and_separated_from_same_name_project() {
    let mut apps = ApplicationIndex::new();
    let example = apps.add(
        "/Applications/Future Editor.app",
        Some("org.synthetic.FutureEditor"),
        None,
    );
    assert_eq!(
        apps.find("org.synthetic.FutureEditor").unwrap().source.id,
        example.source.id
    );
    assert_eq!(
        apps.find("future editor").unwrap().source.confidence,
        Confidence::Medium
    );
    assert_eq!(
        apps.find("org.synthetic.FutureEditor").unwrap().source.confidence,
        Confidence::High
    );
    let project = Classification::identity(Entity::Project, "/Projects/Future Editor");
    let labels = Labels::make(&[
        LabelSource {
            id: example.source.id.clone(),
            name: example.owner.clone(),
            path: example.path.clone(),
            entity: Entity::Application,
        },
        LabelSource {
            id: project.clone(),
            name: example.owner.clone(),
            path: "/Projects/Future Editor".to_string(),
            entity: Entity::Project,
        },
    ]);
    assert_eq!(
        labels.get(&example.source.id).map(String::as_str),
        Some("Future Editor")
    );
    assert_ne!(labels.get(&example.source.id), labels.get(&project));
    let _ = apps.add(
        "/Users/Other/Applications/Future Editor.app",
        Some("org.synthetic.DifferentEditor"),
        None,
    );
    assert!(apps.find("Future Editor").is_none());
    assert_eq!(
        apps.find("org.synthetic.DifferentEditor").unwrap().owner,
        "Future Editor"
    );
}

#[cfg(unix)]
#[test]
fn development_and_volume_discovery_needs_no_particular_home_or_disk_name() {
    use std::os::unix::fs::symlink;
    let case = TempCase::new();
    case.create_node_project("Projects/Team/Alpha", Some("pnpm-lock.yaml"));
    case.file("Code/empty.txt", 6144);
    case.file("Workspace/Private/.git/HEAD", 6144);
    case.create_node_project("Unrelated/personal", Some("pnpm-lock.yaml"));
    symlink(
        "/Volumes/Media 07/src/Media",
        case.path("Projects/Media"),
    )
    .unwrap();
    symlink(
        "/Volumes/Media 07/src/Media",
        case.path("Projects/Media2"),
    )
    .unwrap();
    symlink("/Volumes/Backup", case.path("Projects/Backup")).unwrap();
    let discovered = Discovery::automatic(&case.folder.to_string_lossy());
    let discovered_leaves: Vec<String> = discovered.iter().map(|path| leaf(path)).collect();
    assert_eq!(discovered_leaves, vec!["Projects", "Workspace"]);
    let recommended: Vec<String> = Discovery::recommended(&discovered)
        .iter()
        .map(|path| leaf(path))
        .collect();
    assert_eq!(recommended, vec!["Projects"]);
    let links = Discovery::linked(&discovered, &[]);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].targets, vec!["/Volumes/Media 07/src/Media"]);
    assert!(Discovery::linked(&discovered, &["/Volumes/Media 07/src".to_string()]).is_empty());
    let scanned = roots(&case, &["Projects"]);
    assert!(scanned.unavailable.is_empty());
    assert_eq!(scanned.skipped, 0);
    assert_eq!(
        scanned
            .items
            .iter()
            .filter(|item| item.kind == Kind::PNPM)
            .count(),
        1
    );
}
