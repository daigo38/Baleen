import Foundation

/// One owner × kind aggregate for a single day. Only cells of at least 1 MiB are kept.
public struct CapacityCell: Codable, Equatable {
    public var ownerKey: String
    public var owner: String
    public var kind: String
    public var bytes: UInt64
    public var days: Int
    public var partial: Bool
    public init(
        ownerKey: String, owner: String, kind: String, bytes: UInt64, days: Int = 0, partial: Bool = false
    ) {
        self.ownerKey = ownerKey
        self.owner = owner
        self.kind = kind
        self.bytes = bytes
        self.days = days
        self.partial = partial
    }
    enum CodingKeys: String, CodingKey {
        case ownerKey = "o", owner = "n", kind = "k", bytes = "b", days = "d", partial = "p"
    }
    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        ownerKey = try container.decode(String.self, forKey: .ownerKey)
        owner = try container.decode(String.self, forKey: .owner)
        kind = try container.decode(String.self, forKey: .kind)
        bytes = try container.decode(UInt64.self, forKey: .bytes)
        days = try container.decodeIfPresent(Int.self, forKey: .days) ?? 0
        partial = try container.decodeIfPresent(Bool.self, forKey: .partial) ?? false
    }
    public func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(ownerKey, forKey: .ownerKey)
        try container.encode(owner, forKey: .owner)
        try container.encode(kind, forKey: .kind)
        try container.encode(bytes, forKey: .bytes)
        try container.encode(days, forKey: .days)
        try container.encode(partial, forKey: .partial)
    }
}

public struct CapacityDay: Codable, Equatable {
    public var at: Int64
    public var scope: String
    public var partial: Bool
    public var cells: [CapacityCell]
    public var day: Int64 { at / 86400 }
    public init(at: Int64, scope: String = "test", partial: Bool = false, cells: [CapacityCell] = []) {
        self.at = at
        self.scope = scope
        self.partial = partial
        self.cells = cells
    }
}

public struct CapacityGrowth: Equatable {
    public let ownerKey: String
    public let owner: String
    public let kind: String
    public let fromBytes: UInt64
    public let toBytes: UInt64
    public let delta: Int64
    public let fromAt: Int64
    public let toAt: Int64
}

/// Daily snapshots of storage by owner and kind, kept to detect sustained growth.
public struct CapacityHistory: Codable, Equatable {
    public var days: [CapacityDay]
    public static let retentionDays: Int64 = 90
    public static let window: Int64 = 14 * 86400
    public static let minimumSpan: Int64 = 3 * 86400
    public static let minimumCellBytes: UInt64 = 1 * MiB

    public init(days: [CapacityDay] = []) { self.days = days.sorted { $0.at < $1.at } }

    public static func scope(_ scan: ScanResult) -> String {
        let parts = [
            scan.roots.sorted(), scan.volumes.map(\.root).sorted(), scan.customFolders ?? [],
            scan.automaticFolders ?? [], ["v\(scan.indexVersion ?? 0)"],
        ]
        return key(parts.map { $0.joined(separator: "\u{1F}") }.joined(separator: "\u{1E}"))
    }

    public static func snapshot(_ scan: ScanResult) -> CapacityDay {
        struct Sum {
            var ownerKey: String
            var owner: String
            var kind: String
            var bytes: UInt64
            var mask: UInt32
            var hasMask: Bool
            var partial: Bool
        }
        var groups = [String: Sum]()
        for item in scan.items where item.bytes > 0 {
            let ownerKey = item.classification?.id ?? "name:" + item.owner
            let k = ownerKey + "\u{0}" + item.kind.rawValue
            var sum = groups[k] ?? Sum(
                ownerKey: ownerKey, owner: item.owner, kind: item.kind.rawValue, bytes: 0, mask: 0, hasMask: false,
                partial: false)
            sum.bytes += item.bytes
            sum.partial = sum.partial || item.partial || item.errors > 0
            if let mask = item.dayMask {
                sum.mask |= mask
                sum.hasMask = true
            }
            groups[k] = sum
        }
        let cells = groups.values.compactMap { sum -> CapacityCell? in
            guard sum.bytes >= minimumCellBytes else { return nil }
            return CapacityCell(
                ownerKey: sum.ownerKey, owner: sum.owner, kind: sum.kind, bytes: sum.bytes,
                days: sum.hasMask ? sum.mask.nonzeroBitCount : 0, partial: sum.partial)
        }.sorted {
            $0.bytes == $1.bytes
                ? ($0.ownerKey == $1.ownerKey ? $0.kind < $1.kind : $0.ownerKey < $1.ownerKey) : $0.bytes > $1.bytes
        }
        return CapacityDay(at: scan.at, scope: scope(scan), partial: !scan.unavailable.isEmpty, cells: cells)
    }

