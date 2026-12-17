use crate::local::{key, leaf, parent, subpath};
use crate::storage::{Bucket, Cleanup, Kind};
use crate::FileIdentity;
use ahash::{AHashMap, AHashSet};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use strata_platform::list_directory_names;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Entity {
    Project,
    Application,
    Folder,
    Tool,
    Process,
    System,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Confidence {
    #[serde(rename = "高")]
    High,
    #[serde(rename = "中")]
    Medium,
    #[serde(rename = "低")]
    Low,
}

/// IDs bind a rule or process to its source even when another project has the same display name.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    pub id: String,
    pub entity: Entity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(rename = "workspaceID", skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    pub purpose: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<String>,
    pub confidence: Confidence,
    pub evidence: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regeneration: Option<String>,
}

impl Classification {
    pub fn identity(entity: Entity, source: &str) -> String {
        let entity_name = match entity {
            Entity::Project => "project",
            Entity::Application => "application",
            Entity::Folder => "folder",
            Entity::Tool => "tool",
            Entity::Process => "process",
            Entity::System => "system",
        };
        key(&format!("{entity_name}\0{source}"))
    }

    pub fn resource(entity: Entity, source: &str, reason: &str, confidence: Confidence) -> Self {
        Self {
            id: Self::identity(entity, source),
            entity,
            category: None,
            workspace_id: None,
            workspace: None,
            manager: None,
            purpose: String::new(),
            volume: None,
            confidence,
            evidence: vec![reason.to_string()],
            regeneration: None,
        }
    }

    pub fn resource_high(entity: Entity, source: &str, reason: &str) -> Self {
        Self::resource(entity, source, reason, Confidence::High)
    }

    pub fn for_storage(
        &self,
        b: &Bucket,
        volume: Option<&str>,
        cleanup: Option<Cleanup>,
    ) -> Classification {
        let mut value = self.clone();
        value.volume = volume.map(|v| v.to_string());
        let name = leaf(&b.path);
        value.purpose = b.kind.as_str().to_string();
        if [Kind::PNPM, Kind::BUN, Kind::YARN, Kind::NPM, Kind::NODE].contains(&b.kind) {
            value.manager = if b.kind != Kind::NODE {
                Some(b.kind.as_str().to_string())
            } else {
                None
            };
            if name == "node_modules" {
                value.purpose = "依存パッケージ".to_string();
                if let Some(signal) = &b.dependencies {
                    value.evidence.push(signal.reason.clone());
                    if signal.confidence != Confidence::High {
                        value.confidence = signal.confidence;
                    }
                }
            } else if b.cleanup == Some(Cleanup::Cache) {
                value.purpose = "キャッシュ".to_string();
            } else {
                value.purpose = if name == ".pnpm" {
                    "依存パッケージ".to_string()
                } else {
                    "共有ストア".to_string()
                };
            }
        } else if b.kind == Kind::PYTHON {
            value.purpose = if [".venv", "venv", ".tox"].contains(&name.as_str()) {
                "仮想環境".to_string()
            } else {
                "キャッシュ".to_string()
            };
            if b.context.is_none() && ["uv", "pip"].contains(&b.owner.as_str()) {
                value.manager = Some(b.owner.clone());
            }
            if name == "uv" && b.cleanup.is_none() && b.context.is_none() {
                value.purpose = "開発ツール".to_string();
            }
        } else if b.kind == Kind::PACKAGES {
            value.purpose = "依存パッケージ".to_string();
            if let Some(known) = match name.as_str() {
                "Pods" => Some("CocoaPods"),
                "Carthage" => Some("Carthage"),
                _ => None,
            } {
                value.manager = Some(known.to_string());
            } else if b.context.is_none()
                && ["Homebrew", "Cargo", "Maven", "Dart", "CocoaPods"].contains(&b.owner.as_str())
            {
                value.manager = Some(b.owner.clone());
                value.purpose = "共有ストア".to_string();
            }
        } else if b.kind == Kind::SOURCES {
            value.purpose = "ソース・設定".to_string();
        } else if b.kind == Kind::BUILDS {
            value.purpose = "ビルド成果物".to_string();
            if cleanup.is_none() && value.confidence == Confidence::High {
                value.confidence = Confidence::Medium;
                value.evidence.push("出力先のフォルダ名で推定".to_string());
            }
        } else if b.kind == Kind::LOGS {
            value.evidence.push(
                if b.partial {
                    "ログの名前・拡張子と保存場所で集計"
                } else {
                    "ログの保存場所で分類"
                }
                .to_string(),
            );
        } else if b.kind == Kind::EXECUTABLES {
            value.evidence.push(
                "実行形式の拡張子、または拡張子なしで実行権限のあるファイル".to_string(),
            );
        } else if [
            Kind::ARCHIVES,
            Kind::DOCUMENTS,
            Kind::MEDIA,
            Kind::MODELS,
            Kind::VIRTUAL,
            Kind::LIBRARIES,
            Kind::CONFIG,
            Kind::DATABASE,
            Kind::STRUCTURED,
            Kind::CODE,
            Kind::BINARY,
            Kind::FONTS,
            Kind::BACKUPS,
        ]
        .contains(&b.kind)
        {
            if b.partial || b.identity.map(|i| !i.is_dir).unwrap_or(false) {
                value.evidence.push(
                    "ファイル名・拡張子・保存場所と macOS の形式情報で分類".to_string(),
                );
            }
        } else if b.kind == Kind::METADATA || b.kind == Kind::RESOURCES {
            value.evidence.push("ファイル名と保存場所で分類".to_string());
        } else if b.kind == Kind::OTHER {
            value
                .evidence
                .push("ファイル名と形式から用途を特定できません".to_string());
        } else if b.kind.is_format() {
            value.purpose = "用途未判定".to_string();
            value
                .evidence
                .push("拡張子で集計。内容や用途は未確認です".to_string());
        }
        value.regeneration = Some(
            match cleanup {
                Some(Cleanup::Build) | Some(Cleanup::Derived) => "再ビルド",
                Some(Cleanup::Dependencies) => "再インストール",
                Some(Cleanup::Cache) => "再取得・再作成",
                None => "未確認",
            }
            .to_string(),
        );
        value
    }
}

/// One named source used to build presentation labels.
pub struct LabelSource {
    pub id: String,
    pub name: String,
    pub path: String,
    pub entity: Entity,
}

/// Names are presentation only. Add the shortest distinguishing parent only for collisions.
pub struct Labels;

impl Labels {
    pub fn make(inputs: &[LabelSource]) -> AHashMap<String, String> {
        let mut unique: AHashMap<String, &LabelSource> = AHashMap::new();
        for source in inputs {
            match unique.get(&source.id) {
                Some(existing) if existing.path <= source.path => {}
                _ => {
                    unique.insert(source.id.clone(), source);
                }
            }
        }
        let mut groups: AHashMap<String, Vec<&LabelSource>> = AHashMap::new();
        for source in unique.values() {
            groups.entry(source.name.clone()).or_default().push(source);
        }
        let mut names: Vec<String> = groups.keys().cloned().collect();
        names.sort();
        let mut labels: AHashMap<String, String> = AHashMap::new();
        let mut used: AHashSet<String> = names.iter().cloned().collect();
        for name in names {
            let mut sources = groups.get(&name).cloned().unwrap_or_default();
            sources.sort_by(|a, b| a.id.cmp(&b.id));
            if sources.is_empty() {
                continue;
            }
            if sources.len() == 1 {
                labels.insert(sources[0].id.clone(), name);
                continue;
            }
            let apps = sources
                .iter()
                .filter(|s| s.entity == Entity::Application)
                .count();
            let paths: Vec<Vec<String>> = sources
                .iter()
                .map(|s| {
                    parent(&s.path)
                        .split('/')
                        .filter(|part| !part.is_empty())
                        .map(|part| part.to_string())
                        .collect()
                })
                .collect();
            for (index, entry) in sources.iter().enumerate() {
                if entry.entity == Entity::Application && apps == 1 {
                    labels.insert(entry.id.clone(), name.clone());
                    continue;
                }
                let peers: Vec<usize> = sources
                    .iter()
                    .enumerate()
                    .filter(|(i, s)| *i != index && s.entity == entry.entity)
                    .map(|(i, _)| i)
                    .collect();
                let mut suffix = String::new();
                if peers.is_empty() {
                    suffix = match entry.entity {
                        Entity::Project => "プロジェクト",
                        Entity::Folder => "フォルダ",
                        Entity::Tool => "ツール",
                        _ => "プロセス",
                    }
                    .to_string();
                } else {
                    for n in 1..=3usize {
                        let path = &paths[index];
                        let part: Vec<String> = if path.len() >= n {
                            path[path.len() - n..].to_vec()
                        } else {
                            path.clone()
                        };
                        if part.is_empty() {
                            continue;
                        }
                        let collide = peers.iter().any(|&peer_index| {
                            let peer_path = &paths[peer_index];
                            let peer_part: Vec<String> = if peer_path.len() >= n {
                                peer_path[peer_path.len() - n..].to_vec()
                            } else {
                                peer_path.clone()
                            };
                            peer_part == part
                        });
                        if !collide {
                            suffix = part.join(" › ");
                            break;
                        }
                    }
                }
                let prefix6: String = entry.id.chars().take(6).collect();
                let mut label = format!(
                    "{name} · {}",
                    if suffix.is_empty() {
                        prefix6.clone()
                    } else {
                        suffix
                    }
                );
                if used.contains(&label) {
                    label.push_str(&format!(" · {prefix6}"));
                }
                while used.contains(&label) {
                    label.push('·');
                }
                used.insert(label.clone());
                labels.insert(entry.id.clone(), label);
            }
        }
        labels
    }
}

fn py_locks() -> [(&'static str, &'static str); 3] {
    [
        ("uv.lock", "uv"),
        ("poetry.lock", "Poetry"),
        ("Pipfile.lock", "Pipenv"),
    ]
}

fn gradle() -> [(&'static str, &'static str); 2] {
    [
        ("build.gradle", "Gradle"),
        ("build.gradle.kts", "Gradle"),
    ]
}

fn by_artifact(name: &str) -> Option<Vec<(&'static str, &'static str)>> {
    match name {
        "vendor" => Some(vec![
            ("composer.json", "Composer"),
            ("go.mod", "Go"),
            ("Gemfile", "Bundler"),
        ]),
        ".build" => Some(vec![("Package.swift", "SwiftPM")]),
        "target" => Some(vec![("pom.xml", "Maven"), ("Cargo.toml", "Cargo")]),
        "build" => Some(gradle().to_vec()),
        ".gradle" => Some(gradle().to_vec()),
        ".dart_tool" => Some(vec![("pubspec.yaml", "Dart")]),
        _ => None,
    }
}

fn manager_files() -> Vec<&'static str> {
    static FILES: OnceLock<Vec<&'static str>> = OnceLock::new();
    FILES
        .get_or_init(|| {
            let mut out: Vec<&'static str> = Vec::new();
            for (f, _) in py_locks() {
                out.push(f);
            }
            for artifact in ["vendor", ".build", "target", "build", ".gradle", ".dart_tool"] {
                if let Some(options) = by_artifact(artifact) {
                    for (f, _) in options {
                        if !out.contains(&f) {
                            out.push(f);
                        }
                    }
                }
            }
            if !out.contains(&"requirements.txt") {
                out.push("requirements.txt");
            }
            out
        })
        .clone()
}

