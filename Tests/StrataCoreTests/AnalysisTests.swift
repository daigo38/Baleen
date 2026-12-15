import Metrics
import XCTest

@testable import StrataCore

final class AnalysisTests: TempCase {
    private let t: Int64 = 1_800_000_000
    private func live(
        _ at: Int64, pressure: Pressure = .normal, bytes: UInt64 = GiB,
        free: UInt64 = 20 * GiB, cpu: Double = 32
    ) -> LiveSample {
        let row = RuntimeRow(
            pid: 100, parent: 2, start: 123, name: "Worker", owner: "Browser",
            role: "GPU", memory: bytes, cpu: cpu / 2, adjustable: false)
        return LiveSample(
            at: at, physical: 24 * GiB, used: 14 * GiB, wired: 3 * GiB, compressed: 4 * GiB, swap: bytes,
            swapOut: 0, pressure: pressure, free: free, total: 512 * GiB, cpu: cpu,
            cores: [cpu, cpu], rows: [row], skipped: 4)
    }
    private func synthetic(
        _ name: String = "A", bytes: UInt64 = 2 * GiB, age: Int64 = 45, modified: Int64? = nil,
        cleanup: Cleanup? = .dependencies, identity: FileIdentity? = nil, kind: Kind = .pnpm
    ) -> StorageItem {
        let path = folder.appendingPathComponent(name)
        var st = STStats()
        st.bytes = bytes
        st.logical = bytes
        st.files = 2
        st.accessed = t - age * 86400
        st.modified = modified ?? st.accessed
        return StorageItem(
            Bucket(
                owner: name, folder: path.path, kind: kind, path: path.appendingPathComponent("node_modules").path,
                name: "node_modules", device: 1, cleanup: cleanup, partial: false,
                identity: identity ?? FileIdentity(folder.path)), stats: st)
    }

    func testPressureEvidenceExcludesGapsAndReportsIndependentFreeDiskRange() throws {
        var points = [SamplePoint]()
        for index in 0..<8 {
            let when = t - 60 * Int64(index)
            let used = UInt64(index + 1) * GiB
            let free = UInt64(11 + index) * GiB
            let level: Pressure = index < 4 ? .normal : .warning
            let value = live(when, pressure: level, bytes: used, free: free)
            points.append(SamplePoint(value))
        }
        let outliers = [
            SamplePoint(live(t + 1, pressure: .critical, bytes: 40 * GiB)),
            SamplePoint(live(t - 86401, pressure: .critical, bytes: 42 * GiB)),
        ]
        let e = evidenceFor([], guardPoints: outliers + points, at: t)
        XCTAssertEqual(e.source, "Memory Guard")
        XCTAssertEqual(e.normal, 4)
        XCTAssertEqual(e.warning, 4)
        XCTAssertEqual(e.critical, 0)
        let browser = try XCTUnwrap(e.groups.first)
        XCTAssertEqual(browser.normalMedian, 5 * GiB / 2)
        XCTAssertEqual(browser.warningMedian, 13 * GiB / 2)
        XCTAssertEqual(browser.difference, Int64(4 * GiB))
        XCTAssertEqual(e.freeDisk?.firstBytes, 18 * GiB)
        XCTAssertEqual(e.freeDisk?.lastBytes, 11 * GiB)
        XCTAssertEqual(e.swap?.maximumBytes, 8 * GiB)
        let sparse = evidenceFor([points[0], points[6]], guardPoints: [], at: t)
        XCTAssertEqual(sparse.source, "Strata")
        XCTAssertNil(sparse.groups.first?.normalMedian)
        XCTAssertNil(sparse.groups.first?.difference)
        let advice = Advice.make([], live: nil, usage: Usage(), settings: Settings(), evidence: e, at: t)
        XCTAssertEqual(advice.first?.owner, "Browser")
    }

    func testSuggestionsRequireInactivityRegenerationAndAbsenceOfRecentOrRunningApps() {
        var usage = Usage()
        usage.activate("Recent", at: t - 100)
        var settings = Settings()
        let ignored = synthetic("Ignored")
        settings.ignore = [ignored.id]
        let safe = synthetic()
        let ineligible = [
            synthetic("Recent"), synthetic("New", age: 29), synthetic("Browser"),
            synthetic("Protected", cleanup: nil), synthetic("Tiny", bytes: 300),
            synthetic("Changed", modified: t - 100), ignored,
        ]
        let evidence = evidenceFor([], guardPoints: [], at: t)
        let list = Advice.make(
            ineligible + [safe], live: live(t), usage: usage, settings: settings, evidence: evidence, at: t)
        XCTAssertEqual(list.flatMap(\.itemIDs), [safe.id])
        XCTAssertEqual(list.first?.bytes, safe.bytes)
        settings.age = 60
        XCTAssertTrue(
            Advice.make([safe], live: nil, usage: usage, settings: settings, evidence: evidence, at: t).isEmpty)
    }

