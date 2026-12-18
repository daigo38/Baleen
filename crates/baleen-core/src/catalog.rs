pub use crate::classification::NodeDependencies;
use crate::file_kinds::FileKinds;
use crate::local::{parent, LocalStore};
use crate::storage::{Cleanup, Kind};
use crate::FileIdentity;
use std::sync::OnceLock;
use baleen_platform::spotlight_usage;

#[derive(Clone, Debug)]
pub struct Tool {
    pub suffix: &'static str,
    pub owner: &'static str,
    pub kind: Kind,
    pub cleanup: Option<Cleanup>,
}

#[cfg(target_os = "windows")]
pub fn tools() -> &'static [Tool] {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        vec![
            Tool { suffix: "AppData/Local/pnpm/store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: "AppData/Local/pnpm/global", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: "AppData/Local/pnpm/package-manager-store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: ".pnpm-store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: "AppData/Local/npm-cache/_cacache", owner: "npm ストア", kind: Kind::NPM, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: "AppData/Local/npm-cache/_npx", owner: "npm ストア", kind: Kind::NPM, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: "AppData/Local/npm-cache/_logs", owner: "npm ストア", kind: Kind::LOGS, cleanup: None },
            Tool { suffix: ".bun/install/cache", owner: "Bun", kind: Kind::BUN, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: "AppData/Local/Yarn/Berry/cache", owner: "Yarn", kind: Kind::YARN, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: ".gradle/caches", owner: "Gradle", kind: Kind::CACHES, cleanup: None },
            Tool { suffix: ".cargo/registry", owner: "Cargo", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".cargo/git", owner: "Cargo", kind: Kind::GIT, cleanup: None },
            Tool { suffix: ".rustup/toolchains", owner: "Rust", kind: Kind::TOOLS, cleanup: None },
            Tool { suffix: ".cocoapods/repos", owner: "CocoaPods", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: "AppData/Local/mise/installs", owner: "mise", kind: Kind::TOOLS, cleanup: None },
            Tool { suffix: ".local/share/containers", owner: "Podman", kind: Kind::VIRTUAL, cleanup: None },
            Tool { suffix: "AppData/Local/uv", owner: "uv", kind: Kind::PYTHON, cleanup: None },
            Tool { suffix: ".pub-cache", owner: "Dart", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".m2/repository", owner: "Maven", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".vscode/extensions", owner: "Visual Studio Code", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".cursor/extensions", owner: "Cursor", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".ollama/models", owner: "Ollama", kind: Kind::MODELS, cleanup: None },
        ]
    })
}

#[cfg(not(target_os = "windows"))]
pub fn tools() -> &'static [Tool] {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        vec![
            Tool { suffix: "Library/pnpm/store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: "Library/pnpm/global", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: "Library/pnpm/package-manager-store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: ".local/share/pnpm/store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: ".local/share/pnpm/global", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: ".pnpm-store", owner: "pnpm ストア", kind: Kind::PNPM, cleanup: None },
            Tool { suffix: ".npm/_cacache", owner: "npm ストア", kind: Kind::NPM, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: ".npm/_npx", owner: "npm ストア", kind: Kind::NPM, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: ".npm/_logs", owner: "npm ストア", kind: Kind::LOGS, cleanup: None },
            Tool { suffix: ".bun/install/cache", owner: "Bun", kind: Kind::BUN, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: ".yarn/berry/cache", owner: "Yarn", kind: Kind::YARN, cleanup: Some(Cleanup::Cache) },
            Tool { suffix: ".gradle/caches", owner: "Gradle", kind: Kind::CACHES, cleanup: None },
            Tool { suffix: ".cargo/registry", owner: "Cargo", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".cargo/git", owner: "Cargo", kind: Kind::GIT, cleanup: None },
            Tool { suffix: ".rustup/toolchains", owner: "Rust", kind: Kind::TOOLS, cleanup: None },
            Tool { suffix: ".cocoapods/repos", owner: "CocoaPods", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".local/share/mise/installs", owner: "mise", kind: Kind::TOOLS, cleanup: None },
            Tool { suffix: ".local/share/containers", owner: "Podman", kind: Kind::VIRTUAL, cleanup: None },
            Tool { suffix: ".local/share/uv", owner: "uv", kind: Kind::PYTHON, cleanup: None },
            Tool { suffix: ".pub-cache", owner: "Dart", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".m2/repository", owner: "Maven", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".vscode/extensions", owner: "Visual Studio Code", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".cursor/extensions", owner: "Cursor", kind: Kind::PACKAGES, cleanup: None },
            Tool { suffix: ".terminal-logs", owner: "ターミナル", kind: Kind::LOGS, cleanup: None },
            Tool { suffix: ".ollama/models", owner: "Ollama", kind: Kind::MODELS, cleanup: None },
        ]
    })
}

