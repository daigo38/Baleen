import Metrics
import XCTest

@testable import StrataCore

final class ActionTests: TempCase {
    func testRealFinderTrashAndRestoreOnlyDisposableFolder() throws {
        let item = try setupNode("StrataFixture-" + UUID().uuidString)
        let active = CleanupService()
        let moved = try active.send(item)
        let record = try XCTUnwrap(moved.record)
        XCTAssertTrue(record.source.hasPrefix(root.path + "/"))
        XCTAssertFalse(fm.fileExists(atPath: record.source))
        XCTAssertEqual(FileIdentity(record.destination), item.identity)
        _ = try active.restore(moved)
        XCTAssertTrue(fm.fileExists(atPath: record.source + "/.pnpm/a/file.txt"))
        XCTAssertFalse(fm.fileExists(atPath: record.destination))
    }

    func testProcessIdentityAndPriorityRoundTrip() throws {
        let task = Process()
        task.executableURL = URL(fileURLWithPath: "/bin/sleep")
        task.arguments = ["60"]
        try task.run()
        defer {
            if task.isRunning { task.terminate() }
            task.waitUntilExit()
        }
        let pid = task.processIdentifier
        var p = STProcess()
        XCTAssertTrue(st_process(pid, &p))
        var row = RuntimeRow(
            pid: pid, parent: p.ppid, start: p.start, name: "Strata Test", owner: "Fixture",
            role: "test", memory: p.memory, adjustable: false)
        XCTAssertThrowsError(try ProcessPolicy.lower(row, seconds: 30))
        row.adjustable = true
        row.start += 1
        XCTAssertThrowsError(try ProcessPolicy.lower(row, seconds: 30))
        row.start = p.start
        XCTAssertEqual(st_background_state(pid), 0)
        let change = try ProcessPolicy.lower(row, seconds: 30)
        XCTAssertTrue(change.active)
        XCTAssertEqual(st_background_state(pid), 1)
        XCTAssertThrowsError(try ProcessPolicy.lower(row, seconds: 30))
        try ProcessPolicy.restore(change)
        XCTAssertFalse(change.active)
        XCTAssertEqual(st_background_state(pid), 0)
        try ProcessPolicy.restore(change)
    }

    func testTrackedFilesBlockMove() throws {
        let item = try setupNode()
        for args in [["init", "-q"], ["add", "--force", "node_modules/.pnpm/a/file.txt"]] {
            let task = Process()
            task.executableURL = URL(fileURLWithPath: "/usr/bin/git")
            task.arguments =
                [
                    "-C", folder.appendingPathComponent("App").path, "-c", "core.hooksPath=/dev/null", "-c",
                    "core.fsmonitor=false",
                ] + args
            try task.run()
            task.waitUntilExit()
            XCTAssertEqual(task.terminationStatus, 0)
        }
        let reason = service.review([item]).lines.first?.block
        XCTAssertTrue(reason?.contains("Git") == true)
        XCTAssertThrowsError(try service.send(item))
    }

    func testInspectorDoesNotTraverseSymlinkOrParent() throws {
        let item = try setupNode()
        let path = URL(fileURLWithPath: item.path)
        try fm.createSymbolicLink(at: path.appendingPathComponent("outside"), withDestinationURL: root)
        XCTAssertThrowsError(try Inspector.resolve(item, [".."]))
        XCTAssertThrowsError(try Inspector.resolve(item, [".pnpm/a"]))
        XCTAssertThrowsError(try Inspector.resolve(item, ["outside"]))
        let contents = try Inspector.inspect(item, components: [])
        XCTAssertEqual(contents.rows.map(\.name), [".pnpm"])
        XCTAssertEqual(contents.total, item.bytes)
        let child = try Inspector.inspect(item, components: [".pnpm", "a"])
        XCTAssertEqual(child.rows.first?.name, "file.txt")
        XCTAssertFalse(child.rows[0].directory)
    }

