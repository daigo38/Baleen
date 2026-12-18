use crate::catalog::Catalog;
use crate::classification::{Classification, NodeDependencies, ProjectContext};
use crate::discovery::LinkedProjects;
use crate::i18n::{self, Locale};
use crate::local::{home, key, subpath, LocalStore};
use crate::FileIdentity;
use ahash::{AHashMap, AHashSet};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use strata_platform::{current_uid, volume_info, WalkStats};

/// Display name for a canonical `Kind` wire value in the requested locale.
///
/// Persisted values stay canonical; only prose and reports use this mapping.
pub fn kind_display(raw: &str, loc: Locale) -> String {
    let label = |en: &'static str, zh: &'static str, ja: &'static str| {
        loc.pick(en, zh, ja).to_string()
    };
    if let Some(base) = raw.strip_suffix(Kind::SUFFIX) {
        return loc.pick(
            format!("{base} format"),
            format!("{base} 格式"),
            raw.to_string(),
        );
    }
    match raw {
        "アプリ本体" => label("Application", "应用程序", "アプリ本体"),
        "アプリデータ" => label("App Data", "应用数据", "アプリデータ"),
        "キャッシュ" => label("Caches", "缓存", "キャッシュ"),
        "ビルド" => label("Builds", "构建", "ビルド"),
        "pnpm" => label("pnpm", "pnpm", "pnpm"),
        "npm" => label("npm", "npm", "npm"),
        "Yarn" => label("Yarn", "Yarn", "Yarn"),
        "Bun" => label("Bun", "Bun", "Bun"),
        "node_modules" => label("node_modules", "node_modules", "node_modules"),
        "Python" => label("Python", "Python", "Python"),
        "パッケージ" => label("Packages", "软件包", "パッケージ"),
        "開発ツール" => label("Dev Tools", "开发工具", "開発ツール"),
        "シミュレータ" => label("Simulators", "模拟器", "シミュレータ"),
        "仮想マシン" => label("Virtual Machines", "虚拟机", "仮想マシン"),
        "Git" => label("Git", "Git", "Git"),
        "ログ" => label("Logs", "日志", "ログ"),
        "プロジェクト" => label("Projects", "项目", "プロジェクト"),
        "メディア" => label("Media", "媒体", "メディア"),
        "アーカイブ" => label("Archives", "归档", "アーカイブ"),
        "書類" => label("Documents", "文稿", "書類"),
        "AIモデル" => label("AI Models", "AI 模型", "AIモデル"),
        "ソースコード" => label("Source Code", "源代码", "ソースコード"),
        "設定ファイル" => label("Config Files", "配置文件", "設定ファイル"),
        "構造化データ" => label("Structured Data", "结构化数据", "構造化データ"),
        "データベース" => label("Databases", "数据库", "データベース"),
        "実行ファイル" => label("Executables", "可执行文件", "実行ファイル"),
        "ライブラリ" => label("Libraries", "库", "ライブラリ"),
        "バイナリデータ" => label("Binary Data", "二进制数据", "バイナリデータ"),
        "フォント" => label("Fonts", "字体", "フォント"),
        "バックアップ" => label("Backups", "备份", "バックアップ"),
        "ファイル管理情報" => label("File Metadata", "文件管理信息", "ファイル管理情報"),
        "アプリ内リソース" => label("App Resources", "应用资源", "アプリ内リソース"),
        "その他のファイル" => label("Other Files", "其他文件", "その他のファイル"),
        _ => raw.to_string(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Kind(Cow<'static, str>);

impl Kind {
    const fn borrowed(s: &'static str) -> Kind {
        Kind(Cow::Borrowed(s))
    }
    pub const APPLICATION: Kind = Kind::borrowed("アプリ本体");
    pub const SUPPORT: Kind = Kind::borrowed("アプリデータ");
    pub const CACHES: Kind = Kind::borrowed("キャッシュ");
    pub const BUILDS: Kind = Kind::borrowed("ビルド");
    pub const PNPM: Kind = Kind::borrowed("pnpm");
    pub const NPM: Kind = Kind::borrowed("npm");
    pub const YARN: Kind = Kind::borrowed("Yarn");
    pub const BUN: Kind = Kind::borrowed("Bun");
    pub const NODE: Kind = Kind::borrowed("node_modules");
    pub const PYTHON: Kind = Kind::borrowed("Python");
    pub const PACKAGES: Kind = Kind::borrowed("パッケージ");
    pub const TOOLS: Kind = Kind::borrowed("開発ツール");
    pub const SIMULATORS: Kind = Kind::borrowed("シミュレータ");
    pub const VIRTUAL: Kind = Kind::borrowed("仮想マシン");
    pub const GIT: Kind = Kind::borrowed("Git");
    pub const LOGS: Kind = Kind::borrowed("ログ");
    pub const SOURCES: Kind = Kind::borrowed("プロジェクト");
    pub const MEDIA: Kind = Kind::borrowed("メディア");
    pub const ARCHIVES: Kind = Kind::borrowed("アーカイブ");
    pub const DOCUMENTS: Kind = Kind::borrowed("書類");
    pub const MODELS: Kind = Kind::borrowed("AIモデル");
    pub const CODE: Kind = Kind::borrowed("ソースコード");
    pub const CONFIG: Kind = Kind::borrowed("設定ファイル");
    pub const STRUCTURED: Kind = Kind::borrowed("構造化データ");
    pub const DATABASE: Kind = Kind::borrowed("データベース");
    pub const EXECUTABLES: Kind = Kind::borrowed("実行ファイル");
    pub const LIBRARIES: Kind = Kind::borrowed("ライブラリ");
    pub const BINARY: Kind = Kind::borrowed("バイナリデータ");
    pub const FONTS: Kind = Kind::borrowed("フォント");
    pub const BACKUPS: Kind = Kind::borrowed("バックアップ");
    pub const METADATA: Kind = Kind::borrowed("ファイル管理情報");
    pub const RESOURCES: Kind = Kind::borrowed("アプリ内リソース");
    pub const OTHER: Kind = Kind::borrowed("その他のファイル");

    pub fn application() -> Kind {
        Self::APPLICATION.clone()
    }
    pub fn support() -> Kind {
        Self::SUPPORT.clone()
    }
    pub fn caches() -> Kind {
        Self::CACHES.clone()
    }
    pub fn builds() -> Kind {
        Self::BUILDS.clone()
    }
    pub fn pnpm() -> Kind {
        Self::PNPM.clone()
    }
    pub fn npm() -> Kind {
        Self::NPM.clone()
    }
    pub fn yarn() -> Kind {
        Self::YARN.clone()
    }
    pub fn bun() -> Kind {
        Self::BUN.clone()
    }
    pub fn node() -> Kind {
        Self::NODE.clone()
    }
    pub fn python() -> Kind {
        Self::PYTHON.clone()
    }
    pub fn packages() -> Kind {
        Self::PACKAGES.clone()
    }
    pub fn tools() -> Kind {
        Self::TOOLS.clone()
    }
    pub fn simulators() -> Kind {
        Self::SIMULATORS.clone()
    }
    pub fn virtual_machine() -> Kind {
        Self::VIRTUAL.clone()
    }
    pub fn git() -> Kind {
        Self::GIT.clone()
    }
    pub fn logs() -> Kind {
        Self::LOGS.clone()
    }
    pub fn sources() -> Kind {
        Self::SOURCES.clone()
    }
    pub fn media() -> Kind {
        Self::MEDIA.clone()
    }
    pub fn archives() -> Kind {
        Self::ARCHIVES.clone()
    }
    pub fn documents() -> Kind {
        Self::DOCUMENTS.clone()
    }
    pub fn models() -> Kind {
        Self::MODELS.clone()
    }
    pub fn code() -> Kind {
        Self::CODE.clone()
    }
    pub fn config() -> Kind {
        Self::CONFIG.clone()
    }
    pub fn structured() -> Kind {
        Self::STRUCTURED.clone()
    }
    pub fn database() -> Kind {
        Self::DATABASE.clone()
    }
    pub fn executables() -> Kind {
        Self::EXECUTABLES.clone()
    }
    pub fn libraries() -> Kind {
        Self::LIBRARIES.clone()
    }
    pub fn binary() -> Kind {
        Self::BINARY.clone()
    }
    pub fn fonts() -> Kind {
        Self::FONTS.clone()
    }
    pub fn backups() -> Kind {
        Self::BACKUPS.clone()
    }
    pub fn metadata() -> Kind {
        Self::METADATA.clone()
    }
    pub fn resources() -> Kind {
        Self::RESOURCES.clone()
    }
    pub fn other() -> Kind {
        Self::OTHER.clone()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn display(&self, loc: Locale) -> String {
        kind_display(&self.0, loc)
    }

    fn is_standard(raw: &str) -> bool {
        matches!(
            raw,
            "アプリ本体"
                | "アプリデータ"
                | "キャッシュ"
                | "ビルド"
                | "pnpm"
                | "npm"
                | "Yarn"
                | "Bun"
                | "node_modules"
                | "Python"
                | "パッケージ"
                | "開発ツール"
                | "シミュレータ"
                | "仮想マシン"
                | "Git"
                | "ログ"
                | "プロジェクト"
                | "メディア"
                | "アーカイブ"
                | "書類"
                | "AIモデル"
                | "ソースコード"
                | "設定ファイル"
                | "構造化データ"
                | "データベース"
                | "実行ファイル"
                | "ライブラリ"
                | "バイナリデータ"
                | "フォント"
                | "バックアップ"
                | "ファイル管理情報"
                | "アプリ内リソース"
                | "その他のファイル"
        )
    }

    const SUFFIX: &'static str = " 形式";
    pub fn is_format(&self) -> bool {
        self.0.ends_with(Self::SUFFIX)
    }

    /// Display only short extension tokens. Skip generated hashes, timestamps and filenames.
    pub fn format(ext: &str) -> Option<Kind> {
        let bytes = ext.as_bytes();
        if !(1..=12).contains(&bytes.len()) {
            return None;
        }
        if !bytes[0].is_ascii_lowercase() {
            return None;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return None;
        }
        if bytes.len() >= 7 && bytes.iter().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Kind(Cow::Owned(format!(
            "{}{}",
            ext.to_ascii_uppercase(),
            Self::SUFFIX
        ))))
    }

    pub fn from_raw(raw: &str) -> Option<Kind> {
        if Self::is_standard(raw) {
            return Some(Kind(Cow::Owned(raw.to_string())));
        }
        let base = raw.strip_suffix(Self::SUFFIX)?;
        let formatted = Self::format(&base.to_lowercase())?;
        if formatted.0 == raw {
            Some(formatted)
        } else {
            None
        }
    }
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Kind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Kind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Kind::from_raw(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!("unknown Kind: {raw}"))
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cleanup {
    Build,
    Dependencies,
    Cache,
    Derived,
}

impl Cleanup {
    pub fn effect(&self) -> &'static str {
        match self {
            Cleanup::Build => i18n::pick(
                "Regenerated on the next build. Build time increases and local-only output is lost.",
                "下次构建时会重新生成。构建时间会变长，仅本地的产物会丢失。",
                "次回のビルドで再生成します。ビルド時間が延び、ローカルだけの成果物は失われます。",
            ),
            Cleanup::Dependencies => i18n::pick(
                "Dependency packages will be removed. They must be reinstalled before next use.",
                "依赖包会被移除。下次使用前需要重新安装。",
                "依存パッケージがなくなります。次に使う前に再インストールが必要です。",
            ),
            Cleanup::Cache => i18n::pick(
                "Re-fetched or regenerated on next use. Network usage may increase.",
                "下次使用时会重新获取或生成，可能会增加网络流量。",
                "次回の利用時に再取得または再生成します。通信量が増える場合があります。",
            ),
            Cleanup::Derived => i18n::pick(
                "Xcode will rebuild and recreate its search index.",
                "Xcode 会重新构建并重建搜索索引。",
                "Xcode が再ビルドし、検索用の索引を作り直します。",
            ),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Volume {
    pub name: String,
    pub root: String,
    pub total: u64,
    pub free: u64,
    pub device: i64,
}

impl Volume {
    pub fn new(path: &str) -> Option<Volume> {
        volume_info(path).map(|v| Volume {
            name: v.name,
            root: v.root,
            total: v.total,
            free: v.free,
            device: v.device,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExternalStorageKind {
    Ssd,
    Cloud,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalStorage {
    pub id: String,
    pub name: String,
    pub kind: ExternalStorageKind,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default)]
    pub symlink: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedStorage {
    pub name: String,
    pub kind: ExternalStorageKind,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default)]
    pub supports_evict: bool,
}

pub fn cloud_provider_for_path(path: &str) -> Option<&'static str> {
    if path.contains("/Library/Mobile Documents/com~apple~CloudDocs") {
        Some("icloud")
    } else if path.contains("/Library/CloudStorage/") {
        let lower = path.to_lowercase();
        if lower.contains("googledrive") {
            Some("google-drive")
        } else if lower.contains("dropbox") {
            Some("dropbox")
        } else if lower.contains("onedrive") {
            Some("onedrive")
        } else if lower.contains("box") {
            Some("box")
        } else {
            Some("cloud-storage")
        }
    } else if path.ends_with("/Dropbox") || path.contains("/Dropbox/") {
        Some("dropbox")
    } else {
        None
    }
}

pub fn supports_cloud_evict(path: &str) -> bool {
    #[cfg(not(target_os = "windows"))]
    {
        let home = home();
        let icloud = format!("{home}/Library/Mobile Documents/com~apple~CloudDocs");
        let cloud_storage = format!("{home}/Library/CloudStorage");
        subpath(path, &icloud) || subpath(path, &cloud_storage)
    }
    #[cfg(target_os = "windows")]
    {
        let _ = path;
        false
    }
}

fn detected_cloud(name: String, path: String) -> DetectedStorage {
    let volume = Volume::new(&path);
    let provider = cloud_provider_for_path(&path).map(str::to_string);
    let supports_evict = supports_cloud_evict(&path);
    DetectedStorage {
        name,
        kind: ExternalStorageKind::Cloud,
        path,
        free: volume.as_ref().map(|value| value.free),
        total: volume.map(|value| value.total),
        provider,
        supports_evict,
    }
}

#[cfg(not(target_os = "windows"))]
pub fn detect_external_storages() -> Vec<DetectedStorage> {
    use std::path::Path;

    let mut detected = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/Volumes") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() || !file_type.is_dir() {
                continue;
            }
            if name.starts_with("com.apple.TimeMachine")
                || matches!(name.as_str(), "Recovery" | "Preboot" | "VM" | "Update")
            {
                continue;
            }
            let path = entry.path().to_string_lossy().into_owned();
            let Some(volume) = Volume::new(&path) else {
                continue;
            };
            if volume.root == "/" {
                continue;
            }
            detected.push(DetectedStorage {
                name,
                kind: ExternalStorageKind::Ssd,
                path,
                free: Some(volume.free),
                total: Some(volume.total),
                provider: Some("ssd".to_string()),
                supports_evict: false,
            });
        }
    }

    let home = home();
    let icloud = format!("{home}/Library/Mobile Documents/com~apple~CloudDocs");
    if Path::new(&icloud).is_dir() {
        detected.push(detected_cloud("iCloud Drive".to_string(), icloud));
    }

    let mut has_dropbox = false;
    let cloud_storage = format!("{home}/Library/CloudStorage");
    if let Ok(entries) = std::fs::read_dir(&cloud_storage) {
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let folder = entry.file_name().to_string_lossy().into_owned();
            if folder.starts_with('.') {
                continue;
            }
            let path = entry.path().to_string_lossy().into_owned();
            if !Path::new(&path).is_dir() {
                continue;
            }
            let name = if folder.starts_with("GoogleDrive") {
                "Google Drive".to_string()
            } else if folder.starts_with("Dropbox") {
                has_dropbox = true;
                "Dropbox".to_string()
            } else if folder.starts_with("OneDrive") {
                "OneDrive".to_string()
            } else if folder.starts_with("Box") {
                "Box".to_string()
            } else {
                folder
            };
            detected.push(detected_cloud(name, path));
        }
    }

    let dropbox = format!("{home}/Dropbox");
    if !has_dropbox && Path::new(&dropbox).is_dir() {
        detected.push(detected_cloud("Dropbox".to_string(), dropbox));
    }

    detected
}

#[cfg(target_os = "windows")]
pub fn detect_external_storages() -> Vec<DetectedStorage> {
    Vec::new()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InactiveBytes {
    #[serde(rename = "atLeast7d")]
    pub at_least7d: u64,
    #[serde(rename = "atLeast30d")]
    pub at_least30d: u64,
    #[serde(rename = "atLeast90d")]
    pub at_least90d: u64,
    #[serde(rename = "atLeast180d")]
    pub at_least180d: u64,
    pub unknown: u64,
}

impl InactiveBytes {
    pub fn from_stats(stats: &WalkStats) -> Self {
        Self {
            at_least7d: stats.idle_7,
            at_least30d: stats.idle_30,
            at_least90d: stats.idle_90,
            at_least180d: stats.idle_180,
            unknown: stats.age_unknown,
        }
    }

    pub fn sum(entries: &[StorageItem]) -> Option<InactiveBytes> {
        let mut total = InactiveBytes::default();
        for item in entries {
            let values = item.inactive_bytes.as_ref()?;
            total.at_least7d += values.at_least7d;
            total.at_least30d += values.at_least30d;
            total.at_least90d += values.at_least90d;
            total.at_least180d += values.at_least180d;
            total.unknown += values.unknown;
        }
        Some(total)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Bucket {
    pub owner: String,
    pub folder: String,
    pub kind: Kind,
    pub path: String,
    pub name: String,
    pub device: i64,
    pub cleanup: Option<Cleanup>,
    pub partial: bool,
    pub identity: Option<FileIdentity>,
    pub source: Option<Classification>,
    pub context: Option<ProjectContext>,
    pub dependencies: Option<NodeDependencies>,
}

impl Default for Kind {
    fn default() -> Self {
        Kind::OTHER
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageItem {
    pub id: String,
    pub owner: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classification: Option<Classification>,
    pub folder: String,
    pub kind: Kind,
    pub name: String,
    pub path: String,
    pub device: i64,
    pub bytes: u64,
    pub logical: u64,
    pub shared: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inactive_bytes: Option<InactiveBytes>,
    pub files: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accessed: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
    pub days: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_mask: Option<u32>,
    pub recent: u64,
    pub errors: u32,
    pub stamp: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<FileIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<Cleanup>,
    pub partial: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_use: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_count: Option<i32>,
}

impl StorageItem {
    pub fn from_bucket(b: &Bucket, stats: &WalkStats, volume: Option<&str>) -> StorageItem {
        let id = key(&format!(
            "{}\0{}\0{}",
            b.path,
            b.kind.as_str(),
            b.owner
        ));
        let cleanup = if LocalStore::protects(&b.path)
            || stats.errors > 0
            || b.identity
                .map(|i| i.uid != current_uid() || !i.is_dir)
                .unwrap_or(true)
            || b.partial
            || b.cleanup.is_none()
            || Catalog::is_repository(&b.path)
        {
            None
        } else {
            b.cleanup
        };
        let classification = b
            .source
            .as_ref()
            .map(|s| s.for_storage(b, volume, cleanup));
        StorageItem {
            id,
            owner: b.owner.clone(),
            classification,
            folder: b.folder.clone(),
            kind: b.kind.clone(),
            name: b.name.clone(),
            path: b.path.clone(),
            device: b.device,
            bytes: stats.bytes,
            logical: stats.logical,
            shared: stats.shared,
            inactive_bytes: Some(InactiveBytes::from_stats(stats)),
            files: stats.files,
            accessed: if stats.accessed > 0 {
                Some(stats.accessed)
            } else {
                None
            },
            modified: if stats.modified > 0 {
                Some(stats.modified)
            } else {
                None
            },
            days: stats.day_mask.count_ones() as i64,
            day_mask: Some(stats.day_mask),
            recent: stats.recent,
            errors: stats.errors,
            stamp: format!("{:x}", stats.digest),
            identity: b.identity,
            cleanup,
            partial: b.partial,
            delta: None,
            last_use: None,
            use_count: None,
        }
    }

    pub fn owner_key(&self) -> String {
        self.classification
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_else(|| format!("name:{}", self.owner))
    }

    pub fn last_activity(&self) -> Option<i64> {
        let mut values = Vec::new();
        if let Some(v) = self.accessed {
            values.push(v);
        }
        if let Some(v) = self.modified {
            values.push(v);
        }
        if let Some(v) = self.last_use {
            values.push(v);
        }
        values.into_iter().max()
    }

    pub fn inactive(&self, days: i64, at: i64) -> bool {
        match self.last_activity() {
            Some(last) => at - last >= days * 86400,
            None => false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub label: String,
    pub before: u64,
    pub after: u64,
    pub delta: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub owners: Vec<Change>,
    pub kinds: Vec<Change>,
    pub before: u64,
    pub after: u64,
    pub partial: bool,
    pub different_scope: bool,
}

fn diff_changes(
    prior: &ScanResult,
    current: &ScanResult,
    field: impl Fn(&StorageItem) -> String,
    label: impl Fn(&StorageItem) -> String,
) -> Vec<Change> {
    let mut old: AHashMap<String, u64> = AHashMap::new();
    let mut new: AHashMap<String, u64> = AHashMap::new();
    let mut labels: AHashMap<String, String> = AHashMap::new();
    for item in &prior.items {
        *old.entry(field(item)).or_insert(0) += item.bytes;
        labels.insert(field(item), label(item));
    }
    for item in &current.items {
        *new.entry(field(item)).or_insert(0) += item.bytes;
        labels.insert(field(item), label(item));
    }
    let mut keys: AHashSet<String> = AHashSet::new();
    keys.extend(old.keys().cloned());
    keys.extend(new.keys().cloned());
    let mut changes = Vec::new();
    for id in keys {
        let before = old.get(&id).copied().unwrap_or(0);
        let after = new.get(&id).copied().unwrap_or(0);
        if after != before {
            changes.push(Change {
                label: labels.get(&id).cloned().unwrap_or_else(|| id.clone()),
                before,
                after,
                delta: after as i64 - before as i64,
            });
        }
    }
    changes.sort_by(|a, b| {
        b.delta
            .abs()
            .cmp(&a.delta.abs())
            .then_with(|| a.label.cmp(&b.label))
    });
    changes
}

impl Comparison {
    pub fn new(prior: &ScanResult, current: &ScanResult) -> Comparison {
        let owners = diff_changes(
            prior,
            current,
            |item| {
                item.classification
                    .as_ref()
                    .map(|c| c.id.clone())
                    .unwrap_or_else(|| item.owner.clone())
            },
            |item| item.owner.clone(),
        );
        let kinds = diff_changes(
            prior,
            current,
            |item| item.kind.as_str().to_string(),
            |item| item.kind.as_str().to_string(),
        );
        let prior_roots: AHashSet<&str> = prior.volumes.iter().map(|v| v.root.as_str()).collect();
        let current_roots: AHashSet<&str> =
            current.volumes.iter().map(|v| v.root.as_str()).collect();
        let different_scope = prior_roots != current_roots
            || prior.custom_folders.as_deref().unwrap_or(&[])
                != current.custom_folders.as_deref().unwrap_or(&[])
            || prior.automatic_folders != current.automatic_folders
            || prior.index_version != current.index_version;
        let partial = prior.skipped > 0
            || current.skipped > 0
            || !prior.unavailable.is_empty()
            || !current.unavailable.is_empty();
        Comparison {
            owners,
            kinds,
            before: prior.total(),
            after: current.total(),
            partial,
            different_scope,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub at: i64,
    pub elapsed: i64,
    pub items: Vec<StorageItem>,
    pub volumes: Vec<Volume>,
    pub files: u64,
    pub skipped: u64,
    pub links: u64,
    pub roots: Vec<String>,
    pub unavailable: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparison: Option<Comparison>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_folders: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic_folders: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discovered_folders: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_folders: Option<Vec<LinkedProjects>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_version: Option<i32>,
}

impl ScanResult {
    pub const CURRENT_INDEX_VERSION: i32 = 3;

    pub fn total(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }

    pub fn compare_with(&mut self, prior: Option<&ScanResult>) {
        let Some(prior) = prior else {
            return;
        };
        if !(prior.at < self.at && prior.index_version == self.index_version) {
            return;
        }
        self.previous = Some(prior.at);
        self.comparison = Some(Comparison::new(prior, self));
        let old: AHashMap<String, &StorageItem> =
            prior.items.iter().map(|i| (i.id.clone(), i)).collect();
        let soft_same_scope = self
            .comparison
            .as_ref()
            .map(|c| !c.different_scope && !c.partial)
            .unwrap_or(false);
        for item in self.items.iter_mut() {
            if let Some(before) = old.get(&item.id) {
                if before.device == item.device {
                    item.delta = Some(item.bytes as i64 - before.bytes as i64);
                    continue;
                }
            }
            if soft_same_scope {
                item.delta = Some(item.bytes as i64);
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub location: String,
    pub files: u64,
    pub completed: i64,
    pub total: i64,
}

fn default_true() -> bool {
    true
}

fn default_language() -> String {
    "auto".to_string()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub folders: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic_selection: Option<Vec<String>>,
    pub ignore: Vec<String>,
    pub guard_history: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pins: Option<Vec<String>>,
    pub interval: i64,
    pub age: i64,
    pub notify: bool,
    pub menu: bool,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    #[serde(default)]
    pub external_storages: Vec<ExternalStorage>,
    #[serde(default = "default_language")]
    pub language: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folders: Vec::new(),
            automatic_selection: None,
            ignore: Vec::new(),
            guard_history: true,
            pins: None,
            interval: 60,
            age: 30,
            notify: false,
            menu: false,
            auto_update: true,
            external_storages: Vec::new(),
            language: default_language(),
        }
    }
}