pub fn cache_rule(name: &str) -> Option<(&'static str, Kind, Option<Cleanup>)> {
    Some(match name {
        "pnpm" => ("pnpm ストア", Kind::PNPM, Some(Cleanup::Cache)),
        "bun" => ("Bun", Kind::BUN, Some(Cleanup::Cache)),
        "Yarn" => ("Yarn", Kind::YARN, Some(Cleanup::Cache)),
        "pip" => ("pip", Kind::PYTHON, Some(Cleanup::Cache)),
        "uv" => ("uv", Kind::PYTHON, Some(Cleanup::Cache)),
        "com.apple.dt.Xcode" => ("Xcode", Kind::CACHES, None),
        "ms-playwright" => ("Playwright", Kind::CACHES, None),
        "ms-playwright-go" => ("Playwright", Kind::CACHES, None),
        "org.swift.swiftpm" => ("Swift", Kind::PACKAGES, None),
        "huggingface" => ("Hugging Face", Kind::MODELS, None),
        "whisper" => ("Whisper", Kind::MODELS, None),
        _ => return None,
    })
}

pub fn alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "Code" => "Visual Studio Code",
        "com.google.Chrome" => "Google Chrome",
        "com.microsoft.VSCode" => "Visual Studio Code",
        "com.openai.chat" => "ChatGPT",
        "com.openai.codex" => "Codex",
        "com.openai.atlas" => "ChatGPT Atlas",
        "com.apple.dt.Xcode" => "Xcode",
        "obsidian" => "Obsidian",
        "md.obsidian" => "Obsidian",
        "com.tinyspeck.slackmacgap" => "Slack",
        "com.anthropic.claudefordesktop" => "Claude",
        "t3code-v2" => "T3 Code",
        "T3 Code (Beta)" => "T3 Code",
        "krunkit" => "Podman",
        "node" => "Node.js",
        "com.apple.CoreSimulator" => "Simulator",
        "com.apple.iphonesimulator" => "Simulator",
        "com.google.antigravity" => "Antigravity",
        "dev.todepond.t3code" => "T3 Code",
        "ms-playwright" => "Playwright",
        "XCode" => "Xcode",
        _ => return None,
    })
}

pub fn app(name: &str) -> String {
    let stem = name.strip_suffix(".app").unwrap_or(name);
    if let Some(rest) = stem.strip_prefix("Xcode-") {
        if rest
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
        {
            return "Xcode".to_string();
        }
    }
    alias(stem).unwrap_or(stem).to_string()
}

pub fn known_support(name: &str) -> bool {
    matches!(
        name,
        "Code"
            | "Slack"
            | "Claude"
            | "Claude-3p"
            | "Cursor"
            | "Chromium"
            | "Google"
            | "Microsoft Edge"
            | "Figma"
            | "Discord"
            | "Obsidian"
            | "Zed"
            | "Windsurf"
            | "Firefox"
            | "Vivaldi"
            | "BraveSoftware"
            | "Antigravity"
            | "Spotify"
            | "Notion"
            | "zoom.us"
            | "Docker Desktop"
            | "Arc"
            | "Xcode"
            | "Dropbox"
            | "Codex"
            | "ChatGPT"
            | "Signal"
            | "Telegram Desktop"
            | "Postman"
            | "Steam"
            | "JetBrains"
            | "Adobe"
            | "LM Studio"
            | "Ollama"
            | "GitHub Desktop"
            | "iTerm2"
            | "Unity"
            | "VLC"
            | "Linear"
            | "Tailscale"
            | "com.robotsandpencils.xcodes"
    )
}

pub fn regular_file(path: &str) -> bool {
    FileIdentity::from_path(path)
        .map(|i| i.is_regular)
        .unwrap_or(false)
}

pub fn is_repository(path: &str) -> bool {
    [".git", ".hg", ".svn"]
        .iter()
        .any(|name| FileIdentity::from_path(&format!("{path}/{name}")).is_some())
}