    func testReappearingDirectoryIsReviewedInsteadOfAutomaticallyRecommendingAnotherCleanup() throws {
        let original = try setupNode("A")
        var event = try service.send(original)
        try file("A/node_modules/second")
        let id = try XCTUnwrap(FileIdentity(original.path))
        let current = synthetic(modified: event.at + 1, identity: id)
        XCTAssertNotEqual(id, original.identity)
        let time = event.at + 55 * 86400
        func list() -> [Advice] {
            Advice.make(
                [current], live: nil, usage: Usage(), settings: Settings(),
                evidence: evidenceFor([], guardPoints: [], at: time), events: [event], at: time)
        }
        XCTAssertEqual(list().first?.type, .inspect)
        XCTAssertEqual(list().first?.itemIDs, [current.id])
        event.restored = true
        XCTAssertFalse(list().first?.id.hasPrefix("again-") ?? false)
    }

    func testRuleMustRemainAboveThresholdWithoutGapsAndOnlyFiresOncePerEpisode() {
        var evaluator = RuleEvaluator()
        var rule = Rule(
            id: UUID().uuidString, trigger: .cpu, target: "Browser", threshold: 15, seconds: 30, enabled: true,
            throttle: true)
        func check(_ elapsed: Int64, _ load: Double = 32) -> String? {
            evaluator.check(rule, sample: live(t + elapsed, cpu: load), items: nil, at: t + elapsed)
        }
        XCTAssertTrue(rule.valid)
        XCTAssertNil(check(0))
        XCTAssertNil(check(10))
        XCTAssertNil(check(45))
        XCTAssertNil(check(60))
        XCTAssertNotNil(check(75))
        XCTAssertNil(check(85))
        XCTAssertNil(check(95, 2))
        rule.last = t + 75
        XCTAssertNil(check(100))
        XCTAssertNil(check(115))
        XCTAssertNil(check(130))
        XCTAssertNil(check(675))
        XCTAssertNil(check(685))
        XCTAssertNil(check(695))
        XCTAssertNotNil(check(705))
        rule.target = ""
        XCTAssertFalse(rule.valid)
        rule.target = "Browser"
        rule.seconds = 2
        XCTAssertFalse(rule.valid)
        rule.throttle = false
        rule.threshold = 101
        XCTAssertFalse(rule.valid)
    }

    func testFreePressureAndStorageRulesUseMatchingInputs() {
        var evaluator = RuleEvaluator()
        var rule = Rule(
            id: UUID().uuidString, trigger: .free, target: "", threshold: 20, seconds: 10, enabled: true,
            throttle: false)
        XCTAssertNotNil(evaluator.check(rule, sample: live(t), items: nil, at: t))
        XCTAssertNil(evaluator.check(rule, sample: live(t + 1), items: nil, at: t + 1))
        evaluator.reset(rule.id)
        rule.trigger = .pressure
        XCTAssertNil(evaluator.check(rule, sample: live(t, pressure: .warning), items: nil, at: t))
        XCTAssertNil(evaluator.check(rule, sample: live(t + 7, pressure: .normal), items: nil, at: t + 7))
        XCTAssertNil(evaluator.check(rule, sample: live(t + 10, pressure: .critical), items: nil, at: t + 10))
        XCTAssertNotNil(evaluator.check(rule, sample: live(t + 20, pressure: .warning), items: nil, at: t + 20))
        evaluator.reset(rule.id)
        rule.trigger = .storage
        rule.target = "pnpm"
        rule.threshold = 2
        XCTAssertNil(evaluator.check(rule, sample: live(t), items: nil, at: t))
        XCTAssertNil(evaluator.check(rule, sample: nil, items: [synthetic(bytes: GiB)], at: t))
        XCTAssertNotNil(evaluator.check(rule, sample: nil, items: [synthetic()], at: t))
        evaluator.reset(rule.id)
        rule.storageOwner = "App"
        XCTAssertNil(evaluator.check(rule, sample: nil, items: [synthetic("Other")], at: t))
        XCTAssertNotNil(evaluator.check(rule, sample: nil, items: [synthetic("App")], at: t))
        XCTAssertTrue(rule.title.contains("App の pnpm"))
        rule.target = "unknown"
        XCTAssertFalse(rule.valid)
    }

