import CryptoKit
import Foundation

public let GiB: UInt64 = 1 << 30
public let MiB: UInt64 = 1 << 20
public var epoch: Int64 { Int64(Date().timeIntervalSince1970) }
/// Resolve only a user-selected location or the OS-provided home. Paths found by scanning
/// must continue to pass safePath without resolving symlinks.
public func physicalDirectory(_ path: String) -> String? {
    guard path.hasPrefix("/"), !path.utf8.contains(0), let resolved = realpath(path, nil) else { return nil }
    defer { free(resolved) }
    guard let target = String(validatingUTF8: resolved), FileIdentity(target)?.isDir == true else { return nil }
    return target
}
private let reportedHome = FileManager.default.homeDirectoryForCurrentUser.path
public let home = physicalDirectory(reportedHome) ?? reportedHome
#if DEBUG
    public let project = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent()
#endif
public func compact(_ path: String) -> String {
    if path == home { return "~" }
    return path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path
}
public func subpath(_ path: String, in root: String) -> Bool {
    path == root || path.hasPrefix(root == "/" ? "/" : root + "/")
}
public func leaf(_ path: String) -> String { (path as NSString).lastPathComponent }
public func parent(_ path: String) -> String { (path as NSString).deletingLastPathComponent }
func key(_ s: String) -> String {
    SHA256.hash(data: Data(s.utf8)).prefix(10).map { String(format: "%02x", $0) }.joined()
}
public func number(_ n: UInt64) -> String {
    if n >= GiB { return String(format: "%.1f GiB", Double(n) / Double(GiB)) }
    if n >= MiB { return String(format: "%.1f MiB", Double(n) / Double(MiB)) }
    return "\(n / 1024) KiB"
}
public struct Failure: LocalizedError {
    public let errorDescription: String?
    public init(_ message: String) { errorDescription = message }
}

public final class LocalStore: @unchecked Sendable {
    public let root: URL
    private let serial = NSLock()
    private let fm = FileManager.default
    public static let userRoot: URL = {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let resolved =
            subpath(support.path, in: reportedHome) ? home + support.path.dropFirst(reportedHome.count) : support.path
        return URL(fileURLWithPath: resolved, isDirectory: true).appendingPathComponent("Strata", isDirectory: true)
    }()

    // Only a local source install registers its checkout. The app bundle never carries that path.
    public static let checkout: URL? = {
        #if DEBUG
            return project
        #else
            let record = userRoot.appendingPathComponent("checkout.txt")
            guard let info = FileIdentity(record.path), info.owner == getuid(), !info.link, !info.isDir,
                let path = try? String(contentsOf: record, encoding: .utf8),
                path != "/", safePath(path), FileIdentity(path)?.owner == getuid(),
                FileIdentity(path + "/Sources/StrataCore/StorageScanner.swift")?.link == false,
                FileIdentity(path + "/scripts/package.sh")?.link == false
            else { return nil }
            return URL(fileURLWithPath: path, isDirectory: true)
        #endif
    }()
    public static func protects(_ path: String) -> Bool {
        subpath(path, in: userRoot.path) || checkout.map { subpath(path, in: $0.path) } == true
    }
    static func isPrivateDirectory(_ path: String) -> Bool {
        if path == userRoot.path { return true }
        guard let checkout else { return false }
        return path == checkout.path + "/state" || path == checkout.path + "/logs"
    }
    public init(_ root: URL = LocalStore.userRoot) { self.root = root }
    public var logs: URL {
        let base = root == Self.userRoot ? Self.checkout ?? root : root
        return base.appendingPathComponent("logs", isDirectory: true)
    }
    public var state: URL { root.appendingPathComponent("state", isDirectory: true) }

    public func prepare() throws {
        for folder in [root, logs, state] {
            try fm.createDirectory(
                at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
            guard let identity = FileIdentity(folder.path), identity.owner == getuid(), identity.isDir,
                !identity.link
            else { throw Failure("保存先の所有者または種類を確認できません。") }
            let attrs = try fm.attributesOfItem(atPath: folder.path)
            guard attrs[.type] as? FileAttributeType == .typeDirectory else { throw Failure("保存先がフォルダではありません。") }
            if folder != root || root == Self.userRoot {
                try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: folder.path)
            }
        }
        rotate()
    }

