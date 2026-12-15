import Foundation

/// IDs bind a rule or process to its source even when another project has the same display name.
public struct Classification: Codable, Equatable {
    public enum Entity: String, Codable { case project, application, folder, tool, process, system }
    public enum Confidence: String, Codable {
        case high = "高"
        case medium = "中"
        case low = "低"
    }
    public var id: String
    public var entity: Entity
    public var category: String?
    public var workspaceID: String?
    public var workspace: String?
    public var manager: String?
    public var purpose: String
    public var volume: String?
    public var confidence: Confidence
    public var evidence: [String]
    public var regeneration: String?

    static func identity(_ entity: Entity, _ source: String) -> String {
        key(entity.rawValue + "\u{0}" + source)
    }
    static func resource(
        _ entity: Entity, _ source: String, _ reason: String,
        confidence: Confidence = .high
    ) -> Classification {
        Classification(
            id: identity(entity, source), entity: entity, purpose: "", confidence: confidence, evidence: [reason])
    }
    func forStorage(_ b: Bucket, volume: String?, cleanup: Cleanup?) -> Classification {
        var value = self
        value.volume = volume
        let name = leaf(b.path)
        value.purpose = b.kind.rawValue
        switch b.kind {
        case .pnpm, .bun, .yarn, .npm, .node:
            value.manager = b.kind == .node ? nil : b.kind.rawValue
            if name == "node_modules" {
                value.purpose = "依存パッケージ"
                if let signal = b.dependencies {
                    value.evidence.append(signal.reason)
                    if signal.confidence != .high { value.confidence = signal.confidence }
                }
            } else if b.cleanup == .cache {
                value.purpose = "キャッシュ"
            } else {
                value.purpose = name == ".pnpm" ? "依存パッケージ" : "共有ストア"
            }
        case .python:
            value.purpose = [".venv", "venv", ".tox"].contains(name) ? "仮想環境" : "キャッシュ"
            if b.context == nil && ["uv", "pip"].contains(b.owner) { value.manager = b.owner }
            if name == "uv" && b.cleanup == nil && b.context == nil { value.purpose = "開発ツール" }
        case .packages:
            value.purpose = "依存パッケージ"
            if let known = ["Pods": "CocoaPods", "Carthage": "Carthage"][name] {
                value.manager = known
            } else if b.context == nil && ["Homebrew", "Cargo", "Maven", "Dart", "CocoaPods"].contains(b.owner) {
                value.manager = b.owner
                value.purpose = "共有ストア"
            }
        case .sources: value.purpose = "ソース・設定"
        case .builds:
            value.purpose = "ビルド成果物"
            if cleanup == nil && value.confidence == .high {
                value.confidence = .medium
                value.evidence.append("出力先のフォルダ名で推定")
            }
        case .logs:
            value.evidence.append(b.partial ? "ログの名前・拡張子と保存場所で集計" : "ログの保存場所で分類")
        case .executables:
            value.evidence.append("実行形式の拡張子、または拡張子なしで実行権限のあるファイル")
        case .archives, .documents, .media, .models, .virtual, .libraries, .config, .database,
            .structured, .code, .binary, .fonts, .backups:
            if b.partial || b.identity?.isDir == false { value.evidence.append("ファイル名・拡張子・保存場所と macOS の形式情報で分類") }
        case .metadata, .resources:
            value.evidence.append("ファイル名と保存場所で分類")
        case .other:
            value.evidence.append("ファイル名と形式から用途を特定できません")
        default:
            if b.kind.isFormat {
                value.purpose = "用途未判定"
                value.evidence.append("拡張子で集計。内容や用途は未確認です")
            }
        }
        switch cleanup {
        case .build, .derived: value.regeneration = "再ビルド"
        case .dependencies: value.regeneration = "再インストール"
        case .cache: value.regeneration = "再取得・再作成"
        case nil: value.regeneration = "未確認"
        }
        return value
    }
}

