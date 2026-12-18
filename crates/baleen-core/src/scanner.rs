use crate::catalog::{artifact, Catalog, Partition};
use crate::classification::{
    folder_name_only_evidence, known_location_evidence, Classification, Confidence, Entity,
    LabelSource, Labels, NodeDependencies, ProjectContext,
};
use crate::discovery::{ApplicationIndex, Discovery};
use crate::file_kinds::FileKinds;
use crate::i18n;
use crate::local::{
    epoch, home, leaf, parent, physical_directory, safe_path, subpath, LocalStore,
};
use crate::storage::{
    Bucket, Cleanup, Kind, ScanProgress, ScanResult, Settings, StorageItem, Volume,
};
use crate::{FileIdentity, Failure};
use ahash::{AHashMap, AHashSet};
use rayon::prelude::*;
use std::cmp::Ordering;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use baleen_platform::{
    join_path, list_directory_names, Assignment, BulkEntry, CancelToken, Walk, WalkContext,
    WalkStats,
};

#[derive(Clone)]
struct Job {
    path: String,
    owner: String,
    kind: Kind,
    folder: String,
    name: String,
    clean: Option<Cleanup>,
    explore: bool,
    id: FileIdentity,
    source: Classification,
    context: Option<ProjectContext>,
}

struct MeasuredJob {
    buckets: Vec<Bucket>,
    stats: Vec<WalkStats>,
    files: u64,
    skipped: u64,
    links: u64,
}

pub struct StorageScanner {
    now: i64,
    cancel: CancelToken,
    user_home: String,
    include_system: bool,
    buckets: Vec<Bucket>,
    stats: Vec<WalkStats>,
    kinds: FileKinds,
    volumes: AHashMap<i64, Volume>,
    roots: Vec<String>,
    unavailable: Vec<String>,
    apps: ApplicationIndex,
    discovered: Vec<String>,
    automatic: Vec<String>,
    jobs: Vec<Job>,
    seen_paths: AHashSet<String>,
    skipped: u64,
    symlinks: u64,
    files: u64,
    links: u64,
    seen_links: Arc<Mutex<AHashSet<(u64, u64)>>>,
}

impl StorageScanner {
    pub fn new() -> Self {
        Self::with_home(&home(), true, epoch())
    }

    pub fn new_at(now: i64) -> Self {
        Self::with_home(&home(), true, now)
    }

