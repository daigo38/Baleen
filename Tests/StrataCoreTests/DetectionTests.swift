import Metrics
import XCTest

@testable import StrataCore

final class DetectionTests: TempCase {
    private let t: Int64 = 1_800_000_000

    private func appSource(_ bundle: String) -> Classification {
        Classification.resource(.application, bundle, "アプリの識別子 " + bundle)
    }

    private func item(
        owner: String, kind: Kind, bytes: UInt64, path: String? = nil, name: String? = nil,
        cleanup: Cleanup? = nil, source: Classification? = nil, accessed: Int64? = nil,
        modified: Int64? = nil, lastUse: Int64? = nil
    ) -> StorageItem {
        let target = path ?? folder.appendingPathComponent(owner + "-" + kind.rawValue).path
        var stats = STStats()
        stats.bytes = bytes
        stats.logical = bytes
        stats.files = 1
        stats.accessed = accessed ?? (t - 40 * 86400)
        stats.modified = modified ?? (t - 40 * 86400)
        stats.days = 1
        let bucket = Bucket(
            owner: owner, folder: folder.path, kind: kind, path: target, name: name ?? kind.rawValue,
            device: 1, cleanup: cleanup, partial: false, identity: FileIdentity(folder.path), source: source)
        var value = StorageItem(bucket, stats: stats)
        value.lastUse = lastUse
        return value
    }

    private func row(
        owner: String, memory: UInt64, cpu: Double?, terminable: Bool = false,
        adjustable: Bool = false, classification: Classification? = nil
    ) -> RuntimeRow {
        RuntimeRow(
            pid: 100, parent: 2, start: 123, name: "Worker", owner: owner, role: "アプリ本体",
            memory: memory, cpu: cpu, adjustable: adjustable, terminable: terminable,
            classification: classification)
    }

    private func live(
        _ at: Int64, rows: [RuntimeRow], pressure: Pressure = .normal
    ) -> LiveSample {
        LiveSample(
            at: at, physical: 24 * GiB, used: 14 * GiB, wired: 3 * GiB, compressed: 4 * GiB, swap: 0,
            swapOut: 0, pressure: pressure, free: 20 * GiB, total: 512 * GiB, cpu: 10, cores: [10],
            rows: rows, skipped: 0)
    }

    private func make(
        items: [StorageItem] = [], live: LiveSample? = nil, usage: Usage = Usage(),
        capacity: CapacityHistory = CapacityHistory(), samples: [SamplePoint] = [], events: [Activity] = []
    ) -> [Advice] {
        Advice.make(
            items, live: live, usage: usage, settings: Settings(),
            evidence: evidenceFor([], guardPoints: [], at: t), events: events, at: t, capacity: capacity,
            samples: samples)
    }

    func testCapacityHistoryKeepsOneRowPerOwnerAndKindPerDayAndPrunesOldDays() throws {
        try file("A/cache.bin", 2 * 1024 * 1024)
        var scan = try scan()
        scan.at = t
        var history = CapacityHistory()
        XCTAssertTrue(history.record(scan))
        XCTAssertEqual(history.days.count, 1)
        XCTAssertEqual(history.days[0].at, t)
        let cell = try XCTUnwrap(history.days[0].cells.first)
        XCTAssertEqual(cell.bytes, scan.total)
        XCTAssertEqual(cell.days, 1)
        XCTAssertFalse(history.record(scan))
        scan.at = t + 3600
        XCTAssertTrue(history.record(scan))
        XCTAssertEqual(history.days.count, 1, "A later scan on the same day replaces the day's snapshot")
        history = CapacityHistory(days: [CapacityDay(at: t - 100 * 86400, cells: [])])
        scan.at = t
        XCTAssertTrue(history.record(scan))
        XCTAssertEqual(history.days.map(\.at), [t], "Snapshots older than 90 days are dropped")
    }

