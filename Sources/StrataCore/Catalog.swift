import CoreServices
import Foundation

// The same kind is used for each project's installed dependencies and the corresponding shared store.
enum Catalog {
    static let tools: [(String, String, Kind, Cleanup?)] = [
        ("Library/pnpm/store", "pnpm ストア", .pnpm, nil),
        ("Library/pnpm/global", "pnpm ストア", .pnpm, nil),
        ("Library/pnpm/package-manager-store", "pnpm ストア", .pnpm, nil),
        (".local/share/pnpm/store", "pnpm ストア", .pnpm, nil),
        (".local/share/pnpm/global", "pnpm ストア", .pnpm, nil),
        (".pnpm-store", "pnpm ストア", .pnpm, nil),
        (".npm/_cacache", "npm ストア", .npm, .cache),
        (".npm/_npx", "npm ストア", .npm, .cache),
        (".npm/_logs", "npm ストア", .logs, nil),
        (".bun/install/cache", "Bun", .bun, .cache),
        (".yarn/berry/cache", "Yarn", .yarn, .cache),
        (".gradle/caches", "Gradle", .caches, nil),
        (".cargo/registry", "Cargo", .packages, nil),
        (".cargo/git", "Cargo", .git, nil),
        (".rustup/toolchains", "Rust", .tools, nil),
        (".cocoapods/repos", "CocoaPods", .packages, nil),
        (".local/share/mise/installs", "mise", .tools, nil),
        (".local/share/containers", "Podman", .virtual, nil),
        (".local/share/uv", "uv", .python, nil),
        (".pub-cache", "Dart", .packages, nil),
        (".m2/repository", "Maven", .packages, nil),
        (".vscode/extensions", "Visual Studio Code", .packages, nil),
        (".cursor/extensions", "Cursor", .packages, nil),
        (".terminal-logs", "ターミナル", .logs, nil),
        (".ollama/models", "Ollama", .models, nil),
    ]

    static let cacheRules: [String: (String, Kind, Cleanup?)] = [
        "pnpm": ("pnpm ストア", .pnpm, .cache),
        "bun": ("Bun", .bun, .cache),
        "Yarn": ("Yarn", .yarn, .cache),
        "pip": ("pip", .python, .cache),
        "uv": ("uv", .python, .cache),
        "com.apple.dt.Xcode": ("Xcode", .caches, nil),
        "ms-playwright": ("Playwright", .caches, nil),
        "ms-playwright-go": ("Playwright", .caches, nil),
        "org.swift.swiftpm": ("Swift", .packages, nil),
        "huggingface": ("Hugging Face", .models, nil),
        "whisper": ("Whisper", .models, nil),
    ]

    static let aliases = [
        "Code": "Visual Studio Code", "com.google.Chrome": "Google Chrome",
        "com.microsoft.VSCode": "Visual Studio Code",
        "com.openai.chat": "ChatGPT", "com.openai.codex": "Codex", "com.openai.atlas": "ChatGPT Atlas",
        "com.apple.dt.Xcode": "Xcode", "obsidian": "Obsidian", "md.obsidian": "Obsidian",
        "com.tinyspeck.slackmacgap": "Slack", "com.anthropic.claudefordesktop": "Claude",
        "t3code-v2": "T3 Code", "T3 Code (Beta)": "T3 Code", "krunkit": "Podman", "node": "Node.js",
        "com.apple.CoreSimulator": "Simulator", "com.apple.iphonesimulator": "Simulator",
        "com.google.antigravity": "Antigravity", "dev.todepond.t3code": "T3 Code",
        "ms-playwright": "Playwright", "XCode": "Xcode",
    ]

    static func app(_ name: String) -> String {
        let stem = name.hasSuffix(".app") ? String(name.dropLast(4)) : name
        if stem.hasPrefix("Xcode-"), stem.dropFirst(6).first?.isNumber == true { return "Xcode" }
        return aliases[stem] ?? stem
    }

