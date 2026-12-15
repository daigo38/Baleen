import Foundation
import Metrics

public struct Kind: RawRepresentable, Hashable, Codable {
    public let rawValue: String
    private init(_ label: String) { rawValue = label }
    public static let application = Kind("アプリ本体")
    public static let support = Kind("アプリデータ")
    public static let caches = Kind("キャッシュ")
    public static let builds = Kind("ビルド")
    public static let pnpm = Kind("pnpm")
    public static let npm = Kind("npm")
    public static let yarn = Kind("Yarn")
    public static let bun = Kind("Bun")
    public static let node = Kind("node_modules")
    public static let python = Kind("Python")
    public static let packages = Kind("パッケージ")
    public static let tools = Kind("開発ツール")
    public static let simulators = Kind("シミュレータ")
    public static let virtual = Kind("仮想マシン")
    public static let git = Kind("Git")
    public static let logs = Kind("ログ")
    public static let sources = Kind("プロジェクト")
    public static let media = Kind("メディア")
    public static let archives = Kind("アーカイブ")
    public static let documents = Kind("書類")
    public static let models = Kind("AIモデル")
    public static let code = Kind("ソースコード")
    public static let config = Kind("設定ファイル")
    public static let structured = Kind("構造化データ")
    public static let database = Kind("データベース")
    public static let executables = Kind("実行ファイル")
    public static let libraries = Kind("ライブラリ")
    public static let binary = Kind("バイナリデータ")
    public static let fonts = Kind("フォント")
    public static let backups = Kind("バックアップ")
    public static let metadata = Kind("ファイル管理情報")
    public static let resources = Kind("アプリ内リソース")
    public static let other = Kind("その他のファイル")

    private static let standard: Set<Kind> = [
        .application, .support, .caches, .builds, .pnpm, .npm, .yarn, .bun, .node, .python, .packages, .tools,
        .simulators, .virtual, .git, .logs, .sources, .media, .archives, .documents, .models, .code, .config,
        .structured, .database, .executables, .libraries, .binary, .fonts, .backups, .resources, .metadata, .other,
    ]
    private static let suffix = " 形式"
    public var isFormat: Bool { rawValue.hasSuffix(Self.suffix) }

    // Display only short extension tokens. Skip generated hashes, timestamps and filenames.
    static func format(_ ext: String) -> Kind? {
        let bytes = ext.utf8
        guard (1...12).contains(bytes.count), let first = bytes.first, (97...122).contains(first),
            bytes.allSatisfy({ (97...122).contains($0) || (48...57).contains($0) }),
            bytes.count < 7 || !ext.allSatisfy(\.isHexDigit)
        else { return nil }
        return Kind(ext.uppercased() + Self.suffix)
    }

    public init?(rawValue: String) {
        let candidate = Kind(rawValue)
        if Self.standard.contains(candidate) {
            self = candidate
            return
        }
        guard candidate.isFormat,
            Self.format(String(rawValue.dropLast(Self.suffix.count)).lowercased()) == candidate
        else { return nil }
        self = candidate
    }
}

public enum Cleanup: String, Codable {
    case build, dependencies, cache, derived
    public var effect: String {
        switch self {
        case .build: return "次回のビルドで再生成します。ビルド時間が延び、ローカルだけの成果物は失われます。"
        case .dependencies: return "依存パッケージがなくなります。次に使う前に再インストールが必要です。"
        case .cache: return "次回の利用時に再取得または再生成します。通信量が増える場合があります。"
        case .derived: return "Xcode が再ビルドし、検索用の索引を作り直します。"
        }
    }
}

func regularFile(_ path: String) -> Bool {
    var info = stat()
    return lstat(path, &info) == 0 && (info.st_mode & S_IFMT) == S_IFREG
}

public struct FileIdentity: Codable, Equatable {
    public let device: Int32
    public let inode: UInt64
    public let owner: UInt32
    public let isDir: Bool
    public let link: Bool
    public init?(_ path: String) {
        var v = stat()
        guard lstat(path, &v) == 0 else { return nil }
        device = v.st_dev
        inode = v.st_ino
        owner = v.st_uid
        isDir = (v.st_mode & S_IFMT) == S_IFDIR
        link = (v.st_mode & S_IFMT) == S_IFLNK
    }
}