    @discardableResult
    public mutating func record(_ scan: ScanResult) -> Bool {
        let entry = Self.snapshot(scan)
        let before = days
        if let index = days.firstIndex(where: { $0.day == entry.day }) {
            days[index] = entry
        } else {
            days.append(entry)
        }
        days.sort { $0.at < $1.at }
        let cutoff = entry.day - Self.retentionDays
        days.removeAll { $0.day < cutoff }
        return days != before
    }

    /// Growth from a baseline snapshot (about 7 days back when available) to the latest non-partial snapshot.
    public func growth(at: Int64) -> [CapacityGrowth] {
        let eligible = days.filter { !$0.partial && $0.at <= at + 300 }.sorted { $0.at < $1.at }
        guard let latest = eligible.last, at - latest.at <= 7 * 86400 else { return [] }
        let candidates = eligible.filter {
            $0.scope == latest.scope && $0.at >= latest.at - Self.window && $0.at <= latest.at - Self.minimumSpan
        }
        let target = latest.at - 7 * 86400
        guard let baseline = candidates.min(by: {
            abs($0.at - target) == abs($1.at - target) ? $0.at < $1.at : abs($0.at - target) < abs($1.at - target)
        }) else { return [] }
        var old = [String: (bytes: UInt64, partial: Bool)]()
        for cell in baseline.cells {
            old[cell.ownerKey + "\u{0}" + cell.kind] = (cell.bytes, cell.partial)
        }
        var output = [CapacityGrowth]()
        for cell in latest.cells {
            guard !cell.partial else { continue }
            let prior = old[cell.ownerKey + "\u{0}" + cell.kind]
            guard prior?.partial != true else { continue }
            let before = prior?.bytes ?? 0
            let delta = Int64(cell.bytes) - Int64(before)
            guard delta > 0 else { continue }
            output.append(
                CapacityGrowth(
                    ownerKey: cell.ownerKey, owner: cell.owner, kind: cell.kind, fromBytes: before, toBytes: cell.bytes,
                    delta: delta, fromAt: baseline.at, toAt: latest.at))
        }
        return output.sorted { $0.delta > $1.delta }
    }
}

extension LocalStore {
    /// Record one snapshot for the scan's day. Saves only when the history changes.
    @discardableResult
    public func recordCapacity(_ scan: ScanResult) throws -> CapacityHistory {
        var history: CapacityHistory = try read("capacity") ?? CapacityHistory()
        if history.record(scan) { try write(history, "capacity") }
        return history
    }
}

private func median(_ values: [UInt64]) -> UInt64 {
    guard !values.isEmpty else { return 0 }
    let ordered = values.sorted()
    return (ordered[ordered.count / 2] + ordered[(ordered.count - 1) / 2]) / 2
}

private func spanLabel(_ seconds: Int64) -> String {
    let minutes = max(1, Int((seconds + 30) / 60))
    if minutes >= 60 {
        let remainder = minutes % 60
        return remainder == 0 ? "\(minutes / 60)時間" : "\(minutes / 60)時間\(remainder)分"
    }
    return "\(minutes)分"
}

private func isBundleIdentifier(_ value: String) -> Bool {
    let parts = value.split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count >= 2 else { return false }
    return parts.allSatisfy { part in
        !part.isEmpty && part.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "-" || $0 == "_") }
    }
}

private let wasteKinds: Set<Kind> = [
    .caches, .builds, .logs, .pnpm, .npm, .yarn, .bun, .node, .python, .packages, .tools, .simulators,
    .virtual, .git, .support, .application, .backups, .models,
]
private let surgeKinds: Set<Kind> = wasteKinds.subtracting([.application])
private let staleHoardKinds: Set<Kind> = [.logs, .caches, .builds, .simulators, .backups, .archives, .packages]

