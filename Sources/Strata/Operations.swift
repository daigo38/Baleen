import AppKit
import Foundation
import StrataCore

struct ResultMessage: Encodable {
    let message: String
    var page: String?
}

extension StrataApp {
    func review(_ ids: [String]) {
        guard !ids.isEmpty, scanner == nil, !acting, !reviewing else {
            fail("スキャンまたは実行中の処理が終わってからお試しください。")
            return
        }
        let keys = Set(ids)
        let items = scan?.items.filter { keys.contains($0.id) } ?? []
        guard keys.count == items.count else {
            fail("対象が見つかりません。スキャン結果を確認してください。")
            return
        }
        reviewed = []
        let ticket = UUID()
        reviewTicket = ticket
        reviewing = true
        let stamp = scan?.at
        actionQueue.async { [self] in
            let result = cleaner.review(items)
            DispatchQueue.main.async { [self] in
                guard reviewTicket == ticket else { return }
                reviewTicket = nil
                reviewing = false
                if scan?.at != stamp || scanner != nil {
                    fail("計測結果が変わりました。対象を選び直してください。")
                    return
                }
                reviewed = result.allowed ? items : []
                emit("review", result)
            }
        }
    }
    func trash(_ ids: [String]) {
        guard !acting, !reviewing, scanner == nil, !ids.isEmpty, ids == reviewed.map(\.id), !testing else {
            fail("対象と影響をもう一度確認してください。")
            return
        }
        let lease: ScanLease
        do {
            lease = try store.acquireScan()
            guard store.scanVersion == scanVersion else { throw Failure("別のスキャンが完了しました。対象を再確認してください。") }
        } catch {
            reviewed = []
            fail(error.localizedDescription)
            return
        }
        acting = true
        let files = reviewed
        reviewed = []
        actionQueue.async { [self] in
            var moved = Set<String>()
            var failures = [String]()
            var historyAvailable = true
            for item in files {
                do {
                    _ = try cleaner.send(item) { event in
                        try DispatchQueue.main.sync { try self.appendToHistory(event) }
                    }
                    moved.insert(item.id)
                } catch {
                    failures.append(error.localizedDescription)
                    do {
                        let event = Activity("trash", item.name, error.localizedDescription, failed: true)
                        try DispatchQueue.main.sync { try self.appendToHistory(event) }
                    } catch {
                        historyAvailable = false
                        break
                    }
                }
            }
            DispatchQueue.main.async { [self, moved, failures, historyAvailable, lease] in
                defer { withExtendedLifetime(lease) {} }
                acting = false
                if !moved.isEmpty {
                    scan?.comparison = nil
                    scan?.items.removeAll { moved.contains($0.id) }
                    if let scan {
                        save(scan, "scan")
                        scanVersion = store.scanVersion
                        emit("scan", scan)
                    }
                }
                refresh()
                let failed = failures.count
                if !historyAvailable {
                    fail((failures.last ?? "") + " 履歴に書き込めないため、残りの処理を中止しました。")
                    return
                }
                let text =
                    failed == 0
                    ? "\(moved.count) 件をゴミ箱に移動しました。履歴から復元できます。"
                    : "\(moved.count) 件を移動し、\(failed) 件を見送りました。履歴に理由を記録しました。"
                emit("done", ResultMessage(message: text, page: "history"))
                DispatchQueue.main.async { self.startScan() }
            }
        }
    }
    func confirmPurge(_ id: String) {
        guard !testing, !acting, let event = events.first(where: { $0.id == id }),
            let receipt = event.record, !event.purged, !event.restored
        else {
            fail("削除できる対象はありません。")
            return
        }
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "この1件を完全に削除しますか？"
        alert.informativeText =
            event.target + "（" + number(event.bytes ?? 0) + "）\n" + compact(receipt.source)
            + "\n\nこの操作は取り消せません。ほかのゴミ箱の項目は残します。"
        alert.addButton(withTitle: "キャンセル").keyEquivalent = "\r"
        alert.addButton(withTitle: "完全に削除").hasDestructiveAction = true
        alert.beginSheetModal(for: window) { [self] decision in
            guard decision == .alertSecondButtonReturn else { return }
            acting = true
            emit("purging", true)
            actionQueue.async { [self] in
                do {
                    let result = try cleaner.purgeConfirmed(event)
                    DispatchQueue.main.async { [self] in
                        acting = false
                        if let ix = events.firstIndex(where: { $0.id == id }) { events[ix].purged = true }
                        record(result)
                        refresh()
                        sample()
                        emit("done", ResultMessage(message: "選択した1件だけを完全に削除しました。", page: "history"))
                    }
                } catch {
                    DispatchQueue.main.async { [self] in
                        acting = false
                        record(Activity("purge", event.target, "削除できませんでした。", failed: true))
                        refresh()
                        fail(error.localizedDescription)
                    }
                }
            }
        }
    }