/// A project can be nested inside a workspace without sharing its package manager or cleanup permissions.
#[derive(Clone, Debug)]
pub struct ProjectContext {
    pub path: String,
    pub workspace: String,
    pub root: String,
    pub marker: String,
    pub node: Option<NodeDependencies>,
    manifests: AHashSet<String>,
}

impl ProjectContext {
    pub const MARKERS: &'static [&'static str] = &[
        "pnpm-workspace.yaml",
        "package.json",
        "Package.swift",
        "pyproject.toml",
        "Cargo.toml",
        "go.mod",
        "go.work",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
        "Gemfile",
        "composer.json",
        "pubspec.yaml",
        "mix.exs",
        "CMakeLists.txt",
        "Pipfile",
        "setup.py",
        "requirements.txt",
        "deno.json",
        "deno.jsonc",
        "bun.lock",
        "bun.lockb",
        "pnpm-lock.yaml",
        "package-lock.json",
        "yarn.lock",
        ".git",
        ".hg",
        ".svn",
    ];

    pub fn marker_names() -> &'static [&'static str] {
        Self::MARKERS
    }

    // A repository may use multiple languages. Attribute an artifact only to its own ecosystem.
    pub fn manager_for(&self, name: &str) -> Option<(String, String)> {
        let options: Vec<(&str, &str)> = if name == ".venv" || name == "venv" {
            let locks = py_locks();
            let disjoint = locks
                .iter()
                .all(|(f, _)| !self.manifests.contains(*f));
            if disjoint {
                vec![("requirements.txt", "pip")]
            } else {
                locks.to_vec()
            }
        } else {
            by_artifact(name)?
        };
        let hits: Vec<(&str, &str)> = options
            .into_iter()
            .filter(|(f, _)| self.manifests.contains(*f))
            .collect();
        let tools: AHashSet<&str> = hits.iter().map(|(_, t)| *t).collect();
        if tools.len() != 1 {
            return None;
        }
        let mut sorted_hits: Vec<(&str, &str)> = hits;
        sorted_hits.sort_by(|a, b| a.0.cmp(b.0));
        let (file, tool) = sorted_hits.first()?;
        Some((tool.to_string(), file.to_string()))
    }

    pub fn attribution(&self) -> Classification {
        let mut value = Classification::resource(
            Entity::Project,
            &self.path,
            &format!("プロジェクト直下の {}", self.marker),
            Confidence::High,
        );
        value.category = self.category().map(|c| c.to_string());
        value.workspace = Some(leaf(&self.workspace));
        value.workspace_id = Some(Classification::identity(Entity::Folder, &self.workspace));
        value
    }

    fn category(&self) -> Option<&'static str> {
        match self.marker.as_str() {
            "pnpm-workspace.yaml" | "package.json" | "bun.lock" | "bun.lockb"
            | "pnpm-lock.yaml" | "package-lock.json" | "yarn.lock" | "deno.json" | "deno.jsonc" => {
                Some("JavaScript 系")
            }
            "pyproject.toml" | "Pipfile" | "requirements.txt" | "setup.py" => Some("Python"),
            "Package.swift" => Some("Swift"),
            "Cargo.toml" => Some("Rust"),
            "go.mod" | "go.work" => Some("Go"),
            "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => {
                Some("Gradle")
            }
            "pom.xml" => Some("Maven"),
            "Gemfile" => Some("Ruby"),
            "pubspec.yaml" => Some("Dart"),
            "composer.json" => Some("PHP"),
            "mix.exs" => Some("Elixir"),
            "CMakeLists.txt" => Some("CMake"),
            other => {
                if other.ends_with(".xcodeproj") {
                    Some("Xcode")
                } else if other.ends_with(".csproj") || other.ends_with(".sln") {
                    Some(".NET")
                } else {
                    None
                }
            }
        }
    }

    pub fn detect(
        path: &str,
        within: &str,
        parent_project: Option<&ProjectContext>,
        entries: Option<&[String]>,
    ) -> Option<ProjectContext> {
        if !subpath(path, within) {
            return None;
        }
        let owned: Vec<String>;
        let children: &[String] = match entries {
            Some(list) => list,
            None => {
                owned = list_directory_names(path).ok()?;
                &owned
            }
        };
        let names: AHashSet<String> = children.iter().cloned().collect();
        let is_vcs = |name: &str| [".git", ".hg", ".svn"].contains(&name);
        let non_link_exists = |name: &str| {
            FileIdentity::from_path(&format!("{path}/{name}"))
                .map(|id| !id.is_link)
                .unwrap_or(false)
        };
        let mut marker: Option<String> = None;
        for candidate in Self::MARKERS {
            if !names.contains(*candidate) {
                continue;
            }
            let ok = if is_vcs(candidate) {
                non_link_exists(candidate)
            } else {
                crate::catalog::regular_file(&format!("{path}/{candidate}"))
            };
            if ok {
                marker = Some((*candidate).to_string());
                break;
            }
        }
        if marker.is_none() {
            for child in children {
                if child.ends_with(".xcodeproj")
                    || child.ends_with(".csproj")
                    || child.ends_with(".sln")
                {
                    if non_link_exists(child) {
                        marker = Some(child.clone());
                        break;
                    }
                }
            }
        }
        let marker = marker?;
        let declared = ["pnpm-workspace.yaml", "go.work"]
            .iter()
            .any(|name| names.contains(*name) && crate::catalog::regular_file(&format!("{path}/{name}")));
        let independent = declared || [".git", ".hg", ".svn"].iter().any(|n| names.contains(*n));
        let ancestor = if independent { None } else { parent_project };
        let workspace = ancestor
            .map(|a| a.root.clone())
            .unwrap_or_else(|| {
                if declared {
                    path.to_string()
                } else {
                    parent(path)
                }
            });
        let local = NodeDependencies::signal(path, Some(&names));
        let node = local.or_else(|| {
            ancestor.and_then(|a| a.node.as_ref().map(|n| n.inherited()))
        });
        let manifests: AHashSet<String> = manager_files()
            .into_iter()
            .filter(|f| {
                names.contains(*f) && crate::catalog::regular_file(&format!("{path}/{f}"))
            })
            .map(|f| f.to_string())
            .collect();
        Some(ProjectContext {
            path: path.to_string(),
            workspace,
            root: ancestor.map(|a| a.root.clone()).unwrap_or_else(|| path.to_string()),
            marker,
            node,
            manifests,
        })
    }

    pub fn detect_path(path: &str, within: &str, parent_project: Option<&ProjectContext>) -> Option<ProjectContext> {
        Self::detect(path, within, parent_project, None)
    }
}

