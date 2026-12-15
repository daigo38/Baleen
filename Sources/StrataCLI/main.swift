import AppKit
import Foundation
import StrataCore

private let help = """
    Strata  •  Mac のリソースをローカルで分析します

    strata report [--plan storage|memory|cpu] [--kind pnpm] [--owner 名前] [--folder パス] [--limit 30 | --all] [--paths] [--text]
    strata report [--workspace 名前] [--manager pnpm] [--purpose 依存パッケージ] [--group-by workspace,manager]
    strata scan [同じオプション]
    strata live [--pid 数値 [--open]]
    strata live --group-by workspace,role [--limit 30 | --all]
    strata inspect ID [--open]
    strata review ID [ID …] [--open]

    report は保存済みのスキャンと現在の負荷を読みます。scan は設定した範囲を再計測します。
    --folder はスキャン済みデータを絞り込みます。--paths を指定すると各パスを含めます。
    --plan はレポートに含める提案をストレージ、メモリ、CPU のいずれかに絞ります。
    --owner-id はグループの識別子で絞り込みます。--group-by は2つの属性を指定します。
    属性は owner, project, workspace, kind, manager, purpose, volume, confidence, regeneration, entity です。
    age, frequency, safety, folder でも集計できます。--属性 値 で絞り込めます。
    live はプロセスごとの1秒間の変化を出力します。標準出力は JSON です。
    live の集計には owner, project, workspace, entity, role, manager, confidence を使えます。
    inspect は選んだフォルダの内訳を調べます。review は移動前の再確認だけを行います。
    --open は Strata で確認画面を開きます。
    """

private struct Options {
    let command: String
    var ids: [String] = []
    var filters = [StorageDimension: String]()
    var ownerID: String?
    var plan: PlanMetric?
    var axes: (StorageDimension, StorageDimension)?
    var processAxes: (ProcessDimension, ProcessDimension)?
    var folder: String?
    var pid: Int32?
    var limit = 30
    var open = false, paths = false, text = false
    init() throws {
        let args = Array(CommandLine.arguments.dropFirst())
        command = args.first ?? "report"
        var it = args.dropFirst().makeIterator()
        while let arg = it.next() {
            switch arg {
            case "--json": break
            case "--paths": paths = true
            case "--plan" where command == "report" || command == "scan":
                guard let raw = it.next(), let metric = PlanMetric(rawValue: raw) else {
                    throw Failure("--plan に storage、memory、cpu のいずれかを指定してください。")
                }
                plan = metric
            case "--owner-id" where command == "report" || command == "scan":
                guard let id = it.next(), AppRequest.validID(id) else { throw Failure("グループの識別子を指定してください。") }
                ownerID = id
            case "--group-by" where ["report", "scan", "live"].contains(command):
                let names = it.next()?.components(separatedBy: ",")
                if command == "live", let pair = ProcessDimension.pair(names) {
                    processAxes = pair
                } else if command != "live", let pair = StorageDimension.pair(names) {
                    axes = pair
                } else {
                    throw Failure("この計測に使える異なる2つの属性をコンマで区切ってください。strata --help で確認できます。")
                }
            case "--folder":
                guard let value = it.next() else { throw Failure("パスを指定してください。") }
                let path = URL(fileURLWithPath: (value as NSString).expandingTildeInPath).standardizedFileURL.path
                folder = physicalDirectory(path) ?? path
            case "--limit":
                guard let value = it.next(), let n = Int(value), n > 0 else { throw Failure("正の件数を指定してください。") }
                limit = n
            case "--all": limit = Int.max
            case "--text": text = true
            case "--pid" where command == "live":
                guard let raw = it.next(), let value = Int32(raw), value > 1 else { throw Failure("PID を指定してください。") }
                pid = value
            case "--open" where ["live", "inspect", "review"].contains(command): open = true
            default:
                if ["report", "scan"].contains(command), arg.hasPrefix("--"),
                    let dim = StorageDimension(rawValue: String(arg.dropFirst(2)))
                {
                    guard let value = it.next(), !value.isEmpty else { throw Failure("絞り込みの値を指定してください。") }
                    filters[dim] = value
                } else if ["inspect", "review"].contains(command), AppRequest.validID(arg) {
                    ids.append(arg)
                } else {
                    throw Failure("引数を確認してください。strata --help で使い方を表示します。")
                }
            }
        }
    }
}

private func output<T: Encodable>(_ item: T) throws {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
    var data = try encoder.encode(item)
    data.append(10)
    FileHandle.standardOutput.write(data)
}

