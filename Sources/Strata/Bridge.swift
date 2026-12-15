import AppKit
import StrataCore
import UserNotifications
import WebKit

extension StrataApp {
    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        guard message.frameInfo.isMainFrame, message.frameInfo.request.url?.isFileURL == true,
            message.frameInfo.request.url?.standardizedFileURL == localUI,
            let obj = message.body as? [String: Any], let type = obj["type"] as? String
        else { return }
        if type == "ready" {
            ready = true
            begin()
            return
        }
        if type == "ui-error" {
            store.log("Interface error", level: "error")
            if testing {
                print("UI error", obj["error"] ?? "")
                exit(4)
            }
            fail("表示を更新できません。ウインドウを一度閉じて開き直してください。")
            return
        }
        guard loaded else { return }
        if testing && !["review", "inspect", "stop-inspect", "cancel-review"].contains(type) { return }
        if failedToLoad && !["inspect", "stop-inspect", "export", "reveal"].contains(type) {
            fail("設定を読み込めないため、変更操作を停止しました。")
            return
        }
        let id = obj["id"] as? String ?? ""
        let ids = obj["ids"] as? [String] ?? []
        let parts = obj["components"] as? [String] ?? []
        do {
            switch type {
            case "scan": startScan()
            case "cancel-scan":
                pendingScan = false
                scanner?.cancel()
            case "inspect", "reveal":
                guard let item = scan?.items.first(where: { $0.id == id }) else { throw Failure("項目が見つかりません。") }
                if type == "inspect" {
                    inspect(item, parts)
                } else {
                    let path = try Inspector.resolve(item, parts)
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
                }
            case "stop-inspect": contentsID = nil
            case "review": review(ids)
            case "cancel-review":
                reviewed = []
                reviewTicket = nil
                reviewing = false
            case "trash": trash(ids)
            case "restore": restoreEvent(id)
            case "purge": confirmPurge(id)
            case "lower", "reset", "quit":
                guard let pid = (obj["pid"] as? NSNumber)?.int32Value,
                    let start = (obj["start"] as? NSNumber)?.uint64Value
                else {
                    throw Failure("プロセスを選んでください。")
                }
                if type == "reset", let limit = limits.first(where: { $0.pid == pid && $0.start == start }) {
                    try release(limit)
                } else {
                    guard let row = live?.rows.first(where: { $0.pid == pid && $0.start == start }) else {
                        throw Failure("対象のプロセスは終了しました。")
                    }
                    switch type {
                    case "lower": try throttle(row)
                    case "quit": try quit(row)
                    default: throw Failure("このプロセスの優先度はすでに戻っています。")
                    }
                }
                refresh()
                sample()
                emit(
                    "done",
                    ResultMessage(
                        message: type == "quit" ? "通常終了を依頼しました。" : type == "reset" ? "優先度を元に戻しました。" : "優先度を10分間下げました。"
                    ))
            case "export":
                let plan = (obj["plan"] as? String).flatMap(PlanMetric.init(rawValue:))
                guard obj["plan"] == nil || plan != nil else { throw Failure("最適化の対象を確認してください。") }
                try export(
                    obj["format"] as? String ?? "text", ids: obj["ids"] as? [String],
                    axes: obj["axes"] as? [String], tokens: obj["processes"] as? [String],
                    metric: obj["metric"] as? String, plan: plan)
            case "setting": try updateSetting(id, obj["value"])
            case "add-folder": addFolder()
            case "rule":
                guard let data = obj["rule"] as? [String: Any] else { throw Failure("ルールを選択してください。") }
                var rule = try JSONDecoder().decode(Rule.self, from: JSONSerialization.data(withJSONObject: data))
                guard rule.valid else { throw Failure("しきい値と継続時間を確認してください。") }
                let old = rules.first { $0.id == rule.id }
                try rule.bind(previous: old, items: scan?.items ?? [], rows: live?.rows ?? [])
                rule.last = old?.last
                var list = rules.filter { $0.id != rule.id }
                list.insert(rule, at: 0)
                try store.write(list, "rules")
                rules = list
                evaluator.reset(rule.id)
                if !rule.enabled || old?.target != rule.target || old?.ownerID != rule.ownerID || !rule.throttle {
                    clearExpired(rule: rule.id)
                }
                record(Activity("rule", rule.title, rule.enabled ? "ルールを有効にしました。" : "ルールを停止しました。"))
                refresh()
                emit("done", ResultMessage(message: "ルールを保存しました。", page: "rules"))
                if let scan { handleRules(sample: nil, items: scan.items) }
                if let live { handleRules(sample: live, items: nil) }
            case "remove-rule":
                guard let rule = rules.first(where: { $0.id == id }) else { throw Failure("ルールが見つかりません。") }
                let list = rules.filter { $0.id != id }
                try store.write(list, "rules")
                rules = list
                evaluator.reset(id)
                clearExpired(rule: id)
                record(Activity("rule", rule.title, "ルールを削除しました。"))
                refresh()
                emit("done", ResultMessage(message: "ルールを削除しました。"))
            default: break
            }
        } catch { fail(error.localizedDescription) }
    }
    private func updateSetting(_ key: String, _ value: Any?) throws {
        var config = settings
        let enabled = value as? Bool == true
        switch key {
        case "menu": config.menu = enabled
        case "notify":
            if enabled {
                UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) {
                    [weak self] granted, _ in
                    DispatchQueue.main.async {
                        guard let self else { return }
                        self.settings.notify = granted
                        self.save(self.settings, "settings")
                        self.refresh()
                        if !granted { self.fail("システム設定で Strata の通知を許可してください。") }
                    }
                }
                return
            }
            config.notify = false
        case "automatic-folder":
            guard let path = value as? String, let scan,
                (scan.discoveredFolders ?? []).contains(path) || (scan.automaticFolders ?? []).contains(path)
            else { throw Failure("開発フォルダを再スキャンしてください。") }
            var selected = Set(config.automaticSelection ?? scan.automaticFolders ?? [])
            if selected.contains(path) {
                selected.remove(path)
            } else {
                guard !config.folders.contains(where: { subpath(path, in: $0) || subpath($0, in: path) }) else {
                    throw Failure("追加済みのフォルダと重なります。")
                }
                selected.insert(path)
            }
            config.automaticSelection = selected.sorted()
        case "linked-folders":
            guard let id = value as? String, let scan,
                let group = scan.linkedFolders?.first(where: { $0.id == id }),
                let current = Discovery.linked(in: (scan.automaticFolders ?? []) + config.folders)
                    .first(where: { $0.id == id }), current.targets == group.targets
            else { throw Failure("リンク先が変わりました。再スキャンしてください。") }
            for target in current.targets where !config.folders.contains(target) {
                config.folders.append(target)
            }
        case "guardHistory": config.guardHistory = enabled
        case "interval":
            guard let n = value as? Int, [30, 60, 180, 360, 720, 1440].contains(n) else { return }
            config.interval = n
        case "age":
            guard let n = value as? Int, [7, 14, 30, 60, 90, 180].contains(n) else { return }
            config.age = n
        case "auto-pins": config.pins = nil
        case "pins":
            guard let kinds = value as? [String], kinds.allSatisfy({ Kind(rawValue: $0) != nil }) else { return }
            config.pins = kinds
        case "ignore":
            guard let item = value as? String else { return }
            if config.ignore.contains(item) {
                config.ignore.removeAll { $0 == item }
            } else if scan?.items.contains(where: { $0.id == item }) == true {
                config.ignore.append(item)
            }
        case "remove-folder":
            guard let path = value as? String else { return }
            config.folders.removeAll { $0 == path }
        default: return
        }
        try store.write(config, "settings")
        settings = config
        configureStatus()
        if key == "guardHistory" { guardPoints = config.guardHistory ? SamplePoint.guardHistory() : [] }
        refresh(history: key == "guardHistory")
        if ["remove-folder", "automatic-folder", "linked-folders"].contains(key) { rescanSettings() }
    }
    private func rescanSettings() {
        if let scanner {
            pendingScan = true
            scanner.cancel()
        } else {
            startScan()
        }
    }
    private func addFolder() {
        let dialog = NSOpenPanel()
        dialog.canChooseDirectories = true
        dialog.canChooseFiles = false
        dialog.canCreateDirectories = false
        dialog.allowsMultipleSelection = true
        dialog.prompt = "スキャン対象に追加"
        dialog.beginSheetModal(for: window) { [self] response in
            guard response == .OK else { return }
            var config = settings
            for url in dialog.urls {
                guard let path = physicalDirectory(url.path) else {
                    fail("選択したフォルダにアクセスできません。場所とアクセス権を確認してください。")
                    return
                }
                if (scan?.roots ?? []).contains(where: { subpath(path, in: $0) || subpath($0, in: path) })
                    || config.folders.contains(where: { subpath(path, in: $0) || subpath($0, in: path) })
                {
                    fail("スキャン範囲が重複します。既存の範囲と重ならないフォルダを選んでください。")
                    return
                }
                config.folders.append(path)
            }
            do {
                try store.write(config, "settings")
                settings = config
                refresh()
                rescanSettings()
            } catch { fail(error.localizedDescription) }
        }
    }
}
