import Foundation

public struct PressureEvidence: Codable {
    public struct Group: Codable {
        public let owner: String
        public let peak: UInt64
        public let normalMedian: UInt64?
        public let warningMedian: UInt64?
        public let observations: Int
        public let highCount: Int
        public let peakAt: Int64
        public var difference: Int64? {
            guard let a = normalMedian, let b = warningMedian else { return nil }
            return Int64(b) - Int64(a)
        }
    }
    public struct Range: Codable {
        public let firstAt: Int64
        public let lastAt: Int64
        public let samples: Int
        public let firstBytes: UInt64
        public let lastBytes: UInt64
        public let minimumBytes: UInt64
        public let maximumBytes: UInt64
        init?(_ points: [SamplePoint], value: (SamplePoint) -> UInt64?) {
            let series = points.compactMap { p in value(p).map { (p.at, $0) } }
            guard let first = series.first, let last = series.last else { return nil }
            firstAt = first.0
            lastAt = last.0
            samples = series.count
            firstBytes = first.1
            lastBytes = last.1
            minimumBytes = series.map(\.1).min() ?? first.1
            maximumBytes = series.map(\.1).max() ?? first.1
        }
    }
    public var freeDisk: Range?
    public var swap: Range?
    public var normal = 0
    public var warning = 0
    public var critical = 0
    public var groups: [Group] = []
    public var source: String
    public var points: Int { normal + warning + critical }

    public init(points: [SamplePoint], source: String, now: Int64 = epoch) {
        self.source = source
        let recent = points.filter { $0.at >= now - 86400 && $0.at <= now }.sorted { $0.at < $1.at }
        freeDisk = Range(recent, value: { $0.free })
        swap = Range(recent, value: { $0.swap })
        var high = [String: [UInt64]]()
        var low = [String: [UInt64]]()
        var peak = [String: (UInt64, Int64)]()
        for point in recent {
            switch point.pressure {
            case .normal: normal += 1
            case .warning: warning += 1
            case .critical: critical += 1
            case .unknown: continue
            }
            for (owner, bytes) in point.memoryTop {
                if point.pressure == .normal {
                    low[owner, default: []].append(bytes)
                } else {
                    high[owner, default: []].append(bytes)
                }
                if peak[owner]?.0 ?? 0 < bytes { peak[owner] = (bytes, point.at) }
            }
        }
        func median(_ a: [UInt64]) -> UInt64? {
            guard a.count >= 3 else { return nil }
            let ordered = a.sorted()
            return (ordered[a.count / 2] + ordered[(a.count - 1) / 2]) / 2
        }
        for (owner, (bytes, time)) in peak {
            let normal = low[owner] ?? []
            let warn = high[owner] ?? []
            groups.append(
                Group(
                    owner: owner, peak: bytes, normalMedian: median(normal),
                    warningMedian: median(warn), observations: normal.count + warn.count,
                    highCount: warn.count, peakAt: time))
        }
        groups.sort {
            let a = $0.difference ?? 0
            let b = $1.difference ?? 0
            return a == b ? $0.peak > $1.peak : a > b
        }
    }
}

public enum PlanMetric: String, Codable, CaseIterable {
    case storage, memory, cpu

    public var label: String {
        switch self {
        case .storage: return "ストレージ"
        case .memory: return "メモリ"
        case .cpu: return "CPU"
        }
    }
}

public struct Advice: Codable {
    public enum Action: String, Codable {
        case storage, inspect, free, memory, cpu
    }

    public var plan: PlanMetric {
        switch type {
        case .storage, .inspect, .free: return .storage
        case .memory: return .memory
        case .cpu: return .cpu
        }
    }

    public static func grouped(_ items: [Advice]) -> [String: [Advice]] {
        Dictionary(
            uniqueKeysWithValues: PlanMetric.allCases.map { metric in
                (metric.rawValue, items.filter { $0.plan == metric })
            })
    }

