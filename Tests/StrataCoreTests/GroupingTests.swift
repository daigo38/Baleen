import XCTest

@testable import StrataCore

final class GroupingTests: TempCase {
    private func roots(_ names: [String]) throws -> ScanResult {
        var settings = Settings()
        settings.folders = names.map { folder.appendingPathComponent($0).path }
        return try StorageScanner().run(settings: settings, includeDefaults: false)
    }
    private func createNodeProject(_ name: String, lock: String? = "pnpm-lock.yaml") throws {
        try file(name + "/package.json")
        if let lock { try file(name + "/" + lock) }
        try file(name + "/node_modules/foo/index.js")
    }
    func testNestedProjectBoundaryDoesNotDependOnChosenParent() throws {
        try createNodeProject("Projects/Customer/Web")
        try createNodeProject("Projects/Customer/API")
        try file("Projects/Customer/summary.log")
        try file("Projects/Customer/Web/a.log")
        let result = try roots(["Projects"])
        let projects = result.items.filter { $0.kind == .pnpm }
        XCTAssertEqual(Set(projects.map(\.owner)), ["Web", "API"])
        let direct = try roots(["Projects/Customer"]).items.filter { $0.kind == .pnpm }
        XCTAssertEqual(Set(projects.map(\.id)), Set(direct.map(\.id)))
        let logs = try XCTUnwrap(result.items.first { $0.kind == .logs && $0.owner == "Customer" })
        XCTAssertEqual(logs.files, 1)
        XCTAssertEqual(try Inspector.inspect(logs, components: []).rows.map(\.name), ["summary.log"])
    }
    func testSameNamesStaySeparateWhenBothFoldersAreSelected() throws {
        try createNodeProject("Work/site")
        try createNodeProject("Personal/site")
        let result = try roots(["Work", "Personal"])
        let selected = result.items.filter { $0.kind == .pnpm }
        XCTAssertEqual(Set(selected.map(\.owner)).count, 2)
        XCTAssertEqual(Set(selected.map(\.folder)).count, 2)
        XCTAssertEqual(
            Set(selected.map(\.id)), Set(try roots(["Personal", "Work"]).items.filter { $0.kind == .pnpm }.map(\.id)))
    }
    func testWorkspaceLockGivesAttributionButNeverCleanupAuthority() throws {
        try file("Mono/pnpm-lock.yaml")
        try file("Mono/pnpm-workspace.yaml")
        try file("Mono/package.json")
        try createNodeProject("Mono/packages/mobile", lock: nil)
        try createNodeProject("Mono/packages/other", lock: "yarn.lock")
        let result = try scan()
        let mobile = try XCTUnwrap(result.items.first { $0.path.hasSuffix("mobile/node_modules") })
        XCTAssertEqual(mobile.kind, .pnpm)
        XCTAssertEqual(mobile.owner, "mobile")
        XCTAssertNil(mobile.cleanup)
        XCTAssertTrue(result.items.contains { $0.owner == "other" && $0.kind == .yarn })
    }
    func testUnrelatedRepositoryAndConflictingLocksDoNotInherit() throws {
        try file("Kit/pnpm-lock.yaml")
        try createNodeProject("Kit/Child", lock: nil)
        try file("Kit/Child/.git/HEAD")
        try createNodeProject("Kit/Two")
        try file("Kit/Two/bun.lock")
        try file("Kit/Two/node_modules/.pnpm/data")
        let result = try scan().items.filter { $0.path.hasSuffix("/node_modules") }
        XCTAssertEqual(result.count, 2)
        XCTAssertTrue(result.allSatisfy { $0.cleanup == nil })
        XCTAssertTrue(result.contains { $0.path.hasSuffix("/Child/node_modules") && $0.kind == .node })
    }
}

extension GroupingTests {
    func testARepositoryNamedLikeGeneratedDataIsAlwaysProtected() throws {
        try createNodeProject("Site")
        let prior = try XCTUnwrap(scan().items.first { $0.cleanup == .dependencies })
        try file("Site/node_modules/.git/HEAD")
        try file("Site/node_modules/src/important.ts")
        try file("Site/build/.hg/branch")
        try file("Site/build/notes.md")
        try file("Site/.next/.svn/entries")
        try file("Site/.next/source.ts")
        XCTAssertFalse(service.review([prior]).canProceed)
        let current = try scan()
        XCTAssertTrue(current.items.allSatisfy { $0.cleanup == nil })
        for owner in ["node_modules", "build", ".next"] {
            XCTAssertTrue(current.items.contains { $0.owner == owner && $0.classification?.entity == .project })
        }
    }

    func testDirectoriesWithManifestNamesCannotAuthorizeCleanup() throws {
        try file("Random/Package.swift/note")
        try file("Random/.build/archive")
        try file("Random/package.json/retain")
        try file("Random/.next/backup")
        try file("Random/pnpm-workspace.yaml/draft")
        let current = try scan()
        XCTAssertFalse(current.items.contains { $0.cleanup != nil || $0.classification?.entity == .project })
    }

