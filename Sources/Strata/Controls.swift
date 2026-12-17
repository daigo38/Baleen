import AppKit
import StrataCore
import UserNotifications

extension StrataApp {
    func configureMenu() {
        let menu = NSMenu()
        let primary = NSMenu()
        primary.addItem(
            withTitle: "Strata について", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)),
            keyEquivalent: "")
        primary.addItem(withTitle: "設定…", action: #selector(openSettings), keyEquivalent: ",")
        primary.addItem(.separator())
        primary.addItem(withTitle: "Strata を隠す", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        primary.addItem(withTitle: "Strata を終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        menu.addItem(withTitle: "Strata", action: nil, keyEquivalent: "").submenu = primary
        let file = NSMenu(title: "ファイル")
        file.addItem(withTitle: "再スキャン", action: #selector(rescan), keyEquivalent: "r")
        file.addItem(withTitle: "検索", action: #selector(search), keyEquivalent: "f")
        file.addItem(withTitle: "ウインドウを閉じる", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        menu.addItem(withTitle: "ファイル", action: nil, keyEquivalent: "").submenu = file
        let edit = NSMenu(title: "編集")
        for (name, action, key) in [
            ("取り消す", "undo:", "z"), ("切り取り", "cut:", "x"), ("コピー", "copy:", "c"),
            ("貼り付け", "paste:", "v"), ("すべて選択", "selectAll:", "a"),
        ] {
            edit.addItem(withTitle: name, action: Selector(action), keyEquivalent: key)
        }
        menu.addItem(withTitle: "編集", action: nil, keyEquivalent: "").submenu = edit
        let win = NSMenu(title: "ウインドウ")
        win.addItem(withTitle: "Strata を表示", action: #selector(show), keyEquivalent: "0")
        win.addItem(withTitle: "しまう", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        win.addItem(withTitle: "拡大／縮小", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        menu.addItem(withTitle: "ウインドウ", action: nil, keyEquivalent: "").submenu = win
        NSApp.mainMenu = menu
        NSApp.windowsMenu = win
    }
    @objc func openSettings() {
        show()
        emit("navigate", "settings")
    }
    @objc func search() {
        show()
        emit("navigate", "search")
    }
    @objc func rescan() { startScan() }
    func configureStatus() {
        guard !testing else { return }
        if !settings.menu, let item = status {
            NSStatusBar.system.removeStatusItem(item)
            status = nil
        }
        if settings.menu && status == nil {
            let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
            item.button?.image = NSImage(systemSymbolName: "memorychip", accessibilityDescription: "Strata")
            item.button?.imagePosition = .imageLeading
            let menu = NSMenu()
            menu.addItem(withTitle: "Strata を表示", action: #selector(show), keyEquivalent: "")
            menu.addItem(withTitle: "再スキャン", action: #selector(rescan), keyEquivalent: "")
            menu.addItem(withTitle: "設定…", action: #selector(openSettings), keyEquivalent: "")
            menu.addItem(.separator())
            menu.addItem(withTitle: "終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
            item.menu = menu
            status = item
        }
    }

    func record(_ event: Activity) {
        do { try appendToHistory(event) } catch { fail(error.localizedDescription) }
    }
    func appendToHistory(_ event: Activity) throws {
        guard !testing, !failedToLoad else { throw Failure("実行履歴を保存できません。") }
        var next = [event] + events
        if next.count > 600 {
            next = next.enumerated().compactMap { i, e in
                i < 500 || (e.record != nil && !e.restored && !e.purged) ? e : nil
            }
        }
        try store.write(next, "history")
        events = next
        store.log(
            "Recorded action", level: event.failed ? "error" : "info", ["action": event.action, "id": event.id])
    }
    func clearExpired(all: Bool = false, rule: String? = nil) {
        let foreground = NSWorkspace.shared.frontmostApplication?.processIdentifier
        let name = live?.rows.first(where: { $0.pid == foreground })?.owner
        let prior = limits
        for limit in prior {
            let matchingRule = rule != nil && rule == limit.rule
            let front =
                limit.rule != nil
                && (name == limit.owner
                    || live?.rows.contains(where: {
                        $0.pid == foreground && limit.ownerID != nil && $0.classification?.id == limit.ownerID
                    }) == true)
            if all || matchingRule || limit.until <= epoch || !limit.active || front {
                do { try release(limit) } catch { fail(error.localizedDescription) }
            }
        }
        if prior != limits && visible { refresh() }
    }
    func recoverLimits() { clearExpired(all: true) }
    func release(_ limit: Limit) throws {
        let active = limit.active
        try ProcessPolicy.restore(limit)
        limits.removeAll { $0 == limit }
        save(limits, "limits")
        record(Activity("reset", limit.owner, active ? "優先度を元に戻しました。" : "対象が終了したか、優先度が解除されました。"))
    }
    func throttle(_ row: RuntimeRow, rule: Rule? = nil) throws {
        guard !limits.contains(where: { $0.pid == row.pid && $0.start == row.start }) else {
            throw Failure("すでに優先度を下げています。")
        }
        let limit = try ProcessPolicy.lower(row, seconds: 600, rule: rule?.id)
        do { try store.write(limits + [limit], "limits") } catch {
            try ProcessPolicy.restore(limit)
            throw error
        }
        limits.append(limit)
        let prefix = rule == nil ? "" : "ルールを適用し、"
        record(Activity("lower", row.owner, prefix + "\(row.name)（PID \(row.pid)）の優先度を10分間下げました。"))
    }
    func quit(_ row: RuntimeRow) throws {
        guard row.terminable, ProcessPolicy.valid(pid: row.pid, start: row.start),
            let app = NSRunningApplication(processIdentifier: row.pid), app.activationPolicy == .regular,
            app.bundleURL?.path == row.appPath, app.terminate()
        else {
            throw Failure("通常終了を依頼できません。アプリの状態を確認してください。")
        }
        record(Activity("quit", row.owner, "通常終了を依頼しました。未保存の作業があると確認画面が開く場合があります。"))
        DispatchQueue.main.asyncAfter(deadline: .now() + 4) { [weak self] in
            guard let self else { return }
            let done = app.isTerminated || !ProcessPolicy.valid(pid: row.pid, start: row.start)
            let msg = done ? "終了を確認しました。" : "まだ起動中です。保存画面や実行中の処理を確認してください。"
            record(Activity("quit", row.owner, msg))
            emit("message", row.owner + " · " + msg)
            refresh()
        }
    }

    func handleRules(sample: LiveSample?, items: [StorageItem]?) {
        guard !testing, !failedToLoad else { return }
        var updated = false
        for (i, rule) in rules.enumerated() where rule.enabled {
            guard var message = evaluator.check(rule, sample: sample, items: items) else { continue }
            if rule.throttle, rule.ownerID != nil, let snapshot = sample {
                let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
                let active = snapshot.rows.contains { rule.matches($0) && $0.pid == front }
                let candidate = snapshot.rows.filter {
                    rule.matches($0) && $0.adjustable && !$0.limited && ($0.cpu ?? 0) > 0
                }
                .max { ($0.cpu ?? 0) < ($1.cpu ?? 0) }
                if !active, let row = candidate,
                    !limits.contains(where: { $0.owner == row.owner || $0.rule == rule.id })
                {
                    do {
                        try throttle(row, rule: rule)
                        message += " 最も負荷の高い対象の優先度を10分間下げました。"
                    } catch { message += " " + error.localizedDescription }
                } else {
                    message += " 前面で使用中か、変更できるプロセスがないため優先度は変更していません。"
                }
            }
            rules[i].last = epoch
            record(Activity("alert", rule.title, message))
            if visible { emit("message", rule.title + " · " + message) }
            notify(rule.title, message)
            updated = true
        }
        if updated {
            save(rules, "rules")
            if visible { refresh() }
        }
    }

    func notify(_ title: String, _ body: String) {
        guard settings.notify && !testing else { return }
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        let request = UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil)
        UNUserNotificationCenter.current().add(request) { [weak self] error in
            if error != nil { DispatchQueue.main.async { self?.fail("通知を送れません。システム設定で通知の許可を確認してください。") } }
        }
    }
    func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
        withCompletionHandler completion: @escaping (UNNotificationPresentationOptions) -> Void
    ) {
        completion([.banner, .list])
    }
    func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler completion: @escaping () -> Void
    ) {
        DispatchQueue.main.async { [self] in
            show()
            emit("navigate", "history")
            completion()
        }
    }
}
