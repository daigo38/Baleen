import AppKit
import StrataCore
import UserNotifications
import WebKit

struct Packet<T: Encodable>: Encodable {
    let type: String
    let payload: T
}
struct UsageData: Encodable {
    let last: [String: Int64]
    let counts: [String: Int]
}
struct StatePayload: Encodable {
    let home: String
    let chip: String
    let computer: String
    let computerIcon: String?
    let storePath: String
    let guardAvailable: Bool
    let settings: Settings
    let rules: [Rule]
    let events: [Activity]
    let limits: [Limit]
    let plans: [String: [Advice]]
    let evidence: PressureEvidence
    let usage: UsageData
    var scan: ScanResult?
    var live: LiveSample?
    var samples: [SamplePoint]?
    var guardPoints: [SamplePoint]?
    var icons: [String: String]?
}

final class StrataApp: NSObject, NSApplicationDelegate, NSWindowDelegate, WKScriptMessageHandler,
    WKNavigationDelegate, UNUserNotificationCenterDelegate
{
    #if DEBUG
        let testing =
            CommandLine.arguments.contains("--verify-window") || CommandLine.arguments.contains("--self-test")
    #else
        let testing = CommandLine.arguments.contains("--self-test")
    #endif
    let store: LocalStore
    let includeDefaultRoots: Bool
    init(store: LocalStore = LocalStore(), includeDefaultRoots: Bool = true) {
        self.store = store
        self.includeDefaultRoots = includeDefaultRoots
        super.init()
    }
    let cleaner = CleanupService()
    let probe = SystemProbe()
    let probeQueue = DispatchQueue(label: "local.strata.measure", qos: .utility)
    let fileQueue = DispatchQueue(label: "local.strata.scan", qos: .utility)
    let actionQueue = DispatchQueue(label: "local.strata.review", qos: .userInitiated)
    var window: NSWindow!
    var web: WKWebView!
    var localUI: URL?
    var ready = false
    var loaded = false
    var settings = Settings()
    var runtimeIndex = RuntimeIndex()
    var scan: ScanResult? {
        didSet { runtimeIndex = RuntimeIndex(scan: scan) }
    }
    var scanner: StorageScanner?
    var pendingScan = false
    var lastProgress: ScanProgress?
    var live: LiveSample?
    var usage = Usage()
    var capacity = CapacityHistory()
    var points: [SamplePoint] = []
    var guardPoints: [SamplePoint] = []
    var evidence = PressureEvidence(points: [], source: "Strata")
    var reading = false
    var lastGuard: Int64 = 0
    var lastMeasure: Int64 = 0
    var lastRefresh: Int64 = 0
    var lastScanRequest: Int64 = 0
    var lastCacheCheck: Int64 = 0
    var scanVersion: FileIdentity?
    var reviewTicket: UUID?
    var checkingCache = false
    var lastDay: Int64 = 0
    var status: NSStatusItem?
    var clock: Timer?
    var rules: [Rule] = []
    var evaluator = RuleEvaluator()
    var limits: [Limit] = []
    var events: [Activity] = []
    var iconData: [String: String] = [:]
    var reviewed: [StorageItem] = []
    var reviewing = false
    var acting = false
    var request: AppRequest?
    var contentsID: UUID?
    var failedToLoad = false
    var offscreen = false
    var pendingError: String?
    var advice: [Advice] = []
    var lastVisible = true

    func applicationDidFinishLaunching(_ notification: Notification) {
        if testing {
            DispatchQueue.main.asyncAfter(deadline: .now() + 60) {
                print("Timeout waiting for Strata")
                exit(6)
            }
        } else {
            do {
                try store.prepare()
                store.log("Application started")
            } catch {
                failedToLoad = true
                fail(error.localizedDescription)
            }
        }
        if !testing || Bundle.main.bundleURL.pathExtension == "app" {
            UNUserNotificationCenter.current().delegate = self
            configureMenu()
        }
        buildWindow()
        load()
    }

    func load() {
        fileQueue.async { [self] in
            do {
                let config: Settings = try store.read("settings") ?? Settings()
                let version = store.scanVersion
                let saved: ScanResult? = try store.read("scan")
                let rules: [Rule] = try store.read("rules") ?? []
                let records: [Activity] = try store.read("history") ?? []
                let limited: [Limit] = try store.read("limits") ?? []
                let series: [SamplePoint] = try store.read("samples") ?? []
                var recorded: Usage = try store.read("usage") ?? Usage()
                recorded.trim()
                if recorded.since == nil {
                    recorded.since = epoch
                    if !testing { try store.write(recorded, "usage") }
                }
                var capacityHistory = try store.read("capacity", as: CapacityHistory.self) ?? CapacityHistory()
                if let saved, capacityHistory.record(saved) {
                    if !testing { try store.write(capacityHistory, "capacity") }
                }
                let history = config.guardHistory ? SamplePoint.guardHistory() : []
                DispatchQueue.main.async { [self, recorded, capacityHistory] in
                    settings = config
                    scan = saved
                    scanVersion = version
                    capacity = capacityHistory
                    self.rules = rules.filter { $0.valid }.map { rule in
                        var safe = rule
                        if safe.throttle && safe.ownerID == nil { safe.throttle = false }
                        return safe
                    }
                    usage = recorded
                    events = records
                    limits = limited
                    points = series.filter { $0.at > epoch - 86400 }
                    guardPoints = history
                    lastGuard = epoch
                    if !testing { recoverLimits() }
                    loaded = true
                    begin()
                }
            } catch {
                DispatchQueue.main.async { [self] in
                    failedToLoad = true
                    loaded = true
                    fail(error.localizedDescription)
                    begin()
                }
            }
        }
    }

    func buildWindow(offscreen: Bool = false) {
        self.offscreen = offscreen
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController.add(self, name: "host")
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        let size = NSSize(width: 1340, height: 880)
        let screen = NSScreen.main?.visibleFrame.size ?? size
        let width = testing ? 1340 : min(size.width, screen.width - 48)
        let height = testing ? 880 : min(size.height, screen.height - 52)
        let rect = NSRect(x: 0, y: 0, width: width, height: height)
        let style: NSWindow.StyleMask = [.closable, .resizable, .miniaturizable, .titled, .fullSizeContentView]
        window = NSWindow(contentRect: rect, styleMask: style, backing: .buffered, defer: false)
        window.title = "Strata"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        window.isReleasedWhenClosed = false
        window.minSize = NSSize(width: 960, height: 650)
        window.animationBehavior = .none
        window.backgroundColor = NSColor.windowBackgroundColor
        window.delegate = self
        web = WKWebView(frame: rect, configuration: config)
        web.navigationDelegate = self
        web.setValue(false, forKey: "drawsBackground")
        web.allowsBackForwardNavigationGestures = false
        window.contentView = web
        window.center()
        if testing || offscreen {
            window.setFrameOrigin(NSPoint(x: -6000, y: -6000))
            window.orderBack(nil)
        } else {
            _ = window.setFrameAutosaveName("StrataMain")
            show()
        }
        let root = Bundle.main.resourceURL?.appendingPathComponent("UI", isDirectory: true)
        var target = root?.appendingPathComponent("index.html")
        #if DEBUG
            if !FileManager.default.fileExists(atPath: target?.path ?? "") {
                target = project.appendingPathComponent("dist/index.html")
            }
        #endif
        guard let target, FileManager.default.fileExists(atPath: target.path) else {
            fatalView("画面のファイルがありません。アプリをビルドし直してください。")
            return
        }
        localUI = target.standardizedFileURL
        web.loadFileURL(target, allowingReadAccessTo: target.deletingLastPathComponent())
    }

    func webView(
        _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping (WKNavigationActionPolicy) -> Void
    ) {
        let file = action.request.url
        let allow =
            file?.isFileURL == true && file?.standardizedFileURL == localUI && action.targetFrame?.isMainFrame == true
            && action.navigationType == .other
        decisionHandler(allow ? .allow : .cancel)
    }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        fatalView("画面を読み込めませんでした。")
    }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        ready = false
        store.log("UI process stopped", level: "error")
        webView.reload()
    }
    func fatalView(_ message: String) {
        store.log("Cannot load interface", level: "error")
        if testing { exit(2) }
        let prompt = NSAlert()
        prompt.messageText = message
        prompt.runModal()
        NSApp.terminate(nil)
    }
    func emit<T: Encodable>(_ type: String, _ value: T) {
        guard ready, loaded else { return }
        do {
            let data = try JSONEncoder().encode(Packet(type: type, payload: value))
            guard let body = String(data: data, encoding: .utf8) else { return }
            web.callAsyncJavaScript(
                "window.strataEvent(JSON.parse(packet))", arguments: ["packet": body], in: nil, in: .page
            ) { [weak self] result in
                guard let self else { return }
                if case .failure(let error) = result {
                    self.store.log("UI message failed", level: "error", ["event": type])
                    if self.testing {
                        print(
                            "Failed UI event", type, (error as NSError).userInfo["WKJavaScriptExceptionMessage"] ?? ""
                        )
                        exit(3)
                    }
                }
            }
        } catch { store.log("Encoding failed", level: "error", ["event": type]) }
    }
    func payload(_ full: Bool) -> StatePayload {
        StatePayload(
            home: home, chip: SystemProbe.chip, computer: Computer.label, computerIcon: Computer.icon,
            storePath: compact(store.state.path), guardAvailable: SamplePoint.guardDirectory != nil,
            settings: settings, rules: rules,
            events: events, limits: limits, plans: Advice.grouped(advice), evidence: evidence,
            usage: UsageData(last: usage.last, counts: usage.counts), scan: full ? scan : nil,
            live: full ? live : nil, samples: full ? points : nil, guardPoints: full ? guardPoints : nil,
            icons: full ? iconData : nil)
    }
    func refresh(_ all: Bool = false, history: Bool = false, icons: Bool = false) {
        guard visible else { return }
        evidence = evidenceFor(points, guardPoints: guardPoints)
        advice = Advice.make(
            scan?.items ?? [], live: live, usage: usage, settings: settings, evidence: evidence, events: events,
            capacity: capacity, samples: points, previousScanAt: scan?.previous)
        var data = payload(all)
        if history {
            data.samples = points
            data.guardPoints = guardPoints
        }
        if icons { data.icons = iconData }
        emit(all ? "init" : "refresh", data)
        lastRefresh = epoch
    }

    func begin() {
        guard ready && loaded else { return }
        loadIcons()
        refresh(true)
        if let pendingError {
            emit("failure", pendingError)
            self.pendingError = nil
        }
        if let progress = lastProgress { emit("progress", progress) }
        if clock != nil { return }
        sample()
        if !testing {
            configureStatus()
            NSWorkspace.shared.notificationCenter.addObserver(
                self, selector: #selector(activated(_:)),
                name: NSWorkspace.didActivateApplicationNotification, object: nil)
            if !failedToLoad && scan?.indexVersion != ScanResult.currentIndexVersion { startScan() }
        }
        let timer = Timer(timeInterval: 1, repeats: true) { [weak self] _ in self?.tick() }
        RunLoop.main.add(timer, forMode: .common)
        clock = timer
        if request != nil { showRequest() }
        if CommandLine.arguments.contains("--self-test") { checkBundle() }
        #if DEBUG
            if CommandLine.arguments.contains("--verify-window") { verifyWindow() }
        #endif
    }
    func checkBundle() {
        guard !failedToLoad else {
            print("State could not be loaded")
            exit(2)
        }
        // The WebKit bridge and live data must work even on the first launch without a cache.
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) { [self] in
            if live == nil {
                checkBundle()
                return
            }
            let script = """
                (() => {
                  const count = selector => document.querySelectorAll(selector).length
                  if (count('.metric') !== 3 || count('.brand') !== 1 || !document.styleSheets.length) return false
                  if (\(scan?.items.isEmpty==false ? "true":"false") && count('.node')<2) return false
                  document.querySelector('[data-action="metric"][data-value="memory"]').click()
                  if (!count('.plot') || !count('.node')) return false
                  document.querySelector('[data-action="page"][data-value="plan"]').click()
                  if (count('[role="tab"]') !== 3 || !count('#plan-content.memory')) return false
                  for (const metric of ['cpu', 'storage']) {
                    document.getElementById('plan-tab-' + metric).click()
                    if (!count('#plan-content.' + metric)) return false
                  }
                  document.querySelector('[data-action="page"][data-value="rules"]').click()
                  return count('.rule-template') === 4
                })()
                """
            web.evaluateJavaScript(script) { value, error in
                guard error == nil, value as? Bool == true else {
                    print("Strata controls unavailable")
                    exit(5)
                }
                print("Strata UI, resources, live metrics, plans and rules OK")
                NSApp.terminate(nil)
            }
        }
    }

    func fail(_ message: String) {
        store.log("Request failed", level: "error")
        if ready && loaded { emit("failure", message) } else { pendingError = message }
    }

    @objc func show() {
        if window == nil || testing { return }
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
        if ready && loaded && !lastVisible {
            lastVisible = true
            refresh(true)
        }
    }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        show()
        return true
    }
    func application(_ application: NSApplication, open urls: [URL]) {
        if let valid = urls.compactMap(AppRequest.init).first {
            request = valid
            showRequest()
        }
    }

    func showRequest() {
        guard ready, loaded, let action = request else { return }
        guard !acting, !reviewing, !failedToLoad else {
            self.request = nil
            fail("確認を開始できません。進行中の処理と設定を確認してください。")
            return
        }
        show()
        if case .plan(let metric) = action {
            request = nil
            emit("show-plan", metric)
            return
        }
        if case .process(let pid, let start) = action {
            if live == nil || epoch - (live?.at ?? 0) > 4 {
                sample()
                return
            }
            request = nil
            guard let row = live?.rows.first(where: { $0.pid == pid && $0.start == start }) else {
                fail("対象のプロセスは終了しました。")
                return
            }
            emit("inspect-process", row)
            return
        }
        request = nil
        do {
            let version = store.scanVersion
            scan = try store.read("scan")
            scanVersion = version
            refresh(true)
            switch action {
            case .item(let id):
                guard scan?.items.contains(where: { $0.id == id }) == true else {
                    throw Failure("スキャン結果に項目が見つかりません。")
                }
                emit("inspect-item", id)
            case .review(let ids):
                emit("reviewing", ids)
                review(ids)
            case .process, .plan: break
            }
        } catch { fail(error.localizedDescription) }
    }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if acting {
            emit("message", "処理が終わるまでお待ちください。")
            show()
            return .terminateCancel
        }
        return .terminateNow
    }
    func applicationWillTerminate(_ notification: Notification) {
        scanner?.cancel()
        clock?.invalidate()
        if !testing && !failedToLoad {
            recoverLimits()
            save(points, "samples")
            save(usage, "usage")
            store.log("Application stopped")
        }
    }
}