    func testTwoLiveProcessesWithSameNameUseClosestIndexedProject() throws {
        try createNodeProject("Personal/site")
        try createNodeProject("Work/site")
        try file("Work/site/web/lib/data.log")
        try createNodeProject("Work/site/web")
        let scan = try roots(["Personal", "Work"])
        let index = RuntimeIndex(scan: scan)
        let bin = root.appendingPathComponent("node")
        try fm.copyItem(at: URL(fileURLWithPath: "/bin/sleep"), to: bin)
        var processes = [Process]()
        defer {
            for process in processes {
                if process.isRunning { process.terminate() }
                process.waitUntilExit()
            }
        }
        let paths = ["Work/site", "Personal/site", "Work/site/web/lib"]
        for path in paths {
            let p = Process()
            p.executableURL = bin
            p.arguments = ["90"]
            p.currentDirectoryURL = folder.appendingPathComponent(path)
            try p.run()
            processes.append(p)
        }
        let snapshot = SystemProbe().read(index: index)
        let rows = try processes.map { process in
            try XCTUnwrap(snapshot.rows.first { $0.pid == process.processIdentifier })
        }
        XCTAssertEqual(Set(rows.map(\.owner)).count, 3)
        XCTAssertEqual(Set(rows.compactMap { $0.classification?.id }).count, 3)
        for (i, row) in rows.enumerated() {
            let path = i == 2 ? "Work/site/web" : paths[i]
            let item = try XCTUnwrap(scan.items.first { $0.folder == folder.path + "/" + path && $0.kind == .pnpm })
            XCTAssertEqual(item.owner, row.owner)
            XCTAssertEqual(item.classification?.id, row.classification?.id)
            XCTAssertEqual(row.projectName, row.owner)
            XCTAssertEqual(row.classification?.workspaceID, item.classification?.workspaceID)
            XCTAssertEqual(row.classification?.manager, "pnpm")
            XCTAssertEqual(row.classification?.confidence, .high)
            XCTAssertTrue(row.adjustable)
        }
        let instance = try XCTUnwrap(rows.first)
        var cpu = Rule(
            id: UUID().uuidString, trigger: .cpu, target: instance.owner, threshold: 4, seconds: 60, enabled: true,
            throttle: true)
        try cpu.bind(previous: nil, items: scan.items, rows: rows)
        XCTAssertTrue(cpu.matches(instance))
        var changed = rows[1]
        changed.owner = instance.owner
        XCTAssertFalse(cpu.matches(changed))
        var alternate = instance
        alternate.owner = "site"
        XCTAssertTrue(cpu.matches(alternate))
        var storage = Rule(
            id: UUID().uuidString, trigger: .storage, target: "pnpm", threshold: 1, seconds: 1, enabled: true,
            throttle: false,
            storageOwner: instance.owner)
        try storage.bind(previous: nil, items: scan.items, rows: [])
        XCTAssertEqual(storage.ownerID, cpu.ownerID)
        XCTAssertEqual(scan.items.filter { storage.matches($0) }.count, 1)
    }

    func testIdentityDoesNotChangeWhenAnotherSiteIsAdded() throws {
        try createNodeProject("West/Site")
        try createNodeProject("East/Site")
        let one = try roots(["West"])
        let both = try roots(["East", "West"])
        let first = try XCTUnwrap(one.items.first { $0.kind == .pnpm })
        let second = try XCTUnwrap(both.items.first { $0.path == first.path })
        XCTAssertEqual(first.classification?.id, second.classification?.id)
        XCTAssertEqual(first.id, second.id)
        XCTAssertNotEqual(first.owner, second.owner)
        var rule = Rule(
            id: UUID().uuidString, trigger: .storage, target: "pnpm", threshold: 1, seconds: 1, enabled: true,
            throttle: false, storageOwner: first.owner)
        try rule.bind(previous: nil, items: one.items, rows: [])
        XCTAssertEqual(both.items.filter { rule.matches($0) }.map(\.path), [first.path])
    }
    func testMixedLanguageProjectUsesArtifactAndExecutableInsteadOfOneLockForAllFiles() throws {
        try createNodeProject("Mixed")
        try file("Mixed/pyproject.toml")
        try file("Mixed/uv.lock")
        try file("Mixed/.venv/bin/tool")
        try file("Mixed/Package.swift")
        try file("Mixed/.build/debug/executable")
        try file("Mixed/dist/app.js")
        try file("Mixed/vendor/docs/file")
        let scan = try scan()
        let managers = Dictionary(
            uniqueKeysWithValues: scan.items.compactMap { item -> (String, String)? in
                guard let manager = item.classification?.manager else { return nil }
                return (leaf(item.path), manager)
            })
        XCTAssertEqual(managers, [".venv": "uv", "node_modules": "pnpm", ".build": "SwiftPM"])
        let index = RuntimeIndex(scan: scan)
        let path = folder.path + "/Mixed"
        XCTAssertNil(index.project(at: path)?.source.manager)
        XCTAssertEqual(index.project(at: path, executable: "swift")?.source.manager, "SwiftPM")
        XCTAssertEqual(index.project(at: path, executable: "python3.12")?.source.manager, "uv")
        XCTAssertEqual(index.project(at: path, executable: "node")?.source.manager, "pnpm")
        XCTAssertNil(index.project(at: path, executable: "helper")?.source.manager)
        try file("Mixed/poetry.lock")
        let revised = try roots(["Mixed"])
        XCTAssertNil(revised.items.first { $0.path.hasSuffix("/.venv") }?.classification?.manager)
    }