private func show(_ request: AppRequest) throws {
    guard let url = request.url, let target = NSWorkspace.shared.urlForApplication(toOpen: url),
        Bundle(url: target)?.bundleIdentifier == "local.strata.Strata", NSWorkspace.shared.open(url)
    else {
        throw Failure("Strata の確認画面を開けません。アプリを一度起動してください。")
    }
}

private func main() throws {
    let options = try Options()
    if ["--help", "-h", "help"].contains(options.command) {
        print(help)
        return
    }
    guard ["report", "scan", "live", "review", "inspect"].contains(options.command) else { throw Failure(help) }
    let store = LocalStore()
    let probe = SystemProbe()
    if options.command == "live" {
        guard options.processAxes == nil || (options.pid == nil && !options.open) else {
            throw Failure("live の --group-by と --pid または --open は別々に指定してください。")
        }
        let index = RuntimeIndex(scan: try store.read("scan"))
        _ = probe.read(index: index)
        Thread.sleep(forTimeInterval: 1)
        var data = probe.read(index: index)
        let limits: [Limit] = try store.read("limits") ?? []
        data.identifyApps(limits: limits)
        if let axes = options.processAxes {
            try output(Report.ProcessSelection(sample: data, limit: options.limit, axes: axes))
        } else if let pid = options.pid {
            guard let row = data.rows.first(where: { $0.pid == pid }) else { throw Failure("プロセスが見つかりません。") }
            try output(row)
            if options.open { try show(.process(pid, row.start)) }
        } else {
            guard !options.open else { throw Failure("--open には --pid が必要です。") }
            try output(data)
        }
        return
    }
    try store.prepare()
    let settings: Settings = try store.read("settings") ?? Settings()
    var scan: ScanResult?
    if options.command == "scan" {
        let lease = try store.acquireScan()
        defer { withExtendedLifetime(lease) {} }
        let prior: ScanResult? = try store.read("scan")
        store.log("CLI scan started")
        var result = try StorageScanner().run(settings: settings)
        result.compare(with: prior)
        scan = result
        try store.write(result, "scan")
        try store.recordCapacity(result)
        store.log(
            "CLI scan finished", ["durationMs": result.elapsed, "files": result.files, "skipped": result.skipped])
    } else {
        scan = try store.read("scan")
    }
    guard let scan else { throw Failure("スキャンがまだありません。strata scan を実行してください。") }
    if options.command == "inspect" {
        guard options.ids.count == 1, let item = scan.items.first(where: { $0.id == options.ids[0] }) else {
            throw Failure("スキャン結果から ID を1件指定してください。")
        }
        if item.identity?.isDir == true {
            try output(Inspector.inspect(item, components: []))
        } else {
            try output(item)
        }
        if options.open { try show(.item(item.id)) }
        return
    }
    if options.command == "review" {
        let ids = Set(options.ids)
        let matches = scan.items.filter { ids.contains($0.id) }
        guard !ids.isEmpty, matches.count == ids.count else { throw Failure("最新のスキャン結果から ID を選んでください。") }
        let result = CleanupService().review(matches)
        try output(result)
        if options.open { try show(.review(ids.sorted())) }
        return
    }
    let index = RuntimeIndex(scan: scan)
    _ = probe.read(index: index)
    let items = scan.items.filter { item in
        options.filters.allSatisfy { dimension, value in
            dimension.label(item).caseInsensitiveCompare(value) == .orderedSame
        }
            && (options.ownerID == nil || item.classification?.id == options.ownerID)
            && (options.folder.map { subpath(item.path, in: $0) } ?? true)
    }
    let history: [SamplePoint] = try store.read("samples") ?? []
    let guardPoints = settings.guardHistory ? SamplePoint.guardHistory() : []
    let rules: [Rule] = try store.read("rules") ?? []
    let events: [Activity] = try store.read("history") ?? []
    let capacity: CapacityHistory = try store.read("capacity") ?? CapacityHistory()
    var usage: Usage = try store.read("usage") ?? Usage()
    usage.trim()
    Thread.sleep(forTimeInterval: 0.45)
    let report = Report(
        scan: scan, selected: items, live: probe.read(index: index), settings: settings, usage: usage,
        evidence: evidenceFor(history, guardPoints: guardPoints), rules: rules, events: events, limit: options.limit,
        paths: options.paths, axes: options.axes, plan: options.plan, capacity: capacity, samples: history)
    if options.text { print(report.text) } else { try output(report) }
}
do { try main() } catch {
    FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
    exit(1)
}
