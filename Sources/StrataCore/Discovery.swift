import Foundation

public struct LinkedProjects: Codable {
    public let id: String
    public let folder: String
    public let targets: [String]
}

public enum Discovery {
    // Only use a conventional source folder when a project is actually present.
    static let candidates = Set([
        "dev", "developer", "development", "projects", "code", "source", "src", "repos",
        "repositories", "github", "workspaces", "workspace", "git", "sites", "programming",
    ])
    public static func automatic(in directory: String = home) -> [String] {
        let fm = FileManager.default
        let names = (try? fm.contentsOfDirectory(atPath: directory)) ?? []
        return names.sorted().compactMap { name -> String? in
            let path = directory + "/" + name
            guard candidates.contains(name.lowercased()), FileIdentity(path)?.isDir == true, safePath(path)
            else { return nil }
            func containsProject(_ folder: String, levels: Int) -> Bool {
                if ProjectContext.detect(folder, within: path) != nil { return true }
                guard levels > 0, let children = try? fm.contentsOfDirectory(atPath: folder) else { return false }
                return children.sorted().contains { child in
                    let candidate = folder + "/" + child
                    return !child.hasPrefix(".") && child != "node_modules" && FileIdentity(candidate)?.isDir == true
                        && containsProject(candidate, levels: levels - 1)
                }
            }
            return containsProject(path, levels: 2) ? path : nil
        }
    }
    static func recommended(_ discovered: [String]) -> [String] {
        discovered.filter { !["workspaces", "workspace"].contains(leaf($0).lowercased()) }
    }
    /// Read link destinations only. Never enumerate or open a linked volume without opt-in.
    public static func linked(in folders: [String], selected: [String] = []) -> [LinkedProjects] {
        let fm = FileManager.default
        var targets = Set<String>()
        for folder in folders where safePath(folder) {
            for name in (try? fm.contentsOfDirectory(atPath: folder)) ?? [] {
                let link = folder + "/" + name
                guard FileIdentity(link)?.link == true,
                    let destination = try? fm.destinationOfSymbolicLink(atPath: link)
                else { continue }
                let full = destination.hasPrefix("/") ? destination : folder + "/" + destination
                var parts = [Substring]()
                for component in full.split(separator: "/") where component != "." {
                    if component == ".." { if !parts.isEmpty { parts.removeLast() } } else { parts.append(component) }
                }
                guard parts.first == "Volumes", parts.count > 2 else { continue }
                let path = "/" + parts.joined(separator: "/")
                guard !(folders + selected).contains(where: { subpath(path, in: $0) || subpath($0, in: path) }) else {
                    continue
                }
                targets.insert(path)
            }
        }
        return Dictionary(grouping: targets, by: parent).map { path, children in
            LinkedProjects(id: key(path), folder: path, targets: children.sorted())
        }.sorted { $0.folder < $1.folder }
    }
}

/// Learn names and bundle identifiers from the actual set of installed applications.
struct ApplicationIndex {
    struct App {
        let owner: String
        let source: Classification
        let path: String
    }
    private var names = [String: [App]]()
    private(set) var paths = [String: App]()
    private static let categories = [
        "developer-tools": "開発", "productivity": "仕事効率化", "utilities": "ユーティリティ",
        "business": "ビジネス", "education": "教育", "entertainment": "エンタメ",
        "graphics-design": "デザイン", "music": "音楽", "video": "映像", "photography": "写真",
        "social-networking": "SNS", "games": "ゲーム", "finance": "ファイナンス",
        "reference": "辞書・資料", "healthcare-fitness": "健康", "lifestyle": "ライフスタイル",
        "books": "ブック", "travel": "旅行", "medical": "メディカル", "news": "ニュース",
        "sports": "スポーツ", "weather": "天気",
    ]

    mutating func add(path: String, bundleID: String?, category: String? = nil) -> App {
        let file = leaf(path)
        let owner = Catalog.app(file)
        let actualID = bundleID?.isEmpty == false ? bundleID : nil
        var source = Classification.resource(
            .application, actualID ?? path, actualID.map { "アプリの識別子 " + $0 } ?? "アプリの保存場所")
        let prefix = "public.app-category."
        if let category, category.hasPrefix(prefix) {
            let label = String(category.dropFirst(prefix.count))
            source.category = Self.categories[label.hasSuffix("-games") ? "games" : label]
        }
        let app = App(owner: owner, source: source, path: path)
        paths[path] = app
        for name in Set([String(file.dropLast(4)), owner, actualID].compactMap { $0 }) {
            names[name.lowercased(), default: []].append(app)
        }
        return app
    }
    func find(_ name: String) -> App? {
        for query in [name, Catalog.app(name)] {
            guard let hits = names[query.lowercased()], let first = hits.first else { continue }
            guard hits.allSatisfy({ $0.source.id == first.source.id }) else { return nil }
            var value = first.source
            let exact = value.id == Classification.identity(.application, name)
            value.evidence = [exact ? "アプリの識別子と保存先が一致" : "インストール済みアプリの名前と保存先が一致"]
            if !exact { value.confidence = .medium }
            return App(owner: first.owner, source: value, path: first.path)
        }
        return nil
    }
}