private func growthGuidance(_ kind: Kind) -> String {
    switch kind {
    case .logs: return "ログの保存期間やローテーションを確認してください。"
    case .caches: return "関連アプリのキャッシュ設定や保存期間を確認してください。"
    case .builds: return "使っていない成果物は整理し、作成元の設定を確認してください。"
    case .virtual: return "仮想マシンのディスク割り当てやスナップショットを確認してください。"
    case .simulators: return "使っていないシミュレータ端末を確認し、ストレージの割り当てを見直してください。"
    case .pnpm, .npm, .yarn, .bun, .node, .python, .packages:
        return "使っていないプロジェクトの依存パッケージでないか確認してください。"
    default: return "増加の内訳を確認し、不要なら整理するか、増加を監視するルールを作ってください。"
    }
}

private func staleHoardGuidance(_ kind: Kind) -> String {
    switch kind {
    case .logs: return "ログの保存期間やローテーションを設定し、古いログを整理してください。"
    case .caches: return "キャッシュの保存期間や上限を確認し、使っていない古いキャッシュを整理してください。"
    case .builds: return "使っていない古いビルド成果物を整理し、生成元の保存設定を確認してください。"
    case .simulators: return "使っていないシミュレータ端末や古いデータを整理してください。"
    case .packages: return "使っていないプロジェクトのパッケージが残っていないか確認してください。"
    case .archives: return "不要な古いアーカイブやバックアップを確認し、保存先を見直してください。"
    case .backups: return "古いバックアップの保持期間を確認し、不要なものを整理してください。"
    default: return "古いデータの内訳を確認し、保存期間や容量の上限を見直してください。"
    }
}

public enum AutoScanTrigger: Equatable, Sendable {
    case storageRule
    case daily
}

/// Decides whether Strata should start a scan automatically right now.
public func autoScanTrigger(
    at t: Int64, scanAt: Int64?, lastScanRequest: Int64, hasStorageRule: Bool, intervalMinutes: Int
) -> AutoScanTrigger? {
    let sinceScanOrRequest = max(scanAt ?? 0, lastScanRequest)
    if hasStorageRule, t - sinceScanOrRequest >= Int64(intervalMinutes) * 60 {
        return .storageRule
    }
    if let scanAt, t - scanAt >= 86400, t - lastScanRequest >= 3600 {
        return .daily
    }
    return nil
}

extension Advice {
    static func growthAdvice(
        items: [StorageItem], live: LiveSample?, usage: Usage, settings: Settings,
        history: CapacityHistory, eligibleIDs: Set<String>, at: Int64
    ) -> [Advice] {
        let growths = history.growth(at: at)
        guard !growths.isEmpty else { return [] }
        let ignored = Set(settings.ignore)
        let running = Set((live?.rows ?? []).map(\.owner))
        var appLastUse = [String: Int64]()
        for item in items where item.kind == .application && item.path.hasSuffix(".app") {
            if let last = item.lastUse { appLastUse[item.owner] = max(appLastUse[item.owner] ?? 0, last) }
        }
        var groups = [String: [StorageItem]]()
        for item in items {
            let ownerKey = item.classification?.id ?? "name:" + item.owner
            groups[ownerKey + "\u{0}" + item.kind.rawValue, default: []].append(item)
        }
        var output = [Advice]()
        for g in growths {
            guard let kind = Kind(rawValue: g.kind), wasteKinds.contains(kind) else { continue }
            let k = g.ownerKey + "\u{0}" + g.kind
            guard let all = groups[k], !all.isEmpty else { continue }
            let cellItems = all.filter { !ignored.contains($0.id) }
            guard !cellItems.isEmpty, !cellItems.allSatisfy({ eligibleIDs.contains($0.id) }) else { continue }
            let delta = UInt64(g.delta)
            guard delta >= 512 * MiB,
                g.fromBytes == 0 || delta * 5 >= g.fromBytes || delta >= 2 * GiB
            else { continue }
            let owner = cellItems.max(by: { $0.bytes < $1.bytes })?.owner ?? g.owner
            guard !running.contains(owner), !running.contains(g.owner) else { continue }
            guard usage.activations(of: owner, from: g.fromAt, to: g.toAt) == 0 else { continue }
            let appLast = appLastUse[owner] ?? 0
            guard appLast < g.fromAt else { continue }
            let cellIDs = Set(cellItems.map(\.id))
            let otherLast =
                items.filter {
                    let ownerKey = $0.classification?.id ?? "name:" + $0.owner
                    return ownerKey == g.ownerKey && !cellIDs.contains($0.id)
                }.compactMap(\.lastActivity).max() ?? 0
            guard otherLast < g.fromAt else { continue }
            let lastUsed = max(usage.last[owner] ?? 0, appLast, otherLast)
            guard lastUsed > 0, lastUsed < g.fromAt else { continue }
            let spanDays = max(1, Int((g.toAt - g.fromAt + 43200) / 86400))
            let idleDays = max(0, Int((at - lastUsed) / 86400))
            let rate = number(delta / UInt64(spanDays))
            let guidance = growthGuidance(kind)
            output.append(
                Advice(
                    id: "growth-" + key(g.ownerKey + "\u{0}" + g.kind), type: .inspect,
                    title: "\(owner) の \(g.kind) が使われないまま \(number(delta)) 増加",
                    reason:
                        "直近\(spanDays)日間で \(number(g.fromBytes)) から \(number(g.toBytes)) に増えました（1日平均 +\(rate)）。最終利用は\(idleDays)日前です。",
                    next: guidance, owner: owner, kind: g.kind, itemIDs: cellItems.map(\.id), bytes: delta,
                    signal: "growth", confidence: "中"))
        }
        output.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        return Array(output.prefix(3))
    }