    func restoreEvent(_ id: String) {
        guard !acting, !testing, let event = events.first(where: { $0.id == id }) else {
            fail("復元対象が見つかりません。")
            return
        }
        if let scanner { scanner.cancel() }
        reviewed = []
        acting = true
        fileQueue.async { [self] in
            do {
                let lease = try store.acquireScan()
                defer { withExtendedLifetime(lease) {} }
                let result = try cleaner.restore(event)
                DispatchQueue.main.async { [self] in
                    acting = false
                    if let ix = events.firstIndex(where: { $0.id == id }) { events[ix].restored = true }
                    record(result)
                    refresh()
                    emit("done", ResultMessage(message: "元の場所へ戻しました。", page: "history"))
                    if scanner != nil { pendingScan = true } else { startScan() }
                }
            } catch {
                DispatchQueue.main.async { [self] in
                    acting = false
                    fail(error.localizedDescription)
                }
            }
        }
    }
    func inspect(_ item: StorageItem, _ components: [String]) {
        let token = UUID()
        contentsID = token
        actionQueue.async { [self] in
            do {
                let contents = try Inspector.inspect(item, components: components) {
                    DispatchQueue.main.sync { self.contentsID != token }
                }
                DispatchQueue.main.async { [self] in
                    if contentsID == token { emit("contents", contents) }
                }
            } catch {
                DispatchQueue.main.async { [self] in
                    if contentsID == token { fail(error.localizedDescription) }
                }
            }
        }
    }
    func export(
        _ format: String, ids: [String]?, axes: [String]?, tokens: [String]?, metric: String?, plan: PlanMetric?
    ) throws {
        let grouping = tokens == nil ? StorageDimension.pair(axes) : nil
        let processAxes = tokens == nil ? nil : ProcessDimension.pair(axes)
        guard let live else { throw Failure("最初の計測をお待ちください。") }
        let wanted = ids.map { Set($0) }
        let items = (scan?.items ?? []).filter { wanted?.contains($0.id) ?? true }
        let report = Report(
            scan: scan, selected: items, live: live, settings: settings, usage: usage, evidence: evidence,
            rules: rules, events: events, limit: format == "file" ? Int.max : 30, paths: format == "file",
            axes: grouping, processTokens: tokens.map { Set($0) }, metric: metric, processAxes: processAxes,
            plan: plan, displayedAdvice: plan == nil ? nil : advice, capacity: capacity, samples: points)
        if format == "file" {
            let dialog = NSSavePanel()
            dialog.nameFieldStringValue = "Strata-\(epoch).json"
            dialog.allowedContentTypes = [.json]
            dialog.beginSheetModal(for: window) { [self] response in
                guard response == .OK, let target = dialog.url else { return }
                do {
                    let encoder = JSONEncoder()
                    encoder.outputFormatting = [.prettyPrinted, .withoutEscapingSlashes]
                    try encoder.encode(report).write(to: target, options: .atomic)
                    emit("done", ResultMessage(message: "分析結果を保存しました。"))
                } catch { fail("ファイルを保存できませんでした。") }
            }
            return
        }
        let value: String
        if format == "json" {
            let encoder = JSONEncoder()
            encoder.outputFormatting = [.withoutEscapingSlashes]
            value = String(decoding: try encoder.encode(report), as: UTF8.self)
        } else {
            value = report.text
        }
        NSPasteboard.general.clearContents()
        guard NSPasteboard.general.setString(value, forType: .string) else { throw Failure("クリップボードにコピーできませんでした。") }
        emit("done", ResultMessage(message: "クリップボードにコピーしました。"))
    }
}