    pub fn with_home(user_home: &str, include_system: bool, now: i64) -> Self {
        Self {
            now,
            cancel: CancelToken::new(),
            user_home: physical_directory(user_home).unwrap_or_else(|| user_home.to_string()),
            include_system,
            buckets: Vec::new(),
            stats: Vec::new(),
            kinds: FileKinds::new(),
            volumes: AHashMap::new(),
            roots: Vec::new(),
            unavailable: Vec::new(),
            apps: ApplicationIndex::new(),
            discovered: Vec::new(),
            automatic: Vec::new(),
            jobs: Vec::new(),
            seen_paths: AHashSet::new(),
            skipped: 0,
            symlinks: 0,
            files: 0,
            links: 0,
            seen_links: Arc::new(Mutex::new(AHashSet::new())),
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    pub fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    fn children(&mut self, path: &str) -> Vec<String> {
        match list_directory_names(path) {
            Ok(mut names) => {
                names.retain(|n| n != ".DS_Store" && n != ".localized");
                names.sort();
                names
            }
            Err(_) => {
                self.unavailable.push(path.to_string());
                self.skipped += 1;
                Vec::new()
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue(
        &mut self,
        path: &str,
        owner: &str,
        kind: Kind,
        folder: Option<&str>,
        name: Option<String>,
        clean: Option<Cleanup>,
        explore: bool,
        source: Option<Classification>,
        context: Option<ProjectContext>,
    ) {
        if self.cancelled() {
            return;
        }
        let Some(id) = FileIdentity::from_path(path) else {
            return;
        };
        if id.is_link {
            self.symlinks += 1;
            return;
        }
        if !self.seen_paths.insert(path.to_string()) {
            return;
        }
        if LocalStore::is_private_directory(path) {
            return;
        }
        let label = name.unwrap_or_else(|| leaf(path));
        let identified = context
            .as_ref()
            .map(|c| c.attribution())
            .or(source)
            .or_else(|| self.apps.find(owner).map(|a| a.source))
            .unwrap_or_else(|| {
                Classification::resource(
                    Entity::Tool,
                    owner,
                    i18n::pick(
                        "Standard tool location",
                        "工具的默认保存位置",
                        "ツールの標準保存先",
                    ),
                    Confidence::Medium,
                )
            });
        self.jobs.push(Job {
            path: path.to_string(),
            owner: owner.to_string(),
            kind,
            folder: folder
                .map(|s| s.to_string())
                .unwrap_or_else(|| parent(path)),
            name: label,
            clean,
            explore: explore && id.is_dir,
            id,
            source: identified,
            context,
        });
    }

    fn root(&mut self, path: &str, required: bool) -> bool {
        let id_opt = FileIdentity::from_path(path);
        let valid = id_opt
            .map(|id| id.is_dir && !id.is_link && safe_path(path))
            .unwrap_or(false);
        if !valid {
            if id_opt.map(|i| i.is_link).unwrap_or(false) {
                self.symlinks += 1;
            }
            if required {
                self.unavailable.push(path.to_string());
            }
            return false;
        }
        let id = id_opt.unwrap();
        if !self.volumes.contains_key(&(id.dev as i64)) {
            if let Some(volume) = Volume::new(path) {
                self.volumes.insert(id.dev as i64, volume);
            }
        }
        self.roots.push(path.to_string());
        true
    }

    fn register_application(&mut self, path: &str, depth: u32) {
        let name = leaf(path);
        let Some(info) = FileIdentity::from_path(path) else {
            return;
        };
        if info.is_link {
            return;
        }
        if name.ends_with(".app") && info.is_dir {
            let (bundle_id, category) = ApplicationIndex::bundle_info(path);
            let app = self.apps.add(path, bundle_id.as_deref(), category.as_deref());
            let owner = app.owner.clone();
            let source = app.source.clone();
            self.enqueue(
                path,
                &owner,
                Kind::APPLICATION,
                None,
                None,
                None,
                false,
                Some(source),
                None,
            );
        } else if info.is_dir && depth < 2 && !name.starts_with('.') {
            for nested in self.children(path) {
                self.register_application(&format!("{path}/{nested}"), depth + 1);
            }
        } else {
            let source = Classification::resource(
                Entity::Folder,
                path,
                i18n::pick(
                    "Item in an Applications folder",
                    "应用程序文件夹中的项目",
                    "アプリケーションフォルダ内の項目",
                ),
                Confidence::Low,
            );
            self.enqueue(
                path,
                &Catalog::app(&name),
                Kind::APPLICATION,
                None,
                None,
                None,
                false,
                Some(source),
                None,
            );
        }
    }

    fn applications(&mut self, dir: &str) {
        if !self.root(dir, false) {
            return;
        }
        for name in self.children(dir) {
            self.register_application(&format!("{dir}/{name}"), 0);
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn developer(&mut self, base: &str) {
        if !self.root(base, false) {
            return;
        }
        for name in self.children(base) {
            let path = format!("{base}/{name}");
            if name == "Xcode" || name == "CoreSimulator" {
                if FileIdentity::from_path(&path).map(|i| i.is_dir) != Some(true) {
                    continue;
                }
                for sub in self.children(&path) {
                    let folder = format!("{path}/{sub}");
                    if sub == "Volumes" || sub == "Cryptex" {
                        continue;
                    }
                    if sub == "Devices" || sub == "DerivedData" {
                        if FileIdentity::from_path(&folder).map(|i| i.is_dir) != Some(true) {
                            continue;
                        }
                        for item in self.children(&folder) {
                            let target = format!("{folder}/{item}");
                            if sub == "Devices" {
                                let short: String = item.chars().take(8).collect();
                                self.enqueue(
                                    &target,
                                    "Simulator",
                                    Kind::SIMULATORS,
                                    None,
                                    Some(i18n::pick(
                                        format!("Device {short}"),
                                        format!("设备 {short}"),
                                        format!("端末 {short}"),
                                    )),
                                    None,
                                    false,
                                    None,
                                    None,
                                );
                            } else {
                                let parts: Vec<&str> = item
                                    .split('-')
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                let label = if parts.len() > 1 {
                                    parts[..parts.len() - 1].join("-")
                                } else {
                                    String::new()
                                };
                                let derived = is_derived_name(&item);
                                self.enqueue(
                                    &target,
                                    "Xcode",
                                    Kind::BUILDS,
                                    None,
                                    Some(if label.is_empty() { item.clone() } else { label }),
                                    if derived {
                                        Some(Cleanup::Derived)
                                    } else {
                                        None
                                    },
                                    false,
                                    None,
                                    None,
                                );
                            }
                        }
                    } else {
                        let kind = if ["Caches", "DocumentationCache"].contains(&sub.as_str()) {
                            Kind::CACHES
                        } else if sub == "Archives" {
                            Kind::ARCHIVES
                        } else if name == "Xcode" {
                            Kind::TOOLS
                        } else {
                            Kind::SIMULATORS
                        };
                        let owner = if name == "Xcode" { "Xcode" } else { "Simulator" };
                        self.enqueue(&folder, owner, kind, None, None, None, false, None, None);
                    }
                }
            } else {
                let owner = if name == "CommandLineTools" {
                    "Xcode"
                } else {
                    &name
                };
                self.enqueue(&path, owner, Kind::TOOLS, None, None, None, false, None, None);
            }
        }
    }

    fn library(&mut self, base: &str, kind: Kind) {
        if !self.root(base, false) {
            return;
        }
        for name in self.children(base) {
            if name.starts_with('.') || name == "Baleen" {
                continue;
            }
            let path = format!("{base}/{name}");
            let matched = self.apps.find(&name);
            let owner = matched
                .as_ref()
                .map(|m| m.owner.clone())
                .unwrap_or_else(|| Catalog::app(&name));
            let origin = matched
                .as_ref()
                .map(|m| m.source.clone())
                .unwrap_or_else(|| {
                    if Catalog::aliases(&name).is_some() || Catalog::known_support(&name) {
                        Classification::resource(
                            Entity::Tool,
                            &owner,
                            known_location_evidence(),
                            Confidence::Medium,
                        )
                    } else {
                        Classification::resource(
                            Entity::Folder,
                            &path,
                            folder_name_only_evidence(),
                            Confidence::Low,
                        )
                    }
                });
            if name == "Google"
                && FileIdentity::from_path(&path)
                    .map(|i| i.is_dir)
                    .unwrap_or(false)
            {
                for part in self.children(&path) {
                    if part == "DriveFS" || part.starts_with("Google Drive") {
                        continue;
                    }
                    let app = if part.starts_with("Chrome") {
                        "Google Chrome"
                    } else {
                        "Google"
                    };
                    self.enqueue(
                        &format!("{path}/{part}"),
                        app,
                        kind.clone(),
                        None,
                        None,
                        None,
                        false,
                        None,
                        None,
                    );
                }
            } else if kind == Kind::SUPPORT {
                // Avoid privacy-protected databases and cloud providers. Additional folders are opt-in.
                let keep = Catalog::known_support(&name)
                    || Catalog::aliases(&name).is_some()
                    || (matched.is_some() && !name.starts_with("com.apple."));
                if !keep {
                    continue;
                }
                self.enqueue(
                    &path,
                    &owner,
                    kind.clone(),
                    None,
                    None,
                    None,
                    false,
                    Some(origin),
                    None,
                );
            } else if kind == Kind::CACHES
                && name == "Homebrew"
                && FileIdentity::from_path(&path)
                    .map(|i| i.is_dir)
                    .unwrap_or(false)
            {
                for part in self.children(&path) {
                    self.enqueue(
                        &format!("{path}/{part}"),
                        &owner,
                        kind.clone(),
                        None,
                        None,
                        if part == "downloads" {
                            Some(Cleanup::Cache)
                        } else {
                            None
                        },
                        false,
                        None,
                        None,
                    );
                }
            } else if kind == Kind::CACHES {
                if let Some((rule_owner, rule_kind, rule_cleanup)) = Catalog::cache_rule(&name) {
                    self.enqueue(
                        &path,
                        rule_owner,
                        rule_kind,
                        None,
                        None,
                        rule_cleanup,
                        false,
                        None,
                        None,
                    );
                } else if !name.starts_with("com.apple.") || owner == "Xcode" {
                    self.enqueue(
                        &path,
                        &owner,
                        kind.clone(),
                        None,
                        None,
                        None,
                        false,
                        Some(origin),
                        None,
                    );
                }
            } else if name.starts_with("com.apple.") && owner != "Xcode" && kind != Kind::SUPPORT {
                // For non-cache library roots (logs), com.apple entries are skipped like Swift's final branch.
                if kind == Kind::LOGS {
                    continue;
                }
                self.enqueue(
                    &path,
                    &owner,
                    kind.clone(),
                    None,
                    None,
                    None,
                    false,
                    Some(origin),
                    None,
                );
            } else {
                self.enqueue(
                    &path,
                    &owner,
                    kind.clone(),
                    None,
                    None,
                    None,
                    false,
                    Some(origin),
                    None,
                );
            }
        }
    }

    fn sources(&mut self, path: &str) {
        if !self.root(path, true) {
            return;
        }
        let names = self.children(path);
        if let Some(ctx) = ProjectContext::detect(path, path, None, Some(&names)) {
            self.enqueue(
                path,
                &leaf(path),
                Kind::SOURCES,
                Some(path),
                None,
                None,
                true,
                None,
                Some(ctx),
            );
            return;
        }
        let base_source = Classification::resource(
            Entity::Folder,
            path,
            i18n::pick(
                "Item directly under the selected folder",
                "所选文件夹下的直接项目",
                "選択したフォルダ直下の項目",
            ),
            Confidence::Medium,
        );
        for name in names {
            if [
                ".Trash",
                ".Trashes",
                ".Spotlight-V100",
                ".DocumentRevisions-V100",
                ".fseventsd",
            ]
            .contains(&name.as_str())
            {
                continue;
            }
            let child = format!("{path}/{name}");
            let Some(id) = FileIdentity::from_path(&child) else {
                continue;
            };
            if LocalStore::is_private_directory(&child) {
                continue;
            }
            if id.is_dir {
                if let Some((kind, cleanup)) = artifact(&child, &name) {
                    self.enqueue(
                        &child,
                        &leaf(path),
                        kind,
                        Some(path),
                        None,
                        cleanup,
                        false,
                        Some(base_source.clone()),
                        None,
                    );
                } else {
                    let ctx = ProjectContext::detect(&child, path, None, None);
                    let kind = if ctx.is_none() {
                        Kind::OTHER
                    } else {
                        Kind::SOURCES
                    };
                    let source = Classification::resource(
                        Entity::Folder,
                        &child,
                        i18n::pick(
                            "Grouped by folder name; no project markers found",
                            "按文件夹名称汇总，没有项目标记",
                            "フォルダ名で集計。プロジェクトの印はありません",
                        ),
                        Confidence::Low,
                    );
                    self.enqueue(
                        &child,
                        &name,
                        kind,
                        Some(&child),
                        None,
                        None,
                        true,
                        Some(source),
                        ctx,
                    );
                }
            } else if !id.is_link {
                let executable = id.mode & 0o111 != 0;
                let kind = self.kinds.kind(&child, executable, false);
                self.enqueue(
                    &child,
                    &leaf(path),
                    kind,
                    Some(path),
                    None,
                    None,
                    false,
                    Some(base_source.clone()),
                    None,
                );
            } else {
                self.symlinks += 1;
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn defaults(&mut self, settings: &Settings) {
        self.discovered = Discovery::automatic(&self.user_home);
        self.automatic = settings
            .automatic_selection
            .clone()
            .unwrap_or_else(|| Discovery::recommended(&self.discovered));
        for folder in self.automatic.clone() {
            self.sources(&folder);
        }
        if self.include_system {
            self.applications("/Applications");
        }
        let user_home = self.user_home.clone();
        self.applications(&format!("{user_home}/Applications"));
        self.developer(&format!("{user_home}/Library/Developer"));
        if self.include_system {
            self.developer("/Library/Developer");
        }
        self.library(&format!("{user_home}/Library/Caches"), Kind::CACHES);
        self.library(&format!("{user_home}/.cache"), Kind::CACHES);
        self.library(
            &format!("{user_home}/Library/Application Support"),
            Kind::SUPPORT,
        );
        self.library(&format!("{user_home}/Library/Logs"), Kind::LOGS);
        let tools: Vec<crate::catalog::Tool> = Catalog::tools().to_vec();
        for tool in tools {
            let path = format!("{user_home}/{}", tool.suffix);
            if self.root(&path, false) {
                if tool.suffix == "Library/pnpm/store" {
                    for version in self.children(&path) {
                        self.enqueue(
                            &format!("{path}/{version}"),
                            tool.owner,
                            tool.kind.clone(),
                            None,
                            Some(i18n::pick(
                                format!("Store {version}"),
                                format!("存储 {version}"),
                                format!("ストア {version}"),
                            )),
                            None,
                            false,
                            None,
                            None,
                        );
                    }
                } else {
                    self.enqueue(
                        &path,
                        tool.owner,
                        tool.kind.clone(),
                        None,
                        None,
                        tool.cleanup,
                        false,
                        None,
                        None,
                    );
                }
            }
        }
        if !self.include_system {
            return;
        }
        for dir in [
            "/opt/homebrew/Cellar",
            "/opt/homebrew/Caskroom",
            "/usr/local/Cellar",
            "/usr/local/Caskroom",
        ] {
            if self.root(dir, false) {
                for name in self.children(dir) {
                    self.enqueue(
                        &format!("{dir}/{name}"),
                        "Homebrew",
                        Kind::PACKAGES,
                        None,
                        None,
                        None,
                        false,
                        None,
                        None,
                    );
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    fn defaults(&mut self, settings: &Settings) {
        self.discovered = Discovery::automatic(&self.user_home);
        self.automatic = settings
            .automatic_selection
            .clone()
            .unwrap_or_else(|| Discovery::recommended(&self.discovered));
        for folder in self.automatic.clone() {
            self.sources(&folder);
        }
        let home = self.user_home.clone();
        if self.include_system {
            self.applications("C:/Program Files");
            self.applications("C:/Program Files (x86)");
        }
        self.applications(&format!("{home}/AppData/Local/Programs"));
        self.library(&format!("{home}/AppData/Local"), Kind::CACHES);
        self.library(&format!("{home}/AppData/Roaming"), Kind::SUPPORT);
        let tools: Vec<crate::catalog::Tool> = Catalog::tools().to_vec();
        for tool in tools {
            let path = format!("{home}/{}", tool.suffix);
            if self.root(&path, false) {
                self.enqueue(
                    &path,
                    tool.owner,
                    tool.kind.clone(),
                    None,
                    None,
                    tool.cleanup,
                    false,
                    None,
                    None,
                );
            }
        }
    }

    pub fn run<P>(
        &mut self,
        settings: &Settings,
        include_defaults: bool,
        progress: &mut P,
    ) -> Result<ScanResult, Failure>
    where
        P: FnMut(ScanProgress) + Send,
    {
        let began = Instant::now();
        if include_defaults {
            self.defaults(settings);
        }
        let first_custom = self.jobs.len();
        let mut folders = settings.folders.clone();
        folders.sort();
        for path in folders {
            let covered = self
                .roots
                .iter()
                .any(|root| subpath(&path, root) || subpath(root, &path));
            if covered {
                continue;
            }
            self.sources(&path);
        }
        // Installed packages in user-selected folders must take precedence over their shared store too.
        if first_custom > 0 && first_custom < self.jobs.len() {
            self.jobs.rotate_left(first_custom);
        }
        let jobs = self.jobs.clone();
        let total_jobs = jobs.len() as i64;
        let now = self.now;
        let cancel = self.cancel.clone();
        let seen_links = self.seen_links.clone();
        let last = Mutex::new(0.0f64);
        let completed = AtomicUsize::new(0);
        let files_so_far = AtomicU64::new(0);
        let progress_lock = Mutex::new(&mut *progress);
        let results: Vec<MeasuredJob> = jobs
            .par_iter()
            .map(|job| {
                let index = completed.fetch_add(1, AtomicOrdering::Relaxed);
                let elapsed = began.elapsed().as_secs_f64();
                let should_report = {
                    if let Ok(mut last) = last.lock() {
                        if elapsed - *last > 0.12 {
                            *last = elapsed;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if should_report {
                    if let Ok(mut callback) = progress_lock.lock() {
                        callback(ScanProgress {
                            location: job.owner.clone(),
                            files: files_so_far.load(AtomicOrdering::Relaxed),
                            completed: index as i64,
                            total: total_jobs,
                        });
                    }
                }
                let measured = measure_job(job, now, cancel.clone(), seen_links.clone());
                files_so_far.fetch_add(measured.files, AtomicOrdering::Relaxed);
                measured
            })
            .collect();
        if self.cancelled() {
            return Err(Failure::new(i18n::pick(
                "Scan canceled.",
                "已取消扫描。",
                "スキャンを中止しました。",
            )));
        }
        for measured in results {
            self.buckets.extend(measured.buckets);
            self.stats.extend(measured.stats);
            self.files += measured.files;
            self.skipped += measured.skipped;
            self.links += measured.links;
        }
        let items = self.measured_items();
        let primary = FileIdentity::from_path(&self.user_home).map(|i| i.dev as i64);
        let mut disks: Vec<Volume> = self.volumes.values().cloned().collect();
        disks.sort_by(|lhs, rhs| {
            if lhs.device == rhs.device {
                Ordering::Equal
            } else if Some(lhs.device) == primary {
                Ordering::Less
            } else if Some(rhs.device) == primary {
                Ordering::Greater
            } else {
                lhs.name.cmp(&rhs.name)
            }
        });
        let mut automatic_sorted = self.automatic.clone();
        automatic_sorted.sort();
        let mut custom_sorted = settings.folders.clone();
        custom_sorted.sort();
        let mut linked_input = self.automatic.clone();
        linked_input.extend(settings.folders.clone());
        let linked = Discovery::linked(&linked_input, &[]);
        Ok(ScanResult {
            at: epoch(),
            elapsed: began.elapsed().as_millis() as i64,
            items,
            volumes: disks,
            files: self.files,
            skipped: self.skipped + self.skipped_children_extra(),
            links: self.links + self.symlinks,
            roots: self.roots.clone(),
            unavailable: self.unavailable.clone(),
            previous: None,
            comparison: None,
            custom_folders: Some(custom_sorted),
            automatic_folders: Some(automatic_sorted),
            discovered_folders: Some(self.discovered.clone()),
            linked_folders: Some(linked),
            index_version: Some(ScanResult::CURRENT_INDEX_VERSION),
        })
    }

    fn skipped_children_extra(&self) -> u64 {
        0
    }

    fn measured_items(&self) -> Vec<StorageItem> {
        let mut output: Vec<StorageItem> = Vec::new();
        let mut owners: Vec<LabelSource> = Vec::new();
        let mut spaces: Vec<LabelSource> = Vec::new();
        let roots_with_children: AHashSet<String> = self
            .buckets
            .iter()
            .filter_map(|b| {
                b.context.as_ref().and_then(|ctx| {
                    if ctx.root != ctx.path {
                        Some(ctx.root.clone())
                    } else {
                        None
                    }
                })
            })
            .collect();
        let mut volume_groups: AHashMap<String, usize> = AHashMap::new();
        for volume in self.volumes.values() {
            *volume_groups.entry(volume.name.clone()).or_insert(0) += 1;
        }
        let disks: AHashMap<i64, String> = self
            .volumes
            .iter()
            .map(|(device, volume)| {
                let duplicate = volume_groups
                    .get(&volume.name)
                    .copied()
                    .unwrap_or(0)
                    > 1;
                let label = if duplicate {
                    format!("{} · {}", volume.name, leaf(&volume.root))
                } else {
                    volume.name.clone()
                };
                (*device, label)
            })
            .collect();
        for (index, raw_bucket) in self.buckets.iter().enumerate() {
            let stats = self
                .stats
                .get(index)
                .cloned()
                .unwrap_or_default();
            if !(stats.bytes > 0 || stats.shared > 0) {
                continue;
            }
            let mut bucket = raw_bucket.clone();
            if let Some(ctx) = bucket.context.clone() {
                let workspace = if roots_with_children.contains(&ctx.path) {
                    ctx.path.clone()
                } else {
                    ctx.workspace.clone()
                };
                let id = Classification::identity(Entity::Folder, &workspace);
                spaces.push(LabelSource {
                    id: id.clone(),
                    name: leaf(&workspace),
                    path: workspace.clone(),
                    entity: Entity::Folder,
                });
                if let Some(source) = bucket.source.as_mut() {
                    source.workspace_id = Some(id);
                    source.workspace = Some(leaf(&workspace));
                }
            }
            let mut item = StorageItem::from_bucket(
                &bucket,
                &stats,
                disks.get(&bucket.device).map(String::as_str),
            );
            if let Some(source) = item.classification.as_ref() {
                owners.push(LabelSource {
                    id: source.id.clone(),
                    name: bucket.owner.clone(),
                    path: if source.entity == Entity::Project || source.entity == Entity::Folder {
                        bucket.folder.clone()
                    } else {
                        bucket.path.clone()
                    },
                    entity: source.entity,
                });
            }
            if bucket.kind == Kind::APPLICATION
                && bucket.path.ends_with(".app")
                && self.apps.paths.contains_key(&bucket.path)
            {
                let (last_use, use_count) = Catalog::spotlight(&bucket.path);
                item.last_use = last_use;
                item.use_count = use_count;
            }
            output.push(item);
        }
        let owner_labels = Labels::make(&owners);
        let space_labels = Labels::make(&spaces);
        for item in output.iter_mut() {
            let Some(source) = item.classification.as_ref() else {
                continue;
            };
            if let Some(label) = owner_labels.get(&source.id) {
                item.owner = label.clone();
            }
            if let Some(workspace_id) = &source.workspace_id {
                if let Some(label) = space_labels.get(workspace_id) {
                    if let Some(classification) = item.classification.as_mut() {
                        classification.workspace = Some(label.clone());
                    }
                }
            }
        }
        output.sort_by(|a, b| {
            b.bytes
                .cmp(&a.bytes)
                .then_with(|| a.id.cmp(&b.id))
        });
        output
    }
}

impl Default for StorageScanner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_os = "windows"))]
fn is_derived_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    for n in 24..=32usize {
        if bytes.len() < n + 1 {
            continue;
        }
        let dash = bytes.len() - n - 1;
        if bytes[dash] == b'-'
            && bytes[dash + 1..]
                .iter()
                .all(|b| b.is_ascii_lowercase())
        {
            return true;
        }
    }
    false
}

fn add_bucket(buckets: &mut Vec<Bucket>, bucket: Bucket) -> i32 {
    buckets.push(bucket);
    (buckets.len() - 1) as i32
}

fn measure_job(
    job: &Job,
    now: i64,
    cancel: CancelToken,
    seen: Arc<Mutex<AHashSet<(u64, u64)>>>,
) -> MeasuredJob {
    let device = job.id.dev as i64;
    let mut buckets: Vec<Bucket> = Vec::new();
    let root_bucket = Bucket {
        owner: job.owner.clone(),
        folder: job.folder.clone(),
        kind: job.kind.clone(),
        path: job.path.clone(),
        name: job.name.clone(),
        device,
        cleanup: job.clean,
        partial: job.explore,
        identity: Some(job.id),
        source: Some(job.source.clone()),
        context: job.context.clone(),
        dependencies: if job.name == "node_modules" {
            Some(NodeDependencies::resolve(&job.path, job.context.as_ref()))
        } else {
            None
        },
    };
    buckets.push(root_bucket);
    let mut partitions: AHashMap<String, i32> = AHashMap::new();
    let mut kinds = FileKinds::new();
    let mut walk = Walk::new_full(now, cancel, seen);
    let job_path = job.path.clone();
    let mut callback = |ctx: &WalkContext,
                        entries: &[BulkEntry],
                        assignments: &mut [Assignment]| {
        for (entry, assignment) in entries.iter().zip(assignments.iter_mut()) {
            let parent_id = ctx.group;
            if parent_id < 0 || parent_id as usize >= buckets.len() {
                *assignment = Assignment::skip();
                continue;
            }
            let path = join_path(&ctx.path, &entry.name);
            let is_dir = entry.is_dir;
            let size = entry.logical_bytes as i64;
            let executable = !is_dir && (entry.mode & 0o111) != 0;
            let base_kind = buckets[parent_id as usize].kind.clone();
            let base_project = buckets[parent_id as usize].context.is_some();
            let partition = Catalog::partition(
                &path,
                is_dir,
                size,
                executable,
                base_project,
                &mut kinds,
            );
            match partition {
                Partition::Skip => {
                    *assignment = Assignment::skip();
                }
                Partition::Descend => {
                    let base_context = buckets[parent_id as usize].context.clone();
                    let nested = ProjectContext::detect(
                        &path,
                        &job_path,
                        base_context.as_ref(),
                        None,
                    );
                    match nested {
                        None => {
                            *assignment = Assignment {
                                group: parent_id,
                                explore: true,
                            };
                        }
                        Some(nested) => {
                            let child = Bucket {
                                owner: entry.name.clone(),
                                folder: path.clone(),
                                kind: Kind::SOURCES,
                                path: path.clone(),
                                name: entry.name.clone(),
                                device,
                                cleanup: None,
                                partial: true,
                                identity: FileIdentity::from_path(&path),
                                source: Some(nested.attribution()),
                                context: Some(nested),
                                dependencies: None,
                            };
                            let id = add_bucket(&mut buckets, child);
                            *assignment = Assignment {
                                group: id,
                                explore: true,
                            };
                        }
                    }
                }
                Partition::Artifact(kind, clean) => {
                    let label = if parent(&path) == buckets[parent_id as usize].folder {
                        entry.name.clone()
                    } else {
                        format!("{}/{}", leaf(&parent(&path)), entry.name)
                    };
                    let base_source = buckets[parent_id as usize].source.clone();
                    let base_context = buckets[parent_id as usize].context.clone();
                    let base_owner = buckets[parent_id as usize].owner.clone();
                    let base_folder = buckets[parent_id as usize].folder.clone();
                    let dependencies = if entry.name == "node_modules" {
                        Some(NodeDependencies::resolve(&path, base_context.as_ref()))
                    } else {
                        None
                    };
                    let mut attribution = base_source;
                    if let Some(ctx) = base_context.as_ref() {
                        if let Some((tool, file)) = ctx.manager_for(&entry.name) {
                            if let Some(attr) = attribution.as_mut() {
                                attr.manager = Some(tool);
                                attr.evidence.push(i18n::pick(
                                    format!(
                                        "Inferred package manager from {file} and {}",
                                        entry.name
                                    ),
                                    format!("根据 {file} 和 {} 推断包管理器", entry.name),
                                    format!("{file} と {} から管理ツールを推定", entry.name),
                                ));
                                if attr.confidence == Confidence::High {
                                    attr.confidence = Confidence::Medium;
                                }
                            }
                        }
                    }
                    let final_kind = dependencies
                        .as_ref()
                        .map(|d| d.kind.clone())
                        .unwrap_or(kind);
                    let cleanup = if dependencies.is_some() {
                        dependencies.as_ref().and_then(|d| d.cleanup)
                    } else {
                        clean
                    };
                    let child = Bucket {
                        owner: base_owner,
                        folder: base_folder,
                        kind: final_kind,
                        path: path.clone(),
                        name: label,
                        device,
                        cleanup,
                        partial: false,
                        identity: FileIdentity::from_path(&path),
                        source: attribution,
                        context: base_context,
                        dependencies,
                    };
                    let id = add_bucket(&mut buckets, child);
                    *assignment = Assignment {
                        group: id,
                        explore: false,
                    };
                }
                Partition::Large(type_) => {
                    let owner = buckets[parent_id as usize].owner.clone();
                    let folder = buckets[parent_id as usize].folder.clone();
                    let source = buckets[parent_id as usize].source.clone();
                    let context = buckets[parent_id as usize].context.clone();
                    let child = Bucket {
                        owner,
                        folder,
                        kind: type_,
                        path: path.clone(),
                        name: entry.name.clone(),
                        device,
                        cleanup: None,
                        partial: false,
                        identity: FileIdentity::from_path(&path),
                        source,
                        context,
                        dependencies: None,
                    };
                    let id = add_bucket(&mut buckets, child);
                    *assignment = Assignment {
                        group: id,
                        explore: false,
                    };
                }
                Partition::File(type_) => {
                    if type_ == base_kind {
                        *assignment = Assignment {
                            group: parent_id,
                            explore: false,
                        };
                    } else {
                        let key = format!("{parent_id}:{}", type_.as_str());
                        let id = if let Some(existing) = partitions.get(&key) {
                            *existing
                        } else {
                            let owner = buckets[parent_id as usize].owner.clone();
                            let folder = buckets[parent_id as usize].folder.clone();
                            let source = buckets[parent_id as usize].source.clone();
                            let context = buckets[parent_id as usize].context.clone();
                            let identity = buckets[parent_id as usize].identity;
                            let child = Bucket {
                                owner,
                                folder: folder.clone(),
                                kind: type_.clone(),
                                path: folder,
                                name: type_.as_str().to_string(),
                                device,
                                cleanup: None,
                                partial: true,
                                identity,
                                source,
                                context,
                                dependencies: None,
                            };
                            let id = add_bucket(&mut buckets, child);
                            partitions.insert(key, id);
                            id
                        };
                        *assignment = Assignment {
                            group: id,
                            explore: false,
                        };
                    }
                }
            }
        }
    };
    walk.walk(&job.path, 0, job.explore, &mut callback);
    let (stats, files, skipped, links) = walk.into_stats();
    MeasuredJob {
        buckets,
        stats,
        files,
        skipped,
        links,
    }
}