    func testMeasurementsAndTimebase() throws {
        let probe = SystemProbe()
        let start = probe.read()
        let t = mach_absolute_time()
        var base = mach_timebase_info_data_t()
        mach_timebase_info(&base)
        let nanos: UInt64 = 150_000_000
        while mach_absolute_time() - t < nanos * UInt64(base.denom) / UInt64(base.numer) { _ = getpid() }
        let current = probe.read()
        XCTAssertGreaterThan(current.physical, 0)
        XCTAssertGreaterThan(current.used, 0)
        XCTAssertLessThanOrEqual(current.used, current.physical)
        XCTAssertNil(start.cpu)
        XCTAssertTrue((0...100).contains(try XCTUnwrap(current.cpu)))
        XCTAssertTrue(current.cores.allSatisfy { (0...100).contains($0) })
        XCTAssertEqual(current.cores.count, ProcessInfo.processInfo.activeProcessorCount)
        let me = try XCTUnwrap(current.rows.first { $0.pid == getpid() })
        let cpu = try XCTUnwrap(me.cpu)
        XCTAssertGreaterThan(cpu, 0)
        XCTAssertLessThanOrEqual(cpu, 100)
        XCTAssertFalse(me.adjustable)
    }
}

extension ActionTests {
    func testPurgeVerifiesTrashLocationAndUnchangedContents() throws {
        let active = CleanupService()
        let item = try setupNode("Strata-disposable-" + UUID().uuidString)
        let other = try file("owned-sentinel")
        let outside = try service.send(item)
        XCTAssertThrowsError(try active.purgeConfirmed(outside))
        _ = try service.restore(outside)
        let moved = try active.send(item)
        let record = try XCTUnwrap(moved.record)
        defer {
            if FileIdentity(record.destination) == record.identity { _ = try? active.restore(moved) }
        }
        let added = URL(fileURLWithPath: record.destination).appendingPathComponent("changed-fixture")
        try Data([0, 1, 2]).write(to: added)
        XCTAssertThrowsError(try active.purgeConfirmed(moved))
        XCTAssertTrue(fm.fileExists(atPath: added.path))
        _ = try active.restore(moved)
        let newItem = try XCTUnwrap(scan().items.first { $0.id == item.id })
        let again = try active.send(newItem)
        if let r = again.record {
            defer {
                if FileIdentity(r.destination) == r.identity { _ = try? active.restore(again) }
            }
            XCTAssertTrue(r.source.hasPrefix(root.path + "/"))
            let result = try active.purgeConfirmed(again)
            XCTAssertEqual(result.action, "purge")
            XCTAssertTrue(fm.fileExists(atPath: other.path))
            XCTAssertNil(FileIdentity(r.destination))
            XCTAssertThrowsError(try active.purgeConfirmed(again))
        } else {
            XCTFail("No receipt")
        }
    }
}

extension ActionTests {
    func testNavigationRoutesAllowOnlyKnownViewsAndExactIDs() throws {
        let id = String(repeating: "7e", count: 10)
        let paths: [AppRequest] =
            [.review([id]), .process(728, 90_071_234), .item(id)] + PlanMetric.allCases.map(AppRequest.plan)
        for request in paths {
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(AppRequest(url), request)
        }
        for route in [
            "trash/" + id, "purge/" + id, "quit/728/90071234", "review/" + id + "?delete=true",
            "review/" + id + "," + id,
            "plan/", "plan/inspect", "plan/cpu/quit", "plan/memory?apply=true",
            "review/not-an-id", "process/0/1", "process/9/0", "process/9/1234/lower", "item/" + id + "/other",
            "item/" + id + "%0A", "item/" + id + "#move",
        ] {
            let url = try XCTUnwrap(URL(string: "strata-local://" + route))
            XCTAssertNil(AppRequest(url))
        }
        XCTAssertNil(AppRequest.item("../work").url)
    }
}

extension ActionTests {
    func testReceiptFailureImmediatelyRestoresWithoutOverwriting() throws {
        let item = try setupNode()
        var destination: String?
        XCTAssertThrowsError(
            try service.send(
                item,
                journal: { event in
                    destination = event.record?.destination
                    XCTAssertNil(FileIdentity(item.path))
                    throw Failure("Test journal error")
                }))
        XCTAssertNil(FileIdentity(try XCTUnwrap(destination)))
        XCTAssertEqual(FileIdentity(item.path), item.identity)
        XCTAssertTrue(fm.fileExists(atPath: item.path + "/.pnpm/a/file.txt"))
    }
}