    public var id: String
    public var type: Action
    public var title: String
    public var reason: String
    public var next: String
    public var owner: String?
    public var kind: String?
    public var itemIDs: [String] = []
    public var bytes: UInt64?
    public var pid: Int32?
    /// Named detection that produced this advice, when it is an anomaly or waste signal.
    public var signal: String? = nil
    public var confidence: String? = nil

    public static func make(
        _ items: [StorageItem], live: LiveSample?, usage: Usage, settings: Settings,
        evidence: PressureEvidence, events: [Activity] = [], at: Int64 = epoch,
        capacity: CapacityHistory = CapacityHistory(), samples: [SamplePoint] = [],
        previousScanAt: Int64? = nil
    ) -> [Advice] {
        let ignored = Set(settings.ignore)
        let running = Set(live?.rows.map(\.owner) ?? [])
        let activeIDs = Set(live?.rows.compactMap { $0.classification?.id } ?? [])
        var result = [Advice]()
        let age = settings.age
        let churn = Advice.churnAdvice(items: items, events: events, ignored: ignored, at: at)
        // A cache that keeps returning benefits more from a retention rule than repeated cleanups.
        let previous = Dictionary(
            events.compactMap { event -> (String, Activity)? in
                guard event.action == "trash", !event.failed, !event.restored, let receipt = event.record else {
                    return nil
                }
                return (receipt.source, event)
            }, uniquingKeysWith: { $0.at >= $1.at ? $0 : $1 })
        let rebuilt = items.filter { item in
            guard let last = previous[item.path], let prior = last.record,
                let identity = item.identity, !ignored.contains(item.id), item.cleanup != nil,
                prior.identity != identity, (item.modified ?? 0) >= last.at
            else { return false }
            return item.bytes >= max(100 * MiB, (last.bytes ?? 0) / 2)
        }
        let returned = Set(rebuilt.map(\.id))
        let eligible = items.filter {
            $0.cleanup != nil && $0.bytes >= MiB && !ignored.contains($0.id) && !returned.contains($0.id)
                && $0.inactive(days: age, at: at) && !running.contains($0.owner)
                && !activeIDs.contains($0.classification?.id ?? "")
                && (usage.last[$0.owner] ?? 0) < at - Int64(age * 86400)
                && !LocalStore.protects($0.path)
        }
        for (category, candidates) in Dictionary(grouping: eligible, by: { $0.kind.rawValue }) {
            let bytes = candidates.reduce(0) { $0 + $1.bytes }
            let count = candidates.count
            let name = count == 1 ? candidates[0].owner + " の " + candidates[0].name : category + " の \(count) 件"
            let action = candidates.first?.cleanup
            let next =
                action == .dependencies
                ? "再開時に依存パッケージを入れ直します。使う予定のあるプロジェクトは残してください。"
                : action == .cache ? "次回の利用時にキャッシュを作り直します。同じ種類の増加を監視できます。" : "次回のビルドで再生成します。古い出力の増加をルールで監視できます。"
            result.append(
                Advice(
                    id: "clean-" + category, type: .storage, title: name + " を整理",
                    reason: "ファイルの最終参照・更新から \(age) 日以上経過しています。", next: next,
                    kind: category, itemIDs: candidates.map(\.id), bytes: bytes))
        }
        result.sort { ($0.bytes ?? 0) > ($1.bytes ?? 0) }
        if let again = rebuilt.filter({ !churn.paths.contains($0.path) }).max(by: { $0.bytes < $1.bytes }),
            let event = previous[again.path]
        {
            let days = max(0, (at - event.at) / 86400)
            let period = days == 0 ? "24時間以内" : "\(days)日"
            let tip =
                again.cleanup == .dependencies
                ? "使っている依存パッケージは残し、プロジェクト全体の増加を監視します。" : "定期的に使うデータは残し、保存期間や容量の上限を設定してください。"
            result.append(
                Advice(
                    id: "again-" + again.id, type: .inspect, title: again.owner + " の " + again.name + " が再作成されています",
                    reason: "前回の整理から\(period)で、同じ場所に \(number(again.bytes)) のデータがあります。",
                    next: tip, owner: again.owner, kind: again.kind.rawValue, itemIDs: [again.id], bytes: again.bytes)
            )
        }
        var seenKinds = Set<Kind>()
        let eligibleIDs = Set(eligible.map(\.id))
        let growth = Advice.growthAdvice(
            items: items, live: live, usage: usage, settings: settings, history: capacity, eligibleIDs: eligibleIDs,
            at: at)
        let growthKeys = Set(growth.map { ($0.owner ?? "") + "\u{0}" + ($0.kind ?? "") })
        let surge = Advice.surgeAdvice(
            items: items, settings: settings, eligibleIDs: eligibleIDs, previousScanAt: previousScanAt, at: at
        ).filter { !growthKeys.contains(($0.owner ?? "") + "\u{0}" + ($0.kind ?? "")) }
        let surgeIDs = Set(surge.flatMap(\.itemIDs))
        let churnIDs = Set(churn.advice.flatMap(\.itemIDs))
        let staleHoard = Advice.staleHoardAdvice(
            items: items, ignored: ignored, eligibleIDs: eligibleIDs,
            excludedIDs: returned.union(churnIDs).union(surgeIDs), at: at)
        let surfacedIDs = surgeIDs.union(staleHoard.flatMap(\.itemIDs))
        for heavy in items.sorted(by: { $0.bytes > $1.bytes }) {
            guard heavy.bytes >= 3 * GiB, !ignored.contains(heavy.id), !returned.contains(heavy.id),
                !surfacedIDs.contains(heavy.id),
                [.builds, .caches, .logs, .media, .archives, .packages, .virtual].contains(heavy.kind),
                !eligibleIDs.contains(heavy.id), seenKinds.insert(heavy.kind).inserted
            else { continue }
            let reason: String
            if let amounts = heavy.inactiveBytes {
                reason =
                    amounts.atLeast30d > 0
                    ? "全 \(number(heavy.bytes)) のうち、30日以上参照も更新もないファイルは \(number(amounts.atLeast30d)) です。"
                    : "30日以上参照も更新もないファイルは見つかりません。容量だけで整理を決めず、利用状況を確認してください。"
            } else {
                reason = "ファイルの最終参照日と更新日を確認してください。"
            }
            let next: String
            switch heavy.kind {
            case .logs: next = "出力元にログの保存期間を設定し、このプロジェクトのログ容量を監視できます。"
            case .builds: next = "作業中の成果物を残し、次回からビルド出力の増加を監視できます。"
            case .caches: next = "関連アプリのキャッシュ設定で上限を確認し、使用中のデータは残してください。"
            case .archives, .media: next = "元データの有無を確認し、必要なファイルは別の保存先に保管してください。"
            default: next = "内訳を確認し、増加を検知するルールを設定できます。"
            }
            result.append(
                Advice(
                    id: "inspect-" + heavy.id, type: .inspect, title: heavy.owner + " の " + heavy.name + " を確認",
                    reason: reason, next: next, owner: heavy.owner, kind: heavy.kind.rawValue, itemIDs: [heavy.id],
                    bytes: heavy.bytes))
            if seenKinds.count == 2 { break }
        }
        if let live, live.total > 0, live.free <= live.total / 20 {
            var reason = "内蔵ディスクの空きは \(number(live.free)) で、総容量の5%以下です。"
            if let range = evidence.freeDisk, range.samples > 1 {
                reason += " 直近24時間の記録で最も少なかったときは \(number(range.minimumBytes)) でした。"
            }
            result.append(
                Advice(
                    id: "disk-free", type: .free, title: "空き容量の低下を監視",
                    reason: reason, next: "スワップの推移と増えた項目を確認し、余裕があるうちに気づける通知を設定します。"))
        }
        result.append(contentsOf: growth)
        result.append(contentsOf: surge)
        result.append(contentsOf: staleHoard)
        result.append(contentsOf: churn.advice)
        result.append(
            contentsOf: Advice.orphanAdvice(items: items, live: live, usage: usage, ignored: ignored, at: at))
        result.append(
            contentsOf: Advice.unusedAppAdvice(items: items, live: live, usage: usage, ignored: ignored, at: at))
        if let group = evidence.groups.first, let diff = group.difference, diff >= 256 * MiB {
            let action =
                group.owner == "Simulator"
                ? "検証が終わった端末を確認し、同時起動する端末を減らします。"
                : group.owner == "Google Chrome"
                    ? "タスクマネージャでメモリを多く使うタブを確認し、不要なタブを閉じます。" : "作業を保存し、今は使っていないプロセスの終了を検討してください。"
            result.append(
                Advice(
                    id: "pressure", type: .memory, title: group.owner + " のメモリ使用量を確認",
                    reason: "過去24時間の警告・危険時は正常時より中央値が \(number(UInt64(diff))) 高く、最大 \(number(group.peak)) でした。",
                    next: action, owner: group.owner))
        } else if let live, [.warning, .critical].contains(live.pressure),
            let group = live.groupMemory.max(by: { $0.value < $1.value })
        {
            result.append(
                Advice(
                    id: "pressure", type: .memory, title: group.key + " のメモリ使用量を確認",
                    reason: "メモリプレッシャーが上がっています。現在の推定使用量は \(number(group.value)) です。",
                    next: "重い処理の追加を待ち、不要なアプリを通常の手順で終了します。", owner: group.key))
        }
        let runtime = Advice.runtimeAdvice(items: items, live: live, usage: usage, samples: samples, at: at)
        let spikeOwners = Set(runtime.filter { $0.signal == "pressure-spike" }.compactMap(\.owner))
        if !spikeOwners.isEmpty {
            result.removeAll { $0.id == "pressure" && $0.owner.map(spikeOwners.contains) == true }
        }
        let existing = Set(result.map { "\($0.type.rawValue)|\($0.owner ?? "")" })
        result += runtime.filter { !existing.contains("\($0.type.rawValue)|\($0.owner ?? "")") }
        if let process = live?.rows.filter({ $0.adjustable && !$0.limited }).max(by: { ($0.cpu ?? 0) < ($1.cpu ?? 0) }
        ),
            let cpu = process.cpu, cpu >= 4,
            !result.contains(where: { $0.type == .cpu && $0.owner == process.owner })
        {
            result.append(
                Advice(
                    id: "load", type: .cpu, title: process.owner + " の負荷を確認",
                    reason: "\(process.name) が直近の計測で CPU 全体の \(String(format:"%.1f",cpu))% を使用しました。",
                    next: "一時的な負荷か推移を確認し、バックグラウンド処理なら優先度を下げられます。",
                    owner: process.owner, pid: process.pid))
        }
        return result
    }
}