    static func surgeAdvice(
        items: [StorageItem], settings: Settings, eligibleIDs: Set<String>, previousScanAt: Int64?, at: Int64
    ) -> [Advice] {
        let ignored = Set(settings.ignore)
        var output = [Advice]()
        for item in items {
            guard !ignored.contains(item.id), !item.partial, item.errors == 0,
                !eligibleIDs.contains(item.id), !LocalStore.protects(item.path),
                surgeKinds.contains(item.kind),
                let rawDelta = item.delta, rawDelta > 0
            else { continue }
            let added = UInt64(rawDelta)
            guard added >= GiB else { continue }
            let before = item.bytes > added ? item.bytes - added : 0
            let halfBefore = before / 2 + before % 2
            guard before == 0 || added >= halfBefore || added >= 3 * GiB else { continue }
            let reason: String
            if let previousScanAt, previousScanAt > 0, previousScanAt < at {
                reason =
                    "前回スキャンから約\(spanLabel(at - previousScanAt))で \(number(before)) から \(number(item.bytes)) に増加しました（+\(number(added))）。"
            } else {
                reason = "前回スキャン時点の \(number(before)) から \(number(item.bytes)) に増加しました（+\(number(added))）。"
            }
            output.append(
                Advice(
                    id: "surge-" + item.id, type: .inspect,
                    title: "\(item.owner) の \(item.name) が急増（+\(number(added))）",
                    reason: reason, next: growthGuidance(item.kind), owner: item.owner,
                    kind: item.kind.rawValue, itemIDs: [item.id], bytes: added, signal: "surge",
                    confidence: added >= 3 * GiB ? "高" : "中"))
        }
        output.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        return Array(output.prefix(2))
    }

    static func staleHoardAdvice(
        items: [StorageItem], ignored: Set<String>, eligibleIDs: Set<String>, excludedIDs: Set<String>, at: Int64
    ) -> [Advice] {
        var output = [Advice]()
        for item in items {
            guard !ignored.contains(item.id), !eligibleIDs.contains(item.id), !excludedIDs.contains(item.id),
                staleHoardKinds.contains(item.kind), item.bytes >= 2 * GiB,
                let inactive = item.inactiveBytes,
                inactive.atLeast30d >= GiB,
                inactive.atLeast30d * 10 >= item.bytes * 8
            else { continue }
            let percent = inactive.atLeast30d * 100 / item.bytes
            output.append(
                Advice(
                    id: "stale-hoard-" + item.id, type: .inspect,
                    title: "\(item.owner) の \(item.name) に古いデータが蓄積",
                    reason:
                        "全 \(number(item.bytes)) のうち \(percent)%（\(number(inactive.atLeast30d))）が30日以上参照も更新もされていません。",
                    next: staleHoardGuidance(item.kind), owner: item.owner, kind: item.kind.rawValue,
                    itemIDs: [item.id], bytes: inactive.atLeast30d, signal: "stale-hoard", confidence: "中"))
        }
        output.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        return Array(output.prefix(2))
    }

