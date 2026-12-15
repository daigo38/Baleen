import Foundation
import Metrics

public enum Pressure: String, Codable {
    case normal, warning, critical, unknown
    public var label: String {
        switch self {
        case .normal: return "正常"
        case .warning: return "警告"
        case .critical: return "危険"
        case .unknown: return "不明"
        }
    }
    init(_ level: Int32) {
        switch level {
        case 1: self = .normal
        case 2: self = .warning
        case 4: self = .critical
        default: self = .unknown
        }
    }
}

public struct RuntimeRow: Codable {
    public var pid: Int32
    public var parent: Int32
    public var start: UInt64
    public var name: String
    public var owner: String
    public var role: String
    public var memory: UInt64
    public var cpu: Double?
    public var appPath: String?
    public var projectName: String?
    public var adjustable: Bool
    public var terminable = false
    public var limited = false
    public var classification: Classification?
    public var token: String { "\(pid)-\(start)" }
}

public struct LiveSample: Codable {
    public let at: Int64
    public let physical: UInt64
    public let used: UInt64
    public let wired: UInt64
    public let compressed: UInt64
    public let swap: UInt64
    public let swapOut: UInt64
    public let pressure: Pressure
    public let free: UInt64
    public let total: UInt64
    public let cpu: Double?
    public let cores: [Double]
    public var rows: [RuntimeRow]
    public let skipped: Int
    public var groupMemory: [String: UInt64] {
        Dictionary(grouping: rows, by: \.owner).mapValues { $0.reduce(0) { $0 + $1.memory } }
    }
    public var groupCPU: [String: Double] {
        Dictionary(grouping: rows, by: \.owner).mapValues { $0.reduce(0) { $0 + ($1.cpu ?? 0) } }
    }
}

public final class SystemProbe {
    private var previous: [Int32: STProcess] = [:]
    private var ticks: [STTicks] = []
    private var clock: UInt64 = 0
    private static let runtime = Set([
        "node", "bun", "deno", "python", "python3", "Python", "ruby", "go", "java", "cargo",
        "rustc", "swift", "swift-frontend", "xcodebuild", "esbuild", "tsx", "uv", "codex", "claude",
    ])
    public init() {}
    static func isRuntime(_ name: String) -> Bool {
        runtime.contains(name) || name.hasPrefix("python3.")
    }
    public static var chip: String {
        var size: Int = 0
        let name = "machdep.cpu.brand_string"
        guard sysctlbyname(name, nil, &size, nil, 0) == 0, size > 0 else { return "Mac" }
        var buf = [CChar](repeating: 0, count: size)
        guard sysctlbyname(name, &buf, &size, nil, 0) == 0 else { return "Mac" }
        return String(cString: buf)
    }
    static func change(_ old: STTicks, _ new: STTicks) -> (Double, Double) {
        let work = Double(new.busy &- old.busy)
        let idle = Double(new.idle &- old.idle)
        return (work, work + idle)
    }