public struct Volume: Codable {
    public let name: String
    public let root: String
    public let total: UInt64
    public let free: UInt64
    public let device: Int32
    public init?(path: String = home) {
        var fs = statfs()
        guard statfs(path, &fs) == 0, let identity = FileIdentity(path) else { return nil }
        let url = URL(fileURLWithPath: path)
        let info = try? url.resourceValues(forKeys: [.volumeURLKey, .volumeNameKey])
        let system = identity.device == FileIdentity(home)?.device
        device = identity.device
        root = system ? "/" : info?.volume?.path ?? path
        name =
            system
            ? ((try? URL(fileURLWithPath: "/").resourceValues(forKeys: [.volumeNameKey]).volumeName) ?? "Macintosh HD")
            : info?.volumeName ?? leaf(root)
        total = UInt64(fs.f_blocks) * UInt64(fs.f_bsize)
        free = UInt64(fs.f_bavail) * UInt64(fs.f_bsize)
    }
}

public struct InactiveBytes: Codable {
    public var atLeast7d: UInt64
    public var atLeast30d: UInt64
    public var atLeast90d: UInt64
    public var atLeast180d: UInt64
    public var unknown: UInt64
    init(_ stats: STStats) {
        atLeast7d = stats.idle7
        atLeast30d = stats.idle30
        atLeast90d = stats.idle90
        atLeast180d = stats.idle180
        unknown = stats.ageUnknown
    }
    public static func sum(_ entries: [StorageItem]) -> InactiveBytes? {
        var total = InactiveBytes(STStats())
        for item in entries {
            guard let values = item.inactiveBytes else { return nil }
            total.atLeast7d += values.atLeast7d
            total.atLeast30d += values.atLeast30d
            total.atLeast90d += values.atLeast90d
            total.atLeast180d += values.atLeast180d
            total.unknown += values.unknown
        }
        return total
    }
}

public struct StorageItem: Codable {
    public let id: String
    public internal(set) var owner: String
    public internal(set) var classification: Classification?
    public let folder: String
    public let kind: Kind
    public let name: String
    public let path: String
    public let device: Int32
    public let bytes: UInt64
    public let logical: UInt64
    public let shared: UInt64
    public let inactiveBytes: InactiveBytes?
    public let files: UInt64
    public let accessed: Int64?
    public let modified: Int64?
    public let days: Int
    public let dayMask: UInt32?
    public let recent: UInt64
    public let errors: UInt32
    public let stamp: String
    public let identity: FileIdentity?
    public let cleanup: Cleanup?
    public let partial: Bool
    public var delta: Int64?
    public var lastUse: Int64?
    public var useCount: Int?
    public var ownerKey: String { classification?.id ?? "name:" + owner }
    public var lastActivity: Int64? { [accessed, modified, lastUse].compactMap { $0 }.max() }
    public func inactive(days: Int, at: Int64) -> Bool {
        guard let lastActivity else { return false }
        return at - lastActivity >= days * 86400
    }

    init(_ b: Bucket, stats: STStats, volume: String? = nil) {
        id = key(b.path + "\u{0}" + b.kind.rawValue + "\u{0}" + b.owner)
        owner = b.owner
        folder = b.folder
        kind = b.kind
        name = b.name
        path = b.path
        device = b.device
        bytes = stats.bytes
        logical = stats.logical
        shared = stats.shared
        inactiveBytes = InactiveBytes(stats)
        files = stats.files
        accessed = stats.accessed > 0 ? stats.accessed : nil
        modified = stats.modified > 0 ? stats.modified : nil
        days = stats.days.nonzeroBitCount
        dayMask = stats.days
        recent = stats.recent
        errors = stats.errors
        stamp = String(stats.digest, radix: 16)
        identity = b.identity
        cleanup =
            LocalStore.protects(b.path) || stats.errors > 0 || b.identity?.owner != getuid()
                || b.identity?.isDir != true || b.partial || b.cleanup == nil || Catalog.isRepository(b.path)
            ? nil : b.cleanup
        partial = b.partial
        classification = b.source?.forStorage(b, volume: volume, cleanup: cleanup)
    }
}