    func testPlanGroupsKeepStorageReviewSeparateFromEligibleCleanup() throws {
        var sample = live(t, pressure: .warning, free: 5 * GiB)
        sample.rows[0].adjustable = true
        let clean = synthetic("Unused")
        let review = synthetic("Review", bytes: 5 * GiB, cleanup: nil, kind: .builds)
        let advice = Advice.make(
            [clean, review], live: sample, usage: Usage(), settings: Settings(),
            evidence: evidenceFor([], guardPoints: [], at: t), at: t)
        let plans = Advice.grouped(advice)
        let storage = try XCTUnwrap(plans["storage"])
        XCTAssertEqual(storage.map(\.type), [.storage, .inspect, .free])
        XCTAssertEqual(storage.filter { $0.type == .storage }.flatMap(\.itemIDs), [clean.id])
        XCTAssertEqual(plans["memory"]?.map(\.type), [.memory])
        XCTAssertEqual(plans["cpu"]?.map(\.type), [.cpu])
        XCTAssertEqual(plans.values.flatMap { $0 }.count, advice.count)
        XCTAssertEqual(Set(Advice.grouped([]).keys), ["storage", "memory", "cpu"])
    }

    func testScopedReportsOnlyIncludeSuggestionsFromTheSelectedPlan() throws {
        var sample = live(t, pressure: .warning, free: 5 * GiB)
        sample.rows[0].adjustable = true
        let history = evidenceFor([], guardPoints: [], at: t)
        let items = [synthetic()]
        func report(_ plan: PlanMetric?, displayed: [Advice]? = nil) -> Report {
            Report(
                scan: nil, selected: items, live: sample, settings: Settings(), usage: Usage(),
                evidence: history, plan: plan, displayedAdvice: displayed)
        }
        let all = report(nil)
        XCTAssertEqual(Set(all.advice.map(\.plan)), Set(PlanMetric.allCases))
        for metric in PlanMetric.allCases {
            let selected = report(metric)
            XCTAssertEqual(selected.selectedBytes, all.selectedBytes)
            XCTAssertEqual(selected.advice.map(\.id), all.advice.filter { $0.plan == metric }.map(\.id))
            XCTAssertTrue(selected.text.contains(metric.label + "の提案"))
            let encoded = try JSONSerialization.jsonObject(with: JSONEncoder().encode(selected)) as? [String: Any]
            XCTAssertEqual(encoded?["plan"] as? String, metric.rawValue)
        }
        let none = report(.cpu, displayed: [])
        XCTAssertTrue(none.advice.isEmpty)
        XCTAssertTrue(none.text.contains("現在、提案はありません"))
        let unscoped = try JSONSerialization.jsonObject(with: JSONEncoder().encode(all)) as? [String: Any]
        XCTAssertNil(unscoped?["plan"])
    }

    func testReportContainsExactSelectedTotalsAndDoesNotIncludePathsByDefault() throws {
        _ = try setupNode()
        try file("App/movie.mp4")
        let scan = try scan()
        let history = evidenceFor([], guardPoints: [], at: t)
        var usage = Usage()
        usage.activate("App", at: t - 10)
        let selected = scan.items.filter { $0.kind == .pnpm }
        let report = Report(
            scan: scan, selected: selected, live: live(t), settings: Settings(), usage: usage, evidence: history)
        XCTAssertEqual(report.selectedBytes, selected.first?.bytes)
        XCTAssertEqual(report.selectedItems, 1)
        XCTAssertEqual(report.owners.first?.label, "App")
        XCTAssertEqual(report.kinds.first?.label, "pnpm")
        XCTAssertEqual(report.intersections.first?.bytes, selected.first?.bytes)
        XCTAssertEqual(report.intersections.first?.activity.daysRepresentedByFileAtimes30d, 1)
        XCTAssertEqual(report.kinds.first?.activity.latestFileAccess, selected.first?.accessed)
        XCTAssertNotNil(report.folders.first?.folderID)
        XCTAssertEqual(report.measuredProcessesCPUPercent, 16)
        XCTAssertEqual(report.cpuPercentOfMachine, 32)
        XCTAssertEqual(report.items.first?.foregroundSwitches30d, 1)
        let data = try JSONEncoder().encode(report)
        let unwrapped = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let entries = try XCTUnwrap(unwrapped["items"] as? [[String: Any]])
        XCTAssertNil(entries.first?["path"])
        XCTAssertTrue(report.text.contains("pnpm"))
        let expanded = Report(
            scan: scan, selected: selected, live: live(t), settings: Settings(), usage: usage, evidence: history,
            paths: true)
        XCTAssertEqual(expanded.items.first?.path, selected.first?.path)
    }

    func testHistoryWindowAndForegroundCounts() {
        var u = Usage()
        u.activate("Editor", at: t - 31 * 86400)
        u.activate("Maps", at: t - 368 * 86400)
        u.activate("Editor", at: t - 600)
        u.activate("Editor", at: t)
        XCTAssertEqual(u.counts["Editor"], 2)
        XCTAssertNil(u.last["Maps"])
        XCTAssertEqual(u.last["Editor"], t)
    }
}