    private func describe(_ p: STProcess, _ path: String, _ cpu: Double?, index: RuntimeIndex) -> RuntimeRow {
        let name = leaf(path)
        let bundle = path.range(of: ".app/").map { String(path[..<$0.upperBound].dropLast()) }
        let user = p.uid == getuid()
        let tool = Self.isRuntime(name)
        let system =
            path.hasPrefix("/System/") || path.hasPrefix("/usr/libexec/") || path.hasPrefix("/usr/sbin/")
            || path.hasPrefix("/sbin/")
        let application = bundle.flatMap { index.application(at: $0) }
        var owner = application?.owner ?? bundle.map { Catalog.app(leaf($0)) } ?? Catalog.app(name)
        var role = "バックグラウンド"
        var origin =
            application?.source ?? bundle.map { Classification.resource(.application, $0, "アプリ内の実行ファイル") }
            ?? .resource(.process, name, "実行ファイル名のみ。所属は未確認", confidence: .low)
        var dev: RuntimeIndex.Match?
        if path.contains("/CoreSimulator/") || ["SimRenderServer", "SimMetalHost", "Simulator"].contains(name) {
            owner = "Simulator"
            role = name == "Simulator" ? "アプリ本体" : "仮想端末"
            origin = .resource(.tool, owner, "シミュレータの実行場所・名称")
        } else if path.contains("/ms-playwright/") {
            owner = "Playwright"
            role = name.contains("Renderer") ? "レンダラー" : "ブラウザ"
            origin = .resource(.tool, owner, "Playwright のブラウザ保存先")
        } else if name == "krunkit" || name.hasPrefix("qemu-system") {
            owner = name == "krunkit" ? "Podman" : "QEMU"
            role = "仮想マシン"
            origin = .resource(.tool, owner, "仮想マシンの実行ファイル名", confidence: .medium)
        } else if bundle != nil {
            if application != nil { origin.evidence.append("アプリ内の実行ファイル") }
            if name.contains("Renderer") || name.contains("WebContent") {
                role = "レンダラー"
            } else if name.contains("GPU") {
                role = "GPU"
            } else if name.contains("Helper") || name.contains("crashpad") || path.contains(".xpc/") {
                role = "ヘルパー"
            } else {
                role = "アプリ本体"
            }
        } else if system || !user {
            owner = "macOS"
            role = "システム"
            origin = .resource(.system, "macOS", "システムの保存場所または別ユーザーの処理")
        } else {
            if tool {
                role = name == "node" ? "Node.js" : name.lowercased().hasPrefix("python") ? "Python" : Catalog.app(name)
            }
            var buf = [CChar](repeating: 0, count: Int(MAXPATHLEN))
            if st_cwd(p.pid, &buf, Int32(buf.count)) { dev = index.project(at: String(cString: buf), executable: name) }
            if let match = dev {
                owner = match.owner
                origin = match.source
                origin.evidence.append("作業フォルダを含む最も近いプロジェクト")
                if !tool { origin.confidence = .medium }
            }
        }
        owner = index.unique(owner, for: origin)
        origin.purpose = role
        let installed = bundle.map { $0.hasPrefix("/Applications/") || $0.hasPrefix(home + "/Applications/") } == true
        let adjustable =
            user && !system && p.pid > 1 && p.pid != getpid()
            && !["macOS", "Strata", "Finder", "Dock", "WindowServer", "Simulator"].contains(owner)
            && ((installed && bundle.map({ leaf($0) }) != "Strata.app") || (tool && dev?.protected == false))
        return RuntimeRow(
            pid: p.pid, parent: p.ppid, start: p.start, name: name, owner: owner, role: role,
            memory: p.memory, cpu: cpu, appPath: bundle, projectName: dev?.owner, adjustable: adjustable,
            classification: origin)
    }

    public func read(index: RuntimeIndex = RuntimeIndex()) -> LiveSample {
        let ram = st_memory()
        let drive = Volume()
        var current = [STTicks](repeating: STTicks(), count: 256)
        let n = Int(st_ticks(&current, Int32(current.count)))
        current.removeLast(current.count - n)
        var load: Double?
        var cores: [Double] = []
        if ticks.count == n && n > 0 {
            var work = 0.0
            var total = 0.0
            for i in current.indices {
                let (used, t) = Self.change(ticks[i], current[i])
                cores.append(t == 0 ? 0 : (1000 * used / t).rounded() / 10)
                work += used
                total += t
            }
            if total > 0 { load = (1000 * work / total).rounded() / 10 }
        }
        ticks = current
        var rows = [RuntimeRow]()
        var userPIDs = Set<Int32>()
        var samples = [Int32: STProcess]()
        let now = mach_absolute_time()
        // proc_pid_rusage and mach_absolute_time use the same hardware timebase.
        let duration = now - clock
        let skipped = st_processes { [self] p, raw in
            guard let raw else { return }
            let path = String(cString: raw)
            var usage: Double?
            if let old = previous[p.pid], old.start == p.start, duration > 0, n > 0, old.time <= p.time {
                let percent = 100 * Double(p.time - old.time) / Double(duration) / Double(n)
                usage = min(100, (percent * 1000).rounded() / 1000)
            }
            if p.uid == getuid() { userPIDs.insert(p.pid) }
            rows.append(describe(p, path, usage, index: index))
            samples[p.pid] = p
        }
        RuntimeIndex.inheritParents(&rows, userPIDs: userPIDs)
        clock = now
        previous = samples
        rows.sort { $0.memory > $1.memory }
        return LiveSample(
            at: epoch, physical: ram.physical, used: ram.used, wired: ram.wired, compressed: ram.compressed,
            swap: ram.swap, swapOut: ram.swapOut, pressure: Pressure(ram.pressure),
            free: drive?.free ?? 0, total: drive?.total ?? 0, cpu: load, cores: cores, rows: rows,
            skipped: Int(skipped))
    }
}

public struct SamplePoint: Codable {
    public var at: Int64
    public var pressure: Pressure
    public var swap: UInt64
    public var free: UInt64?
    public var memory: UInt64?
    public var cpu: Double?
    public var memoryTop: [String: UInt64]
    public var cpuTop: [String: Double]
    public struct UsagePoint: Codable {
        public var memory: UInt64 = 0
        public var cpu: Double?
    }
    public var identities: [String: String]?
    public var workspaces: [String: UsagePoint]?
    /// Foreground app owner at this sample, when the measurement observed it.
    public var front: String?