struct Bucket {
    let owner: String
    let folder: String
    let kind: Kind
    let path: String
    let name: String
    let device: Int32
    let cleanup: Cleanup?
    let partial: Bool
    let identity: FileIdentity?
    var source: Classification?
    var context: ProjectContext?
    var dependencies: NodeDependencies?
}

public struct Change: Codable {
    public let label: String
    public let before: UInt64
    public let after: UInt64
    public let delta: Int64
}

public struct Comparison: Codable {
    public let owners: [Change]
    public let kinds: [Change]
    public let before: UInt64
    public let after: UInt64
    public let partial: Bool
    public let differentScope: Bool

    init(_ prior: ScanResult, _ current: ScanResult) {
        func diff(_ field: (StorageItem) -> String, label: (StorageItem) -> String) -> [Change] {
            func group(_ list: [StorageItem]) -> [String: UInt64] {
                Dictionary(grouping: list, by: field).mapValues { $0.reduce(0) { $0 + $1.bytes } }
            }
            let old = group(prior.items)
            let new = group(current.items)
            var labels = [String: String]()
            for item in prior.items + current.items { labels[field(item)] = label(item) }
            var changes = [Change]()
            for id in Set(old.keys).union(new.keys) {
                let before = old[id] ?? 0
                let after = new[id] ?? 0
                if after != before {
                    changes.append(
                        Change(
                            label: labels[id] ?? id, before: before, after: after, delta: Int64(after) - Int64(before)))
                }
            }
            return changes.sorted { abs($0.delta) > abs($1.delta) }
        }
        owners = diff({ $0.classification?.id ?? $0.owner }, label: \.owner)
        kinds = diff({ $0.kind.rawValue }, label: { $0.kind.rawValue })
        before = prior.total
        after = current.total
        partial =
            prior.skipped > 0 || current.skipped > 0 || !prior.unavailable.isEmpty || !current.unavailable.isEmpty
        differentScope =
            Set(current.volumes.map(\.root)) != Set(prior.volumes.map(\.root))
            || (prior.customFolders ?? []) != (current.customFolders ?? [])
            || prior.automaticFolders != current.automaticFolders || prior.indexVersion != current.indexVersion
    }
}

public struct ScanResult: Codable {
    public static let currentIndexVersion = 3
    public var at: Int64
    public var elapsed: Int
    public var items: [StorageItem]
    public var volumes: [Volume]
    public var files: UInt64
    public var skipped: UInt64
    public var links: UInt64
    public var roots: [String]
    public var unavailable: [String]
    public var previous: Int64?
    public var comparison: Comparison?
    public var customFolders: [String]?
    public var automaticFolders: [String]?
    public var discoveredFolders: [String]?
    public var linkedFolders: [LinkedProjects]?
    public var indexVersion: Int?
    public var total: UInt64 { items.reduce(0) { $0 + $1.bytes } }
    public mutating func compare(with prior: ScanResult?) {
        guard let prior, prior.at < at, prior.indexVersion == indexVersion else { return }
        previous = prior.at
        comparison = Comparison(prior, self)
        let old = Dictionary(prior.items.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        for i in items.indices {
            if let before = old[items[i].id], before.device == items[i].device {
                items[i].delta = Int64(items[i].bytes) - Int64(before.bytes)
            } else if comparison?.differentScope == false, comparison?.partial == false {
                items[i].delta = Int64(items[i].bytes)
            }
        }
    }
}
public struct ScanProgress: Codable {
    public let location: String
    public let files: UInt64
    public let completed: Int
    public let total: Int
}

public struct Settings: Codable {
    public var folders: [String] = []
    public var automaticSelection: [String]?
    public var ignore: [String] = []
    public var guardHistory = true
    public var pins: [String]?
    public var interval = 60
    public var age = 30
    public var notify = false
    public var menu = false
    public init() {}
}