public struct Rule: Codable, Identifiable, Equatable {
    public enum Trigger: String, Codable { case storage, free, pressure, cpu }
    public var id: String
    public var trigger: Trigger
    public var target: String
    public var threshold: Double
    public var seconds: Int
    public var enabled: Bool
    public var throttle: Bool
    public var last: Int64?
    public var storageOwner: String?
    public var ownerID: String?

    public func matches(_ row: RuntimeRow) -> Bool {
        ownerID.map { row.classification?.id == $0 } ?? (row.owner == target)
    }
    public func matches(_ item: StorageItem) -> Bool {
        let same = ownerID.map { item.classification?.id == $0 } ?? (storageOwner == nil || item.owner == storageOwner)
        return same && (target.isEmpty || item.kind.rawValue == target)
    }
    public mutating func bind(previous: Rule?, items: [StorageItem], rows: [RuntimeRow]) throws {
        let name = trigger == .cpu ? target : storageOwner ?? ""
        ownerID = nil
        guard !name.isEmpty else { return }
        if let previous, previous.trigger == trigger, let priorID = previous.ownerID,
            trigger == .cpu ? previous.target == name : previous.storageOwner == name
        {
            ownerID = priorID
            return
        }
        let ids =
            trigger == .cpu
            ? Set(rows.filter { $0.owner == name }.compactMap { $0.classification?.id })
            : Set(items.filter { $0.owner == name }.compactMap { $0.classification?.id })
        guard ids.count == 1 else {
            throw Failure("対象を一意に識別できません。最新の一覧から選び直してください。")
        }
        ownerID = ids.first
    }
    public var title: String {
        switch trigger {
        case .storage:
            let subject = [storageOwner, target.isEmpty ? nil : target].compactMap { $0 }.joined(separator: " の ")
            return "\(subject.isEmpty ? "スキャン対象" : subject) が \(threshold.formatted()) GiB 以上"
        case .free: return "内蔵ディスクの空きが \(threshold.formatted()) GiB 以下"
        case .pressure: return "メモリの警告・危険が \(seconds) 秒継続"
        case .cpu: return "\(target.isEmpty ? "全体" : target) の CPU 使用率が \(threshold.formatted())% 以上で \(seconds) 秒継続"
        }
    }
    public var valid: Bool {
        guard UUID(uuidString: id) != nil, threshold.isFinite, target.count < 512,
            threshold > 0, threshold <= 1_000_000, (1...86400).contains(seconds)
        else { return false }
        if let ownerID,
            !AppRequest.validID(ownerID)
                || !((trigger == .storage && storageOwner != nil) || (trigger == .cpu && !target.isEmpty))
        {
            return false
        }
        if let storageOwner, trigger != .storage || storageOwner.isEmpty || storageOwner.count >= 512 { return false }
        if trigger == .cpu && threshold > 100 { return false }
        if trigger == .storage && !target.isEmpty && Kind(rawValue: target) == nil { return false }
        if throttle && (trigger != .cpu || target.isEmpty || seconds < 30) { return false }
        return true
    }
}

