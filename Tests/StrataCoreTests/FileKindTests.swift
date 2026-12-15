import Foundation
import XCTest

@testable import StrataCore

final class FileKindTests: TempCase {
    func testMetadataPartitionsLeaveOnlyUnrecognizedFilesAndAreNotCleanupAuthority() throws {
        let samples: [(String, Kind)] = [
            ("run.EXE", .executables), ("lib.dylib", .libraries), ("helper.dll", .libraries),
            ("lib.so.1.2", .libraries), ("code.py", .code), ("INDEX.tsx", .code), ("README", .documents),
            ("notes.Md", .documents), ("library.sqlite", .database), ("library.sqlite-wal", .database),
            ("records.JSON", .structured), ("settings.ini", .config), (".gitignore", .config),
            ("family.woff2", .fonts), ("cache.bin", .binary), ("photo.avif", .media), ("profile.zip", .archives),
            ("movie.mxf", .media), ("output.log.2", .logs), ("docs.backup", .backups), ("weights.gguf", .models),
            ("blob", .other), ("x.unknownstrataformat", .other),
        ]
        for (name, _) in samples { try file("Mixed/deep/" + name) }
        let executable = try file("Mixed/deep/tool")
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: executable.path)
        let scan = try scan()
        XCTAssertEqual(scan.indexVersion, ScanResult.currentIndexVersion)
        XCTAssertEqual(scan.files, UInt64(samples.count + 1))
        XCTAssertEqual(Set(scan.items.map(\.id)).count, scan.items.count)
        XCTAssertEqual(scan.items.filter { $0.kind == .other }.first?.files, 2)
        let expected = Dictionary(grouping: samples + [("tool", Kind.executables)], by: { $0.1 })
        XCTAssertEqual(Set(scan.items.map(\.kind)), Set(expected.keys))
        for item in scan.items {
            XCTAssertNil(item.cleanup)
            XCTAssertTrue(item.partial)
            let list = try Inspector.inspect(item, components: ["deep"])
            XCTAssertEqual(Set(list.rows.map(\.name)), Set(expected[item.kind]!.map { $0.0 }))
            XCTAssertEqual(item.bytes, list.total)
            XCTAssertEqual(try Inspector.inspect(item, components: []).total, item.bytes)
        }
    }

    func testNamesWithoutExtensionsUseStorageContextWithoutAuthorizingCleanup() throws {
        let samples: [(String, Kind)] = [
            ("Shared/Foo.framework/Versions/A/Resources/helper", .resources),
            ("Shared/Foo.framework/Versions/A/_CodeSignature/CodeResources", .metadata),
            ("Shared/.DS_Store", .metadata), ("Shared/.gitkeep", .metadata),
            ("Shared/Docker.raw", .virtual),
            ("Shared/lib/site-packages/a/DATA", .packages),
            ("Shared/Default/History", .database), ("Shared/Default/Preferences", .config),
            ("Shared/Default/Network/Cookies", .database),
            ("Shared/Default/GPUCache/index", .caches), ("Shared/Default/GPUCache/data_1", .caches),
            ("Shared/Local Storage/leveldb/CURRENT", .database),
            ("Shared/Local Storage/leveldb/LOG", .logs),
            ("Shared/db/LOCK", .database), ("Shared/db/CURRENT", .database),
            ("Shared/db/MANIFEST-0007", .database),
            ("Shared/GPUCache/notes", .other), ("Shared/notes/Default/History", .other),
            ("Shared/notes/History", .other), ("Shared/notes/index", .other),
            ("Shared/notes/LOG", .other), ("Shared/notes/LOCK", .other),
            ("Shared/CodeResources", .other), ("Shared/notes/data_1", .other),
        ]
        for (name, _) in samples { try file(name) }
        let scan = try scan()
        XCTAssertEqual(scan.files, UInt64(samples.count))
        let expected = Dictionary(grouping: samples, by: { $0.1 })
        XCTAssertEqual(Set(scan.items.map(\.kind)), Set(expected.keys))
        for item in scan.items {
            XCTAssertNil(item.cleanup)
            XCTAssertEqual(Int(item.files), expected[item.kind]?.count)
            XCTAssertEqual(try Inspector.inspect(item, components: []).total, item.bytes)
        }
    }

    func testStandaloneFilesProjectSourcesAndPackagesStayDisjoint() throws {
        try file("Space/package.json")
        try file("Space/src/header.h")
        try file("Space/src/manifest.json")
        try file("Space/node_modules/lib/file.json")
        let big = try file("Space/data/large.json")
        let handle = try FileHandle(forWritingTo: big)
        try handle.truncate(atOffset: 110 * MiB)
        try handle.close()
        let flat = try file("tool")
        try fm.setAttributes([.posixPermissions: 0o755], ofItemAtPath: flat.path)
        let scan = try scan()
        XCTAssertEqual(scan.files, 6)
        XCTAssertEqual(scan.items.first { $0.path == flat.path }?.kind, .executables)
        let project = scan.items.filter { $0.owner == "Space" }
        XCTAssertEqual(project.first { $0.kind == .sources }?.files, 1)
        XCTAssertEqual(project.first { $0.kind == .node }?.files, 1)
        XCTAssertEqual(project.first { $0.kind == .code }?.files, 1)
        XCTAssertEqual(project.filter { $0.kind == .structured }.count, 2)
        let individual = try XCTUnwrap(project.first { $0.path == big.path })
        XCTAssertFalse(individual.partial)
        let group = try XCTUnwrap(project.first { $0.kind == .structured && $0.partial })
        XCTAssertEqual(try Inspector.inspect(group, components: []).rows.map(\.name), ["src"])
        XCTAssertTrue(project.allSatisfy { $0.classification?.category == "JavaScript 系" })
    }

    func testUnfamiliarFileFormatsRemainSeparateAndRoundTripAsStrings() throws {
        for name in ["first.xyztest", "another.XYZTEST", "odd.b8c", "unknown", "data.1200", "data.fa329b56"] {
            try file("Mixed/" + name)
        }
        let result = try scan()
        let format = try XCTUnwrap(result.items.first { $0.kind.rawValue == "XYZTEST 形式" })
        XCTAssertEqual(format.classification?.purpose, "用途未判定")
        XCTAssertNil(format.cleanup)
        XCTAssertEqual(format.files, 2)
        XCTAssertEqual(try Inspector.inspect(format, components: []).rows.count, 2)
        XCTAssertEqual(result.items.first { $0.kind == .other }?.files, 3)
        XCTAssertEqual(result.items.first { $0.kind.rawValue == "B8C 形式" }?.files, 1)
        let encoded = try JSONEncoder().encode(result)
        XCTAssertEqual(
            try JSONDecoder().decode(ScanResult.self, from: encoded).items.map(\.kind), result.items.map(\.kind))
        XCTAssertEqual(String(decoding: try JSONEncoder().encode(Kind.pnpm), as: UTF8.self), #""pnpm""#)
        XCTAssertNil(Kind(rawValue: "<x> 形式"))
        XCTAssertNil(Kind(rawValue: "unknown"))
    }

    func testDeclaredAppCategoryFollowsBundleAcrossRenamesAndMatchingSupportData() {
        var index = ApplicationIndex()
        let app = index.add(
            path: "/Applications/Example.app", bundleID: "org.example.test",
            category: "public.app-category.developer-tools")
        XCTAssertEqual(app.source.category, "開発")
        XCTAssertEqual(index.find("org.example.test")?.source.category, "開発")
        XCTAssertEqual(index.find("Example")?.source.id, app.source.id)
        XCTAssertNil(index.add(path: "/Applications/Unknown.app", bundleID: nil, category: "unknown").source.category)
    }
}
