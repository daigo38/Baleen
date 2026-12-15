import Foundation

/// Built once per completed scan. Sampling processes never walks directories or reads project files.
public struct RuntimeIndex {
    struct Match {
        let owner: String
        var source: Classification
        let protected: Bool
    }
    private var projects = [String: Match]()
    private var bundles = [String: Match]()
    private var names = [String: String]()
    private var managers = [String: Set<String>]()

    public init(scan: ScanResult? = nil) {
        for item in scan?.items ?? [] {
            guard var origin = item.classification else { continue }
            names[item.owner] = origin.id
            if origin.entity == .project {
                if let manager = origin.manager { managers[item.folder, default: []].insert(manager) }
                if projects[item.folder] == nil || item.kind == .sources {
                    origin.evidence = Array(origin.evidence.prefix(1))
                    origin.confidence = .high
                    origin.manager = nil
                    origin.regeneration = nil
                    projects[item.folder] = Match(
                        owner: item.owner, source: origin,
                        protected: LocalStore.protects(item.folder))
                }
            } else if origin.entity == .application && item.kind == .application && item.path.hasSuffix(".app") {
                origin.regeneration = nil
                bundles[item.path] = Match(owner: item.owner, source: origin, protected: false)
            }
        }
        for (path, tools) in managers where tools.count == 1 { projects[path]?.source.manager = tools.first }
    }

    func project(at workingDirectory: String, executable: String? = nil) -> Match? {
        guard !projects.isEmpty && workingDirectory.hasPrefix("/") else { return nil }
        var path = workingDirectory[...]
        while !path.isEmpty {
            let folder = String(path)
            if var match = projects[folder] {
                if let executable, let choices = managers[folder] {
                    let compatible: Set<String>
                    switch executable {
                    case "node", "bun", "deno", "esbuild", "tsx": compatible = ["pnpm", "npm", "Bun", "Yarn"]
                    case "swift", "swift-frontend": compatible = ["SwiftPM"]
                    case "rustc", "cargo": compatible = ["Cargo"]
                    case "java": compatible = ["Maven", "Gradle"]
                    case "ruby": compatible = ["Bundler", "CocoaPods"]
                    case "go": compatible = ["Go"]
                    case "uv", "Python": compatible = ["uv", "Poetry", "Pipenv", "pip"]
                    default: compatible = executable.hasPrefix("python") ? ["uv", "Poetry", "Pipenv", "pip"] : []
                    }
                    let hits = choices.intersection(compatible)
                    if !compatible.isEmpty { match.source.manager = hits.count == 1 ? hits.first : nil }
                }
                if let tool = match.source.manager {
                    match.source.evidence.append("プロジェクト内の依存データ・生成物から " + tool + " と推定")
                }
                return match
            }
            guard let slash = path.lastIndex(of: "/") else { break }
            path = path[..<slash]
        }
        return nil
    }
    func application(at bundle: String) -> Match? { bundles[bundle] }
    func unique(_ name: String, for source: Classification) -> String {
        guard let known = names[name], known != source.id else { return name }
        return name + " · " + (source.entity == .application ? "アプリ" : "プロセス")
    }

    /// An inferred relationship is evidence for display only. It cannot authorize changing priority.
    static func inheritParents(_ rows: inout [RuntimeRow], userPIDs: Set<Int32>) {
        let entries = Dictionary(rows.map { ($0.pid, $0) }, uniquingKeysWith: { _, b in b })
        for i in rows.indices {
            let row = rows[i]
            guard row.classification?.entity == .process, userPIDs.contains(row.pid) else { continue }
            var seen = Set<Int32>([row.pid])
            var current = row
            while let parent = entries[current.parent], parent.start <= current.start,
                seen.insert(parent.pid).inserted, userPIDs.contains(parent.pid),
                var origin = parent.classification
            {
                if origin.entity == .project || origin.entity == .application {
                    // Terminal shells launch many unrelated commands. Avoid charging these to the host app.
                    if origin.entity == .application
                        && (current.pid != row.pid || SystemProbe.isRuntime(row.name)
                            || ["sh", "zsh", "bash", "fish", "login", "tmux", "screen"].contains(row.name))
                    {
                        break
                    }
                    origin.confidence = .medium
                    origin.evidence = ["親プロセスの所属から推定（PID \(parent.pid)）"]
                    origin.purpose = row.role
                    rows[i].owner = parent.owner
                    rows[i].projectName = parent.projectName
                    rows[i].classification = origin
                    rows[i].adjustable = false
                    break
                }
                if origin.entity != .process
                    || ["sh", "zsh", "bash", "fish", "login", "tmux", "screen"].contains(parent.name)
                {
                    break
                }
                current = parent
            }
        }
    }
}