    public func read<T: Decodable>(_ name: String, as: T.Type = T.self) throws -> T? {
        let file = state.appendingPathComponent(name + ".json")
        if !fm.fileExists(atPath: file.path) { return nil }
        do { return try JSONDecoder().decode(T.self, from: Data(contentsOf: file)) } catch {
            log("Cannot read \(name)", level: "error")
            throw Failure("保存したデータ（\(name)）を読み込めません。")
        }
    }

    public func write<T: Encodable>(_ object: T, _ name: String) throws {
        let file = state.appendingPathComponent(name + ".json")
        do {
            let data = try JSONEncoder().encode(object)
            try data.write(to: file, options: .atomic)
            try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path)
        } catch {
            log("Cannot write \(name)", level: "error")
            throw Failure("結果を保存できません。保存先の権限と空き容量を確認してください。")
        }
    }

    public func log(_ message: String, level: String = "info", _ values: [String: Any] = [:]) {
        serial.lock()
        defer { serial.unlock() }
        let format = ISO8601DateFormatter()
        format.timeZone = .current
        let ts = format.string(from: Date())
        var row = values
        row["ts"] = ts
        row["level"] = level
        row["service"] = "strata"
        row["message"] = message
        guard var data = try? JSONSerialization.data(withJSONObject: row) else { return }
        data.append(10)
        for name in (["error", "fatal"].contains(level) ? ["app", "error"] : ["app"]) {
            let url = logs.appendingPathComponent("\(name)-\(ts.prefix(10)).jsonl")
            let fd = open(url.path, O_WRONLY | O_APPEND | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0o600)
            if fd >= 0 {
                _ = data.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) }
                close(fd)
            }
        }
    }

    public func rotate() {
        let keys: Set<URLResourceKey> = [
            .creationDateKey, .contentModificationDateKey, .isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey,
        ]
        for url in (try? fm.contentsOfDirectory(at: logs, includingPropertiesForKeys: Array(keys))) ?? [] {
            guard let attrs = try? url.resourceValues(forKeys: keys), attrs.isRegularFile == true,
                attrs.isSymbolicLink != true, let modified = attrs.contentModificationDate
            else { continue }
            let age = -modified.timeIntervalSinceNow
            let name = url.lastPathComponent
            if name.range(of: #"^(app|error)-\d{4}-\d{2}-\d{2}\.jsonl$"#, options: .regularExpression) != nil {
                let keep =
                    name.hasPrefix("error")
                    ? age < 604800 : age < 86400 && -(attrs.creationDate ?? modified).timeIntervalSinceNow < 172800
                if !keep { try? fm.removeItem(at: url) }
            } else if ["stdout.log", "stderr.log"].contains(name), age > 604800 || (attrs.fileSize ?? 0) > 10_485_760 {
                let h = try? FileHandle(forWritingTo: url)
                try? h?.truncate(atOffset: 0)
                try? h?.close()
            }
        }
    }
}

// The CLI and GUI share a cache. A process exiting releases the advisory lock automatically.
public final class ScanLease {
    private let descriptor: Int32
    fileprivate init(_ path: String) throws {
        descriptor = open(path, O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC | O_EXLOCK | O_NONBLOCK, 0o600)
        guard descriptor >= 0 else {
            if errno == EWOULDBLOCK { throw Failure("別のスキャンか整理が進行中です。完了後にお試しください。") }
            throw Failure("スキャンの保存先を確認できません。")
        }
    }
    deinit { close(descriptor) }
}

extension LocalStore {
    public func acquireScan() throws -> ScanLease {
        try ScanLease(state.appendingPathComponent("scan.lock").path)
    }
    public var scanVersion: FileIdentity? {
        FileIdentity(state.appendingPathComponent("scan.json").path)
    }
}
