import Foundation
import Metrics

public struct DirectoryEntry: Encodable {
    public let id: String
    public let path: String
    public let name: String
    public let bytes: UInt64
    public let directory: Bool
    public let accessed: Int64?
    public let modified: Int64?
    public let inactiveBytes: InactiveBytes
    public let files: UInt64
    public let errors: UInt32
}
public struct DirectoryContents: Encodable {
    public var itemID: String
    public var components: [String]
    public var rows: [DirectoryEntry]
    public var total: UInt64
    public var skipped: UInt64
}
public enum Inspector {
    public static func resolve(_ item: StorageItem, _ components: [String]) throws -> String {
        guard FileIdentity(item.path) == item.identity, safePath(item.path) else {
            throw Failure("場所が変わりました。再スキャンしてください。")
        }
        var path = item.path
        for part in components {
            guard !part.isEmpty, !part.contains("/"), !part.utf8.contains(0), part != "..", part != "." else {
                throw Failure("不正なフォルダ名です。")
            }
            path += "/" + part
            guard let id = FileIdentity(path), id.device == item.device, !id.link else {
                throw Failure("同じディスク上の項目を選んでください。")
            }
        }
        return path
    }
    public static func inspect(_ item: StorageItem, components: [String], cancelled: () -> Bool = { false }) throws
        -> DirectoryContents
    {
        let path = try resolve(item, components)
        guard FileIdentity(path)?.isDir == true else { throw Failure("フォルダを選んでください。") }
        guard let scan = st_new(epoch) else { throw Failure("メモリを確保できませんでした。") }
        defer { st_free(scan) }
        let names = try FileManager.default.contentsOfDirectory(atPath: path).sorted()
        var rows: [DirectoryEntry] = []
        let kinds = FileKinds()
        func includes(_ path: String, _ directory: Bool, _ size: Int64, _ executable: Bool) -> Bool {
            guard item.partial else { return true }
            switch Catalog.partition(
                path, directory: directory, size: size, executable: executable,
                project: item.classification?.entity == .project, kinds: kinds)
            {
            case .descend: return ProjectContext.detect(path, within: item.folder) == nil
            case .file(let type): return type == item.kind
            default: return false
            }
        }
        for (i, name) in names.enumerated() {
            if cancelled() { throw Failure("内訳の計測を中止しました。") }
            let child = path + "/" + name
            guard let id = FileIdentity(child), !id.link, id.device == item.device else { continue }
            if item.partial {
                var statInfo = stat()
                guard lstat(child, &statInfo) == 0,
                    includes(child, id.isDir, statInfo.st_size, statInfo.st_mode & 0o111 != 0)
                else { continue }
                st_walk(scan, child, Int32(i), true) { raw, group, directory, size, executable in
                    guard let raw, includes(String(cString: raw), directory, size, executable) else {
                        return STAssignment(group: -1, explore: false)
                    }
                    return STAssignment(group: group, explore: directory)
                }
            } else {
                st_walk(scan, child, Int32(i), false, nil)
            }
            let s = st_stats(scan, Int32(i))
            if item.partial && s.files == 0 && s.errors == 0 { continue }
            let access = s.accessed > 0 ? s.accessed : nil
            let modification = s.modified > 0 ? s.modified : nil
            rows.append(
                DirectoryEntry(
                    id: key(child), path: child, name: name, bytes: s.bytes, directory: id.isDir,
                    accessed: access, modified: modification, inactiveBytes: InactiveBytes(s), files: s.files,
                    errors: s.errors))
        }
        rows.sort { $0.bytes == $1.bytes ? $0.name < $1.name : $0.bytes > $1.bytes }
        return DirectoryContents(
            itemID: item.id, components: components, rows: rows,
            total: rows.reduce(0) { $0 + $1.bytes }, skipped: st_skipped(scan))
    }
}
