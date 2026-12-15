import Foundation
import Metrics

public final class StorageScanner {
    private let scan: OpaquePointer?
    private let userHome: String
    private let includeSystem: Bool
    private var buckets: [Bucket] = []
    private let kinds = FileKinds()
    private var partitions: [String: Int32] = [:]
    private var volumes: [Int32: Volume] = [:]
    private var roots: [String] = []
    private var unavailable: [String] = []
    private var apps = ApplicationIndex()
    private var discovered = [String]()
    private var automatic = [String]()
    private var jobs: [Job] = []
    private var seenPaths = Set<String>()
    private let fm = FileManager.default
    private var skipped: UInt64 = 0
    private var symlinks: UInt64 = 0

    private struct Job {
        var path: String
        var owner: String
        var kind: Kind
        var folder: String
        var name: String
        var clean: Cleanup?
        var explore: Bool
        var id: FileIdentity
        var source: Classification
        var context: ProjectContext?
    }
    public convenience init(now: Int64 = epoch) {
        self.init(userHome: home, includeSystem: true, now: now)
    }
    init(userHome: String, includeSystem: Bool, now: Int64 = epoch) {
        self.userHome = physicalDirectory(userHome) ?? userHome
        self.includeSystem = includeSystem
        scan = st_new(now)
    }
    deinit { st_free(scan) }
    public func cancel() { st_cancel(scan) }
    public var cancelled: Bool { st_stopped(scan) }

    private func children(_ path: String) -> [String] {
        do {
            return try fm.contentsOfDirectory(atPath: path).filter { $0 != ".DS_Store" && $0 != ".localized" }
                .sorted()
        } catch {
            unavailable.append(path)
            skipped += 1
            return []
        }
    }

    private func enqueue(
        _ path: String, _ owner: String, _ kind: Kind, folder: String? = nil,
        name: String? = nil, clean: Cleanup? = nil, explore: Bool = false,
        source: Classification? = nil, context: ProjectContext? = nil
    ) {
        guard !cancelled, let id = FileIdentity(path) else { return }
        guard !id.link else {
            symlinks += 1
            return
        }
        guard seenPaths.insert(path).inserted else { return }
        guard !LocalStore.isPrivateDirectory(path) else { return }
        let label = name ?? leaf(path)
        let identified =
            context?.attribution ?? source ?? apps.find(owner)?.source
            ?? .resource(.tool, owner, "ツールの標準保存先", confidence: .medium)
        jobs.append(
            Job(
                path: path, owner: owner, kind: kind, folder: folder ?? parent(path), name: label,
                clean: clean, explore: explore && id.isDir, id: id, source: identified, context: context))
    }

    private func root(_ path: String, required: Bool = false) -> Bool {
        guard let id = FileIdentity(path), id.isDir, !id.link, safePath(path) else {
            if FileIdentity(path)?.link == true { symlinks += 1 }
            if required { unavailable.append(path) }
            return false
        }
        if volumes[id.device] == nil { volumes[id.device] = Volume(path: path) }
        roots.append(path)
        return true
    }

    private func applications(_ dir: String) {
        guard root(dir) else { return }
        func register(_ path: String, depth: Int) {
            let name = leaf(path)
            guard let info = FileIdentity(path), !info.link else { return }
            if name.hasSuffix(".app") && info.isDir {
                let bundle = Bundle(path: path)
                let app = apps.add(
                    path: path, bundleID: bundle?.bundleIdentifier,
                    category: bundle?.object(forInfoDictionaryKey: "LSApplicationCategoryType") as? String)
                enqueue(path, app.owner, .application, source: app.source)
            } else if info.isDir && depth < 2 && !name.hasPrefix(".") {
                for nested in children(path) { register(path + "/" + nested, depth: depth + 1) }
            } else {
                enqueue(
                    path, Catalog.app(name), .application,
                    source: .resource(.folder, path, "アプリケーションフォルダ内の項目", confidence: .low))
            }
        }
        for name in children(dir) { register(dir + "/" + name, depth: 0) }
    }

