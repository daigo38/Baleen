import Foundation

public protocol ReportAxis: RawRepresentable, CaseIterable, Encodable, Equatable where RawValue == String {}
extension ReportAxis {
    public static func pair(_ values: [String]?) -> (Self, Self)? {
        guard let values, values.count == 2, let a = Self(rawValue: values[0]), let b = Self(rawValue: values[1]),
            a != b
        else { return nil }
        return (a, b)
    }
    var title: String {
        switch rawValue {
        case "owner": return "アプリ・プロジェクト"
        case "project": return "プロジェクト"
        case "workspace": return "ワークスペース"
        case "kind": return "データの種類"
        case "manager": return "パッケージ管理"
        case "purpose": return "データの用途"
        case "volume": return "ディスク"
        case "confidence": return "分類の確度"
        case "regeneration": return "再生成の方法"
        case "entity": return "所属の種類"
        case "folder": return "フォルダ"
        case "age": return "最終アクセス"
        case "frequency": return "参照日数（30日間）"
        case "safety": return "整理の可否"
        case "role": return "プロセスの種類"
        default: return rawValue
        }
    }
}

extension Classification.Entity {
    var title: String {
        switch self {
        case .application: return "アプリ"
        case .project: return "プロジェクト"
        case .folder: return "フォルダ"
        case .tool: return "ツール"
        case .system: return "システム"
        case .process: return "プロセス"
        }
    }
}

public enum StorageDimension: String, ReportAxis {
    case owner, project, workspace, kind, manager, purpose, volume, confidence, regeneration, entity,
        folder, age, frequency, safety
    public func label(_ item: StorageItem) -> String {
        let c = item.classification
        switch self {
        case .owner: return item.owner
        case .folder: return leaf(item.folder) + " · " + String(key(item.folder).prefix(6))
        case .age:
            guard let time = item.accessed else { return "記録なし" }
            switch max(0, (epoch - time) / 86400) {
            case 0: return "24時間以内"
            case 1...6: return "1〜6日前"
            case 7...29: return "7〜29日前"
            case 30...89: return "30〜89日前"
            case 90...179: return "90〜179日前"
            default: return "180日以上前"
            }
        case .frequency:
            guard item.accessed != nil else { return "記録なし" }
            switch item.days {
            case 0: return "0日"
            case 1: return "1日"
            case 2...3: return "2〜3日"
            case 4...7: return "4〜7日"
            case 8...14: return "8〜14日"
            default: return "15日以上"
            }
        case .safety: return item.cleanup == nil ? "確認のみ" : "整理可能"
        case .project: return c?.entity == .project ? item.owner : "プロジェクト外"
        case .workspace: return c?.workspace ?? "ワークスペース外"
        case .kind: return item.kind.rawValue
        case .manager: return c?.manager ?? "対象外・不明"
        case .purpose: return c?.purpose ?? item.kind.rawValue
        case .volume: return c?.volume ?? "不明"
        case .confidence: return c?.confidence.rawValue ?? "未判定"
        case .regeneration: return c?.regeneration ?? "未確認"
        case .entity: return c?.entity.title ?? "未判定"
        }
    }
}

public struct GroupedStorage: Encodable {
    public struct Intersection: Encodable {
        public let row: String
        public let column: String
        public let bytes: UInt64
        public let count: Int
        public let inactiveBytes: InactiveBytes?
    }
    public let row: StorageDimension
    public let column: StorageDimension
    public let cells: [Intersection]
    public init(_ items: [StorageItem], row: StorageDimension, column: StorageDimension, limit: Int) {
        self.row = row
        self.column = column
        var results = [Intersection]()
        for (r, values) in Dictionary(grouping: items, by: row.label) {
            for (c, entries) in Dictionary(grouping: values, by: column.label) {
                results.append(
                    Intersection(
                        row: r, column: c, bytes: entries.reduce(0) { $0 + $1.bytes },
                        count: entries.count, inactiveBytes: InactiveBytes.sum(entries)))
            }
        }
        cells = Array(
            results.sorted {
                $0.bytes == $1.bytes ? ($0.row, $0.column) < ($1.row, $1.column) : $0.bytes > $1.bytes
            }.prefix(limit))
    }
}

public enum ProcessDimension: String, ReportAxis {
    case owner, workspace, project, entity, role, manager, confidence
    public func label(_ row: RuntimeRow) -> String {
        let c = row.classification
        switch self {
        case .owner: return row.owner
        case .workspace: return c?.workspace ?? "ワークスペース外"
        case .project: return c?.entity == .project ? row.owner : "プロジェクト外"
        case .entity: return c?.entity.title ?? "未判定"
        case .role: return row.role
        case .manager: return c?.manager ?? "対象外・不明"
        case .confidence: return c?.confidence.rawValue ?? "未判定"
        }
    }
}

public struct GroupedProcesses: Encodable {
    public struct Intersection: Encodable {
        public let row: String
        public let column: String
        public let processCount: Int
        public let footprintBytes: UInt64
        public let cpuPercentOfMachine: Double?
        public let cpuSampleCount: Int
    }
    public let row: ProcessDimension
    public let column: ProcessDimension
    public let cells: [Intersection]

    public init(_ items: [RuntimeRow], row: ProcessDimension, column: ProcessDimension, limit: Int, byCPU: Bool) {
        self.row = row
        self.column = column
        var results = [Intersection]()
        for (r, values) in Dictionary(grouping: items, by: row.label) {
            for (c, entries) in Dictionary(grouping: values, by: column.label) {
                let cpu = entries.compactMap(\.cpu)
                results.append(
                    Intersection(
                        row: r, column: c, processCount: entries.count,
                        footprintBytes: entries.reduce(0) { $0 + $1.memory },
                        cpuPercentOfMachine: cpu.isEmpty ? nil : cpu.reduce(0, +),
                        cpuSampleCount: cpu.count))
            }
        }
        cells = Array(
            results.sorted {
                if byCPU && $0.cpuPercentOfMachine != $1.cpuPercentOfMachine {
                    return ($0.cpuPercentOfMachine ?? -1) > ($1.cpuPercentOfMachine ?? -1)
                }
                return $0.footprintBytes == $1.footprintBytes
                    ? ($0.row, $0.column) < ($1.row, $1.column) : $0.footprintBytes > $1.footprintBytes
            }.prefix(limit))
    }
}