#[derive(Clone, Debug)]
pub struct NodeDependencies {
    pub kind: Kind,
    pub reason: String,
    pub confidence: Confidence,
    pub cleanup: Option<Cleanup>,
}

impl NodeDependencies {
    fn locks() -> [(&'static [&'static str], Kind); 4] {
        [
            (&["pnpm-lock.yaml"], Kind::PNPM),
            (&["bun.lock", "bun.lockb"], Kind::BUN),
            (&["yarn.lock"], Kind::YARN),
            (&["package-lock.json", "npm-shrinkwrap.json"], Kind::NPM),
        ]
    }

    fn conflict() -> Self {
        Self {
            kind: Kind::NODE,
            reason: "複数の管理ツールの印があり、判定を保留".to_string(),
            confidence: Confidence::Low,
            cleanup: None,
        }
    }

    pub fn inherited(&self) -> Self {
        if self.kind == Kind::NODE {
            return self.clone();
        }
        Self {
            kind: self.kind.clone(),
            reason: if self.confidence == Confidence::Medium {
                self.reason.clone()
            } else {
                format!("上位プロジェクトの {}", self.reason)
            },
            confidence: Confidence::Medium,
            cleanup: None,
        }
    }

    pub fn signal(path: &str, entries: Option<&AHashSet<String>>) -> Option<Self> {
        let exists = |name: &str| -> bool {
            if let Some(entries) = entries {
                if !entries.contains(name) {
                    return false;
                }
            }
            crate::catalog::regular_file(&format!("{path}/{name}"))
        };
        let mut hits: Vec<(Kind, &'static str)> = Vec::new();
        for (names, kind) in Self::locks() {
            if let Some(found) = names.iter().find(|name| exists(name)) {
                hits.push((kind, found));
            }
        }
        if hits.len() > 1 {
            return Some(Self::conflict());
        }
        if let Some((kind, file)) = hits.first() {
            if *kind != Kind::PNPM && exists("pnpm-workspace.yaml") {
                return Some(Self::conflict());
            }
            return Some(Self {
                kind: kind.clone(),
                reason: (*file).to_string(),
                confidence: Confidence::High,
                cleanup: if exists("package.json") {
                    Some(Cleanup::Dependencies)
                } else {
                    None
                },
            });
        }
        if exists("pnpm-workspace.yaml") {
            return Some(Self {
                kind: Kind::PNPM,
                reason: "pnpm-workspace.yaml".to_string(),
                confidence: Confidence::High,
                cleanup: None,
            });
        }
        None
    }

    pub fn resolve(path: &str, context: Option<&ProjectContext>) -> Self {
        let here = parent(path);
        let local = Self::signal(&here, None);
        let marker = [".pnpm", ".modules.yaml"].into_iter().find(|marker| {
            FileIdentity::from_path(&format!("{path}/{marker}"))
                .map(|id| !id.is_link)
                .unwrap_or(false)
        });
        if let Some(marker) = marker {
            let mismatch = local
                .as_ref()
                .map(|l| l.kind != Kind::PNPM)
                .unwrap_or(false);
            let reason = format!(
                "node_modules/{marker}{}",
                if mismatch {
                    " とロックファイルが不一致"
                } else {
                    ""
                }
            );
            return Self {
                kind: Kind::PNPM,
                reason,
                confidence: if mismatch {
                    Confidence::Medium
                } else {
                    Confidence::High
                },
                cleanup: if mismatch {
                    None
                } else {
                    local.as_ref().and_then(|l| l.cleanup)
                },
            };
        }
        if let Some(local) = local {
            return local;
        }
        if let Some(ctx) = context {
            if let Some(signal) = &ctx.node {
                return if here == ctx.path {
                    signal.clone()
                } else {
                    signal.inherited()
                };
            }
        }
        Self {
            kind: Kind::NODE,
            reason: "管理ツールを特定できる印がありません".to_string(),
            confidence: Confidence::Low,
            cleanup: None,
        }
    }
}
