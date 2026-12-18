use crate::catalog::{app, regular_file};
use crate::classification::{Classification, Confidence, Entity, ProjectContext};
use crate::i18n;
use crate::local::{key, leaf, parent, safe_path, subpath};
use crate::FileIdentity;
use ahash::AHashMap;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use strata_platform::list_directory_names;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LinkedProjects {
    pub id: String,
    pub folder: String,
    pub targets: Vec<String>,
}

pub enum Discovery {}

impl Discovery {
    // Only use a conventional source folder when a project is actually present.
    const CANDIDATES: &'static [&'static str] = &[
        "dev",
        "developer",
        "development",
        "projects",
        "code",
        "source",
        "src",
        "repos",
        "repositories",
        "github",
        "workspaces",
        "workspace",
        "git",
        "sites",
        "programming",
    ];

    pub fn automatic(directory: &str) -> Vec<String> {
        let mut names = list_directory_names(directory).unwrap_or_default();
        names.sort();
        let mut out = Vec::new();
        for name in names {
            let path = format!("{directory}/{name}");
            if !Self::CANDIDATES.contains(&name.to_lowercase().as_str()) {
                continue;
            }
            if !FileIdentity::from_path(&path)
                .map(|i| i.is_dir)
                .unwrap_or(false)
            {
                continue;
            }
            if !safe_path(&path) {
                continue;
            }
            if Self::contains_project(&path, &path, 2) {
                out.push(path);
            }
        }
        out
    }

    fn contains_project(folder: &str, within: &str, levels: u32) -> bool {
        if ProjectContext::detect_path(folder, within, None).is_some() {
            return true;
        }
        if levels == 0 {
            return false;
        }
        let mut children = match list_directory_names(folder) {
            Ok(c) => c,
            Err(_) => return false,
        };
        children.sort();
        for child in children {
            if child.starts_with('.') || child == "node_modules" {
                continue;
            }
            let candidate = format!("{folder}/{child}");
            if !FileIdentity::from_path(&candidate)
                .map(|i| i.is_dir)
                .unwrap_or(false)
            {
                continue;
            }
            if Self::contains_project(&candidate, within, levels - 1) {
                return true;
            }
        }
        false
    }

    pub fn recommended(discovered: &[String]) -> Vec<String> {
        discovered
            .iter()
            .filter(|folder| {
                let name = leaf(folder).to_lowercase();
                name != "workspaces" && name != "workspace"
            })
            .cloned()
            .collect()
    }

    /// Read link destinations only. Never enumerate or open a linked volume without opt-in.
    pub fn linked(folders: &[String], selected: &[String]) -> Vec<LinkedProjects> {
        let mut targets: BTreeSet<String> = BTreeSet::new();
        for folder in folders {
            if !safe_path(folder) {
                continue;
            }
            let names = list_directory_names(folder).unwrap_or_default();
            for name in names {
                let link = format!("{folder}/{name}");
                let is_link = FileIdentity::from_path(&link)
                    .map(|i| i.is_link)
                    .unwrap_or(false);
                if !is_link {
                    continue;
                }
                let Ok(destination_path) = std::fs::read_link(&link) else {
                    continue;
                };
                let destination = destination_path.to_string_lossy().into_owned();
                let full = if destination.starts_with('/') {
                    destination
                } else {
                    format!("{folder}/{destination}")
                };
                let mut parts: Vec<String> = Vec::new();
                for component in full.split('/') {
                    if component.is_empty() || component == "." {
                        continue;
                    }
                    if component == ".." {
                        if !parts.is_empty() {
                            parts.pop();
                        }
                    } else {
                        parts.push(component.to_string());
                    }
                }
                if parts.first().map(String::as_str) != Some("Volumes") || parts.len() <= 2 {
                    continue;
                }
                let path = format!("/{}", parts.join("/"));
                let overlaps = folders
                    .iter()
                    .chain(selected.iter())
                    .any(|f| subpath(&path, f) || subpath(f, &path));
                if overlaps {
                    continue;
                }
                targets.insert(path);
            }
        }
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for target in targets {
            groups.entry(parent(&target)).or_default().push(target);
        }
        groups
            .into_iter()
            .map(|(folder, mut children)| {
                children.sort();
                LinkedProjects {
                    id: key(&folder),
                    folder,
                    targets: children,
                }
            })
            .collect()
    }
}

/// Learn names and bundle identifiers from the actual set of installed applications.
#[derive(Default)]
pub struct ApplicationIndex {
    names: AHashMap<String, Vec<App>>,
    pub paths: AHashMap<String, App>,
}

#[derive(Clone, Debug)]
pub struct App {
    pub owner: String,
    pub source: Classification,
    pub path: String,
}