    static func churnAdvice(
        items: [StorageItem], events: [Activity], ignored: Set<String>, at: Int64
    ) -> (advice: [Advice], paths: Set<String>) {
        let window: Int64 = 90 * 86400
        var times = [String: [Int64]]()
        for event in events where event.action == "trash" && !event.failed && !event.restored {
            guard let record = event.record, event.at >= at - window, event.at <= at else { continue }
            times[record.source, default: []].append(event.at)
        }
        var output = [Advice]()
        var paths = Set<String>()
        for item in items where !ignored.contains(item.id) && item.bytes >= 100 * MiB {
            guard let list = times[item.path], list.count >= 2 else { continue }
            paths.insert(item.path)
            let days = max(1, Int((at - (list.min() ?? at)) / 86400))
            let guidance: String
            switch item.cleanup {
            case .build, .derived: guidance = "都度消すのではなく、成果物の保存期間や生成元の設定を見直してください。"
            case .dependencies: guidance = "使うプロジェクトか確認し、容量の上限を設定するか監視ルールを作成してください。"
            default: guidance = "同じ場所が繰り返し作られるため、保存期間や容量の上限を設定するか、生成元の設定を見直してください。"
            }
            output.append(
                Advice(
                    id: "churn-" + item.id, type: .inspect,
                    title: "\(item.owner) の \(item.name) が繰り返し再生成",
                    reason: "過去\(days)日間に同じ場所を\(list.count)回整理しましたが、現在 \(number(item.bytes)) が再び生成されています。",
                    next: guidance, owner: item.owner, kind: item.kind.rawValue, itemIDs: [item.id], bytes: item.bytes,
                    signal: "churn", confidence: "高"))
        }
        output.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        return (Array(output.prefix(2)), paths)
    }

    static func orphanAdvice(
        items: [StorageItem], live: LiveSample?, usage: Usage, ignored: Set<String>, at: Int64
    ) -> [Advice] {
        let appItems = items.filter { $0.kind == .application && $0.path.hasSuffix(".app") }
        var installedOwners = Set<String>()
        var installedIDs = Set<String>()
        var installedBundleIDs = Set<String>()
        for item in appItems {
            installedOwners.insert(item.owner.lowercased())
            installedOwners.insert(Catalog.app(leaf(item.path)).lowercased())
            if let id = item.classification?.id { installedIDs.insert(id) }
            for evidence in item.classification?.evidence ?? [] where evidence.hasPrefix("アプリの識別子 ") {
                installedBundleIDs.insert(String(evidence.dropFirst("アプリの識別子 ".count)))
            }
        }
        let running = Set((live?.rows ?? []).map { $0.owner.lowercased() })
        let inactive: Int64 = 14 * 86400
        struct Group {
            var owner: String
            var items: [StorageItem]
            var bytes: UInt64
            var last: Int64
        }
        var groups = [String: Group]()
        for item in items where !ignored.contains(item.id) {
            guard item.kind == .support || item.kind == .caches || item.kind == .logs else { continue }
            guard let c = item.classification else { continue }
            let ownerLower = item.owner.lowercased()
            guard !installedOwners.contains(ownerLower), !running.contains(ownerLower) else { continue }
            if let used = usage.last[item.owner], used > at - inactive { continue }
            let orphan: Bool
            if c.entity == .application {
                orphan = !installedIDs.contains(c.id)
            } else if c.entity == .tool && c.confidence == .medium && c.evidence.contains("既知の保存先名で判定") {
                orphan = true
            } else if c.entity == .folder && c.confidence == .low
                && c.evidence.contains("保存先名のみ。アプリとの対応は未確認") && isBundleIdentifier(item.owner)
            {
                orphan = !installedBundleIDs.contains {
                    item.owner == $0 || item.owner.hasPrefix($0 + ".") || $0.hasPrefix(item.owner + ".")
                }
            } else {
                orphan = false
            }
            guard orphan, let activity = item.lastActivity, at - activity >= inactive else { continue }
            var g = groups[ownerLower] ?? Group(owner: item.owner, items: [], bytes: 0, last: activity)
            g.items.append(item)
            g.bytes += item.bytes
            g.last = max(g.last, activity)
            groups[ownerLower] = g
        }
        var output = [Advice]()
        for g in groups.values where g.bytes >= 256 * MiB {
            let days = max(1, Int((at - g.last) / 86400))
            let primary = g.items.max { $0.bytes < $1.bytes }
            output.append(
                Advice(
                    id: "orphan-" + key(g.owner), type: .inspect,
                    title: "\(g.owner) のアプリデータが残っています",
                    reason: "対応するアプリ本体が見つからず、最後の利用から\(days)日以上経過しています。\(number(g.bytes)) を占めています。",
                    next: "使う予定がなければ、内容を確認して削除を検討してください。アプリを入れ直すと再利用できます。",
                    owner: g.owner, kind: primary?.kind.rawValue, itemIDs: g.items.sorted { $0.bytes > $1.bytes }.map(\.id),
                    bytes: g.bytes, signal: "orphan", confidence: "中"))
        }
        output.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        return Array(output.prefix(2))
    }