pub fn artifact(path: &str, name: &str) -> Option<(Kind, Option<Cleanup>)> {
    let category = artifact_candidate(path, name)?;
    if ![".git", ".hg", ".svn"].contains(&name) && is_repository(path) {
        return None;
    }
    Some(category)
}

fn artifact_candidate(path: &str, name: &str) -> Option<(Kind, Option<Cleanup>)> {
    let has = |marker: &str| regular_file(&format!("{}/{marker}", parent(path)));
    match name {
        "node_modules" => {
            let resolution = NodeDependencies::resolve(path, None);
            Some((resolution.kind, resolution.cleanup))
        }
        ".pnpm-store" | ".pnpm" => Some((Kind::PNPM, None)),
        ".yarn" => Some((Kind::YARN, None)),
        ".git" | ".hg" | ".svn" => Some((Kind::GIT, None)),
        ".venv" | "venv" | "__pycache__" | ".tox" | ".mypy_cache" | ".pytest_cache"
        | ".ruff_cache" => Some((Kind::PYTHON, None)),
        ".build" => Some((
            Kind::BUILDS,
            if has("Package.swift") {
                Some(Cleanup::Build)
            } else {
                None
            },
        )),
        ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".parcel-cache" | ".vite" => Some((
            Kind::BUILDS,
            if has("package.json") {
                Some(Cleanup::Build)
            } else {
                None
            },
        )),
        "target" => Some((
            Kind::BUILDS,
            if has("Cargo.toml") && has("target/CACHEDIR.TAG") {
                Some(Cleanup::Build)
            } else {
                None
            },
        )),
        "dist" | "build" | "out" | "DerivedData" | ".gradle" | ".dart_tool" | "coverage" => {
            Some((Kind::BUILDS, None))
        }
        "Pods" | "vendor" | "Carthage" => Some((Kind::PACKAGES, None)),
        ".cache" | "Cache" | "Caches" => Some((Kind::CACHES, None)),
        "logs" | "Logs" => Some((Kind::LOGS, None)),
        _ if name.ends_with(".app") => Some((Kind::APPLICATION, None)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Partition {
    Skip,
    Descend,
    Artifact(Kind, Option<Cleanup>),
    Large(Kind),
    File(Kind),
}

pub fn partition(
    path: &str,
    directory: bool,
    size: i64,
    executable: bool,
    project: bool,
    kinds: &mut FileKinds,
) -> Partition {
    if directory {
        let name = crate::local::leaf(path);
        if LocalStore::is_private_directory(path) || name == ".Trash" || name == ".Trashes" {
            return Partition::Skip;
        }
        if let Some((kind, action)) = artifact(path, &name) {
            return Partition::Artifact(kind, action);
        }
        return Partition::Descend;
    }
    let type_ = kinds.kind(path, executable, project);
    if size >= 100 * 1024 * 1024 {
        Partition::Large(type_)
    } else {
        Partition::File(type_)
    }
}

pub fn spotlight(file: &str) -> (Option<i64>, Option<i32>) {
    let usage = spotlight_usage(file);
    (usage.last_used, usage.use_count)
}

pub struct Catalog;

impl Catalog {
    pub fn tools() -> &'static [Tool] {
        tools()
    }
    pub fn cache_rule(name: &str) -> Option<(&'static str, Kind, Option<Cleanup>)> {
        cache_rule(name)
    }
    pub fn aliases(name: &str) -> Option<&'static str> {
        alias(name)
    }
    pub fn known_support(name: &str) -> bool {
        known_support(name)
    }
    pub fn app(name: &str) -> String {
        app(name)
    }
    pub fn is_repository(path: &str) -> bool {
        is_repository(path)
    }
    pub fn artifact(path: &str, name: &str) -> Option<(Kind, Option<Cleanup>)> {
        artifact(path, name)
    }
    pub fn partition(
        path: &str,
        directory: bool,
        size: i64,
        executable: bool,
        project: bool,
        kinds: &mut FileKinds,
    ) -> Partition {
        partition(path, directory, size, executable, project, kinds)
    }
    pub fn spotlight(file: &str) -> (Option<i64>, Option<i32>) {
        spotlight(file)
    }
    pub fn regular_file(path: &str) -> bool {
        regular_file(path)
    }
}
