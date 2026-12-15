import Metrics
import XCTest

@testable import StrataCore

final class TestTrash: Recycler {
    let directory: URL
    init(_ directory: URL) { self.directory = directory }
    func send(_ url: URL) throws -> URL {
        let next = directory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.moveItem(at: url, to: next)
        return next
    }
}

class TempCase: XCTestCase {
    let fm = FileManager.default
    var root: URL!
    var folder: URL { root.appendingPathComponent("sandbox") }
    var checkpoint: URL { root.appendingPathComponent("recycle") }
    var service: CleanupService { CleanupService(recycler: TestTrash(checkpoint)) }
    override func setUpWithError() throws {
        let paths = try XCTUnwrap(realpath(fm.temporaryDirectory.path, nil))
        defer { free(paths) }
        root = URL(fileURLWithPath: String(cString: paths)).appendingPathComponent(
            "Strata-tests-" + UUID().uuidString)
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        try fm.createDirectory(at: checkpoint, withIntermediateDirectories: true)
    }
    override func tearDownWithError() throws { try fm.removeItem(at: root) }
    @discardableResult
    func file(_ relative: String, _ bytes: Int = 6144) throws -> URL {
        let path = folder.appendingPathComponent(relative)
        try fm.createDirectory(at: path.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data(repeating: 62, count: bytes).write(to: path)
        return path
    }
    func scan() throws -> ScanResult {
        var options = Settings()
        options.folders = [folder.path]
        return try StorageScanner().run(settings: options, includeDefaults: false)
    }
    func setupNode(_ name: String = "App") throws -> StorageItem {
        try file(name + "/package.json")
        try file(name + "/pnpm-lock.yaml")
        try file(name + "/node_modules/.pnpm/a/file.txt")
        return try XCTUnwrap(scan().items.first { $0.owner == name && $0.kind == .pnpm })
    }
}
final class ScannerTests: TempCase {
    func testDimensionsAndLinks() throws {
        let one = try setupNode("赤いプロジェクト")
        XCTAssertEqual(one.cleanup, .dependencies)
        try file("Another/package.json")
        try file("Another/package-lock.json")
        let a = try file("Another/node_modules/file.bin", 13584)
        let second = folder.appendingPathComponent("赤いプロジェクト/node_modules/shared.bin")
        try fm.linkItem(at: a, to: second)
        try fm.createSymbolicLink(at: folder.appendingPathComponent("recursive"), withDestinationURL: folder)
        try file("Another/public/movie.mp4")
        let result = try scan()
        XCTAssertEqual(result.files, 8)
        XCTAssertEqual(result.links, 1)
        XCTAssertEqual(result.skipped, 0)
        XCTAssertEqual(result.items.count, Set(result.items.map(\.id)).count)
        XCTAssertTrue(result.items.contains { $0.kind == .media })
        let linked = result.items.filter { $0.shared > 0 }
        XCTAssertEqual(linked.count, 2)
        let media = try XCTUnwrap(result.items.first { $0.kind == .media })
        var s = stat()
        XCTAssertEqual(lstat(a.path, &s), 0)
        XCTAssertEqual(result.total, media.bytes * 6 + UInt64(s.st_blocks) * 512)
        XCTAssertEqual(result.items.filter { $0.kind == .pnpm }.count, 1)
        XCTAssertEqual(result.items.filter { $0.kind == .npm }.count, 1)
        XCTAssertGreaterThan(one.accessed ?? 0, 0)
        XCTAssertEqual(one.days, 1)
    }

    func testRestoreAndConflict() throws {
        let item = try setupNode()
        let event = try service.send(item)
        XCTAssertFalse(fm.fileExists(atPath: item.path))
        XCTAssertTrue(fm.fileExists(atPath: folder.appendingPathComponent("App/package.json").path))
        try fm.createDirectory(atPath: item.path, withIntermediateDirectories: false)
        XCTAssertThrowsError(try service.restore(event))
        try fm.removeItem(atPath: item.path)
        _ = try service.restore(event)
        XCTAssertEqual(FileIdentity(item.path), item.identity)
        XCTAssertThrowsError(try service.restore(event))
    }