fn category_label(category: &str) -> Option<&'static str> {
    let prefix = "public.app-category.";
    let label = category.strip_prefix(prefix)?;
    let key = if label.ends_with("-games") { "games" } else { label };
    Some(match key {
        "developer-tools" => i18n::pick("Development", "开发", "開発"),
        "productivity" => i18n::pick("Productivity", "效率", "仕事効率化"),
        "utilities" => i18n::pick("Utilities", "实用工具", "ユーティリティ"),
        "business" => i18n::pick("Business", "商务", "ビジネス"),
        "education" => i18n::pick("Education", "教育", "教育"),
        "entertainment" => i18n::pick("Entertainment", "娱乐", "エンタメ"),
        "graphics-design" => i18n::pick("Graphics & Design", "图形与设计", "デザイン"),
        "music" => i18n::pick("Music", "音乐", "音楽"),
        "video" => i18n::pick("Video", "视频", "映像"),
        "photography" => i18n::pick("Photography", "摄影", "写真"),
        "social-networking" => i18n::pick("Social", "社交", "SNS"),
        "games" => i18n::pick("Games", "游戏", "ゲーム"),
        "finance" => i18n::pick("Finance", "财务", "ファイナンス"),
        "reference" => i18n::pick("Reference", "参考资料", "辞書・資料"),
        "healthcare-fitness" => i18n::pick("Health & Fitness", "健康健美", "健康"),
        "lifestyle" => i18n::pick("Lifestyle", "生活", "ライフスタイル"),
        "books" => i18n::pick("Books", "图书", "ブック"),
        "travel" => i18n::pick("Travel", "旅行", "旅行"),
        "medical" => i18n::pick("Medical", "医疗", "メディカル"),
        "news" => i18n::pick("News", "新闻", "ニュース"),
        "sports" => i18n::pick("Sports", "体育", "スポーツ"),
        "weather" => i18n::pick("Weather", "天气", "天気"),
        _ => return None,
    })
}

impl ApplicationIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(
        &mut self,
        path: &str,
        bundle_id: Option<&str>,
        category: Option<&str>,
    ) -> App {
        let file = leaf(path);
        let owner = app(&file);
        let actual_id = bundle_id.filter(|id| !id.is_empty());
        let reason = match actual_id {
            Some(id) => crate::classification::app_identifier_evidence(id),
            None => i18n::pick(
                "App location",
                "应用保存位置",
                "アプリの保存場所",
            )
            .to_string(),
        };
        let source_key = actual_id.unwrap_or(path);
        let mut source = Classification::resource(
            Entity::Application,
            source_key,
            &reason,
            Confidence::High,
        );
        if let Some(category) = category {
            if let Some(label) = category_label(category) {
                source.category = Some(label.to_string());
            }
        }
        let application = App {
            owner: owner.clone(),
            source,
            path: path.to_string(),
        };
        self.paths.insert(path.to_string(), application.clone());
        let chars: Vec<char> = file.chars().collect();
        let stem: String = if chars.len() >= 4 {
            chars[..chars.len() - 4].iter().collect()
        } else {
            String::new()
        };
        let mut keys: BTreeSet<String> = BTreeSet::new();
        keys.insert(stem);
        keys.insert(owner);
        if let Some(id) = actual_id {
            keys.insert(id.to_string());
        }
        for name in keys {
            self.names
                .entry(name.to_lowercase())
                .or_default()
                .push(application.clone());
        }
        application
    }

    pub fn find(&self, name: &str) -> Option<App> {
        for query in [name.to_string(), app(name)] {
            let Some(hits) = self.names.get(&query.to_lowercase()) else {
                continue;
            };
            let Some(first) = hits.first() else {
                continue;
            };
            if !hits.iter().all(|h| h.source.id == first.source.id) {
                return None;
            }
            let mut value = first.source.clone();
            let exact = value.id == Classification::identity(Entity::Application, name);
            value.evidence = vec![if exact {
                i18n::pick(
                    "App identifier and location match",
                    "应用标识符与保存位置一致",
                    "アプリの識別子と保存先が一致",
                )
                .to_string()
            } else {
                i18n::pick(
                    "Installed app name and location match",
                    "已安装应用的名称与保存位置一致",
                    "インストール済みアプリの名前と保存先が一致",
                )
                .to_string()
            }];
            if !exact {
                value.confidence = Confidence::Medium;
            }
            return Some(App {
                owner: first.owner.clone(),
                source: value,
                path: first.path.clone(),
            });
        }
        None
    }

    /// Read CFBundleIdentifier and LSApplicationCategoryType from a macOS .app bundle.
    pub fn bundle_info(path: &str) -> (Option<String>, Option<String>) {
        let info_path = format!("{path}/Contents/Info.plist");
        if !regular_file(&info_path) {
            return (None, None);
        }
        let Ok(value) = plist::Value::from_file(&info_path) else {
            return (None, None);
        };
        let Some(dict) = value.as_dictionary() else {
            return (None, None);
        };
        let bundle_id = dict
            .get("CFBundleIdentifier")
            .and_then(|v| v.as_string())
            .map(|s| s.to_string());
        let category = dict
            .get("LSApplicationCategoryType")
            .and_then(|v| v.as_string())
            .map(|s| s.to_string());
        (bundle_id, category)
    }
}
