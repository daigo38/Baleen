import Foundation
import Metrics

public struct Activity: Codable, Identifiable {
    public let id: String
    public let at: Int64
    public let action: String
    public let target: String
    public let message: String
    public let bytes: UInt64?
    public var record: TrashRecord?
    public var restored: Bool = false
    public var purged: Bool = false
    public var failed: Bool
    public init(
        _ action: String, _ target: String, _ message: String, bytes: UInt64? = nil,
        record: TrashRecord? = nil, failed: Bool = false, at: Int64 = epoch
    ) {
        id = UUID().uuidString
        self.at = at
        self.action = action
        self.target = target
        self.message = message
        self.bytes = bytes
        self.record = record
        self.failed = failed
    }
}

public struct TrashRecord: Codable {
    public let source: String
    public let destination: String
    public let identity: FileIdentity
    public let parentID: FileIdentity
    public let stamp: String
    public let files: UInt64
}

public struct ReviewLine: Codable {
    public var item: StorageItem
    public var warning: String
    public var block: String?
}

public struct Review: Codable {
    public var lines: [ReviewLine]
    public var bytes: UInt64
    public var allowed: Bool { !lines.isEmpty && lines.allSatisfy { $0.block == nil } }
    public var canProceed: Bool
}

public protocol Recycler {
    func send(_ url: URL) throws -> URL
}
public struct FinderTrash: Recycler {
    public init() {}
    public func send(_ url: URL) throws -> URL {
        var result: NSURL?
        try FileManager.default.trashItem(at: url, resultingItemURL: &result)
        guard let target = result as URL? else { throw Failure("ゴミ箱内の移動先を取得できませんでした。Finder で確認してください。") }
        return target
    }
}

public final class CleanupService {
    private let recycler: Recycler
    private let fm = FileManager.default
    public init(recycler: Recycler = FinderTrash()) { self.recycler = recycler }