    public init(_ sample: LiveSample) {
        at = sample.at
        pressure = sample.pressure
        swap = sample.swap
        free = sample.free
        memory = sample.used
        cpu = sample.cpu
        memoryTop = Dictionary(
            uniqueKeysWithValues: sample.groupMemory.sorted { $0.value > $1.value }.prefix(24).map {
                ($0.key, $0.value)
            })
        cpuTop = Dictionary(
            uniqueKeysWithValues: sample.groupCPU.filter { $0.value >= 0.01 }.sorted { $0.value > $1.value }.prefix(
                24
            ).map { ($0.key, $0.value) })
        let labels = Set(memoryTop.keys).union(cpuTop.keys)
        var ids = [String: String]()
        var groups = [String: UsagePoint]()
        for row in sample.rows {
            guard let c = row.classification else { continue }
            if labels.contains(row.owner) { ids[row.owner] = c.id }
            guard let group = c.workspaceID else { continue }
            var usage = groups[group] ?? UsagePoint()
            usage.memory += row.memory
            if let cpu = row.cpu { usage.cpu = (usage.cpu ?? 0) + cpu }
            groups[group] = usage
        }
        identities = ids
        workspaces = groups
    }

    public static let guardDirectory: URL? = {
        guard let url = LocalStore.checkout?.deletingLastPathComponent().appendingPathComponent("memory-guard/logs"),
            FileIdentity(url.path)?.isDir == true, safePath(url.path)
        else { return nil }
        return url
    }()
    public static func guardHistory(
        dir: URL? = nil,
        now: Int64 = epoch
    ) -> [SamplePoint] {
        let fm = FileManager.default
        guard let dir = dir ?? guardDirectory,
            let files = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
        else { return [] }
        let parser = ISO8601DateFormatter()
        var points: [SamplePoint] = []
        for file in files.filter({ $0.lastPathComponent.hasPrefix("app-") && $0.pathExtension == "jsonl" }).sorted(
            by: { $0.path > $1.path }).prefix(3)
        {
            guard FileIdentity(file.path)?.link == false, let data = try? Data(contentsOf: file) else { continue }
            for line in data.split(separator: 10) {
                guard let row = try? JSONDecoder().decode(GuardRow.self, from: line),
                    row.message == "Memory sample", let time = parser.date(from: row.ts)
                else { continue }
                let t = Int64(time.timeIntervalSince1970)
                if t < now - 86400 * 2 || t > now { continue }
                var snapshot = SamplePoint(
                    at: t, pressure: row.pressure, swap: row.swapMiB * MiB,
                    free: row.freeGiB.map { UInt64(max(0, $0) * Double(GiB)) })
                for (k, v) in row.groupsMiB { snapshot.memoryTop[Catalog.app(k), default: 0] += v * MiB }
                points.append(snapshot)
            }
        }
        return points.sorted { $0.at < $1.at }
    }

    private init(at: Int64, pressure: Pressure, swap: UInt64, free: UInt64?) {
        self.at = at
        self.pressure = pressure
        self.swap = swap
        self.free = free
        memoryTop = [:]
        cpuTop = [:]
    }

    private struct GuardRow: Decodable {
        let ts: String
        let message: String
        let pressure: Pressure
        let swapMiB: UInt64
        let freeGiB: Double?
        let groupsMiB: [String: UInt64]
    }
}

public struct Usage: Codable {
    public var byDay: [String: [String: Int]] = [:]
    public var last: [String: Int64] = [:]
    /// When Strata started observing foreground activations.
    public var since: Int64?
    public init() {}
    public mutating func activate(_ app: String, at: Int64 = epoch) {
        if since == nil { since = at }
        let day = String(at / 86400)
        byDay[day, default: [:]][app, default: 0] += 1
        last[app] = at
        trim(at: at)
    }
    public func activations(of app: String, from: Int64, to: Int64) -> Int {
        let first = from / 86400, last = to / 86400
        return byDay.reduce(0) { total, entry in
            guard let day = Int64(entry.key), day >= first, day <= last else { return total }
            return total + (entry.value[app] ?? 0)
        }
    }
    public mutating func trim(at: Int64 = epoch) {
        byDay = byDay.filter { (Int64($0.key) ?? 0) > at / 86400 - 30 }
        last = last.filter { $0.value > at - 365 * 86400 }
    }
    public var counts: [String: Int] {
        var output: [String: Int] = [:]
        for apps in byDay.values {
            for (app, count) in apps { output[app, default: 0] += count }
        }
        return output
    }
}
