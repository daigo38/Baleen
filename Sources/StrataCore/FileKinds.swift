import Foundation
import UniformTypeIdentifiers

/// Classify from directory metadata, without opening files or running the owner's tools.
/// One resolver per walk keeps Launch Services queries off the hot path.
final class FileKinds {
    private var known = [String: Kind]()
    private static let manifests = Set(ProjectContext.markers).union([
        "package-lock.json", "npm-shrinkwrap.json", "poetry.lock", "uv.lock", "Pipfile.lock",
        "Gemfile.lock", "Cargo.lock", "go.sum", "Package.resolved", "composer.lock", "pubspec.lock",
    ])
    private static let codeNames: Set<String> = [
        "dockerfile", "containerfile", "makefile", "gnumakefile", "rakefile", "jenkinsfile", "buildfile",
        "procfile", "podfile", "justfile", "vagrantfile", "brewfile", "cmakelists.txt", "gradlew",
    ]
    private static let documentNames: Set<String> = [
        "readme", "license", "licence", "notice", "changelog", "authors", "copying", "contributing", "news",
    ]
    private static let settingsNames: Set<String> = [
        ".env", ".editorconfig", ".gitignore", ".gitattributes", ".gitmodules", ".npmrc", ".nvmrc",
        ".yarnrc", ".dockerignore", ".eslintrc", ".prettierrc", ".zshrc", ".bashrc", ".tool-versions",
        ".swift-version", ".python-version", ".ruby-version", ".node-version",
    ]

    private static let metadataNames: Set<String> = [
        ".ds_store", ".localized", "icon\r", "desktop.ini", "thumbs.db", ".gitkeep", "cachedir.tag",
    ]
    private static let profileDatabases: Set<String> = [
        "cookies", "history", "web data", "login data", "favicons", "top sites", "shortcuts", "visited links",
        "network action predictor", "media history", "affiliation database",
    ]

    func kind(_ path: String, executable: Bool, project: Bool = false) -> Kind {
        let name = leaf(path)
        if project && Self.manifests.contains(name) { return .sources }
        let lower = name.lowercased()
        if Self.metadataNames.contains(lower) { return .metadata }
        if lower == "docker.raw" { return .virtual }
        if Self.documentNames.contains(lower) { return .documents }
        if Self.codeNames.contains(lower) { return .code }
        if Self.settingsNames.contains(lower) || lower.hasPrefix(".env.") { return .config }
        if lower.hasSuffix(".sqlite-wal") || lower.hasSuffix(".sqlite-shm") || lower.hasSuffix(".db-wal")
            || lower.hasSuffix(".db-shm")
        {
            return .database
        }
        let ext = (lower as NSString).pathExtension
        if ext.isEmpty {
            if executable { return .executables }
            return Self.contextual(path, lower) ?? (project ? .sources : .other)
        }
        if ext.first?.isNumber == true {
            if lower.contains(".so.") { return .libraries }
            if lower.contains(".log.") { return .logs }
        }
        let type: Kind
        if let previous = known[ext] {
            type = previous
        } else {
            type = Self.resolve(ext)
            if known.count < 4096 { known[ext] = type }
        }
        if type != .other { return type }
        return Self.contextual(path, lower) ?? (project ? .sources : Kind.format(ext) ?? .other)
    }

    /// Use enclosing structures only for names with no better format signal.
    /// Keep these decisions separate from the extension cache and cleanup eligibility.
    private static func contextual(_ path: String, _ name: String) -> Kind? {
        let directory = parent(path)
        let folder = leaf(directory)
        if folder == "_CodeSignature" && name == "coderesources" { return .metadata }
        if directory.contains(".app/Contents/") || directory.contains(".framework/")
            || directory.contains(".bundle/Contents/") || directory.contains(".appex/Contents/")
        {
            return .resources
        }
        if directory.contains("/site-packages/") || folder == "site-packages" || directory.contains("/dist-packages/")
            || folder == "dist-packages"
        {
            return .packages
        }
        if [
            "GPUCache", "ShaderCache", "GrShaderCache", "GraphiteDawnCache", "DawnCache", "Cache_Data",
            "DawnWebGPUCache", "DawnGraphiteCache", "DawnShaderCache",
        ].contains(folder),
            name == "index" || name.hasPrefix("data_") || name.hasPrefix("f_")
        {
            return .caches
        }
        if name == "log" || name == "log.old" || name == "lock" || name == "current" || name.hasPrefix("manifest-") {
            let database =
                folder == "leveldb" || folder.hasSuffix(".leveldb") || folder == "Session Storage"
                || (regularFile(directory + "/CURRENT") && regularFile(directory + "/LOCK"))
            if database { return name == "log" || name == "log.old" ? .logs : .database }
        }
        if folder == "Default" || folder.hasPrefix("Profile ") || folder == "Guest Profile" {
            if Self.profileDatabases.contains(name) && regularFile(directory + "/Preferences") { return .database }
            if ["preferences", "secure preferences", "network persistent state", "bookmarks"].contains(name),
                regularFile(directory + "/Preferences")
                    && (regularFile(directory + "/History") || regularFile(directory + "/Secure Preferences"))
            {
                return .config
            }
        }
        if folder == "Network" && name == "cookies" && regularFile(parent(directory) + "/Preferences") {
            return .database
        }
        if folder == "etc" && ["hosts", "protocols", "services", "networks"].contains(name) { return .config }
        return nil
    }