    static func unusedAppAdvice(
        items: [StorageItem], live: LiveSample?, usage: Usage, ignored: Set<String>, at: Int64
    ) -> [Advice] {
        let running = Set((live?.rows ?? []).map(\.owner))
        var appsByOwner = [String: [StorageItem]]()
        for item in items where item.kind == .application && item.path.hasSuffix(".app") && !ignored.contains(item.id) {
            appsByOwner[item.owner, default: []].append(item)
        }
        var output = [Advice]()
        let minimumAge: Int64 = 60 * 86400
        let minimumBytes: UInt64 = 1 * GiB
        let observedDays = usage.since.map { max(0, Int((at - $0) / 86400)) } ?? 0
        for (owner, apps) in appsByOwner {
            guard !running.contains(owner) else { continue }
            let owned = items.filter { $0.owner == owner && !ignored.contains($0.id) }
            let bytes = owned.reduce(UInt64(0)) { $0 + $1.bytes }
            guard bytes >= minimumBytes else { continue }
            let lastUsed = max(usage.last[owner] ?? 0, apps.compactMap(\.lastUse).max() ?? 0)
            guard lastUsed > 0, at - lastUsed >= minimumAge else { continue }
            let days = max(1, Int((at - lastUsed) / 86400))
            var activity = ""
            if let since = usage.since, observedDays >= 7 {
                let from = max(since, at - 30 * 86400)
                activity = "直近\(min(observedDays, 30))日の起動は \(usage.activations(of: owner, from: from, to: at)) 回です。"
            }
            output.append(
                Advice(
                    id: "unused-" + key(owner), type: .inspect,
                    title: "\(owner) は\(days)日以上使われていません",
                    reason: "最終利用は\(days)日前で、アプリと関連データが \(number(bytes)) あります。\(activity)",
                    next: "使う予定がなければ、アンインストールやデータの削除を検討してください。キャッシュだけを整理できる場合もあります。",
                    owner: owner, itemIDs: owned.sorted { $0.bytes > $1.bytes }.map(\.id), bytes: bytes,
                    signal: "unused-app", confidence: "中"))
        }
        output.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        return Array(output.prefix(2))
    }