    func testModifiedBusyReplacedAndProtected() throws {
        let item = try setupNode()
        let a = try FileHandle(forReadingFrom: URL(fileURLWithPath: item.path + "/.pnpm/a/file.txt"))
        XCTAssertTrue(service.review([item]).lines[0].block?.contains("使用中") == true)
        try a.close()
        try file("App/node_modules/changed")
        XCTAssertThrowsError(try service.send(item))
        let path = URL(fileURLWithPath: item.path)
        try fm.moveItem(at: path, to: checkpoint.appendingPathComponent("moved"))
        try fm.createSymbolicLink(at: path, withDestinationURL: checkpoint)
        XCTAssertThrowsError(try service.send(item))
        let src = try XCTUnwrap(scan().items.first { $0.kind == .sources && $0.owner == "App" })
        XCTAssertNil(src.cleanup)
        XCTAssertFalse(service.review([src]).allowed)
        XCTAssertTrue(fm.fileExists(atPath: checkpoint.appendingPathComponent("moved/changed").path))
    }

    func testCancelAndDuplicateRoot() throws {
        try file("Demo/.git/HEAD")
        var options = Settings()
        options.folders = [folder.path, folder.path, folder.path + "/Demo"]
        let scan = try StorageScanner().run(settings: options, includeDefaults: false)
        XCTAssertEqual(scan.items.count, 1)
        let scanner = StorageScanner()
        scanner.cancel()
        XCTAssertThrowsError(try scanner.run(settings: options, includeDefaults: false))
    }
}

extension ScannerTests {
    func testDrillingIntoGroupedFilesKeepsTheChosenCategoryAndExcludesStandaloneRows() throws {
        let log = try file("App/output/current.log")
        try file("App/output/movie.mov")
        try file("App/logs/excluded.log")
        try file("App/other/more.jsonl")
        try file("App/output/readme")
        try file("App/node_modules/package/in-package.log")
        try fm.createSymbolicLink(at: folder.appendingPathComponent("App/output/link.log"), withDestinationURL: log)
        let result = try scan()
        let group = try XCTUnwrap(result.items.first { $0.kind == .logs && $0.partial })
        XCTAssertEqual(group.files, 2)
        let listing = try Inspector.inspect(group, components: [])
        XCTAssertEqual(Set(listing.rows.map(\.name)), Set(["output", "other"]))
        XCTAssertEqual(listing.total, group.bytes)
        let nested = try Inspector.inspect(group, components: ["output"])
        XCTAssertEqual(nested.rows.map(\.name), ["current.log"])
        let project = try XCTUnwrap(result.items.first { $0.kind == .documents })
        XCTAssertEqual(try Inspector.inspect(project, components: ["output"]).rows.map(\.name), ["readme"])
    }

    func testFileAgesCountOnlyAllocatedBytesWithBothOldReadAndWriteTimes() throws {
        let reference = epoch
        let rows = [(12, 12), (46, 70), (97, 121), (90, 2), (9, 210), (184, 186)]
        for (i, record) in rows.enumerated() {
            let p = try file("Workspace/Files/\(i).bin")
            var times = [
                timeval(tv_sec: Int(reference) - record.0 * 86400, tv_usec: 0),
                timeval(tv_sec: Int(reference) - record.1 * 86400, tv_usec: 0),
            ]
            XCTAssertEqual(utimes(p.path, &times), 0)
        }
        let files = try scan().items
        let selected = try XCTUnwrap(files.first)
        let unit = selected.bytes / 6
        XCTAssertGreaterThan(unit, 0)
        let data = try XCTUnwrap(InactiveBytes.sum(files))
        XCTAssertEqual(data.atLeast7d, unit * 5)
        XCTAssertEqual(data.atLeast30d, unit * 3)
        XCTAssertEqual(data.atLeast90d, unit * 2)
        XCTAssertEqual(data.atLeast180d, unit)
        XCTAssertEqual(data.unknown, 0)
        let details = try Inspector.inspect(selected, components: [])
        XCTAssertEqual(details.rows.first?.inactiveBytes.atLeast30d, unit * 3)
    }
}
