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
        modified: Int64? = nil, lastUse: Int64? = nil, partial: Bool = false, errors: UInt32 = 0,
        idle30: UInt64 = 0
    ) -> StorageItem {
        let target = path ?? folder.appendingPathComponent(owner + "-" + kind.rawValue).path
        var stats = STStats()
        stats.bytes = bytes
        stats.logical = bytes
        stats.files = 1
        stats.accessed = accessed ?? (t - 40 * 86400)
        stats.modified = modified ?? (t - 40 * 86400)
        stats.days = 1
        stats.errors = errors
        stats.idle30 = idle30
        let bucket = Bucket(
            owner: owner, folder: folder.path, kind: kind, path: target, name: name ?? kind.rawValue,
            device: 1, cleanup: cleanup, partial: partial, identity: FileIdentity(folder.path), source: source)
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
        _ at: Int64, rows: [RuntimeRow], pressure: Pressure = .normal, free: UInt64 = 20 * GiB
    ) -> LiveSample {
        LiveSample(
            at: at, physical: 24 * GiB, used: 14 * GiB, wired: 3 * GiB, compressed: 4 * GiB, swap: 0,
            swapOut: 0, pressure: pressure, free: free, total: 512 * GiB, cpu: 10, cores: [10],
            rows: rows, skipped: 0)
    }

    private func make(
        items: [StorageItem] = [], live: LiveSample? = nil, usage: Usage = Usage(),
        capacity: CapacityHistory = CapacityHistory(), samples: [SamplePoint] = [], events: [Activity] = [],
        evidence: PressureEvidence? = nil, previousScanAt: Int64? = nil
    ) -> [Advice] {
        Advice.make(
            items, live: live, usage: usage, settings: Settings(),
            evidence: evidence ?? evidenceFor([], guardPoints: [], at: t), events: events, at: t, capacity: capacity,
            samples: samples, previousScanAt: previousScanAt)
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

    func testCapacitySnapshotMarksCellsAndDaysPartialOnlyForUnavailableRoots() throws {
        let partialCache = item(owner: "AppA", kind: .caches, bytes: 2 * GiB, partial: true)
        let errorLogs = item(owner: "AppB", kind: .logs, bytes: 2 * GiB, errors: 1)
        let clean = item(owner: "AppC", kind: .caches, bytes: 2 * GiB)
        var scan = try scan()
        scan.at = t
        scan.items = [partialCache, errorLogs, clean]
        scan.skipped = 5
        scan.unavailable = []
        let day = CapacityHistory.snapshot(scan)
        XCTAssertFalse(day.partial, "A few skipped files no longer invalidate the whole day")
        let cells = Dictionary(
            uniqueKeysWithValues: day.cells.map { ($0.owner + "|" + $0.kind, $0) })
        XCTAssertEqual(cells["AppA|" + Kind.caches.rawValue]?.partial, true)
        XCTAssertEqual(cells["AppB|" + Kind.logs.rawValue]?.partial, true)
        XCTAssertEqual(cells["AppC|" + Kind.caches.rawValue]?.partial, false)
        scan.unavailable = ["/Volumes/Missing"]
        XCTAssertTrue(CapacityHistory.snapshot(scan).partial, "Only unavailable roots invalidate the whole day")
    }

    func testCapacityCellDecodesLegacyJSONWithoutPartialFlag() throws {
        let legacy = Data(#"{"o":"owner","n":"App","k":"キャッシュ","b":1073741824,"d":3}"#.utf8)
        let cell = try JSONDecoder().decode(CapacityCell.self, from: legacy)
        XCTAssertFalse(cell.partial)
        XCTAssertEqual(cell.bytes, 1 * GiB)
        XCTAssertEqual(cell.days, 3)
        var marked = cell
        marked.partial = true
        let data = try JSONEncoder().encode(marked)
        let decoded = try JSONDecoder().decode(CapacityCell.self, from: data)
        XCTAssertTrue(decoded.partial)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        XCTAssertEqual(json["p"] as? Bool, true)
        XCTAssertEqual(json["o"] as? String, "owner")
    }

    func testGrowthComparesCleanCellsEvenWhenOtherCellsArePartial() {
        let cleanKey = "app-clean"
        let old = CapacityDay(
            at: t - 10 * 86400,
            cells: [
                CapacityCell(ownerKey: cleanKey, owner: "Clean", kind: Kind.caches.rawValue, bytes: GiB),
                CapacityCell(ownerKey: "other", owner: "Other", kind: Kind.caches.rawValue, bytes: GiB),
            ])
        let latest = CapacityDay(
            at: t,
            cells: [
                CapacityCell(ownerKey: cleanKey, owner: "Clean", kind: Kind.caches.rawValue, bytes: 4 * GiB),
                CapacityCell(
                    ownerKey: "other", owner: "Other", kind: Kind.caches.rawValue, bytes: 4 * GiB, partial: true),
            ])
        let growth = CapacityHistory(days: [old, latest]).growth(at: t)
        XCTAssertEqual(growth.map(\.ownerKey), [cleanKey])

        let partialBaseline = CapacityDay(
            at: t - 10 * 86400,
            cells: [
                CapacityCell(
                    ownerKey: cleanKey, owner: "Clean", kind: Kind.caches.rawValue, bytes: GiB, partial: true)
            ])
        let latestOnly = CapacityDay(
            at: t,
            cells: [CapacityCell(ownerKey: cleanKey, owner: "Clean", kind: Kind.caches.rawValue, bytes: 4 * GiB)])
        XCTAssertTrue(CapacityHistory(days: [partialBaseline, latestOnly]).growth(at: t).isEmpty)
    }

    func testSurgeDetectsActiveRunningAppFolderGrowth() {
        var cache = item(owner: "Active", kind: .caches, bytes: 3 * GiB)
        cache.delta = Int64(2 * GiB)
        var usage = Usage()
        usage.activate("Active", at: t - 60)
        let running = live(t, rows: [row(owner: "Active", memory: GiB, cpu: 1)])
        let advice = make(items: [cache], live: running, usage: usage, previousScanAt: t - 3600)
        let surge = advice.first { $0.signal == "surge" }
        XCTAssertNotNil(surge, "Running apps are not excluded from surge detection")
        XCTAssertEqual(surge?.id, "surge-" + cache.id)
        XCTAssertEqual(surge?.type, .inspect)
        XCTAssertEqual(surge?.owner, "Active")
        XCTAssertEqual(surge?.kind, Kind.caches.rawValue)
        XCTAssertEqual(surge?.itemIDs, [cache.id])
        XCTAssertEqual(surge?.bytes, 2 * GiB)
        XCTAssertEqual(surge?.confidence, "中")
        XCTAssertTrue(surge?.title.contains("急増") == true)
        XCTAssertTrue(surge?.reason.contains("1.0 GiB") == true)
        XCTAssertTrue(surge?.reason.contains("3.0 GiB") == true)
        XCTAssertTrue(surge?.reason.contains("1時間") == true)
        XCTAssertNil(advice.first { $0.id == "inspect-" + cache.id })
    }

    func testSurgeRespectsThresholdsAndExclusions() {
        func surgeFor(
            owner: String = "Big", kind: Kind = .caches, bytes: UInt64, delta: Int64,
            partial: Bool = false, errors: UInt32 = 0, cleanup: Cleanup? = nil
        ) -> Advice? {
            var value = item(
                owner: owner, kind: kind, bytes: bytes, cleanup: cleanup, partial: partial, errors: errors)
            value.delta = delta
            return Advice.make(
                [value], live: nil, usage: Usage(), settings: Settings(),
                evidence: evidenceFor([], guardPoints: [], at: t), at: t
            ).first { $0.signal == "surge" }
        }
        XCTAssertEqual(surgeFor(bytes: 1 * GiB, delta: Int64(1 * GiB))?.confidence, "中")
        XCTAssertNil(surgeFor(bytes: 512 * MiB, delta: Int64(512 * MiB)))
        XCTAssertNil(surgeFor(bytes: 5 * GiB, delta: Int64(1 * GiB)), "Under 50% and under 3 GiB absolute jump")
        XCTAssertEqual(surgeFor(bytes: 13 * GiB, delta: Int64(3 * GiB))?.confidence, "高")
        XCTAssertNil(surgeFor(bytes: 5 * GiB, delta: Int64(2 * GiB), partial: true))
        XCTAssertNil(surgeFor(bytes: 5 * GiB, delta: Int64(2 * GiB), errors: 2))
        XCTAssertNil(
            surgeFor(
                owner: "App", kind: .application, bytes: 5 * GiB, delta: Int64(4 * GiB)),
            "Applications themselves are not treated as surge folders")

        var ignored = item(owner: "Ignored", kind: .caches, bytes: 5 * GiB)
        ignored.delta = Int64(2 * GiB)
        var settings = Settings()
        settings.ignore = [ignored.id]
        let ignoredAdvice = Advice.make(
            [ignored], live: nil, usage: Usage(), settings: settings,
            evidence: evidenceFor([], guardPoints: [], at: t), at: t)
        XCTAssertNil(ignoredAdvice.first { $0.signal == "surge" })

        let eligible = surgeFor(
            owner: "Old", kind: .pnpm, bytes: 5 * GiB, delta: Int64(2 * GiB), cleanup: .dependencies)
        XCTAssertNil(eligible, "Items already eligible for cleanup are left to the cleanup advice")
    }

    func testSurgeEmitsAtMostTwoLargestAndReplacesGenericHeavyInspect() {
        func itemWithDelta(_ owner: String, added: UInt64) -> StorageItem {
            var value = item(owner: owner, kind: .caches, bytes: added + GiB)
            value.delta = Int64(added)
            return value
        }
        let first = itemWithDelta("One", added: 4 * GiB)
        let second = itemWithDelta("Two", added: 3 * GiB)
        let third = itemWithDelta("Three", added: 2 * GiB)
        let advice = make(items: [third, first, second])
        let surges = advice.filter { $0.signal == "surge" }
        XCTAssertEqual(surges.map(\.owner), ["One", "Two"])
        for surge in surges {
            for id in surge.itemIDs {
                XCTAssertNil(advice.first { $0.id == "inspect-" + id })
            }
        }
        let large = item(owner: "Large", kind: .caches, bytes: 5 * GiB)
        let other = make(items: [large])
        XCTAssertNotNil(other.first { $0.id == "inspect-" + large.id })
    }

    func testSurgeDoesNotDuplicateGrowthForSameOwnerAndKind() {
        var cache = item(owner: "SlowApp", kind: .caches, bytes: 3 * GiB)
        cache.delta = Int64(2 * GiB)
        let ownerKey = cache.ownerKey
        let old = CapacityDay(
            at: t - 10 * 86400,
            cells: [CapacityCell(ownerKey: ownerKey, owner: "SlowApp", kind: Kind.caches.rawValue, bytes: GiB, days: 2)])
        let latest = CapacityDay(
            at: t,
            cells: [
                CapacityCell(
                    ownerKey: ownerKey, owner: "SlowApp", kind: Kind.caches.rawValue, bytes: 3 * GiB, days: 2)
            ])
        var usage = Usage()
        usage.last["SlowApp"] = t - 40 * 86400
        let advice = make(items: [cache], usage: usage, capacity: CapacityHistory(days: [old, latest]))
        let matching = advice.filter {
            $0.owner == "SlowApp" && $0.kind == Kind.caches.rawValue
                && ($0.signal == "growth" || $0.signal == "surge")
        }
        XCTAssertEqual(matching.count, 1)
        XCTAssertEqual(matching.first?.signal, "growth")
    }

    func testStaleHoardDetectsMostlyUntouchedLargeFolder() {
        let stale = item(owner: "LogApp", kind: .logs, bytes: 5 * GiB, modified: t - 2 * 86400, idle30: 4 * GiB)
        let advice = make(items: [stale])
        let hoard = advice.first { $0.signal == "stale-hoard" }
        XCTAssertNotNil(hoard)
        XCTAssertEqual(hoard?.id, "stale-hoard-" + stale.id)
        XCTAssertEqual(hoard?.type, .inspect)
        XCTAssertEqual(hoard?.owner, "LogApp")
        XCTAssertEqual(hoard?.kind, Kind.logs.rawValue)
        XCTAssertEqual(hoard?.itemIDs, [stale.id])
        XCTAssertEqual(hoard?.bytes, 4 * GiB)
        XCTAssertEqual(hoard?.confidence, "中")
        XCTAssertTrue(hoard?.title.contains("古いデータが蓄積") == true)
        XCTAssertTrue(hoard?.reason.contains("80%") == true)
        XCTAssertTrue(hoard?.reason.contains("4.0 GiB") == true)
        XCTAssertNil(advice.first { $0.id == "inspect-" + stale.id })

        let below = item(
            owner: "LogB", kind: .logs, bytes: 5 * GiB, modified: t - 2 * 86400, idle30: 4 * GiB - 1 * MiB)
        XCTAssertNil(make(items: [below]).first { $0.signal == "stale-hoard" })

        let small = item(owner: "LogC", kind: .logs, bytes: 1536 * MiB, idle30: 1400 * MiB)
        XCTAssertNil(make(items: [small]).first { $0.signal == "stale-hoard" })

        let eligibleStale = item(
            owner: "Eligible", kind: .logs, bytes: 5 * GiB, cleanup: .cache, accessed: t - 40 * 86400,
            modified: t - 40 * 86400, idle30: 4 * GiB)
        XCTAssertNil(make(items: [eligibleStale]).first { $0.signal == "stale-hoard" })

        var surged = item(
            owner: "Cache", kind: .caches, bytes: 6 * GiB, modified: t - 2 * 86400, idle30: 5 * GiB)
        surged.delta = Int64(4 * GiB)
        let surgedAdvice = make(items: [surged])
        XCTAssertNotNil(surgedAdvice.first { $0.signal == "surge" })
        XCTAssertNil(surgedAdvice.first { $0.signal == "stale-hoard" })
    }

    func testMemoryLeakDetectsSustainedMonotonicIncrease() {
        let owner = "Leaky"
        let count = 25
        let spacing: Int64 = 480
        let start = t - Int64(count - 1) * spacing
        var samples: [SamplePoint] = []
        for index in 0..<count {
            let when = start + Int64(index) * spacing
            let memory = 2 * GiB + UInt64(index) * (2 * GiB / UInt64(count - 1))
            samples.append(
                SamplePoint(live(when, rows: [row(owner: owner, memory: memory, cpu: 2.0)])))
        }
        let currentMemory = samples.last?.memoryTop[owner] ?? 0
        let current = live(t, rows: [row(owner: owner, memory: currentMemory, cpu: 2.0)])
        let advice = make(live: current, samples: samples)
        let leak = advice.first { $0.signal == "memory-leak" }
        XCTAssertNotNil(leak)
        XCTAssertEqual(leak?.id, "memory-leak-" + key(owner))
        XCTAssertEqual(leak?.type, .memory)
        XCTAssertEqual(leak?.owner, owner)
        XCTAssertEqual(leak?.confidence, "中")
        XCTAssertTrue((leak?.bytes ?? 0) >= 512 * MiB)
        XCTAssertTrue(leak?.title.contains("メモリ使用量が増え続けています") == true)
        XCTAssertTrue(leak?.reason.contains("1時間あたり約") == true)
        XCTAssertTrue(leak?.reason.contains("解放されていません") == true)
    }

    func testMemoryLeakIgnoresSpikeThenRelease() {
        let owner = "Spiky"
        let count = 25
        let spacing: Int64 = 480
        let start = t - Int64(count - 1) * spacing
        var samples: [SamplePoint] = []
        for index in 0..<count {
            let when = start + Int64(index) * spacing
            let memory: UInt64 = (12..<19).contains(index) ? 8 * GiB : 2 * GiB
            samples.append(
                SamplePoint(live(when, rows: [row(owner: owner, memory: memory, cpu: 2.0)])))
        }
        let current = live(t, rows: [row(owner: owner, memory: 2 * GiB, cpu: 2.0)])
        XCTAssertNil(make(live: current, samples: samples).first { $0.signal == "memory-leak" })
    }

    func testPressureSpikeDetectsJumpBeforeWarningAndReplacesPressureAdvice() {
        let owner = "Spiky"
        func point(_ when: Int64, _ pressure: Pressure, _ memory: UInt64) -> SamplePoint {
            SamplePoint(live(when, rows: [row(owner: owner, memory: memory, cpu: 2.0)], pressure: pressure))
        }
        let transition = t - 600
        let samples = [
            point(transition - 600, .normal, 2 * GiB),
            point(transition - 300, .normal, 2 * GiB),
            point(transition - 60, .normal, 2 * GiB),
            point(transition, .warning, 5 * GiB),
            point(transition + 60, .warning, 5 * GiB + 512 * MiB),
        ]
        let current = live(t, rows: [row(owner: owner, memory: 5 * GiB, cpu: 2.0)], pressure: .warning)
        let evidence = PressureEvidence(points: samples, source: "Strata", now: t)
        XCTAssertEqual(evidence.groups.first?.owner, owner)
        let advice = make(live: current, samples: samples, evidence: evidence)
        let spike = advice.first { $0.signal == "pressure-spike" }
        XCTAssertNotNil(spike)
        XCTAssertEqual(spike?.id, "pressure-spike-" + key(owner))
        XCTAssertEqual(spike?.type, .memory)
        XCTAssertEqual(spike?.owner, owner)
        XCTAssertEqual(spike?.bytes, 3 * GiB + 512 * MiB)
        XCTAssertEqual(spike?.confidence, "中")
        XCTAssertTrue(spike?.title.contains("メモリ圧迫の直前に急増") == true)
        XCTAssertTrue(spike?.reason.contains("検知 1 回") == true)
        XCTAssertNil(advice.first { $0.id == "pressure" }, "pressure-spike replaces the generic pressure card")
    }

    func testPressureSpikeIgnoresFlatHighUsageAndSmallJump() {
        let owner = "Flat"
        func point(_ when: Int64, _ pressure: Pressure, _ memory: UInt64) -> SamplePoint {
            SamplePoint(live(when, rows: [row(owner: owner, memory: memory, cpu: 2.0)], pressure: pressure))
        }
        let flat = (0..<6).map { index in
            point(t - Int64(6 - index) * 60, .warning, 4 * GiB)
        }
        let current = live(t, rows: [row(owner: owner, memory: 4 * GiB, cpu: 2.0)], pressure: .warning)
        XCTAssertNil(make(live: current, samples: flat).first { $0.signal == "pressure-spike" })

        let smallJump = [
            point(t - 300, .normal, 4 * GiB),
            point(t - 180, .normal, 4 * GiB),
            point(t - 60, .normal, 4 * GiB),
            point(t, .warning, 4 * GiB),
            point(t + 60, .warning, 4 * GiB + 100 * MiB),
        ]
        XCTAssertNil(make(live: current, samples: smallJump).first { $0.signal == "pressure-spike" })
    }

    func testAutoScanTriggerHandlesDailyAndStorageRule() {
        XCTAssertEqual(
            autoScanTrigger(
                at: t, scanAt: t - 86400, lastScanRequest: t - 3600, hasStorageRule: false, intervalMinutes: 60),
            .daily)
        XCTAssertNil(
            autoScanTrigger(
                at: t, scanAt: t - 86399, lastScanRequest: t - 3600, hasStorageRule: false, intervalMinutes: 60))
        XCTAssertNil(
            autoScanTrigger(
                at: t, scanAt: t - 86400, lastScanRequest: t - 3599, hasStorageRule: false, intervalMinutes: 60))
        XCTAssertNil(
            autoScanTrigger(
                at: t, scanAt: nil, lastScanRequest: 0, hasStorageRule: false, intervalMinutes: 60))
        XCTAssertEqual(
            autoScanTrigger(
                at: t, scanAt: t - 7200, lastScanRequest: t - 3600, hasStorageRule: true, intervalMinutes: 30),
            .storageRule)
    }
}