    static let knownSupport: Set<String> = [
        "Code", "Slack", "Claude", "Claude-3p", "Cursor", "Chromium", "Google", "Microsoft Edge",
        "Figma", "Discord", "Obsidian", "Zed", "Windsurf", "Firefox", "Vivaldi", "BraveSoftware", "Antigravity",
        "Spotify", "Notion", "zoom.us", "Docker Desktop", "Arc", "Xcode", "Dropbox", "Codex", "ChatGPT",
        "Signal", "Telegram Desktop", "Postman", "Steam", "JetBrains", "Adobe", "LM Studio", "Ollama",
        "GitHub Desktop", "iTerm2", "Unity", "VLC", "Linear", "Tailscale", "com.robotsandpencils.xcodes",
    ]

    static func isRepository(_ path: String) -> Bool {
        [".git", ".hg", ".svn"].contains { FileIdentity(path + "/" + $0) != nil }
    }

    static func artifact(_ path: String, name: String) -> (Kind, Cleanup?)? {
        guard let category = artifactCandidate(path, name: name),
            [".git", ".hg", ".svn"].contains(name) || !isRepository(path)
        else { return nil }
        return category
    }

    private static func artifactCandidate(_ path: String, name: String) -> (Kind, Cleanup?)? {
        func has(_ marker: String) -> Bool { regularFile(parent(path) + "/" + marker) }
        switch name {
        case "node_modules":
            let resolution = NodeDependencies.resolve(path)
            return (resolution.kind, resolution.cleanup)
        case ".pnpm-store", ".pnpm": return (.pnpm, nil)
        case ".yarn": return (.yarn, nil)
        case ".git", ".hg", ".svn": return (.git, nil)
        case ".venv", "venv", "__pycache__", ".tox", ".mypy_cache", ".pytest_cache", ".ruff_cache":
            return (.python, nil)
        case ".build": return (.builds, has("Package.swift") ? .build : nil)
        case ".next", ".nuxt", ".svelte-kit", ".turbo", ".parcel-cache", ".vite":
            return (.builds, has("package.json") ? .build : nil)
        case "target": return (.builds, has("Cargo.toml") && has("target/CACHEDIR.TAG") ? .build : nil)
        case "dist", "build", "out", "DerivedData", ".gradle", ".dart_tool", "coverage": return (.builds, nil)
        case "Pods", "vendor", "Carthage": return (.packages, nil)
        case ".cache", "Cache", "Caches": return (.caches, nil)
        case "logs", "Logs": return (.logs, nil)
        default: return name.hasSuffix(".app") ? (.application, nil) : nil
        }
    }

    enum Partition {
        case skip, descend
        case artifact(Kind, Cleanup?)
        case large(Kind)
        case file(Kind)
    }

    // Scanner and drill-down must agree on whether a child belongs to an aggregate or its own row.
    static func partition(
        _ path: String, directory: Bool, size: Int64, executable: Bool, project: Bool, kinds: FileKinds
    ) -> Partition {
        if directory {
            let name = leaf(path)
            if LocalStore.isPrivateDirectory(path) || name == ".Trash"
                || name == ".Trashes"
            {
                return .skip
            }
            if let (kind, action) = artifact(path, name: name) { return .artifact(kind, action) }
            return .descend
        }
        let type = kinds.kind(path, executable: executable, project: project)
        return size >= 100 * 1024 * 1024 ? .large(type) : .file(type)
    }

    static func spotlight(_ file: String) -> (Int64?, Int?) {
        guard let item = MDItemCreate(kCFAllocatorDefault, file as CFString) else { return (nil, nil) }
        let used = MDItemCopyAttribute(item, kMDItemLastUsedDate) as? Date
        let count = MDItemCopyAttribute(item, "kMDItemUseCount" as CFString) as? NSNumber
        return (used.map { Int64($0.timeIntervalSince1970) }, count?.intValue)
    }
}