    private func developer(_ base: String) {
        guard root(base) else { return }
        for name in children(base) {
            let path = base + "/" + name
            if name == "Xcode" || name == "CoreSimulator" {
                guard FileIdentity(path)?.isDir == true else { continue }
                for sub in children(path) {
                    let folder = path + "/" + sub
                    if sub == "Volumes" || sub == "Cryptex" { continue }
                    if sub == "Devices" || sub == "DerivedData" {
                        guard FileIdentity(folder)?.isDir == true else { continue }
                        for item in children(folder) {
                            let target = folder + "/" + item
                            if sub == "Devices" {
                                enqueue(target, "Simulator", .simulators, name: "端末 " + String(item.prefix(8)))
                            } else {
                                let label = item.split(separator: "-").dropLast().joined(separator: "-")
                                let derived = item.range(of: #"-[a-z]{24,32}$"#, options: .regularExpression) != nil
                                enqueue(
                                    target, "Xcode", .builds, name: label.isEmpty ? item : label,
                                    clean: derived ? .derived : nil)
                            }
                        }
                    } else {
                        let kind: Kind =
                            ["Caches", "DocumentationCache"].contains(sub)
                            ? .caches : sub == "Archives" ? .archives : name == "Xcode" ? .tools : .simulators
                        enqueue(folder, name == "Xcode" ? "Xcode" : "Simulator", kind)
                    }
                }
            } else {
                enqueue(path, name == "CommandLineTools" ? "Xcode" : name, .tools)
            }
        }
    }

    private func library(_ base: String, kind: Kind) {
        guard root(base) else { return }
        for name in children(base) {
            if name.hasPrefix(".") || name == "Strata" { continue }
            let path = base + "/" + name
            let match = apps.find(name)
            let owner = match?.owner ?? Catalog.app(name)
            let origin =
                match?.source
                ?? (Catalog.aliases[name] != nil || Catalog.knownSupport.contains(name)
                    ? Classification.resource(.tool, owner, "既知の保存先名で判定", confidence: .medium)
                    : Classification.resource(.folder, path, "保存先名のみ。アプリとの対応は未確認", confidence: .low))
            if name == "Google" && FileIdentity(path)?.isDir == true {
                for part in children(path) {
                    if part == "DriveFS" || part.hasPrefix("Google Drive") { continue }
                    let app = part.hasPrefix("Chrome") ? "Google Chrome" : "Google"
                    enqueue(path + "/" + part, app, kind)
                }
            } else if kind == .support {
                // Avoid privacy-protected databases and cloud providers. Additional folders are opt-in.
                guard
                    Catalog.knownSupport.contains(name) || Catalog.aliases[name] != nil
                        || (match != nil && !name.hasPrefix("com.apple."))
                else { continue }
                enqueue(path, owner, kind, source: origin)
            } else if kind == .caches, name == "Homebrew", FileIdentity(path)?.isDir == true {
                for part in children(path) {
                    enqueue(path + "/" + part, owner, kind, clean: part == "downloads" ? .cache : nil)
                }
            } else if kind == .caches, let rule = Catalog.cacheRules[name] {
                enqueue(path, rule.0, rule.1, clean: rule.2)
            } else if !name.hasPrefix("com.apple.") || owner == "Xcode" {
                enqueue(path, owner, kind, source: origin)
            }
        }
    }

    private func sources(_ path: String) {
        guard root(path, required: true) else { return }
        if let ctx = ProjectContext.detect(path, within: path) {
            enqueue(path, leaf(path), .sources, folder: path, explore: true, context: ctx)
            return
        }
        let baseSource = Classification.resource(.folder, path, "選択したフォルダ直下の項目", confidence: .medium)
        for name in children(path) {
            if [".Trash", ".Trashes", ".Spotlight-V100", ".DocumentRevisions-V100", ".fseventsd"].contains(name) {
                continue
            }
            let child = path + "/" + name
            guard let id = FileIdentity(child), !LocalStore.isPrivateDirectory(child) else { continue }
            if id.isDir {
                if let pair = Catalog.artifact(child, name: name) {
                    enqueue(child, leaf(path), pair.0, folder: path, clean: pair.1, source: baseSource)
                } else {
                    let ctx = ProjectContext.detect(child, within: path)
                    enqueue(
                        child, name, ctx == nil ? .other : .sources, folder: child, explore: true,
                        source: .resource(.folder, child, "フォルダ名で集計。プロジェクトの印はありません", confidence: .low),
                        context: ctx)
                }
            } else if !id.link {
                var metadata = stat()
                let executable = lstat(child, &metadata) == 0 && metadata.st_mode & 0o111 != 0
                enqueue(child, leaf(path), kinds.kind(child, executable: executable), folder: path, source: baseSource)
            } else {
                symlinks += 1
            }
        }
    }

    private func defaults(_ settings: Settings) {
        discovered = Discovery.automatic(in: userHome)
        automatic = settings.automaticSelection ?? Discovery.recommended(discovered)
        for folder in automatic { sources(folder) }
        if includeSystem { applications("/Applications") }
        applications(userHome + "/Applications")
        developer(userHome + "/Library/Developer")
        if includeSystem { developer("/Library/Developer") }
        library(userHome + "/Library/Caches", kind: .caches)
        library(userHome + "/.cache", kind: .caches)
        library(userHome + "/Library/Application Support", kind: .support)
        library(userHome + "/Library/Logs", kind: .logs)
        for (suffix, owner, kind, clean) in Catalog.tools {
            let path = userHome + "/" + suffix
            if root(path) {
                if suffix == "Library/pnpm/store" {
                    for version in children(path) {
                        enqueue(path + "/" + version, owner, kind, name: "ストア " + version)
                    }
                } else {
                    enqueue(path, owner, kind, clean: clean)
                }
            }
        }
        guard includeSystem else { return }
        for dir in ["/opt/homebrew/Cellar", "/opt/homebrew/Caskroom", "/usr/local/Cellar", "/usr/local/Caskroom"]
        where root(dir) {
            for name in children(dir) { enqueue(dir + "/" + name, "Homebrew", .packages) }
        }
    }

    private func add(_ bucket: Bucket) -> Int32 {
        buckets.append(bucket)
        return Int32(buckets.count - 1)
    }

    private func measure(_ job: Job) {
        let group = add(
            Bucket(
                owner: job.owner, folder: job.folder, kind: job.kind, path: job.path,
                name: job.name, device: job.id.device, cleanup: job.clean, partial: job.explore, identity: job.id,
                source: job.source, context: job.context,
                dependencies: job.name == "node_modules" ? NodeDependencies.resolve(job.path) : nil))
        let device = job.id.device
        st_walk(scan, job.path, group, job.explore) { [self] raw, parentID, isDir, size, executable in
            guard let raw else { return STAssignment(group: -1, explore: false) }
            let path = String(cString: raw)
            let base = buckets[Int(parentID)]
            let name = leaf(path)
            let id: Int32
            switch Catalog.partition(
                path, directory: isDir, size: size, executable: executable, project: base.context != nil, kinds: kinds
            ) {
            case .skip: return STAssignment(group: -1, explore: false)
            case .descend:
                guard let nested = ProjectContext.detect(path, within: job.path, parentProject: base.context) else {
                    return STAssignment(group: parentID, explore: true)
                }
                let child = add(
                    Bucket(
                        owner: name, folder: path, kind: .sources, path: path, name: name, device: device,
                        cleanup: nil, partial: true, identity: FileIdentity(path), source: nested.attribution,
                        context: nested))
                return STAssignment(group: child, explore: true)
            case .artifact(let kind, let clean):
                let label = parent(path) == base.folder ? name : leaf(parent(path)) + "/" + name
                let dependencies = name == "node_modules" ? NodeDependencies.resolve(path, in: base.context) : nil
                var attribution = base.source
                if let match = base.context?.manager(for: name) {
                    attribution?.manager = match.tool
                    attribution?.evidence.append(match.file + " と " + name + " から管理ツールを推定")
                    if attribution?.confidence == .high { attribution?.confidence = .medium }
                }
                id = add(
                    Bucket(
                        owner: base.owner, folder: base.folder, kind: dependencies?.kind ?? kind, path: path,
                        name: label,
                        device: device, cleanup: dependencies == nil ? clean : dependencies?.cleanup,
                        partial: false, identity: FileIdentity(path), source: attribution, context: base.context,
                        dependencies: dependencies))
            case .large(let type):
                id = add(
                    Bucket(
                        owner: base.owner, folder: base.folder, kind: type, path: path,
                        name: name, device: device, cleanup: nil, partial: false, identity: FileIdentity(path),
                        source: base.source, context: base.context))
            case .file(let type) where type == base.kind: id = parentID
            case .file(let type):
                let k = String(parentID) + ":" + type.rawValue
                if let existing = partitions[k] {
                    id = existing
                } else {
                    id = add(
                        Bucket(
                            owner: base.owner, folder: base.folder, kind: type, path: base.folder, name: type.rawValue,
                            device: device, cleanup: nil, partial: true, identity: base.identity,
                            source: base.source, context: base.context))
                    partitions[k] = id
                }
            }
            return STAssignment(group: id, explore: false)
        }
    }

    private func measuredItems() -> [StorageItem] {
        var output = [StorageItem]()
        var owners = [Labels.Source]()
        var spaces = [Labels.Source]()
        let rootsWithChildren = Set(
            buckets.compactMap { b -> String? in
                guard let ctx = b.context, ctx.root != ctx.path else { return nil }
                return ctx.root
            })
        let volumeGroups = Dictionary(grouping: volumes.values, by: \.name)
        let disks = volumes.mapValues { v in
            (volumeGroups[v.name]?.count ?? 0) > 1 ? v.name + " · " + leaf(v.root) : v.name
        }
        for (index, var b) in buckets.enumerated() {
            let stats = st_stats(scan, Int32(index))
            guard stats.bytes > 0 || stats.shared > 0 else { continue }
            if let ctx = b.context {
                let workspace = rootsWithChildren.contains(ctx.path) ? ctx.path : ctx.workspace
                let id = Classification.identity(.folder, workspace)
                spaces.append(.init(id: id, name: leaf(workspace), path: workspace, entity: .folder))
                b.source?.workspaceID = id
                b.source?.workspace = leaf(workspace)
            }
            var item = StorageItem(b, stats: stats, volume: disks[b.device])
            if let source = item.classification {
                owners.append(
                    .init(
                        id: source.id, name: b.owner,
                        path: source.entity == .project || source.entity == .folder ? b.folder : b.path,
                        entity: source.entity))
            }
            if b.kind == .application && b.path.hasSuffix(".app") && apps.paths[b.path] != nil {
                (item.lastUse, item.useCount) = Catalog.spotlight(b.path)
            }
            output.append(item)
        }
        let ownerLabels = Labels.make(owners)
        let spaceLabels = Labels.make(spaces)
        for i in output.indices {
            guard let source = output[i].classification else { continue }
            if let label = ownerLabels[source.id] { output[i].owner = label }
            if let workspace = source.workspaceID { output[i].classification?.workspace = spaceLabels[workspace] }
        }
        return output.sorted { $0.bytes == $1.bytes ? $0.id < $1.id : $0.bytes > $1.bytes }
    }

    public func run(
        settings: Settings = Settings(), includeDefaults: Bool = true,
        progress: (ScanProgress) -> Void = { _ in }
    ) throws -> ScanResult {
        guard scan != nil else { throw Failure("計測用のメモリを確保できませんでした。") }
        let began = ProcessInfo.processInfo.systemUptime
        if includeDefaults { defaults(settings) }
        let firstCustom = jobs.count
        for path in settings.folders.sorted() {
            guard !roots.contains(where: { subpath(path, in: $0) || subpath($0, in: path) }) else { continue }
            sources(path)
        }
        // Installed packages in user-selected folders must take precedence over their shared store too.
        if firstCustom > 0 && firstCustom < jobs.count {
            jobs = Array(jobs[firstCustom...]) + jobs[..<firstCustom]
        }
        var last = 0.0
        for (i, job) in jobs.enumerated() {
            if cancelled { throw Failure("スキャンを中止しました。") }
            let now = ProcessInfo.processInfo.systemUptime
            if now - last > 0.12 {
                progress(ScanProgress(location: job.owner, files: st_total(scan), completed: i, total: jobs.count))
                last = now
            }
            autoreleasepool { measure(job) }
        }
        if cancelled { throw Failure("スキャンを中止しました。") }
        let items = measuredItems()
        let primary = FileIdentity(userHome)?.device
        let disks = volumes.values.sorted { lhs, rhs in
            lhs.device != rhs.device && (lhs.device == primary || (rhs.device != primary && lhs.name < rhs.name))
        }
        return ScanResult(
            at: epoch, elapsed: Int((ProcessInfo.processInfo.systemUptime - began) * 1000),
            items: items, volumes: disks, files: st_total(scan), skipped: st_skipped(scan) + skipped,
            links: st_links(scan) + symlinks, roots: roots, unavailable: unavailable,
            customFolders: settings.folders.sorted(), automaticFolders: automatic.sorted(),
            discoveredFolders: discovered,
            linkedFolders: Discovery.linked(in: automatic + settings.folders),
            indexVersion: ScanResult.currentIndexVersion)
    }
}
