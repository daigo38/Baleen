use crate::catalog::regular_file;
use crate::classification::ProjectContext;
use crate::local::{leaf, parent};
use crate::storage::Kind;
use ahash::AHashMap;
use strata_platform::{uttype_kind, UtTypeKind};

fn manifests() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = ProjectContext::MARKERS.to_vec();
    for name in [
        "package-lock.json",
        "npm-shrinkwrap.json",
        "poetry.lock",
        "uv.lock",
        "Pipfile.lock",
        "Gemfile.lock",
        "Cargo.lock",
        "go.sum",
        "Package.resolved",
        "composer.lock",
        "pubspec.lock",
    ] {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

fn is_manifest(name: &str) -> bool {
    manifests().contains(&name)
}

fn code_name(name: &str) -> bool {
    matches!(
        name,
        "dockerfile"
            | "containerfile"
            | "makefile"
            | "gnumakefile"
            | "rakefile"
            | "jenkinsfile"
            | "buildfile"
            | "procfile"
            | "podfile"
            | "justfile"
            | "vagrantfile"
            | "brewfile"
            | "cmakelists.txt"
            | "gradlew"
    )
}

fn document_name(name: &str) -> bool {
    matches!(
        name,
        "readme"
            | "license"
            | "licence"
            | "notice"
            | "changelog"
            | "authors"
            | "copying"
            | "contributing"
            | "news"
    )
}

fn settings_name(name: &str) -> bool {
    matches!(
        name,
        ".env"
            | ".editorconfig"
            | ".gitignore"
            | ".gitattributes"
            | ".gitmodules"
            | ".npmrc"
            | ".nvmrc"
            | ".yarnrc"
            | ".dockerignore"
            | ".eslintrc"
            | ".prettierrc"
            | ".zshrc"
            | ".bashrc"
            | ".tool-versions"
            | ".swift-version"
            | ".python-version"
            | ".ruby-version"
            | ".node-version"
    )
}

fn metadata_name(name: &str) -> bool {
    matches!(
        name,
        ".ds_store" | ".localized" | "icon\r" | "desktop.ini" | "thumbs.db" | ".gitkeep" | "cachedir.tag"
    )
}

fn profile_database(name: &str) -> bool {
    matches!(
        name,
        "cookies"
            | "history"
            | "web data"
            | "login data"
            | "favicons"
            | "top sites"
            | "shortcuts"
            | "visited links"
            | "network action predictor"
            | "media history"
            | "affiliation database"
    )
}

fn path_extension(name: &str) -> &str {
    match name.rfind('.') {
        None => "",
        Some(0) => "",
        Some(i) if i + 1 >= name.len() => "",
        Some(i) => &name[i + 1..],
    }
}

/// Classify from directory metadata, without opening files or running the owner's tools.
/// One resolver per walk keeps Launch Services queries off the hot path.
#[derive(Default)]
pub struct FileKinds {
    known: AHashMap<String, Kind>,
}

impl FileKinds {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn kind(&mut self, path: &str, executable: bool, project: bool) -> Kind {
        let name = leaf(path);
        if project && is_manifest(&name) {
            return Kind::SOURCES;
        }
        let lower = name.to_lowercase();
        if metadata_name(&lower) {
            return Kind::METADATA;
        }
        if lower == "docker.raw" {
            return Kind::VIRTUAL;
        }
        if document_name(&lower) {
            return Kind::DOCUMENTS;
        }
        if code_name(&lower) {
            return Kind::CODE;
        }
        if settings_name(&lower) || lower.starts_with(".env.") {
            return Kind::CONFIG;
        }
        if lower.ends_with(".sqlite-wal")
            || lower.ends_with(".sqlite-shm")
            || lower.ends_with(".db-wal")
            || lower.ends_with(".db-shm")
        {
            return Kind::DATABASE;
        }
        let ext = path_extension(&lower).to_string();
        if ext.is_empty() {
            if executable {
                return Kind::EXECUTABLES;
            }
            return Self::contextual(path, &lower).unwrap_or_else(|| {
                if project {
                    Kind::SOURCES
                } else {
                    Kind::OTHER
                }
            });
        }
        if ext.as_bytes().first().map(|b| b.is_ascii_digit()).unwrap_or(false) {
            if lower.contains(".so.") {
                return Kind::LIBRARIES;
            }
            if lower.contains(".log.") {
                return Kind::LOGS;
            }
        }
        let type_ = if let Some(previous) = self.known.get(&ext) {
            previous.clone()
        } else {
            let resolved = resolve(&ext);
            if self.known.len() < 4096 {
                self.known.insert(ext.clone(), resolved.clone());
            }
            resolved
        };
        if type_ != Kind::OTHER {
            return type_;
        }
        Self::contextual(path, &lower).unwrap_or_else(|| {
            if project {
                Kind::SOURCES
            } else {
                Kind::format(&ext).unwrap_or(Kind::OTHER)
            }
        })
    }

    /// Use enclosing structures only for names with no better format signal.
    /// Keep these decisions separate from the extension cache and cleanup eligibility.
    fn contextual(path: &str, name: &str) -> Option<Kind> {
        let directory = parent(path);
        let folder = leaf(&directory);
        if folder == "_CodeSignature" && name == "coderesources" {
            return Some(Kind::METADATA);
        }
        if directory.contains(".app/Contents/")
            || directory.contains(".framework/")
            || directory.contains(".bundle/Contents/")
            || directory.contains(".appex/Contents/")
        {
            return Some(Kind::RESOURCES);
        }
        if directory.contains("/site-packages/")
            || folder == "site-packages"
            || directory.contains("/dist-packages/")
            || folder == "dist-packages"
        {
            return Some(Kind::PACKAGES);
        }
        if [
            "GPUCache",
            "ShaderCache",
            "GrShaderCache",
            "GraphiteDawnCache",
            "DawnCache",
            "Cache_Data",
            "DawnWebGPUCache",
            "DawnGraphiteCache",
            "DawnShaderCache",
        ]
        .contains(&folder.as_str())
            && (name == "index" || name.starts_with("data_") || name.starts_with("f_"))
        {
            return Some(Kind::CACHES);
        }
        if name == "log"
            || name == "log.old"
            || name == "lock"
            || name == "current"
            || name.starts_with("manifest-")
        {
            let database = folder == "leveldb"
                || folder.ends_with(".leveldb")
                || folder == "Session Storage"
                || (regular_file(&format!("{directory}/CURRENT"))
                    && regular_file(&format!("{directory}/LOCK")));
            if database {
                return Some(if name == "log" || name == "log.old" {
                    Kind::LOGS
                } else {
                    Kind::DATABASE
                });
            }
        }
        if folder == "Default" || folder.starts_with("Profile ") || folder == "Guest Profile" {
            if profile_database(name) && regular_file(&format!("{directory}/Preferences")) {
                return Some(Kind::DATABASE);
            }
            if ["preferences", "secure preferences", "network persistent state", "bookmarks"]
                .contains(&name)
                && regular_file(&format!("{directory}/Preferences"))
                && (regular_file(&format!("{directory}/History"))
                    || regular_file(&format!("{directory}/Secure Preferences")))
            {
                return Some(Kind::CONFIG);
            }
        }
        if folder == "Network"
            && name == "cookies"
            && regular_file(&format!("{}/Preferences", parent(&directory)))
        {
            return Some(Kind::DATABASE);
        }
        if folder == "etc"
            && ["hosts", "protocols", "services", "networks"].contains(&name)
        {
            return Some(Kind::CONFIG);
        }
        None
    }
}

fn resolve(ext: &str) -> Kind {
    // Static extension tables match FileKinds.swift. Categories are ordered by the
    // first matching rule in the Swift switch and the later UTType fallback.
    if matches!(
        ext,
        "mp4" | "mov" | "m4v" | "wav" | "mp3" | "m4a" | "flac" | "webm" | "mkv" | "png" | "jpeg"
            | "gif" | "jpg" | "heic" | "webp" | "psd" | "tif" | "tiff" | "avi" | "aac" | "avif"
            | "heif" | "svg" | "svgz" | "ico" | "icns" | "dng" | "cr2" | "cr3" | "nef" | "arw"
            | "raf" | "orf" | "bmp" | "exr" | "opus" | "ogg" | "m4b" | "aiff" | "aif" | "midi"
            | "mid" | "mxf" | "mts" | "m2ts" | "flv" | "wmv" | "m4s" | "aep" | "prproj" | "blend"
            | "obj" | "fbx" | "glb" | "gltf" | "usdz" | "sketch" | "fig" | "ai" | "indd"
    ) {
        return Kind::MEDIA;
    }
    if matches!(
        ext,
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "dmg" | "pkg" | "zst" | "bz2" | "tgz"
            | "ipsw" | "tbz" | "tbz2" | "txz" | "lz4" | "lzma" | "cab" | "xip" | "iso" | "apk"
            | "aab" | "ipa" | "whl" | "gem" | "jar" | "war" | "aar" | "vsix" | "crx" | "deb"
            | "rpm" | "nupkg"
    ) {
        return Kind::ARCHIVES;
    }
    if matches!(ext, "bak" | "backup" | "bkp" | "orig") {
        return Kind::BACKUPS;
    }
    if matches!(
        ext,
        "safetensors"
            | "onnx"
            | "gguf"
            | "ggml"
            | "mlmodel"
            | "mlmodelc"
            | "pt"
            | "ckpt"
            | "pth"
            | "tflite"
            | "coreml"
    ) {
        return Kind::MODELS;
    }
    if matches!(
        ext,
        "pdf" | "doc" | "docx" | "xlsx" | "csv" | "xls" | "ppt" | "pptx" | "key" | "pages"
            | "numbers" | "epub" | "txt" | "text" | "rtf" | "rtfd" | "md" | "mdx" | "markdown"
            | "rst" | "adoc" | "odt" | "ods" | "odp" | "xlsm" | "tex" | "tsv" | "eml" | "mobi"
            | "srt" | "vtt" | "ass" | "org"
    ) {
        return Kind::DOCUMENTS;
    }
    if matches!(
        ext,
        "log" | "jsonl" | "trace" | "har" | "ips" | "crash" | "dmp" | "pcap" | "pcapng"
            | "etl" | "profraw" | "profdata"
    ) {
        return Kind::LOGS;
    }
    if matches!(
        ext,
        "qcow2" | "vmdk" | "vdi" | "vhd" | "vhdx" | "sparseimage" | "hdd"
    ) {
        return Kind::VIRTUAL;
    }
    if matches!(
        ext,
        "exe" | "msi" | "wasm" | "appimage" | "ex4" | "ex5"
    ) {
        return Kind::EXECUTABLES;
    }
    if matches!(
        ext,
        "dll" | "dylib" | "so" | "bundle" | "node" | "pyd" | "a" | "lib" | "rlib"
            | "xcframework" | "tbd" | "ocx" | "sys"
    ) {
        return Kind::LIBRARIES;
    }
    if matches!(
        ext,
        "db" | "db3" | "sqlite" | "sqlite3" | "sqlitedb" | "sqlite3-wal" | "sqlite3-shm"
            | "realm" | "mdb" | "accdb" | "duckdb" | "parquet" | "arrow" | "feather" | "rdb"
            | "dbf" | "sst" | "ldb" | "db-shm" | "db-wal" | "db-journal" | "sqlite-journal"
    ) {
        return Kind::DATABASE;
    }
    if matches!(
        ext,
        "json" | "geojson" | "jsonc" | "json5" | "ndjson" | "xml" | "bson" | "msgpack" | "npy"
            | "npz" | "h5" | "hdf5" | "mat" | "avro" | "orc" | "ics" | "vcf"
    ) {
        return Kind::STRUCTURED;
    }
    if matches!(
        ext,
        "ini" | "conf" | "config" | "cfg" | "toml" | "yml" | "yaml" | "plist" | "xcconfig"
            | "entitlements" | "properties" | "lock" | "reg" | "env" | "editorconfig" | "iml"
            | "pbxproj" | "xcsettings" | "xcscheme" | "strings" | "stringsdict"
    ) {
        return Kind::CONFIG;
    }
    if matches!(
        ext,
        "py" | "pyi" | "ipynb" | "swift" | "m" | "mm" | "c" | "cpp" | "cc" | "cxx" | "h"
            | "hh" | "hpp" | "cs" | "rs" | "go" | "java" | "php" | "rb" | "js" | "jsx" | "cjs"
            | "mjs" | "ts" | "tsx" | "cts" | "vue" | "svelte" | "astro" | "html" | "htm"
            | "xhtml" | "scss" | "css" | "less" | "sass" | "styl" | "kt" | "kts" | "dart"
            | "scala" | "r" | "jl" | "lua" | "pl" | "sh" | "zsh" | "fish" | "bash" | "bat"
            | "cmd" | "ps1" | "asm" | "s" | "ex" | "exs" | "erl" | "zig" | "clj" | "fs" | "vb"
            | "mq4" | "mq5" | "mqh" | "sql" | "proto" | "graphql" | "gql" | "gradle" | "cmake"
            | "applescript" | "scpt" | "metal" | "glsl" | "wgsl" | "sol" | "tf"
    ) {
        return Kind::CODE;
    }
    if matches!(
        ext,
        "woff" | "woff2" | "ttf" | "otf" | "ttc" | "eot" | "dfont" | "fon" | "otc"
    ) {
        return Kind::FONTS;
    }
    if matches!(
        ext,
        "bin" | "dat" | "pkl" | "pickle" | "blob" | "pak" | "res" | "pdb" | "pyc" | "class"
            | "o" | "bc" | "dex" | "nls" | "msstyles" | "resources" | "icudtl" | "mo" | "car"
    ) {
        return Kind::BINARY;
    }
    let valid = ext.chars().count() <= 16
        && ext.chars().next().map(|c| c.is_alphabetic()).unwrap_or(false)
        && ext.chars().all(|c| c.is_alphanumeric());
    if !valid {
        return Kind::OTHER;
    }
    match uttype_kind(ext) {
        Some(UtTypeKind::Media) => Kind::MEDIA,
        Some(UtTypeKind::Font) => Kind::FONTS,
        Some(UtTypeKind::Code) => Kind::CODE,
        Some(UtTypeKind::Config) => Kind::CONFIG,
        Some(UtTypeKind::Structured) => Kind::STRUCTURED,
        Some(UtTypeKind::Database) => Kind::DATABASE,
        Some(UtTypeKind::Documents) => Kind::DOCUMENTS,
        Some(UtTypeKind::Archives) => Kind::ARCHIVES,
        Some(UtTypeKind::Executable) => Kind::EXECUTABLES,
        None => Kind::OTHER,
    }
}