    func testGrowthAdviceFiresOnlyForUnusedCellGrowth() {
        let source = appSource("com.example.slow")
        let cache = item(owner: "SlowApp", kind: .caches, bytes: 3 * GiB, source: source)
        let ownerKey = cache.ownerKey
        let kind = Kind.caches.rawValue
        let old = CapacityDay(
            at: t - 10 * 86400, cells: [CapacityCell(ownerKey: ownerKey, owner: "SlowApp", kind: kind, bytes: GiB, days: 2)])
        let latest = CapacityDay(
            at: t, cells: [CapacityCell(ownerKey: ownerKey, owner: "SlowApp", kind: kind, bytes: 3 * GiB, days: 2)])
        var usage = Usage()
        usage.last["SlowApp"] = t - 40 * 86400
        let history = CapacityHistory(days: [old, latest])
        let advice = make(items: [cache], usage: usage, capacity: history)
        let growth = advice.first { $0.signal == "growth" }
        XCTAssertNotNil(growth)
        XCTAssertEqual(growth?.type, .inspect)
        XCTAssertEqual(growth?.owner, "SlowApp")
        XCTAssertEqual(growth?.kind, Kind.caches.rawValue)
        XCTAssertEqual(growth?.bytes, 2 * GiB)
        XCTAssertEqual(growth?.itemIDs, [cache.id])
        XCTAssertTrue(growth?.title.contains("2.0 GiB") == true)

        var used = usage
        used.last["SlowApp"] = t - 2 * 86400
        XCTAssertNil(make(items: [cache], usage: used, capacity: history).first { $0.signal == "growth" })

        let running = live(t, rows: [row(owner: "SlowApp", memory: GiB, cpu: 0)])
        XCTAssertNil(
            make(items: [cache], live: running, usage: usage, capacity: history).first { $0.signal == "growth" })

        let small = CapacityDay(
            at: t, cells: [CapacityCell(ownerKey: ownerKey, owner: "SlowApp", kind: kind, bytes: GiB + 200 * MiB, days: 2)])
        XCTAssertNil(
            make(items: [cache], usage: usage, capacity: CapacityHistory(days: [old, small])).first {
                $0.signal == "growth"
            })

        let partial = CapacityDay(
            at: t, scope: latest.scope, partial: true,
            cells: [CapacityCell(ownerKey: ownerKey, owner: "SlowApp", kind: kind, bytes: 3 * GiB, days: 2)])
        XCTAssertNil(
            make(items: [cache], usage: usage, capacity: CapacityHistory(days: [old, partial])).first {
                $0.signal == "growth"
            })

        let changedScope = CapacityDay(
            at: t, scope: "other",
            cells: [CapacityCell(ownerKey: ownerKey, owner: "SlowApp", kind: kind, bytes: 3 * GiB, days: 2)])
        XCTAssertNil(
            make(items: [cache], usage: usage, capacity: CapacityHistory(days: [old, changedScope])).first {
                $0.signal == "growth"
            })
    }

    func testRepeatedRegenerationReplacesSingleRegrowthAdvice() throws {
        let path = folder.appendingPathComponent("A/node_modules").path
        let current = item(
            owner: "A", kind: .pnpm, bytes: 2 * GiB, path: path, name: "node_modules",
            cleanup: .dependencies, modified: t - 2 * 86400)
        let record = TrashRecord(
            source: path, destination: "/tmp/trash", identity: FileIdentity(folder.path)!,
            parentID: FileIdentity(folder.path)!, stamp: current.stamp, files: current.files)
        let events = [
            Activity("trash", "A · node_modules", "ゴミ箱に移動しました。", bytes: 2 * GiB, record: record, at: t - 20 * 86400),
            Activity("trash", "A · node_modules", "ゴミ箱に移動しました。", bytes: 2 * GiB, record: record, at: t - 3 * 86400),
        ]
        let advice = make(items: [current], events: events)
        let churn = advice.first { $0.signal == "churn" }
        XCTAssertNotNil(churn)
        XCTAssertEqual(churn?.type, .inspect)
        XCTAssertEqual(churn?.confidence, "高")
        XCTAssertTrue(churn?.title.contains("繰り返し再生成") == true)
        XCTAssertNil(advice.first { $0.id.hasPrefix("again-") })

        let restored = Activity(
            "trash", "A · node_modules", "ゴミ箱に移動しました。", bytes: 2 * GiB, record: record, at: t - 1 * 86400)
        var onlyRestored = events
        onlyRestored[1].restored = true
        XCTAssertNil(make(items: [current], events: onlyRestored).first { $0.signal == "churn" })
        _ = restored
    }

    func testOrphanAdviceFindsStaleAppDataWhoseAppIsNotInstalled() {
        let installedSource = appSource("com.test.installed")
        let installedApp = item(
            owner: "Installed", kind: .application, bytes: 400 * MiB,
            path: folder.appendingPathComponent("Installed.app").path, source: installedSource)
        let installedData = item(
            owner: "Installed", kind: .support, bytes: 400 * MiB, source: installedSource)
        let toolSource = Classification.resource(.tool, "Gone", "既知の保存先名で判定", confidence: .medium)
        let gone = item(owner: "Gone", kind: .support, bytes: 400 * MiB, source: toolSource)
        let recentSource = Classification.resource(.tool, "RecentGone", "既知の保存先名で判定", confidence: .medium)
        let recent = item(
            owner: "RecentGone", kind: .support, bytes: 400 * MiB, source: recentSource, accessed: t - 2 * 86400,
            modified: t - 2 * 86400)
        let runningSource = Classification.resource(.tool, "RunningGone", "既知の保存先名で判定", confidence: .medium)
        let running = item(owner: "RunningGone", kind: .support, bytes: 400 * MiB, source: runningSource)
        let smallSource = Classification.resource(.tool, "SmallGone", "既知の保存先名で判定", confidence: .medium)
        let small = item(owner: "SmallGone", kind: .support, bytes: 200 * MiB, source: smallSource)
        let sample = live(t, rows: [row(owner: "RunningGone", memory: 100 * MiB, cpu: 0)])
        let advice = make(
            items: [installedApp, installedData, gone, recent, running, small], live: sample)
        let orphans = advice.filter { $0.signal == "orphan" }
        XCTAssertEqual(orphans.map(\.owner), ["Gone"])
        XCTAssertEqual(orphans.first?.type, .inspect)
        XCTAssertEqual(orphans.first?.itemIDs, [gone.id])
        XCTAssertEqual(orphans.first?.bytes, 400 * MiB)

        var used = Usage()
        used.activate("Gone", at: t - 86400)
        XCTAssertTrue(make(items: [gone], usage: used).filter { $0.signal == "orphan" }.isEmpty)
    }