    // Never rely on a path or permission sent from the UI or stored in an old scan.
    private func matchesPolicy(_ item: StorageItem) -> Bool {
        guard let cleanup = item.cleanup, !item.partial, !item.path.isEmpty,
            item.identity?.owner == getuid(), item.identity?.isDir == true,
            item.errors == 0, item.files > 0
        else { return false }
        let path = item.path
        let dir = parent(path)
        guard !Catalog.isRepository(path) else { return false }
        switch cleanup {
        case .cache:
            if Catalog.tools.contains(where: { $0.3 == cleanup && path == home + "/" + $0.0 }) { return true }
            if path == home + "/Library/Caches/Homebrew/downloads" { return true }
            return [home + "/Library/Caches", home + "/.cache"].contains(dir)
                && Catalog.cacheRules[leaf(path)]?.2 == cleanup
        case .derived:
            return dir == home + "/Library/Developer/Xcode/DerivedData"
                && leaf(path).range(of: #"-[a-z]{24,32}$"#, options: .regularExpression) != nil
        case .dependencies, .build:
            let rule = Catalog.artifact(path, name: leaf(path))
            return rule?.1 == cleanup && rule?.0 == item.kind && !LocalStore.protects(path)
        }
    }

    private func tracked(_ path: String) -> Bool {
        var directory = parent(path)
        var found = false
        while directory != "/" && !directory.isEmpty {
            if fm.fileExists(atPath: directory + "/.git") {
                found = true
                break
            }
            directory = parent(directory)
        }
        if !found { return false }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        proc.arguments = [
            "--no-optional-locks", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null",
            "-C", parent(path), "ls-files", "--error-unmatch", "--", leaf(path),
        ]
        proc.environment = [
            "PATH": "/usr/bin:/bin", "HOME": home, "GIT_TERMINAL_PROMPT": "0",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_LITERAL_PATHSPECS": "1",
        ]
        proc.standardInput = FileHandle.nullDevice
        proc.standardOutput = FileHandle.nullDevice
        proc.standardError = FileHandle.nullDevice
        do {
            try proc.run()
            proc.waitUntilExit()
        } catch { return true }
        return proc.terminationStatus != 1
    }

    private func openItems(_ items: [StorageItem]) -> Set<String> {
        guard !items.isEmpty else { return [] }
        var found = Set<String>()
        let paths = items.map { ($0.path, $0.id) }
        let projects = items.filter { $0.cleanup == .dependencies || $0.cleanup == .build }
        if !projects.isEmpty {
            let state = st_processes { proc, exe in
                guard let exe, proc.uid == getuid(), proc.pid != getpid(),
                    SystemProbe.isRuntime(leaf(String(cString: exe)))
                else { return }
                var buf = [CChar](repeating: 0, count: Int(MAXPATHLEN))
                guard st_cwd(proc.pid, &buf, Int32(buf.count)) else { return }
                let dir = String(cString: buf)
                for item in projects where subpath(dir, in: parent(item.path)) { found.insert(item.id) }
            }
            if state < 0 { return Set(items.map(\.id)) }
        }
        let inspected = st_open_paths { value in
            guard let value, value.pointee == 47 else { return }
            let path = String(cString: value)
            for (dir, id) in paths where subpath(path, in: dir) { found.insert(id) }
        }
        return inspected ? found : Set(items.map(\.id))
    }

    private func unchanged(_ item: StorageItem) -> String? {
        let path = item.path
        guard item.identity == FileIdentity(path), safePath(path) else { return "場所または所有者が変わりました。再スキャンしてください。" }
        guard matchesPolicy(item) else { return "再生成できることを確認できないため、保護しています。" }
        if tracked(path) { return "Git の管理対象が含まれるか、管理状態を確認できません。" }
        guard let walk = st_new(epoch) else { return "再確認のためのメモリを確保できません。" }
        defer { st_free(walk) }
        st_walk(walk, path, 0, false, nil)
        let stats = st_stats(walk, 0)
        guard !st_stopped(walk), stats.errors == 0, stats.files == item.files,
            String(stats.digest, radix: 16) == item.stamp, FileIdentity(path) == item.identity
        else {
            return "スキャン後に内容が変わりました。再スキャンしてください。"
        }
        if stats.accessed > (item.accessed ?? 0) { return "スキャン後に参照されました。再スキャンしてください。" }
        return nil
    }

    public func review(_ items: [StorageItem]) -> Review {
        let busy = openItems(items)
        var seen = Set<String>()
        var lines: [ReviewLine] = []
        for item in items where seen.insert(item.id).inserted {
            let reason = busy.contains(item.id) ? "使用中のファイルがあります。関連する作業を終了してください。" : unchanged(item)
            lines.append(ReviewLine(item: item, warning: item.cleanup?.effect ?? "保護対象です。", block: reason))
        }
        return Review(
            lines: lines, bytes: lines.reduce(0) { $0 + $1.item.bytes },
            canProceed: !lines.isEmpty && lines.allSatisfy { $0.block == nil })
    }

    public func send(_ item: StorageItem, journal: ((Activity) throws -> Void)? = nil) throws -> Activity {
        let check = review([item])
        guard check.allowed else { throw Failure(check.lines.first?.block ?? "対象を確認できません。") }
        guard let before = item.identity, let container = FileIdentity(parent(item.path)),
            container.isDir, FileIdentity(item.path) == before
        else { throw Failure("移動前にフォルダが変わりました。") }
        let url = try recycler.send(URL(fileURLWithPath: item.path))
        guard FileIdentity(item.path) == nil, FileIdentity(url.path) == before else {
            throw Failure("移動後の場所を検証できません。Finder のゴミ箱を確認してください。")
        }
        let record = TrashRecord(
            source: item.path, destination: url.path, identity: before, parentID: container, stamp: item.stamp,
            files: item.files)
        let event = Activity(
            "trash", item.owner + " · " + item.name, "ゴミ箱に移動しました。", bytes: item.bytes, record: record)
        do {
            try journal?(event)
        } catch {
            do { _ = try restore(event) } catch { throw Failure("移動先を保存できず、元の場所にも戻せません。Finder のゴミ箱を確認してください。") }
            throw Failure("復元に必要な履歴を保存できなかったため、元の場所に戻しました。")
        }
        return event
    }

    public func purgeConfirmed(_ event: Activity) throws -> Activity {
        guard let r = event.record, event.action == "trash", !event.failed, !event.restored, !event.purged,
            r.identity.owner == getuid(), r.identity.isDir, r.files > 0,
            FileIdentity(r.destination) == r.identity, safePath(r.destination)
        else {
            throw Failure("移動した項目を特定できません。削除は行いませんでした。")
        }
        let url = URL(fileURLWithPath: r.destination)
        guard let trash = try? fm.url(for: .trashDirectory, in: .userDomainMask, appropriateFor: url, create: false),
            let expected = FileIdentity(trash.path), expected.isDir, !expected.link, expected.owner == getuid(),
            FileIdentity(parent(r.destination)) == expected
        else {
            throw Failure("このユーザーのゴミ箱直下にあることを確認できません。")
        }
        var busy = false
        let inspected = st_open_paths { value in
            if let value, !busy, subpath(String(cString: value), in: r.destination) { busy = true }
        }
        guard inspected, !busy, let walk = st_new(epoch) else { throw Failure("項目が使用中か、確認できません。") }
        defer { st_free(walk) }
        st_walk(walk, r.destination, 0, false, nil)
        let stats = st_stats(walk, 0)
        guard !st_stopped(walk), stats.errors == 0, stats.files == r.files,
            String(stats.digest, radix: 16) == r.stamp, FileIdentity(r.destination) == r.identity
        else {
            throw Failure("ゴミ箱への移動後に内容が変わりました。削除は行いませんでした。")
        }
        try fm.removeItem(at: url)
        guard FileIdentity(r.destination) == nil else { throw Failure("削除結果を確認できませんでした。") }
        return Activity("purge", event.target, "選択した1件をゴミ箱から削除しました。", bytes: event.bytes)
    }

    public func restore(_ event: Activity) throws -> Activity {
        guard let r = event.record, event.action == "trash", !event.restored, !event.purged else {
            throw Failure("復元対象がありません。")
        }
        guard FileIdentity(r.destination) == r.identity, safePath(r.destination) else {
            throw Failure("ゴミ箱に同じ項目が見つかりません。移動済みか、ゴミ箱が空になっています。")
        }
        guard FileIdentity(parent(r.source)) == r.parentID, safePath(parent(r.source)) else {
            throw Failure("元の親フォルダが変わったため、復元を中止しました。")
        }
        guard FileIdentity(r.source) == nil else { throw Failure("元の場所に同名の項目があります。上書きはしません。") }
        guard renamex_np(r.destination, r.source, UInt32(RENAME_EXCL)) == 0, FileIdentity(r.source) == r.identity
        else {
            throw Failure("元の場所に戻せませんでした。Finder のゴミ箱を確認してください。")
        }
        return Activity("restore", event.target, "元の場所へ戻しました。", bytes: event.bytes)
    }
}

func safePath(_ path: String) -> Bool {
    guard path.hasPrefix("/"), !path.contains("//"), !path.utf8.contains(0),
        !path.split(separator: "/").contains(where: { $0 == "." || $0 == ".." })
    else { return false }
    var current = path
    while current != "/" {
        guard FileIdentity(current)?.link == false else { return false }
        current = parent(current)
    }
    return true
}

public struct Limit: Codable, Equatable {
    public let pid: Int32
    public let start: UInt64
    public let owner: String
    public let name: String
    public let until: Int64
    public let rule: String?
    public var ownerID: String?
    public var active: Bool { ProcessPolicy.valid(pid: pid, start: start) && st_background_state(pid) == 1 }
}

public enum ProcessPolicy {
    public static func valid(pid: Int32, start: UInt64) -> Bool {
        var current = STProcess()
        return pid > 1 && pid != getpid() && st_process(pid, &current) && current.uid == getuid()
            && current.start == start
    }