/// Names are presentation only. Add the shortest distinguishing parent only for collisions.
struct Labels {
    struct Source {
        let id: String
        let name: String
        let path: String
        let entity: Classification.Entity
    }
    static func make(_ inputs: [Source]) -> [String: String] {
        let unique = Dictionary(inputs.map { ($0.id, $0) }, uniquingKeysWith: { a, b in a.path < b.path ? a : b })
        let groups = Dictionary(grouping: unique.values, by: \.name)
        var labels = [String: String]()
        var used = Set(groups.keys)
        for name in groups.keys.sorted() {
            let sources = groups[name]!.sorted { $0.id < $1.id }
            if sources.count == 1 {
                labels[sources[0].id] = name
                continue
            }
            let apps = sources.filter { $0.entity == .application }
            let paths = sources.map { parent($0.path).split(separator: "/") }
            for (index, entry) in sources.enumerated() {
                if entry.entity == .application && apps.count == 1 {
                    labels[entry.id] = name
                    continue
                }
                let peers = sources.indices.filter { $0 != index && sources[$0].entity == entry.entity }
                var suffix = ""
                if peers.isEmpty {
                    switch entry.entity {
                    case .project: suffix = "プロジェクト"
                    case .folder: suffix = "フォルダ"
                    case .tool: suffix = "ツール"
                    default: suffix = "プロセス"
                    }
                } else {
                    for n in 1...3 {
                        let part = paths[index].suffix(n)
                        if !part.isEmpty && !peers.contains(where: { paths[$0].suffix(n).elementsEqual(part) }) {
                            suffix = part.joined(separator: " › ")
                            break
                        }
                    }
                }
                var label = name + " · " + (suffix.isEmpty ? String(entry.id.prefix(6)) : suffix)
                if used.contains(label) { label += " · " + String(entry.id.prefix(6)) }
                while used.contains(label) { label += "·" }
                used.insert(label)
                labels[entry.id] = label
            }
        }
        return labels
    }
}

/// A project can be nested inside a workspace without sharing its package manager or cleanup permissions.
struct ProjectContext {
    let path: String
    let workspace: String
    let root: String
    let marker: String
    let node: NodeDependencies?
    private let manifests: Set<String>
    private static let pythonLocks = ["uv.lock": "uv", "poetry.lock": "Poetry", "Pipfile.lock": "Pipenv"]
    private static let gradle = ["build.gradle": "Gradle", "build.gradle.kts": "Gradle"]
    private static let byArtifact = [
        "vendor": ["composer.json": "Composer", "go.mod": "Go", "Gemfile": "Bundler"],
        ".build": ["Package.swift": "SwiftPM"], "target": ["pom.xml": "Maven", "Cargo.toml": "Cargo"],
        "build": gradle, ".gradle": gradle, ".dart_tool": ["pubspec.yaml": "Dart"],
    ]
    private static let managerFiles = Set(pythonLocks.keys).union(byArtifact.values.flatMap { $0.keys }).union([
        "requirements.txt"
    ])

    // A repository may use multiple languages. Attribute an artifact only to its own ecosystem.
    func manager(for name: String) -> (tool: String, file: String)? {
        let options: [String: String]
        if name == ".venv" || name == "venv" {
            options = manifests.isDisjoint(with: Self.pythonLocks.keys) ? ["requirements.txt": "pip"] : Self.pythonLocks
        } else {
            guard let known = Self.byArtifact[name] else { return nil }
            options = known
        }
        let hits = options.filter { manifests.contains($0.key) }
        guard Set(hits.values).count == 1, let file = hits.keys.sorted().first, let tool = hits[file] else {
            return nil
        }
        return (tool, file)
    }

    var attribution: Classification {
        var value = Classification.resource(.project, path, "プロジェクト直下の " + marker)
        value.category = category
        value.workspace = leaf(workspace)
        value.workspaceID = Classification.identity(.folder, workspace)
        return value
    }

    private var category: String? {
        switch marker {
        case "pnpm-workspace.yaml", "package.json", "bun.lock", "bun.lockb", "pnpm-lock.yaml",
            "package-lock.json", "yarn.lock", "deno.json", "deno.jsonc":
            return "JavaScript 系"
        case "pyproject.toml", "Pipfile", "requirements.txt", "setup.py": return "Python"
        case "Package.swift": return "Swift"
        case "Cargo.toml": return "Rust"
        case "go.mod", "go.work": return "Go"
        case "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts": return "Gradle"
        case "pom.xml": return "Maven"
        case "Gemfile": return "Ruby"
        case "pubspec.yaml": return "Dart"
        case "composer.json": return "PHP"
        case "mix.exs": return "Elixir"
        case "CMakeLists.txt": return "CMake"
        default:
            if marker.hasSuffix(".xcodeproj") { return "Xcode" }
            if marker.hasSuffix(".csproj") || marker.hasSuffix(".sln") { return ".NET" }
            return nil
        }
    }

