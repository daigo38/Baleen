import Metrics
import XCTest

@testable import StrataCore

final class StoreTests: TempCase {
    func testExclusiveScanAndAtomicPublication() throws {
        let a = LocalStore(root)
        let b = LocalStore(root)
        try a.prepare()
        func write() throws {
            let lease = try a.acquireScan()
            defer { withExtendedLifetime(lease) {} }
            XCTAssertThrowsError(try b.acquireScan())
            try a.write(Settings(), "settings")
            try a.write(try scan(), "scan")
            let first = a.scanVersion
            XCTAssertNotNil(first)
            XCTAssertEqual(first, b.scanVersion)
            _ = try file("A/readme")
            try a.write(try scan(), "scan")
            XCTAssertNotEqual(first, a.scanVersion)
        }
        try write()
        let next = try b.acquireScan()
        try withExtendedLifetime(next) { XCTAssertThrowsError(try a.acquireScan()) }
        let saved: ScanResult? = try b.read("scan")
        XCTAssertEqual(saved?.files, 1)
        let settings: Settings? = try b.read("settings")
        XCTAssertNotNil(settings)
        XCTAssertNil(settings?.pins)
        var custom = Settings()
        custom.pins = []
        try a.write(custom, "settings")
        XCTAssertEqual(try b.read("settings", as: Settings.self)?.pins, [])
        try Data("invalid".utf8).write(to: a.state.appendingPathComponent("settings.json"))
        XCTAssertThrowsError(try b.read("settings", as: Settings.self))
        let attrs = try fm.attributesOfItem(atPath: a.state.path)
        XCTAssertEqual((attrs[.posixPermissions] as? NSNumber)?.intValue, 0o700)
    }

    func testLogsAreLocalAndRotationOnlyRemovesOwnedExpiredFiles() throws {
        let store = LocalStore(root)
        try store.prepare()
        let expired = store.logs.appendingPathComponent("app-2025-01-01.jsonl")
        let retained = store.logs.appendingPathComponent("error-2025-01-01.jsonl")
        let unrelated = store.logs.appendingPathComponent("app-unrelated.jsonl")
        for f in [expired, retained, unrelated] {
            try Data("log".utf8).write(to: f)
            try fm.setAttributes([.modificationDate: Date(timeIntervalSinceNow: -120000)], ofItemAtPath: f.path)
        }
        store.log("Example", level: "error", ["count": 3])
        store.rotate()
        XCTAssertFalse(fm.fileExists(atPath: expired.path))
        XCTAssertTrue(fm.fileExists(atPath: retained.path))
        XCTAssertTrue(fm.fileExists(atPath: unrelated.path))
        let names = try fm.contentsOfDirectory(atPath: store.logs.path)
        XCTAssertEqual(names.count, 4)
        for name in names where ![retained.lastPathComponent, unrelated.lastPathComponent].contains(name) {
            let row = try Data(contentsOf: store.logs.appendingPathComponent(name))
            let value = try XCTUnwrap(JSONSerialization.jsonObject(with: row) as? [String: Any])
            XCTAssertEqual(value["service"] as? String, "strata")
            XCTAssertEqual(value["level"] as? String, "error")
            XCTAssertEqual(value["count"] as? Int, 3)
        }
    }

    func testReleasesAndNewFoldersRemainVisibleInBothChangeDimensions() throws {
        try file("A/work.log", 16384)
        try file("A/image.png", 8192)
        var before = try scan()
        before.at -= 10
        try fm.removeItem(at: folder.appendingPathComponent("A/work.log"))
        try file("B/video.mp4", 65536)
        var current = try scan()
        current.compare(with: before)
        let difference = try XCTUnwrap(current.comparison)
        let delta = Int64(current.total) - Int64(before.total)
        XCTAssertEqual(difference.owners.reduce(0) { $0 + $1.delta }, delta)
        XCTAssertEqual(difference.kinds.reduce(0) { $0 + $1.delta }, delta)
        XCTAssertTrue(difference.kinds.contains { $0.label == "ログ" && $0.delta < 0 && $0.after == 0 })
        XCTAssertEqual(difference.owners.first?.label, "B")
        XCTAssertEqual(current.items.first?.delta, Int64(current.items.first!.bytes))
        XCTAssertFalse(difference.differentScope)
        var separate = try scan()
        separate.customFolders = ["/additional"]
        separate.compare(with: before)
        XCTAssertTrue(separate.comparison?.differentScope == true)
        XCTAssertNil(separate.items.first?.delta)
    }

    func testDayMaskUsesDistinctLocalDaysNotTimesOrNumberOfFiles() throws {
        let anchor = Calendar.current.startOfDay(for: Date()).addingTimeInterval(3600 * 14)
        let now = Int64(anchor.timeIntervalSince1970)
        for (i, day) in [0, 0, 3, 29, 30, 40].enumerated() {
            let url = try file("ages/entry-\(i)")
            let stamp = Int(now) - day * 86400
            let ts = timeval(tv_sec: stamp, tv_usec: 0)
            var times = [ts, ts]
            XCTAssertEqual(utimes(url.path, &times), 0)
        }
        var config = Settings()
        config.folders = [folder.path]
        let result = try StorageScanner(now: now).run(settings: config, includeDefaults: false)
        let item = try XCTUnwrap(result.items.first)
        XCTAssertEqual(item.files, 6)
        XCTAssertEqual(item.recent, 4)
        XCTAssertEqual(item.days, 3)
        XCTAssertEqual(item.dayMask, UInt32(1 | (1 << 3) | (1 << 29)))
        XCTAssertEqual(item.accessed, now)
    }

    func testActiveRuntimeInProjectBlocksMovingDependenciesEvenWithoutOpenFile() throws {
        let item = try setupNode("Active")
        let worker = root.appendingPathComponent("node")
        try fm.copyItem(at: URL(fileURLWithPath: "/bin/sleep"), to: worker)
        let process = Process()
        process.executableURL = worker
        process.currentDirectoryURL = folder.appendingPathComponent("Active")
        process.arguments = ["90"]
        try process.run()
        defer {
            if process.isRunning { process.terminate() }
            process.waitUntilExit()
        }
        let review = service.review([item])
        XCTAssertFalse(review.canProceed)
        XCTAssertTrue(review.lines.first?.block?.contains("使用中") == true)
        XCTAssertEqual(FileIdentity(item.path), item.identity)
    }

    func testCargoCacheMarkerMustBelongToTarget() throws {
        try file("Rust/Cargo.toml")
        try file("Rust/CACHEDIR.TAG")
        try file("Rust/target/artifact")
        let first = try XCTUnwrap(try scan().items.first { $0.kind == .builds })
        XCTAssertNil(first.cleanup)
        try file("Rust/target/CACHEDIR.TAG")
        let generated = try XCTUnwrap(try scan().items.first { $0.kind == .builds })
        XCTAssertEqual(generated.cleanup, .build)
    }
}