    public static func lower(_ row: RuntimeRow, seconds: Int64, rule: String? = nil) throws -> Limit {
        guard row.adjustable, valid(pid: row.pid, start: row.start) else { throw Failure("プロセスが終了したか、操作の対象外です。") }
        guard st_background_state(row.pid) == 0 else { throw Failure("すでに優先度が調整されているため、変更しませんでした。") }
        guard st_background(row.pid, true) == 0 else { throw Failure("macOS が優先度の変更を許可しませんでした。") }
        let limit = Limit(
            pid: row.pid, start: row.start, owner: row.owner, name: row.name, until: epoch + seconds, rule: rule,
            ownerID: row.classification?.id)
        guard limit.active else {
            if valid(pid: row.pid, start: row.start) { _ = st_background(row.pid, false) }
            throw Failure("優先度の変更を検証できませんでした。")
        }
        return limit
    }

    public static func restore(_ limit: Limit) throws {
        // Exited processes need no reset. Never touch a new process reusing the same PID.
        guard limit.pid > 1, limit.pid != getpid() else { throw Failure("対象を確認できません。") }
        var process = STProcess()
        if !st_process(limit.pid, &process) {
            if kill(limit.pid, 0) == -1 && errno == ESRCH { return }
            throw Failure("プロセスの状態が読めないため、優先度を確認できません。")
        }
        guard process.start == limit.start, process.uid == getuid() else { return }
        let state = st_background_state(limit.pid)
        if state == 0 { return }
        guard state == 1, st_background(limit.pid, false) == 0, st_background_state(limit.pid) == 0 else {
            throw Failure("優先度を戻せませんでした。再試行してください。")
        }
    }
}