public struct RuleEvaluator {
    private var start: [String: Int64] = [:]
    private var previous: [String: Int64] = [:]
    private var fired = Set<String>()
    public init() {}
    public mutating func reset(_ id: String) {
        start[id] = nil
        previous[id] = nil
        fired.remove(id)
    }

    public mutating func check(_ rule: Rule, sample: LiveSample?, items: [StorageItem]?, at: Int64 = epoch) -> String? {
        guard rule.enabled, rule.valid else {
            reset(rule.id)
            return nil
        }
        let condition: Bool
        var value: String
        switch rule.trigger {
        case .storage:
            guard let items else { return nil }
            let bytes = items.lazy.filter { rule.matches($0) }.reduce(0) { $0 + $1.bytes }
            condition = Double(bytes) >= rule.threshold * Double(GiB)
            value = "対象の合計は \(number(bytes)) です。"
        case .free:
            guard let sample, sample.total > 0 else { return nil }
            condition = Double(sample.free) <= rule.threshold * Double(GiB)
            value = "空き容量は \(number(sample.free)) です。"
        case .pressure:
            guard let sample else { return nil }
            condition = [.warning, .critical].contains(sample.pressure)
            value = "現在のスワップは \(number(sample.swap)) です。"
        case .cpu:
            guard let sample, let total = sample.cpu else { return nil }
            let load =
                rule.target.isEmpty ? total : sample.rows.filter { rule.matches($0) }.reduce(0) { $0 + ($1.cpu ?? 0) }
            condition = load >= rule.threshold
            value = "現在の使用率は \(String(format:"%.1f",load))% です。"
        }
        return evaluate(rule, condition: condition, at: at) ? value : nil
    }
    mutating func evaluate(_ rule: Rule, condition: Bool, at: Int64) -> Bool {
        let timed = rule.trigger == .cpu || rule.trigger == .pressure
        if let last = previous[rule.id], timed && (at < last || at - last > 20) { reset(rule.id) }
        if !condition {
            reset(rule.id)
            return false
        }
        previous[rule.id] = at
        let since = start[rule.id] ?? at
        start[rule.id] = since
        if timed && at - since < rule.seconds { return false }
        guard !fired.contains(rule.id), rule.last.map({ at - $0 >= 600 }) ?? true else { return false }
        fired.insert(rule.id)
        return true
    }
}
