import AppKit
import IOKit
import StrataCore
import UserNotifications
import WebKit

enum Computer {
    static let label: String = {
        let device = IORegistryEntryFromPath(kIOMainPortDefault, "IODeviceTree:/product")
        if device != IO_OBJECT_NULL {
            defer { IOObjectRelease(device) }
            if let data = IORegistryEntryCreateCFProperty(device, "product-name" as CFString, kCFAllocatorDefault, 0)?
                .takeRetainedValue() as? Data
            {
                let name = String(decoding: data.prefix(while: { $0 != 0 }), as: UTF8.self)
                if let model = name.components(separatedBy: " (").first, !model.isEmpty { return model }
            }
        }
        var buf = [CChar](repeating: 0, count: 64)
        var n = buf.count
        if sysctlbyname("hw.model", &buf, &n, nil, 0) == 0 {
            let id = String(cString: buf)
            for family in [
                "MacBook Pro", "MacBook Air", "MacBook", "iMac Pro", "iMac", "Mac mini", "Mac Pro", "Mac Studio",
            ]
            where id.hasPrefix(family.replacingOccurrences(of: " ", with: "")) { return family }
        }
        return "この Mac"
    }()
    @MainActor static let icon = NSImage(named: NSImage.computerName).flatMap(png)
    @MainActor static func png(_ icon: NSImage) -> String? {
        let rect = NSRect(x: 0, y: 0, width: 64, height: 64)
        guard
            let bitmap = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 64, pixelsHigh: 64,
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
                bytesPerRow: 0, bitsPerPixel: 0), let ctx = NSGraphicsContext(bitmapImageRep: bitmap)
        else { return nil }
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = ctx
        ctx.imageInterpolation = .high
        icon.draw(in: rect, from: .zero, operation: .copy, fraction: 1)
        NSGraphicsContext.restoreGraphicsState()
        return bitmap.representation(using: .png, properties: [:]).map {
            "data:image/png;base64," + $0.base64EncodedString()
        }
    }
}