    func testUnknownHelperMayInheritEvidenceButNeverAuthority() throws {
        try createNodeProject("Work/Tool")
        let result = try roots(["Work"])
        let source = try XCTUnwrap(result.items.first?.classification)
        let owner = RuntimeRow(
            pid: 99, parent: 1, start: 1, name: "node", owner: "Tool", role: "Node.js", memory: 1,
            projectName: "Tool", adjustable: true, classification: source)
        var helper = RuntimeRow(
            pid: 100, parent: 99, start: 2, name: "worker", owner: "worker", role: "バックグラウンド",
            memory: 1, adjustable: false, classification: .resource(.process, "worker", "不明"))
        var rows = [owner, helper]
        RuntimeIndex.inheritParents(&rows, userPIDs: [99, 100])
        XCTAssertEqual(rows[1].classification?.id, source.id)
        XCTAssertEqual(rows[1].classification?.confidence, .medium)
        XCTAssertFalse(rows[1].adjustable)
        helper.start = 0
        rows = [owner, helper]
        RuntimeIndex.inheritParents(&rows, userPIDs: [99, 100])
        XCTAssertEqual(rows[1].owner, "worker")
    }
    func testBundleIdentityIsDiscoveredWithoutNameTableAndSeparatedFromSameNameProject() throws {
        var apps = ApplicationIndex()
        let example = apps.add(path: "/Applications/Future Editor.app", bundleID: "org.synthetic.FutureEditor")
        XCTAssertEqual(apps.find("org.synthetic.FutureEditor")?.source.id, example.source.id)
        XCTAssertEqual(apps.find("future editor")?.source.confidence, .medium)
        XCTAssertEqual(apps.find("org.synthetic.FutureEditor")?.source.confidence, .high)
        let project = Classification.identity(.project, "/Projects/Future Editor")
        let labels = Labels.make([
            .init(id: example.source.id, name: example.owner, path: example.path, entity: .application),
            .init(id: project, name: example.owner, path: "/Projects/Future Editor", entity: .project),
        ])
        XCTAssertEqual(labels[example.source.id], "Future Editor")
        XCTAssertNotEqual(labels[example.source.id], labels[project])
        _ = apps.add(path: "/Users/Other/Applications/Future Editor.app", bundleID: "org.synthetic.DifferentEditor")
        XCTAssertNil(apps.find("Future Editor"))
        XCTAssertEqual(apps.find("org.synthetic.DifferentEditor")?.owner, "Future Editor")
    }
    func testDevelopmentAndVolumeDiscoveryNeedsNoParticularHomeOrDiskName() throws {
        try createNodeProject("Projects/Team/Alpha")
        try file("Code/empty.txt")
        try file("Workspace/Private/.git/HEAD")
        try createNodeProject("Unrelated/personal")
        try fm.createSymbolicLink(
            atPath: folder.path + "/Projects/Media", withDestinationPath: "/Volumes/Media 07/src/Media")
        try fm.createSymbolicLink(
            atPath: folder.path + "/Projects/Media2", withDestinationPath: "/Volumes/Media 07/src/Media")
        try fm.createSymbolicLink(atPath: folder.path + "/Projects/Backup", withDestinationPath: "/Volumes/Backup")
        let discovered = Discovery.automatic(in: folder.path)
        XCTAssertEqual(discovered.map(leaf), ["Projects", "Workspace"])
        XCTAssertEqual(Discovery.recommended(discovered).map(leaf), ["Projects"])
        let links = Discovery.linked(in: discovered)
        XCTAssertEqual(links.count, 1)
        XCTAssertEqual(links.first?.targets, ["/Volumes/Media 07/src/Media"])
        XCTAssertTrue(Discovery.linked(in: discovered, selected: ["/Volumes/Media 07/src"]).isEmpty)
        let scanned = try roots(["Projects"])
        XCTAssertEqual(scanned.unavailable, [])
        XCTAssertEqual(scanned.skipped, 0)
        XCTAssertEqual(scanned.items.filter { $0.kind == .pnpm }.count, 1)
    }
}