    static func runtimeAdvice(
        items: [StorageItem], live: LiveSample?, usage: Usage, samples: [SamplePoint], at: Int64
    ) -> [Advice] {
        guard let live, !samples.isEmpty else { return [] }
        let recent = samples.filter { $0.at >= at - 86400 && $0.at <= at + 120 && $0.cpu != nil }.sorted {
            $0.at < $1.at
        }
        guard recent.count >= 2 else { return [] }
        let excluded: Set<String> = [
            "macOS", "Strata", "Finder", "WindowServer", "Dock", "SystemUIServer", "ControlCenter", "loginwindow",
            "WindowManager",
        ]
        var appLastUse = [String: Int64]()
        for item in items where item.kind == .application && item.path.hasSuffix(".app") {
            if let last = item.lastUse { appLastUse[item.owner] = max(appLastUse[item.owner] ?? 0, last) }
        }
        let rowsByOwner = Dictionary(grouping: live.rows, by: \.owner)
        let liveOwners = Set(rowsByOwner.keys)
        var output = [Advice]()

        struct Idle {
            let owner: String
            let memory: UInt64
            let duration: Int64
            let idleGap: Int64?
        }
        var idles = [Idle]()
        for (owner, rows) in rowsByOwner {
            guard !excluded.contains(owner), rows.contains(where: \.terminable) else { continue }
            let current = rows.reduce(UInt64(0)) { $0 + $1.memory }
            guard current >= 512 * MiB else { continue }
            var observed = [(at: Int64, memory: UInt64, cpu: Double)]()
            for sample in recent {
                guard let memory = sample.memoryTop[owner] else { continue }
                observed.append((sample.at, memory, sample.cpuTop[owner] ?? 0))
            }
            let idleSamples = observed.filter { $0.memory >= 512 * MiB && $0.cpu <= 1.0 }
            guard observed.count >= 10, idleSamples.count >= 10, idleSamples.count * 4 >= observed.count * 3,
                let first = idleSamples.first, let last = idleSamples.last, last.at - first.at >= 15 * 60
            else { continue }
            let lastUsed = max(usage.last[owner] ?? 0, appLastUse[owner] ?? 0)
            guard lastUsed <= first.at, lastUsed <= at - 15 * 60 else { continue }
            idles.append(
                Idle(
                    owner: owner, memory: median(idleSamples.map(\.memory)), duration: last.at - first.at + 60,
                    idleGap: lastUsed > 0 ? at - lastUsed : nil))
        }
        idles.sort { $0.memory > $1.memory }
        for idle in idles.prefix(2) {
            let gap =
                idle.idleGap.map { "最後に前面へ切り替えてから約\(spanLabel($0))経っています。" }
                ?? "前面へ切り替えた記録はありません。"
            output.append(
                Advice(
                    id: "idle-memory-" + key(idle.owner), type: .memory,
                    title: "\(idle.owner) が使われないままメモリを保持",
                    reason: "過去24時間の計測で、CPU がほぼ0のまま \(number(idle.memory)) を約\(spanLabel(idle.duration))保持しています。\(gap)",
                    next: "使う予定がなければ、通常終了してメモリを空けてください。",
                    owner: idle.owner, bytes: idle.memory, signal: "idle-memory", confidence: "中"))
        }

        struct Leak {
            let owner: String
            let m1: UInt64
            let m3: UInt64
            let gain: UInt64
            let span: Int64
            let perHour: UInt64
        }
        var leaks = [Leak]()
        for (owner, rows) in rowsByOwner {
            guard !excluded.contains(owner) else { continue }
            var observed = [(at: Int64, memory: UInt64)]()
            for sample in recent {
                if let memory = sample.memoryTop[owner] { observed.append((sample.at, memory)) }
            }
            guard observed.count >= 20 else { continue }
            var start = observed.count - 1
            while start > 0 && observed[start].at - observed[start - 1].at <= 600 { start -= 1 }
            let run = Array(observed[start...])
            guard run.count >= 20, let first = run.first, let last = run.last,
                last.at - first.at >= 7200
            else { continue }
            let n = run.count
            let q = n / 4
            let m1 = median(Array(run[0..<q].map(\.memory)))
            let m2 = median(Array(run[q..<(n - q)].map(\.memory)))
            let m3 = median(Array(run[(n - q)...].map(\.memory)))
            let peak = run.map(\.memory).max() ?? 0
            let current = rows.reduce(UInt64(0)) { $0 + $1.memory }
            guard m1 > 0, m2 >= m1, m3 > m2 else { continue }
            let gain = m3 - m1
            guard gain >= 512 * MiB, gain * 10 >= m1 * 3 else { continue }
            guard m3 * 100 >= peak * 85, current * 100 >= peak * 80 else { continue }
            let span = last.at - first.at
            let hours = Double(span) / 3600
            let perHour = UInt64(Double(gain) / hours)
            leaks.append(Leak(owner: owner, m1: m1, m3: m3, gain: gain, span: span, perHour: perHour))
        }
        leaks.sort { $0.gain > $1.gain }
        for leak in leaks.prefix(2) {
            output.append(
                Advice(
                    id: "memory-leak-" + key(leak.owner), type: .memory,
                    title: "\(leak.owner) のメモリ使用量が増え続けています",
                    reason:
                        "約\(spanLabel(leak.span))で \(number(leak.m1)) から \(number(leak.m3)) へ増加（1時間あたり約 +\(number(leak.perHour))）し、解放されていません。",
                    next: "作業を保存したうえでアプリの再起動や不要なタブ・処理の整理を検討してください。",
                    owner: leak.owner, bytes: leak.gain, signal: "memory-leak", confidence: "中"))
        }

        struct Spike {
            var owner: String
            var hits: Int
            var maxGain: UInt64
            var peak: UInt64
        }
        var spikes = [String: Spike]()
        if recent.count >= 2 {
            for index in 1..<recent.count {
                let previous = recent[index - 1]
                let current = recent[index]
                guard previous.pressure == .normal,
                    current.pressure == .warning || current.pressure == .critical,
                    current.at >= previous.at, current.at - previous.at <= 180
                else { continue }
                let transitionAt = current.at
                let baselineSamples = recent.filter {
                    $0.pressure == .normal && $0.at >= transitionAt - 1200 && $0.at <= transitionAt - 60
                }
                let spikeSamples = recent.filter {
                    ($0.pressure == .warning || $0.pressure == .critical) && $0.at >= transitionAt
                        && $0.at <= transitionAt + 180
                }
                var baseline = [String: [UInt64]]()
                for sample in baselineSamples {
                    for (owner, memory) in sample.memoryTop where !excluded.contains(owner) {
                        baseline[owner, default: []].append(memory)
                    }
                }
                var peaks = [String: UInt64]()
                for sample in spikeSamples {
                    for (owner, memory) in sample.memoryTop where !excluded.contains(owner) {
                        peaks[owner] = max(peaks[owner] ?? 0, memory)
                    }
                }
                for (owner, peak) in peaks {
                    guard let base = baseline[owner], !base.isEmpty else { continue }
                    let middle = median(base)
                    guard peak > middle else { continue }
                    let gain = peak - middle
                    guard gain >= 256 * MiB else { continue }
                    var entry = spikes[owner] ?? Spike(owner: owner, hits: 0, maxGain: 0, peak: 0)
                    entry.hits += 1
                    entry.maxGain = max(entry.maxGain, gain)
                    entry.peak = max(entry.peak, peak)
                    spikes[owner] = entry
                }
            }
        }
        if let best = spikes.values.sorted(by: {
            $0.hits == $1.hits ? $0.maxGain > $1.maxGain : $0.hits > $1.hits
        }).first {
            output.append(
                Advice(
                    id: "pressure-spike-" + key(best.owner), type: .memory,
                    title: "\(best.owner) がメモリ圧迫の直前に急増",
                    reason:
                        "過去24時間のメモリ警告・危険への移行直前に \(number(best.maxGain)) 増加しました（検知 \(best.hits) 回、ピーク \(number(best.peak))）。",
                    next: "圧迫の引き金になっている可能性があります。重い処理やタブ・端末の同時起動を見直してください。",
                    owner: best.owner, bytes: best.maxGain, signal: "pressure-spike", confidence: "中"))
        }

        var highByOwner = [String: [(at: Int64, cpu: Double)]]()
        for sample in recent {
            for (owner, value) in sample.cpuTop where value >= 5.0 {
                guard !excluded.contains(owner), liveOwners.contains(owner) else { continue }
                if let front = sample.front {
                    if front == owner { continue }
                } else {
                    let last = usage.last[owner] ?? 0
                    if last > 0 && sample.at >= last && sample.at - last < 3600 { continue }
                    if last > sample.at { continue }
                }
                highByOwner[owner, default: []].append((sample.at, value))
            }
        }
        struct Run {
            let owner: String
            let start: Int64
            let end: Int64
            let mean: Double
            let peak: Double
        }
        var runs = [Run]()
        for (owner, values) in highByOwner {
            let sorted = values.sorted { $0.at < $1.at }
            var index = 0
            while index < sorted.count {
                var end = index
                while end + 1 < sorted.count && sorted[end + 1].at - sorted[end].at <= 150 { end += 1 }
                let slice = sorted[index...end]
                guard let first = slice.first, let last = slice.last else { break }
                let duration = last.at - first.at + 60
                if duration >= 15 * 60 {
                    let mean = slice.reduce(0.0) { $0 + $1.cpu } / Double(slice.count)
                    runs.append(Run(owner: owner, start: first.at, end: last.at, mean: mean, peak: slice.map(\.cpu).max() ?? 0))
                }
                index = end + 1
            }
        }
        runs.sort { $0.mean * Double($0.end - $0.start + 60) > $1.mean * Double($1.end - $1.start + 60) }
        var seen = Set<String>()
        var cpuCount = 0
        for run in runs {
            guard !seen.contains(run.owner) else { continue }
            let lastUsed = max(usage.last[run.owner] ?? 0, appLastUse[run.owner] ?? 0)
            guard lastUsed <= run.start else { continue }
            seen.insert(run.owner)
            let duration = run.end - run.start + 60
            output.append(
                Advice(
                    id: "background-cpu-" + key(run.owner), type: .cpu,
                    title: "\(run.owner) が背景で CPU を使い続けています",
                    reason:
                        "過去24時間で、前面での利用がないまま CPU 全体の平均 \(String(format: "%.1f", run.mean))% を約\(spanLabel(duration))使用しました（最大 \(String(format: "%.1f", run.peak))%）。",
                    next: "処理の内容を確認し、不要ならプロセスの終了や優先度の低下を検討してください。",
                    owner: run.owner, signal: "background-cpu", confidence: "中"))
            cpuCount += 1
            if cpuCount == 2 { break }
        }
        return output
    }
}