extension StrataApp {
    func save<T: Encodable>(_ record: T, _ key: String) {
        guard !testing, !failedToLoad else { return }
        do { try store.write(record, key) } catch { fail(error.localizedDescription) }
    }
    var visible: Bool {
        testing || offscreen || (window?.isVisible == true && window?.occlusionState.contains(.visible) == true)
    }
    var monitoring: Bool { settings.menu || rules.contains(where: \.enabled) || !limits.isEmpty }
    func tick() {
        let t = epoch
        if t / 86400 != lastDay {
            if !testing {
                store.rotate()
                usage.trim()
            }
            lastDay = t / 86400
        }
        if !visible && !monitoring && (testing || failedToLoad) {
            lastVisible = false
            return
        }
        let appeared = visible && !lastVisible
        let rate: Int64 = visible ? 3 : (monitoring ? 10 : 30)
        if !reading && (t - lastMeasure >= rate || t < lastMeasure || appeared) { sample() }
        if appeared { refresh(true) }
        lastVisible = visible
        if testing || failedToLoad { return }
        if t - lastCacheCheck >= 5 && scanner == nil && !acting && !checkingCache && !reviewing {
            lastCacheCheck = t
            if let version = store.scanVersion, version != scanVersion { reloadCache(version) }
        }
        if settings.guardHistory && t - lastGuard >= 300 {
            lastGuard = t
            probeQueue.async { [weak self] in
                let historic = SamplePoint.guardHistory()
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.settings.guardHistory else { return }
                    self.guardPoints = historic
                    if self.visible { self.refresh(history: true) }
                }
            }
        }
        if !acting, scanner == nil {
            let trigger = autoScanTrigger(
                at: t, scanAt: scan?.at, lastScanRequest: lastScanRequest,
                hasStorageRule: rules.contains(where: { $0.enabled && $0.trigger == .storage }),
                intervalMinutes: settings.interval)
            if trigger != nil { startScan() }
        }
    }

    func sample() {
        guard !reading else { return }
        reading = true
        lastMeasure = epoch
        let index = runtimeIndex
        probeQueue.async { [self] in
            let snapshot = probe.read(index: index)
            DispatchQueue.main.async { [self] in accept(snapshot) }
        }
    }

    func accept(_ snapshot: LiveSample) {
        reading = false
        var data = snapshot
        data.identifyApps(limits: limits)
        let first = live == nil
        let readingsChanged = (live?.cpu == nil) != (data.cpu == nil) || live?.pressure != data.pressure
        live = data
        if first { loadIcons() }
        if visible { emit("sample", data) }
        if request != nil { showRequest() }
        if !testing && !failedToLoad {
            if let status {
                let ram = Double(data.used) / Double(max(1, data.physical)) * 100
                status.button?.title = String(format: " %.0f%%", ram)
                status.button?.toolTip =
                    "メモリ \(number(data.used)) ・ CPU \(Int(data.cpu ?? 0))% ・ 空き \(number(data.free))"
            }
            if data.cpu != nil && data.at - (points.last?.at ?? 0) >= 60 {
                points = points.filter { $0.at > data.at - 86400 }
                var point = SamplePoint(data)
                if let pid = NSWorkspace.shared.frontmostApplication?.processIdentifier,
                    let front = data.rows.first(where: { $0.pid == pid })
                {
                    point.front = front.owner
                }
                points.append(point)
                save(points, "samples")
                if visible { refresh(history: true) }
            }
            handleRules(sample: data, items: nil)
            clearExpired()
        }
        // Refresh recommendations as soon as CPU samples become available or pressure changes.
        if visible && (first || (readingsChanged && data.at > lastRefresh) || data.at - lastRefresh > 30) {
            refresh(icons: first)
        }
    }
    @objc func activated(_ notification: Notification) {
        guard !testing, !failedToLoad,
            let app = notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
            app.activationPolicy == .regular, app.processIdentifier != getpid()
        else { return }
        let base = app.bundleURL?.deletingPathExtension().lastPathComponent ?? app.localizedName ?? ""
        guard !base.isEmpty else { return }
        let name = live?.rows.first { $0.pid == app.processIdentifier }?.owner ?? base
        usage.activate(name)
        save(usage, "usage")
        if limits.contains(where: { $0.rule != nil && $0.owner == name }) { clearExpired() }
    }
    private func reloadCache(_ version: FileIdentity) {
        checkingCache = true
        fileQueue.async { [self] in
            do {
                let saved: ScanResult? = try store.read("scan")
                let capacityHistory = try saved.map { try store.recordCapacity($0) } ?? CapacityHistory()
                DispatchQueue.main.async { [self, capacityHistory] in
                    checkingCache = false
                    guard !acting, !reviewing, scanner == nil, store.scanVersion == version, let saved else { return }
                    scan = saved
                    scanVersion = version
                    capacity = capacityHistory
                    reviewed = []
                    loadIcons()
                    if visible { emit("scan", saved) }
                    handleRules(sample: nil, items: saved.items)
                    if visible { refresh(icons: true) }
                }
            } catch {
                DispatchQueue.main.async { [self] in
                    checkingCache = false
                    scanVersion = version
                    fail(error.localizedDescription)
                }
            }
        }
    }

    func startScan() {
        guard !testing, !failedToLoad, !acting, scanner == nil else { return }
        let worker = StorageScanner()
        scanner = worker
        lastScanRequest = epoch
        let config = settings
        reviewed = []
        store.log("Scan started")
        fileQueue.async { [self] in
            do {
                let lease = try store.acquireScan()
                defer { withExtendedLifetime(lease) {} }
                let old: ScanResult? = try store.read("scan")
                var result = try worker.run(settings: config, includeDefaults: includeDefaultRoots) { p in
                    DispatchQueue.main.async { [weak self] in
                        self?.lastProgress = p
                        if self?.visible == true { self?.emit("progress", p) }
                    }
                }
                result.compare(with: old)
                guard !worker.cancelled else { throw Failure("スキャンを中止しました。") }
                try store.write(result, "scan")
                let capacityHistory = try store.recordCapacity(result)
                let version = store.scanVersion
                store.log(
                    "Scan completed",
                    ["durationMs": result.elapsed, "files": result.files, "skipped": result.skipped])
                DispatchQueue.main.async { [self, result, capacityHistory] in
                    scan = result
                    scanVersion = version
                    capacity = capacityHistory
                    finishScan()
                    loadIcons()
                    if visible { emit("scan", result) }
                    handleRules(sample: nil, items: result.items)
                    if visible { refresh(icons: true) }
                }
            } catch {
                DispatchQueue.main.async { [self] in
                    if worker.cancelled {
                        store.log("Scan cancelled")
                        emit("message", "スキャンを中止しました。前回の結果を表示しています。")
                    } else {
                        fail(error.localizedDescription)
                    }
                    finishScan()
                }
            }
        }
    }
    func finishScan() {
        lastProgress = nil
        scanner = nil
        if visible { emit("progress", Optional<ScanProgress>.none) }
        if pendingScan {
            pendingScan = false
            startScan()
        }
    }

    func loadIcons() {
        let list = scan?.items ?? []
        var urls: [String: String] = [:]
        for item in list where item.kind == .application && item.path.hasSuffix(".app") {
            if item.path.hasPrefix("/Applications/") || item.path.hasPrefix(home + "/Applications/") {
                urls[item.owner] = item.path
            }
        }
        if let xcode = urls["Xcode"] { urls["Simulator"] = xcode + "/Contents/Developer/Applications/Simulator.app" }
        let liveRows = live?.rows ?? []
        for item in liveRows {
            if let path = item.appPath, path.hasPrefix("/Applications/") || path.hasPrefix("/System/Applications/") {
                urls[item.owner] = path
            }
        }
        let topOwners = Dictionary(grouping: list, by: \.owner).mapValues { $0.reduce(0) { $0 + $1.bytes } }
        var names = Set(topOwners.sorted { $0.value > $1.value }.prefix(75).map(\.key))
        names.formUnion(liveRows.prefix(70).map(\.owner))
        for name in names where iconData[name] == nil {
            guard let path = urls[name], FileManager.default.fileExists(atPath: path) else { continue }
            iconData[name] = Computer.png(NSWorkspace.shared.icon(forFile: path))
        }
    }
}
