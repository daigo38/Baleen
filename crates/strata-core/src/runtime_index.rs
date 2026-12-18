use crate::classification::{Classification, Confidence, Entity};
use crate::i18n;
use crate::live::{RuntimeRow, SystemProbe};
use crate::local::LocalStore;
use crate::storage::{Kind, ScanResult};
use ahash::{AHashMap, AHashSet};
use std::collections::BTreeSet;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug)]
pub struct RuntimeMatch {
    pub owner: String,
    pub source: Classification,
    pub protected: bool,
}

/// Built once per completed scan. Sampling processes never walks directories or reads project files.
#[derive(Clone, Debug)]
pub struct RuntimeIndex {
    projects: AHashMap<String, RuntimeMatch>,
    bundles: AHashMap<String, RuntimeMatch>,
    names: AHashMap<String, String>,
    managers: AHashMap<String, BTreeSet<String>>,
    signature: u64,
}

fn confidence_rank(value: Confidence) -> u8 {
    match value {
        Confidence::High => 0,
        Confidence::Medium => 1,
        Confidence::Low => 2,
    }
}

fn entity_rank(value: Entity) -> u8 {
    match value {
        Entity::Project => 0,
        Entity::Application => 1,
        Entity::Folder => 2,
        Entity::Tool => 3,
        Entity::Process => 4,
        Entity::System => 5,
    }
}

fn hash_classification<H: Hasher>(value: &Classification, state: &mut H) {
    value.id.hash(state);
    entity_rank(value.entity).hash(state);
    value.category.hash(state);
    value.workspace_id.hash(state);
    value.workspace.hash(state);
    value.manager.hash(state);
    value.purpose.hash(state);
    value.volume.hash(state);
    confidence_rank(value.confidence).hash(state);
    value.evidence.hash(state);
    value.regeneration.hash(state);
}

impl Default for RuntimeIndex {
    fn default() -> Self {
        Self::new(None)
    }
}

impl RuntimeIndex {
    pub fn new(scan: Option<&ScanResult>) -> Self {
        let mut projects: AHashMap<String, RuntimeMatch> = AHashMap::new();
        let mut bundles: AHashMap<String, RuntimeMatch> = AHashMap::new();
        let mut names: AHashMap<String, String> = AHashMap::new();
        let mut managers: AHashMap<String, BTreeSet<String>> = AHashMap::new();
        if let Some(scan) = scan {
            for item in &scan.items {
                let Some(mut origin) = item.classification.clone() else {
                    continue;
                };
                names.insert(item.owner.clone(), origin.id.clone());
                if origin.entity == Entity::Project {
                    if let Some(manager) = &origin.manager {
                        managers
                            .entry(item.folder.clone())
                            .or_default()
                            .insert(manager.clone());
                    }
                    if !projects.contains_key(&item.folder) || item.kind == Kind::SOURCES {
                        if origin.evidence.len() > 1 {
                            origin.evidence.truncate(1);
                        }
                        origin.confidence = Confidence::High;
                        origin.manager = None;
                        origin.regeneration = None;
                        projects.insert(
                            item.folder.clone(),
                            RuntimeMatch {
                                owner: item.owner.clone(),
                                source: origin,
                                protected: LocalStore::protects(&item.folder),
                            },
                        );
                    }
                } else if origin.entity == Entity::Application
                    && item.kind == Kind::APPLICATION
                    && item.path.ends_with(".app")
                {
                    origin.regeneration = None;
                    bundles.insert(
                        item.path.clone(),
                        RuntimeMatch {
                            owner: item.owner.clone(),
                            source: origin,
                            protected: false,
                        },
                    );
                }
            }
        }
        for (path, tools) in &managers {
            if tools.len() == 1 {
                if let Some(project) = projects.get_mut(path) {
                    if let Some(tool) = tools.iter().next() {
                        project.source.manager = Some(tool.clone());
                    }
                }
            }
        }
        let mut index = Self {
            projects,
            bundles,
            names,
            managers,
            signature: 0,
        };
        index.signature = index.compute_signature();
        index
    }

    pub fn from_scan(scan: &ScanResult) -> Self {
        Self::new(Some(scan))
    }

    fn compute_signature(&self) -> u64 {
        let mut state = DefaultHasher::new();
        let mut project_paths: Vec<&String> = self.projects.keys().collect();
        project_paths.sort();
        for path in project_paths {
            if let Some(entry) = self.projects.get(path) {
                path.hash(&mut state);
                entry.owner.hash(&mut state);
                entry.protected.hash(&mut state);
                hash_classification(&entry.source, &mut state);
            }
        }
        let mut bundle_paths: Vec<&String> = self.bundles.keys().collect();
        bundle_paths.sort();
        for path in bundle_paths {
            if let Some(entry) = self.bundles.get(path) {
                path.hash(&mut state);
                entry.owner.hash(&mut state);
                entry.protected.hash(&mut state);
                hash_classification(&entry.source, &mut state);
            }
        }
        let mut name_keys: Vec<&String> = self.names.keys().collect();
        name_keys.sort();
        for name in name_keys {
            if let Some(id) = self.names.get(name) {
                name.hash(&mut state);
                id.hash(&mut state);
            }
        }
        let mut manager_paths: Vec<&String> = self.managers.keys().collect();
        manager_paths.sort();
        for path in manager_paths {
            if let Some(tools) = self.managers.get(path) {
                path.hash(&mut state);
                for tool in tools {
                    tool.hash(&mut state);
                }
            }
        }
        state.finish()
    }