    private static func resolve(_ ext: String) -> Kind {
        switch ext {
        case "mp4", "mov", "m4v", "wav", "mp3", "m4a", "flac", "webm", "mkv", "png", "jpeg", "gif", "jpg", "heic",
            "webp",
            "psd", "tif", "tiff", "avi", "aac", "avif", "heif", "svg", "svgz", "ico", "icns", "dng", "cr2", "cr3",
            "nef", "arw",
            "raf", "orf", "bmp", "exr", "opus", "ogg", "m4b", "aiff", "aif", "midi", "mid", "mxf", "mts", "m2ts", "flv",
            "wmv",
            "m4s", "aep", "prproj", "blend", "obj", "fbx", "glb", "gltf", "usdz", "sketch", "fig", "ai", "indd":
            return .media
        case "zip", "7z", "rar", "tar", "gz", "xz", "dmg", "pkg", "zst", "bz2", "tgz", "ipsw", "tbz", "tbz2", "txz",
            "lz4", "lzma",
            "cab", "xip", "iso", "apk", "aab", "ipa", "whl", "gem", "jar", "war", "aar", "vsix", "crx", "deb", "rpm",
            "nupkg":
            return .archives
        case "bak", "backup", "bkp", "orig": return .backups
        case "safetensors", "onnx", "gguf", "ggml", "mlmodel", "mlmodelc", "pt", "ckpt", "pth", "tflite", "coreml":
            return .models
        case "pdf", "doc", "docx", "xlsx", "csv", "xls", "ppt", "pptx", "key", "pages", "numbers", "epub", "txt",
            "text",
            "rtf", "rtfd", "md", "mdx", "markdown", "rst", "adoc", "odt", "ods", "odp", "xlsm", "tex", "tsv", "eml",
            "mobi",
            "srt", "vtt", "ass", "org":
            return .documents
        case "log", "jsonl", "trace", "har", "ips", "crash", "dmp", "pcap", "pcapng", "etl", "profraw", "profdata":
            return .logs
        case "qcow2", "vmdk", "vdi", "vhd", "vhdx", "sparseimage", "hdd": return .virtual
        case "exe", "msi", "wasm", "appimage", "ex4", "ex5": return .executables
        case "dll", "dylib", "so", "bundle", "node", "pyd", "a", "lib", "rlib", "xcframework", "tbd", "ocx", "sys":
            return .libraries
        case "db", "db3", "sqlite", "sqlite3", "sqlitedb", "sqlite3-wal", "sqlite3-shm", "realm", "mdb", "accdb",
            "duckdb", "parquet", "arrow", "feather", "rdb", "dbf", "sst", "ldb", "db-shm", "db-wal", "db-journal",
            "sqlite-journal":
            return .database
        case "json", "geojson", "jsonc", "json5", "ndjson", "xml", "bson", "msgpack", "npy", "npz", "h5", "hdf5", "mat",
            "avro", "orc", "ics", "vcf":
            return .structured
        case "ini", "conf", "config", "cfg", "toml", "yml", "yaml", "plist", "xcconfig", "entitlements", "properties",
            "lock", "reg", "env", "editorconfig", "iml", "pbxproj", "xcsettings", "xcscheme", "strings", "stringsdict":
            return .config
        case "py", "pyi", "ipynb", "swift", "m", "mm", "c", "cpp", "cc", "cxx", "h", "hh", "hpp", "cs", "rs", "go",
            "java",
            "php", "rb", "js", "jsx", "cjs", "mjs", "ts", "tsx", "cts", "vue", "svelte", "astro", "html", "htm",
            "xhtml",
            "scss", "css", "less", "sass", "styl", "kt", "kts", "dart", "scala", "r", "jl", "lua", "pl", "sh", "zsh",
            "fish",
            "bash", "bat", "cmd", "ps1", "asm", "s", "ex", "exs", "erl", "zig", "clj", "fs", "vb", "mq4", "mq5", "mqh",
            "sql", "proto", "graphql", "gql", "gradle", "cmake", "applescript", "scpt", "metal", "glsl", "wgsl", "sol",
            "tf":
            return .code
        case "woff", "woff2", "ttf", "otf", "ttc", "eot", "dfont", "fon", "otc": return .fonts
        case "bin", "dat", "pkl", "pickle", "blob", "pak", "res", "pdb", "pyc", "class", "o", "bc", "dex", "nls",
            "msstyles", "resources", "icudtl", "mo", "car":
            return .binary
        default: break
        }
        guard ext.utf8.count <= 16, ext.first?.isLetter == true, ext.allSatisfy({ $0.isLetter || $0.isNumber }),
            let type = UTType(filenameExtension: ext), !type.isDynamic
        else { return .other }
        if type.conforms(to: .image) || type.conforms(to: .audiovisualContent) { return .media }
        if type.conforms(to: .font) { return .fonts }
        if type.conforms(to: .sourceCode) || type.conforms(to: .script) { return .code }
        if type.conforms(to: .propertyList) { return .config }
        if type.conforms(to: .json) || type.conforms(to: .xml) { return .structured }
        if type.conforms(to: .database) { return .database }
        if type.conforms(to: .text) || type.conforms(to: .spreadsheet) || type.conforms(to: .presentation)
            || type.conforms(to: .pdf)
        {
            return .documents
        }
        if type.conforms(to: .archive) || type.conforms(to: .diskImage) { return .archives }
        if type.conforms(to: .executable) { return .executables }
        return .other
    }
}
