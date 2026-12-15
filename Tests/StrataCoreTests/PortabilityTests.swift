import XCTest

@testable import StrataCore

final class PortabilityTests: TempCase {
    private func scanProfile(_ settings: Settings = Settings()) throws -> ScanResult {
        try StorageScanner(userHome: folder.path, includeSystem: false).run(settings: settings)
    }
    func testFreshProfileWithoutDeveloperFoldersAndUnlistedApplication() throws {
        let bundleID = "test.strata.Unknown\(UUID().uuidString.replacingOccurrences(of:"-",with:""))"
        let path = "Applications/Photography/Glacier.app"
        let url = try file(path + "/Contents/Info.plist")
        let dict = [
            "CFBundleIdentifier": bundleID, "CFBundleName": "Glacier", "CFBundlePackageType": "APPL",
            "CFBundleVersion": "1", "CFBundleExecutable": "Glacier",
        ]
        try PropertyListSerialization.data(fromPropertyList: dict, format: .xml, options: 0).write(to: url)
        try file(path + "/Contents/MacOS/Glacier")
        try file("Library/Caches/" + bundleID + "/some.cache")
        try file("Library/Application Support/" + bundleID + "/some.db")
        try file("Library/Application Support/Glacier/another.db")
        try file("Library/Application Support/Unrecognized/private")
        try file("Library/Logs/" + bundleID + "/debug.log")
        try file("Documents/personal.pdf")
        let result = try scanProfile()
        XCTAssertEqual(result.automaticFolders, [])
        XCTAssertTrue(result.unavailable.isEmpty)
        XCTAssertEqual(result.skipped, 0)
        XCTAssertEqual(result.files, 6)
        XCTAssertEqual(Set(result.items.map(\.owner)), ["Glacier"])
        XCTAssertEqual(Set(result.items.map(\.kind)), [.application, .caches, .support, .logs])
        XCTAssertEqual(Set(result.items.compactMap { $0.classification?.id }).count, 1)
        XCTAssertTrue(result.items.allSatisfy { $0.classification?.entity == .application && $0.cleanup == nil })
        let index = RuntimeIndex(scan: result)
        XCTAssertEqual(index.application(at: folder.path + "/" + path)?.owner, "Glacier")
        XCTAssertFalse(result.items.contains { $0.path.contains("Unrecognized") || $0.path.contains("Documents") })
    }
    func testAliasedHomeResolvesOnlyItsAnchorAndSkipsLinksInside() throws {
        let alias = root.appendingPathComponent("Home alias")
        try fm.createSymbolicLink(at: alias, withDestinationURL: folder)
        try file("Repos/調査/Desk/package.json")
        try file("Repos/調査/Desk/pnpm-lock.yaml")
        try file("Repos/調査/Desk/node_modules/foo/lib.js")
        try file("Documents/Private/photo.jpg")
        try fm.createSymbolicLink(
            at: folder.appendingPathComponent("Repos/任意"),
            withDestinationURL: folder.appendingPathComponent("Documents"))
        try fm.createSymbolicLink(
            at: folder.appendingPathComponent("Projects"), withDestinationURL: folder.appendingPathComponent("Repos"))
        XCTAssertEqual(physicalDirectory(alias.path), folder.path)
        XCTAssertNil(physicalDirectory(alias.path + "/missing"))
        let result = try StorageScanner(userHome: alias.path, includeSystem: false).run()
        XCTAssertEqual(result.automaticFolders, [folder.path + "/Repos"])
        XCTAssertEqual(result.files, 3)
        XCTAssertEqual(Set(result.items.map(\.owner)), ["Desk"])
        XCTAssertGreaterThan(result.links, 0)
    }
    func testAutoDiscoveryAndExplicitScopesDriveTheSameIndex() throws {
        try file("Projects/Customer/Web/package.json")
        try file("Projects/Customer/Web/pnpm-lock.yaml")
        try file("Projects/Customer/Web/node_modules/entry")
        try file("Projects/Customer/API/go.mod")
        try file("Library/pnpm/store/v10/files/shared.bin")
        try file("Data/lab/pyproject.toml")
        try file("Data/lab/uv.lock")
        try file("Data/lab/.venv/bin/tool")
        try file("Workspace/.git/HEAD")
        try file("Workspace/writing.docx")
        let result = try scanProfile()
        XCTAssertEqual(result.automaticFolders, [folder.path + "/Projects"])
        XCTAssertEqual(result.discoveredFolders, [folder.path + "/Projects", folder.path + "/Workspace"])
        XCTAssertEqual(Set(result.items.map(\.owner)), ["Web", "API", "pnpm ストア"])
        XCTAssertEqual(
            Set(result.items.filter { $0.kind == .pnpm }.compactMap { $0.classification?.purpose }),
            ["依存パッケージ", "共有ストア"])
        XCTAssertTrue(
            result.items.filter { $0.owner != "pnpm ストア" }.allSatisfy { $0.classification?.workspace == "Customer" })
        var settings = Settings()
        settings.automaticSelection = []
        settings.folders = [folder.path + "/Data"]
        let custom = try scanProfile(settings)
        XCTAssertEqual(Set(custom.items.map(\.owner)), ["lab", "pnpm ストア"])
        let current = RuntimeIndex(scan: custom)
        XCTAssertNil(current.project(at: folder.path + "/Projects/Customer/Web"))
        let project = try XCTUnwrap(current.project(at: folder.path + "/Data/lab/.venv/bin"))
        XCTAssertEqual(project.owner, "lab")
        XCTAssertEqual(project.source.manager, "uv")
        XCTAssertNil(current.project(at: folder.path + "/Data/lab", executable: "node")?.source.manager)
        XCTAssertFalse(LocalStore.userRoot.path.contains("/Dev/"))
        XCTAssertEqual(LocalStore().state.deletingLastPathComponent().path, LocalStore.userRoot.path)
    }
    func testReportConservesAllAxesAndIdentifiesActiveOwnerWithoutExposingItsPath() throws {
        try file("Projects/Org/App/package.json")
        try file("Projects/Org/App/pnpm-lock.yaml")
        try file("Projects/Org/App/node_modules/entry")
        try file("Projects/Org/App/test.log")
        try file("Projects/Org/Web/Cargo.toml")
        try file(".pnpm-store/v3/entry")
        let scan = try scanProfile()
        let test = try XCTUnwrap(scan.items.first { $0.owner == "App" && $0.kind == .pnpm })
        let a = try XCTUnwrap(test.classification)
        var live = SystemProbe().read()
        live.rows = [
            RuntimeRow(
                pid: 21, parent: 1, start: 42, name: "node", owner: "App", role: "Node.js", memory: 120,
                cpu: 0.2, adjustable: false, classification: a),
            RuntimeRow(
                pid: 22, parent: 21, start: 43, name: "worker", owner: "App", role: "Helper", memory: 14,
                cpu: 0.3, adjustable: false, classification: a),
        ]
        let sample = SamplePoint(live)
        XCTAssertEqual(sample.workspaces?[try XCTUnwrap(a.workspaceID)]?.memory, 134)
        XCTAssertEqual(sample.workspaces?[try XCTUnwrap(a.workspaceID)]?.cpu, 0.5)
        XCTAssertEqual(sample.identities?["App"], a.id)
        let r = Report(
            scan: scan, selected: scan.items, live: live, settings: Settings(), usage: Usage(),
            evidence: evidenceFor([], guardPoints: []),
            limit: Int.max, axes: (.workspace, .manager))
        for totals in [r.owners, r.kinds, r.managers, r.purposes, r.volumes, r.workspaces, r.confidence] {
            XCTAssertEqual(totals.reduce(0) { $0 + $1.bytes }, scan.total)
        }
        let row = try XCTUnwrap(r.resources.first { $0.ownerID == a.id })
        XCTAssertEqual(row.processCount, 2)
        XCTAssertEqual(row.footprintBytes, 134)
        XCTAssertEqual(row.cpuPercentOfMachine, 0.5)
        XCTAssertEqual(row.pids, [21, 22])
        XCTAssertNil(r.resources.first { $0.owner == "Web" }?.footprintBytes)
        XCTAssertEqual(r.items.first { $0.id == test.id }?.activeProcessesForOwner, 2)
        XCTAssertEqual(r.grouped?.cells.first { $0.row == "Org" && $0.column == "pnpm" }?.bytes, test.bytes)
        let raw = String(decoding: try JSONEncoder().encode(r), as: UTF8.self).replacingOccurrences(
            of: "\\/", with: "/")
        XCTAssertFalse(raw.contains(folder.path))
        for left in StorageDimension.allCases {
            for right in StorageDimension.allCases where left != right {
                let cross = GroupedStorage(scan.items, row: left, column: right, limit: Int.max)
                XCTAssertEqual(cross.cells.reduce(0) { $0 + $1.bytes }, scan.total)
                XCTAssertEqual(cross.cells.reduce(0) { $0 + $1.count }, scan.items.count)
            }
        }
    }
    func testProcessAxesMatchLiveSelectionAndKeepMissingCPUSeparateFromIdle() throws {
        try file("Projects/Org/Web/package.json")
        try file("Projects/Org/Web/pnpm-lock.yaml")
        try file("Projects/Org/Web/node_modules/foo/index.js")
        let scan = try scanProfile()
        let source = try XCTUnwrap(scan.items.first { $0.kind == .pnpm }?.classification)
        var sample = SystemProbe().read()
        sample.rows = [
            RuntimeRow(
                pid: 11, parent: 1, start: 42, name: "node", owner: "Web", role: "Node.js", memory: 123, cpu: 4.6,
                adjustable: false, classification: source),
            RuntimeRow(
                pid: 12, parent: 11, start: 43, name: "worker", owner: "Web", role: "ヘルパー", memory: 67, cpu: nil,
                adjustable: false, classification: source),
            RuntimeRow(
                pid: 13, parent: 1, start: 44, name: "app", owner: "App", role: "アプリ本体", memory: 40, cpu: 0,
                adjustable: false, classification: .resource(.application, "test.app", "Test")),
        ]
        XCTAssertNil(ProcessDimension.pair(["role", "role"]))
        XCTAssertNil(ProcessDimension.pair(["owner", "volume"]))
        XCTAssertNil(StorageDimension.pair(["role", "workspace"]))
        for x in ProcessDimension.allCases {
            for y in ProcessDimension.allCases where x != y {
                let group = GroupedProcesses(sample.rows, row: x, column: y, limit: Int.max, byCPU: true)
                XCTAssertEqual(group.cells.reduce(0) { $0 + $1.footprintBytes }, 230)
                XCTAssertEqual(group.cells.reduce(0) { $0 + $1.processCount }, 3)
                XCTAssertEqual(group.cells.reduce(0) { $0 + $1.cpuSampleCount }, 2)
                XCTAssertEqual(group.cells.compactMap(\.cpuPercentOfMachine).reduce(0, +), 4.6, accuracy: 0.001)
            }
        }
        let report = Report(
            scan: scan, selected: scan.items, live: sample, settings: Settings(), usage: Usage(),
            evidence: evidenceFor([], guardPoints: []),
            processTokens: ["11-42", "12-43", "13-40"], metric: "cpu",
            processAxes: ProcessDimension.pair(["workspace", "role"]))
        let series = try XCTUnwrap(report.processSelection)
        XCTAssertEqual(series.requestedCount, 3)
        XCTAssertEqual(series.measuredCount, 2)
        XCTAssertEqual(series.footprintBytes, 190)
        XCTAssertEqual(series.grouped.cells.count, 2)
        XCTAssertEqual(series.grouped.cells.first?.column, "Node.js")
        XCTAssertEqual(series.grouped.cells.first?.cpuPercentOfMachine, 4.6)
        XCTAssertNil(series.grouped.cells.last?.cpuPercentOfMachine)
        XCTAssertEqual(series.grouped.cells.last?.cpuSampleCount, 0)
        XCTAssertTrue(report.text.contains("ワークスペース × プロセスの種類"))
        XCTAssertTrue(report.text.contains("Org × ヘルパー"))
    }
    func testIDBasedComparisonDoesNotInventGrowthWhenLabelChanges() throws {
        try file("Projects/Team/site/package.json")
        let original = try scanProfile()
        var prior = original
        prior.at -= 10
        try file("Projects/Personal/site/package.json")
        var updated = try scanProfile()
        updated.compare(with: prior)
        let changes = try XCTUnwrap(updated.comparison?.owners)
        XCTAssertEqual(changes.count, 1)
        XCTAssertTrue(changes[0].label.contains("Personal"))
        XCTAssertEqual(changes[0].before, 0)
    }
}