    pub fn signature(&self) -> u64 {
        self.signature
    }

    pub fn project(&self, working_directory: &str, executable: Option<&str>) -> Option<RuntimeMatch> {
        if self.projects.is_empty() || !working_directory.starts_with('/') {
            return None;
        }
        let mut path = working_directory;
        while !path.is_empty() {
            if let Some(mut matched) = self.projects.get(path).cloned() {
                if let Some(executable) = executable {
                    if let Some(choices) = self.managers.get(path) {
                        let compatible: &[&str] = match executable {
                            "node" | "bun" | "deno" | "esbuild" | "tsx" => {
                                &["pnpm", "npm", "Bun", "Yarn"]
                            }
                            "swift" | "swift-frontend" => &["SwiftPM"],
                            "rustc" | "cargo" => &["Cargo"],
                            "java" => &["Maven", "Gradle"],
                            "ruby" => &["Bundler", "CocoaPods"],
                            "go" => &["Go"],
                            "uv" | "Python" => &["uv", "Poetry", "Pipenv", "pip"],
                            _ if executable.starts_with("python") => {
                                &["uv", "Poetry", "Pipenv", "pip"]
                            }
                            _ => &[],
                        };
                        if !compatible.is_empty() {
                            let hits: Vec<&String> = choices
                                .iter()
                                .filter(|choice| compatible.contains(&choice.as_str()))
                                .collect();
                            matched.source.manager = if hits.len() == 1 {
                                Some(hits[0].clone())
                            } else {
                                None
                            };
                        }
                    }
                }
                if let Some(tool) = &matched.source.manager {
                    matched.source.evidence.push(i18n::pick(
                        format!("Inferred {tool} from dependency data and artifacts in the project"),
                        format!("根据项目内的依赖数据和生成物推断为 {tool}"),
                        format!("プロジェクト内の依存データ・生成物から {tool} と推定"),
                    ));
                }
                return Some(matched);
            }
            match path.rfind('/') {
                Some(index) => {
                    if index == 0 {
                        break;
                    }
                    path = &path[..index];
                }
                None => break,
            }
        }
        None
    }

    pub fn application(&self, bundle: &str) -> Option<RuntimeMatch> {
        self.bundles.get(bundle).cloned()
    }

    pub fn unique(&self, name: &str, source: &Classification) -> String {
        match self.names.get(name) {
            Some(known) if known != &source.id => {
                let suffix = if source.entity == Entity::Application {
                    i18n::pick("App", "应用", "アプリ")
                } else {
                    i18n::pick("Process", "进程", "プロセス")
                };
                format!("{name} · {suffix}")
            }
            _ => name.to_string(),
        }
    }

    /// An inferred relationship is evidence for display only. It cannot authorize changing priority.
    pub fn inherit_parents(rows: &mut [RuntimeRow], user_pids: &AHashSet<i32>) {
        let mut entries: AHashMap<i32, RuntimeRow> = AHashMap::new();
        for row in rows.iter() {
            entries.insert(row.pid, row.clone());
        }
        let shells = ["sh", "zsh", "bash", "fish", "login", "tmux", "screen"];
        for index in 0..rows.len() {
            let row = rows[index].clone();
            let is_process = row
                .classification
                .as_ref()
                .map(|c| c.entity == Entity::Process)
                .unwrap_or(false);
            if !is_process || !user_pids.contains(&row.pid) {
                continue;
            }
            let mut seen: AHashSet<i32> = AHashSet::new();
            seen.insert(row.pid);
            let mut current = row.clone();
            loop {
                let Some(parent) = entries.get(&current.parent).cloned() else {
                    break;
                };
                if parent.start > current.start
                    || !seen.insert(parent.pid)
                    || !user_pids.contains(&parent.pid)
                {
                    break;
                }
                let Some(mut origin) = parent.classification.clone() else {
                    break;
                };
                if origin.entity == Entity::Project || origin.entity == Entity::Application {
                    // Terminal shells launch many unrelated commands. Avoid charging these to the host app.
                    if origin.entity == Entity::Application
                        && (current.pid != row.pid
                            || SystemProbe::is_runtime(&row.name)
                            || shells.contains(&row.name.as_str()))
                    {
                        break;
                    }
                    origin.confidence = Confidence::Medium;
                    origin.evidence = vec![i18n::pick(
                        format!("Inferred from parent process owner (PID {})", parent.pid),
                        format!("根据父进程的所属推断（PID {}）", parent.pid),
                        format!("親プロセスの所属から推定（PID {}）", parent.pid),
                    )];
                    origin.purpose = row.role.clone();
                    rows[index].owner = parent.owner.clone();
                    rows[index].project_name = parent.project_name.clone();
                    rows[index].classification = Some(origin);
                    rows[index].adjustable = false;
                    break;
                }
                if origin.entity != Entity::Process || shells.contains(&parent.name.as_str()) {
                    break;
                }
                current = parent;
            }
        }
    }
}