    static let markers = [
        "pnpm-workspace.yaml", "package.json", "Package.swift", "pyproject.toml", "Cargo.toml", "go.mod",
        "go.work", "pom.xml", "build.gradle", "build.gradle.kts", "settings.gradle", "settings.gradle.kts",
        "Gemfile", "composer.json", "pubspec.yaml", "mix.exs", "CMakeLists.txt", "Pipfile", "setup.py",
        "requirements.txt", "deno.json", "deno.jsonc", "bun.lock", "bun.lockb", "pnpm-lock.yaml",
        "package-lock.json", "yarn.lock", ".git", ".hg", ".svn",
    ]

    static func detect(_ path: String, within root: String, parentProject: ProjectContext? = nil) -> ProjectContext? {
        // Only directory entries are inspected. Do not read manifests or run a project's tooling.
        guard subpath(path, in: root), let children = try? FileManager.default.contentsOfDirectory(atPath: path) else {
            return nil
        }
        let names = Set(children)
        guard
            let marker = markers.first(where: {
                names.contains($0)
                    && ([".git", ".hg", ".svn"].contains($0)
                        ? FileIdentity(path + "/" + $0)?.link == false : regularFile(path + "/" + $0))
            })
                ?? children.first(where: {
                    ($0.hasSuffix(".xcodeproj") || $0.hasSuffix(".csproj") || $0.hasSuffix(".sln"))
                        && FileIdentity(path + "/" + $0)?.link == false
                })
        else { return nil }
        let declared = ["pnpm-workspace.yaml", "go.work"].contains {
            names.contains($0) && regularFile(path + "/" + $0)
        }
        let independent = declared || !names.isDisjoint(with: [".git", ".hg", ".svn"])
        let ancestor = independent ? nil : parentProject
        let workspace = ancestor?.root ?? (declared ? path : parent(path))
        let local = NodeDependencies.signal(at: path, entries: names)
        let node = local ?? ancestor?.node?.inherited()
        let manifests = Set(Self.managerFiles.intersection(names).filter { regularFile(path + "/" + $0) })
        return ProjectContext(
            path: path, workspace: workspace, root: ancestor?.root ?? path, marker: marker,
            node: node, manifests: manifests)
    }
}

struct NodeDependencies {
    let kind: Kind
    let reason: String
    let confidence: Classification.Confidence
    var cleanup: Cleanup?

    static let locks: [(Kind, [String])] = [
        (.pnpm, ["pnpm-lock.yaml"]), (.bun, ["bun.lock", "bun.lockb"]),
        (.yarn, ["yarn.lock"]), (.npm, ["package-lock.json", "npm-shrinkwrap.json"]),
    ]
    private static let conflict = NodeDependencies(kind: .node, reason: "複数の管理ツールの印があり、判定を保留", confidence: .low)
    func inherited() -> Self {
        guard kind != .node else { return self }
        return Self(kind: kind, reason: confidence == .medium ? reason : "上位プロジェクトの " + reason, confidence: .medium)
    }
    static func signal(at path: String, entries: Set<String>? = nil) -> Self? {
        func exists(_ name: String) -> Bool {
            if let entries, !entries.contains(name) { return false }
            return regularFile(path + "/" + name)
        }
        let hits = locks.compactMap { (kind, names) -> (Kind, String)? in
            names.first(where: exists).map { (kind, $0) }
        }
        if hits.count > 1 { return conflict }
        if let hit = hits.first {
            if hit.0 != .pnpm && exists("pnpm-workspace.yaml") { return conflict }
            return Self(
                kind: hit.0, reason: hit.1, confidence: .high, cleanup: exists("package.json") ? .dependencies : nil)
        }
        if exists("pnpm-workspace.yaml") {
            return Self(kind: .pnpm, reason: "pnpm-workspace.yaml", confidence: .high)
        }
        return nil
    }
    static func resolve(_ path: String, in context: ProjectContext? = nil) -> Self {
        let here = parent(path)
        let local = signal(at: here)
        if let marker = [".pnpm", ".modules.yaml"].first(where: { FileIdentity(path + "/" + $0)?.link == false }) {
            let mismatch = local != nil && local?.kind != .pnpm
            return Self(
                kind: .pnpm, reason: "node_modules/" + marker + (mismatch ? " とロックファイルが不一致" : ""),
                confidence: mismatch ? .medium : .high, cleanup: mismatch ? nil : local?.cleanup)
        }
        if let local { return local }
        if let ctx = context, let signal = ctx.node {
            return here == ctx.path ? signal : signal.inherited()
        }
        return Self(kind: .node, reason: "管理ツールを特定できる印がありません", confidence: .low)
    }
}