    func testUnusedAppAdviceUsesLastUseAndObservedSwitches() {
        let app = item(
            owner: "OldApp", kind: .application, bytes: 2 * GiB,
            path: folder.appendingPathComponent("OldApp.app").path, source: appSource("com.test.oldapp"),
            lastUse: t - 90 * 86400)
        let advice = make(items: [app])
        let unused = advice.first { $0.signal == "unused-app" }
        XCTAssertNotNil(unused)
        XCTAssertEqual(unused?.type, .inspect)
        XCTAssertEqual(unused?.owner, "OldApp")
        XCTAssertEqual(unused?.bytes, 2 * GiB)
        XCTAssertTrue(unused?.title.contains("90日以上") == true)

        let recentApp = item(
            owner: "OldApp", kind: .application, bytes: 2 * GiB,
            path: folder.appendingPathComponent("OldApp.app").path, source: appSource("com.test.oldapp"),
            lastUse: t - 10 * 86400)
        XCTAssertTrue(make(items: [recentApp]).filter { $0.signal == "unused-app" }.isEmpty)

        let running = live(t, rows: [row(owner: "OldApp", memory: GiB, cpu: 0)])
        XCTAssertTrue(make(items: [app], live: running).filter { $0.signal == "unused-app" }.isEmpty)

        let small = item(
            owner: "SmallApp", kind: .application, bytes: 500 * MiB,
            path: folder.appendingPathComponent("SmallApp.app").path, source: appSource("com.test.small"),
            lastUse: t - 90 * 86400)
        XCTAssertTrue(make(items: [small]).filter { $0.signal == "unused-app" }.isEmpty)
    }

    func testIdleMemoryAdviceNeedsLowCPUAndNoRecentActivation() {
        let owner = "IdleApp"
        let history = (0..<25).map { offset -> SamplePoint in
            SamplePoint(
                live(
                    t - Int64(24 - offset) * 60,
                    rows: [row(owner: owner, memory: 2 * GiB, cpu: 0.2, terminable: true)]))
        }
        let current = live(t, rows: [row(owner: owner, memory: 2 * GiB, cpu: 0.2, terminable: true)])
        let advice = make(live: current, samples: history)
        let idle = advice.first { $0.signal == "idle-memory" }
        XCTAssertNotNil(idle)
        XCTAssertEqual(idle?.type, .memory)
        XCTAssertEqual(idle?.owner, owner)
        XCTAssertEqual(idle?.bytes, 2 * GiB)
        XCTAssertTrue(idle?.title.contains("メモリを保持") == true)

        var recent = Usage()
        recent.activate(owner, at: t - 5 * 60)
        XCTAssertNil(make(live: current, usage: recent, samples: history).first { $0.signal == "idle-memory" })

        let busy = (0..<25).map { offset -> SamplePoint in
            SamplePoint(
                live(
                    t - Int64(24 - offset) * 60,
                    rows: [row(owner: owner, memory: 2 * GiB, cpu: 12, terminable: true)]))
        }
        XCTAssertNil(make(live: current, samples: busy).first { $0.signal == "idle-memory" })
    }

    func testSustainedBackgroundCPUAdviceNeedsAStretchAndIgnoresForegroundUse() {
        let owner = "Busy"
        var history = (0..<20).map { offset -> SamplePoint in
            SamplePoint(
                live(
                    t - Int64(19 - offset) * 60,
                    rows: [row(owner: owner, memory: 400 * MiB, cpu: 12)]))
        }
        let current = live(t, rows: [row(owner: owner, memory: 400 * MiB, cpu: 12)])
        let advice = make(live: current, samples: history)
        let load = advice.first { $0.signal == "background-cpu" }
        XCTAssertNotNil(load)
        XCTAssertEqual(load?.type, .cpu)
        XCTAssertEqual(load?.owner, owner)
        XCTAssertTrue(load?.reason.contains("12.0%") == true)

        for index in history.indices { history[index].front = owner }
        XCTAssertNil(make(live: current, samples: history).first { $0.signal == "background-cpu" })

        for index in history.indices { history[index].front = nil }
        var recent = Usage()
        recent.activate(owner, at: t)
        XCTAssertNil(make(live: current, usage: recent, samples: history).first { $0.signal == "background-cpu" })

        let brief = Array(history.prefix(6))
        XCTAssertNil(make(live: current, samples: brief).first { $0.signal == "background-cpu" })
    }
}
