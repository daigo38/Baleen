#if DEBUG
    import AppKit
    import Foundation
    import StrataCore
    import WebKit
    import XCTest
    @testable import Strata

    // This exercises the real WebKit bridge and Finder Trash using only a freshly-created fixture.
    final class WindowTests: XCTestCase {
        private func fixtureLocation() throws -> URL {
            let path = try XCTUnwrap(realpath(FileManager.default.temporaryDirectory.path, nil))
            defer { free(path) }
            return URL(fileURLWithPath: String(cString: path)).appendingPathComponent(
                "StrataUI-" + UUID().uuidString)
        }
        @MainActor private func waitFor(_ what: String, _ predicate: () -> Bool) async throws {
            for _ in 0..<200 {
                if predicate() { return }
                try await Task.sleep(nanoseconds: 30_000_000)
            }
            throw Failure("Timed out waiting for " + what)
        }
        @MainActor private func run(_ controller: StrataApp, _ script: String) async throws {
            let js = """
                (()=>{
                  function click(key,value){
                    const target=[...document.querySelectorAll('[data-action="'+key+'"]')].find(b=>value==null||b.dataset.value===value)
                    if(!target)throw new Error('Cannot click '+key)
                    target.click()
                  }
                  \(script)
                  return true
                })()
                """
            do { _ = try await controller.web.evaluateJavaScript(js) } catch {
                let detail = (error as NSError).userInfo["WKJavaScriptExceptionMessage"] as? String
                throw Failure(detail ?? error.localizedDescription)
            }
        }

        @MainActor private func closeWindow(_ controller: StrataApp) {
            controller.clock?.invalidate()
            controller.scanner?.cancel()
            NSWorkspace.shared.notificationCenter.removeObserver(controller)
            controller.web.configuration.userContentController.removeScriptMessageHandler(forName: "host")
            controller.window.close()
        }

        @MainActor
        func testGroupMapDrillsDownWithoutLosingTheParentSelection() async throws {
            _ = NSApplication.shared
            NSApp.setActivationPolicy(.accessory)
            let fm = FileManager.default
            guard fm.fileExists(atPath: project.appendingPathComponent("dist/index.html").path) else {
                throw XCTSkip("Run bun run build before exercising the native web view.")
            }
            let root = try fixtureLocation()
            let library = root.appendingPathComponent("local")
            defer { try? fm.removeItem(at: root) }
            // The first seven projects occupy the main flow. All other projects share a family.
            for index in 0..<157 {
                let folder = library.appendingPathComponent(String(format: "Studio-%03d", index))
                try fm.createDirectory(at: folder, withIntermediateDirectories: true)
                try Data("{}".utf8).write(to: folder.appendingPathComponent("package.json"))
                try Data(repeating: UInt8(index), count: index < 7 ? 128 * 1024 : 4096).write(
                    to: folder.appendingPathComponent("work.md"))
            }
            let store = LocalStore(root)
            try store.prepare()
            let controller = StrataApp(store: store, includeDefaultRoots: false)
            controller.settings.folders = [library.path]
            controller.settings.guardHistory = false
            let scan = try StorageScanner().run(settings: controller.settings, includeDefaults: false)
            XCTAssertEqual(scan.files, 314)
            try store.write(scan, "scan")
            controller.scan = scan
            controller.scanVersion = store.scanVersion
            controller.loaded = true
            controller.buildWindow(offscreen: true)
            defer { closeWindow(controller) }
            try await waitFor("ready") { controller.ready && controller.live != nil }
            controller.clock?.invalidate()
            try await run(
                controller,
                """
                const sheet=document.getElementById('sheet')
                const find=selector=>sheet.querySelector(selector)
                const press=selector=>find(selector).click()
                const board=document.getElementById('board')
                const first=board.querySelector('.group-node.left')
                if(first?.querySelector('.node-count').textContent!=='150') throw new Error('Group size')
                const label=first.getAttribute('aria-label')
                const cells=[...board.querySelectorAll('.ribbon')].map(e=>e.dataset.tip).sort()
                click('mode','matrix')
                const row=board.querySelector('.matrix .group-node.left')
                if(row?.getAttribute('aria-label')!==label||row.querySelector('.node-count').textContent!=='150')
                  throw new Error('Top-level matrix ungrouped the projects')
                const values=[...board.querySelectorAll('.matrix .cell')].map(e=>e.dataset.tip).sort()
                if(JSON.stringify(cells)!==JSON.stringify(values))throw new Error('Flow and matrix intersections diverged')
                row.click()
                if(!find('.matrix')||!find('.chart-pager.members'))throw new Error('Matrix did not keep its mode')
                press('[data-action=close]')
                click('mode','flow')
                const root = board.querySelector('.flow')
                root.querySelector('.group-node.left').click()
                if(!find('.flow .ribbon')||find('[data-action=add-lens]'))throw new Error('Missing or actionable chart')
                const total=find('.detail-totals strong').textContent
                press('.chart-pager.members button:not(:disabled)')
                const members=selector=>[...sheet.querySelectorAll(selector)].map(e=>e.getAttribute('aria-label')).join('|')
                const names=members('.node.left')
                const subtotal=find('.page-total').textContent
                const member=find('.node.left .node-title').textContent
                press('.node.left')
                if(!find('#sheet-title').textContent.includes(member))throw new Error('Incorrect member on next page')
                press('[data-action=back]')
                if(+find('.chart-pager.members select').value!==1)throw new Error('Member page reset')
                press('[data-action=mode][data-value=matrix]')
                if(find('.detail-totals strong').textContent!==total || !find('.matrix .cell'))throw new Error('Matrix total')
                if(members('.matrix-label.left')!==names||find('.page-total').textContent!==subtotal)
                  throw new Error('Matrix did not preserve the same 12 names on page two')
                if(+find('.chart-pager.members select').value!==1)throw new Error('Switch reset member page')
                const cell=find('.cell')
                const amount=cell.textContent
                cell.click()
                if(find('.fact strong').textContent!==amount)throw new Error('Wrong item')
                press('[data-action=back]')
                if(members('.matrix-label.left')!==names)throw new Error('Back changed matrix rows')
                press('[data-action=mode][data-value=flow]')
                if(members('.node.left')!==names)throw new Error('Flow did not preserve the same 12 names')
                press('[data-action=mode][data-value=list]')
                if(sheet.querySelectorAll('.bar-row').length!==150)throw new Error('Incomplete member list')
                window.strataEvent({type:'navigate',payload:'search'})
                const input=find('#detail-search')
                if(!sheet.open || document.activeElement!==input)throw new Error('Search left the group')
                input.value='Studio-156'
                input.dispatchEvent(new Event('input',{bubbles:true}))
                if(sheet.querySelectorAll('.bar-row').length!==1)throw new Error('Search scope')
                press('[data-action=mode][data-value=flow]')
                if(!find('.node.left').textContent.includes('Studio-156'))throw new Error('Search lost')
                if(root!==document.querySelector('#board .flow')||document.querySelector('#board .token'))throw new Error('Mutated main view')
                press('[data-action=focus-map]')
                if(sheet.open||document.querySelectorAll('#board .node.left').length!==1||
                  !document.querySelector('#board .node.left').textContent.includes('Studio-156'))throw new Error('Focus did not preserve search')
                """)
        }

        @MainActor
        func testPhotoLibraryProfileWithNoDevelopmentData() async throws {
            _ = NSApplication.shared
            NSApp.setActivationPolicy(.accessory)
            let fm = FileManager.default
            guard fm.fileExists(atPath: project.appendingPathComponent("dist/index.html").path) else {
                throw XCTSkip("Run bun run build before exercising the native web view.")
            }
            let root = try fixtureLocation()
            let library = root.appendingPathComponent("写真と書類")
            try fm.createDirectory(at: library, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: root) }
            for file in ["撮影/風景.heic", "資料/一覧.pdf", "共有/素材.zip"] {
                let url = library.appendingPathComponent(file)
                try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try Data(repeating: 35, count: 4096).write(to: url)
            }
            let store = LocalStore(root)
            try store.prepare()
            let controller = StrataApp(store: store, includeDefaultRoots: false)
            controller.settings.folders = [library.path]
            controller.settings.guardHistory = false
            let scan = try StorageScanner().run(settings: controller.settings, includeDefaults: false)
            XCTAssertEqual(scan.files, 3)
            XCTAssertEqual(Set(scan.items.map(\.kind)), [.media, .documents, .archives])
            XCTAssertTrue(scan.items.allSatisfy { $0.cleanup == nil })
            try store.write(scan, "scan")
            controller.scan = scan
            controller.scanVersion = store.scanVersion
            controller.loaded = true
            controller.buildWindow(offscreen: true)
            defer { closeWindow(controller) }
            try await waitFor("ready") { controller.ready && controller.live != nil }
            controller.clock?.invalidate()
            try await run(
                controller,
                """
                const pins = Array.from(document.querySelectorAll('#rail .pin'),b=>b.dataset.value)
                if(pins.length!==3 || pins.includes('pnpm')) throw new Error('Expected three local categories')
                click('pin','メディア')
                click('axis','left');click('axis-set','folder')
                click('axis','right');click('axis-set','purpose')
                click('mode','matrix')
                if(document.querySelectorAll('.cell').length!==1) throw new Error('Wrong filtered matrix')
                click('cell')
                if(!document.querySelector('#sheet[open]').innerText.includes("撮影"))throw new Error('Lost folder name')
                click('close')
                click('pins');click('pin-toggle','メディア')
                """)
            try await waitFor("manual pins") { controller.settings.pins?.count == 2 }
            XCTAssertEqual(Set(try store.read("settings", as: Settings.self)?.pins ?? []), ["書類", "アーカイブ"])
            try await run(controller, "click('auto-pins')")
            try await waitFor("automatic pins") { controller.settings.pins == nil }
            XCTAssertNil(try store.read("settings", as: Settings.self)?.pins)
            try await run(
                controller,
                """
                click('close')
                click('page','plan')
                if(!document.querySelector('#plan-content.storage') || document.querySelector('[data-action="candidates-all"]'))
                  throw new Error('Unexpected storage cleanup on a media-only profile')
                click('plan-tab','memory'); click('page','rules'); click('page','plan')
                if(!document.querySelector('#plan-content.memory')) throw new Error('Plan tab lost on return')
                click('pin','メディア'); click('page','settings')
                if(document.querySelector('[data-action="linked-folders"],[data-action="automatic-folder"]'))
                  throw new Error('Unexpected folders on a clean profile')
                """)
        }

        @MainActor
        func testSelectionReviewTrashRestoreAndScopedRule() async throws {
            _ = NSApplication.shared
            NSApp.setActivationPolicy(.accessory)
            let fm = FileManager.default
            let root = try fixtureLocation()
            let workspace = root.appendingPathComponent("workspace")
            let name = "Sample-" + UUID().uuidString
            let app = workspace.appendingPathComponent(name)
            let modules = app.appendingPathComponent("node_modules")
            let sentinel = modules.appendingPathComponent("tiny-fixture.txt")
            try fm.createDirectory(at: modules, withIntermediateDirectories: true)
            defer { try? fm.removeItem(at: root) }
            try Data("{}".utf8).write(to: app.appendingPathComponent("package.json"))
            try Data("lockfileVersion: 9.0".utf8).write(to: app.appendingPathComponent("pnpm-lock.yaml"))
            try Data(repeating: 65, count: 4096).write(to: sentinel)
            let store = LocalStore(root)
            try store.prepare()
            let controller = StrataApp(store: store, includeDefaultRoots: false)
            controller.settings.folders = [workspace.path]
            controller.settings.guardHistory = false
            let initial = try StorageScanner().run(settings: controller.settings, includeDefaults: false)
            let entry = try XCTUnwrap(initial.items.first { $0.path == modules.path })
            guard entry.cleanup == .dependencies, initial.items.allSatisfy({ subpath($0.path, in: workspace.path) })
            else {
                throw Failure("Fixture scope not isolated")
            }
            try store.write(initial, "scan")
            controller.scan = initial
            controller.scanVersion = store.scanVersion
            controller.loaded = true
            guard fm.fileExists(atPath: project.appendingPathComponent("dist/index.html").path) else {
                throw XCTSkip("Run bun run build before exercising the native web view.")
            }
            controller.buildWindow(offscreen: true)
            defer {
                closeWindow(controller)
                if let event = controller.events.first(where: { $0.record?.source == modules.path && !$0.restored }) {
                    _ = try? controller.cleaner.restore(event)
                }
            }
            try await waitFor("ready") { controller.ready && controller.live != nil }
            controller.clock?.invalidate()
            try await run(
                controller,
                "click('pin','pnpm');click('mode','list');click('item','\(entry.id)');click('review-one','\(entry.id)')"
            )
            try await waitFor("review") { controller.reviewed.map(\.id) == [entry.id] }
            XCTAssertTrue(fm.fileExists(atPath: sentinel.path))
            try await run(controller, "click('trash')")
            try await waitFor("trash and refresh") {
                controller.events.contains(where: { $0.record?.source == modules.path }) && !controller.acting
                    && controller.scanner == nil
                    && controller.scan?.items.contains(where: { $0.id == entry.id }) == false
            }
            let events: [Activity] = try XCTUnwrap(store.read("history"))
            let event = try XCTUnwrap(events.first)
            let receipt = try XCTUnwrap(event.record)
            XCTAssertEqual(receipt.source, modules.path)
            XCTAssertEqual(FileIdentity(receipt.destination), entry.identity)
            XCTAssertFalse(fm.fileExists(atPath: sentinel.path))
            try await run(controller, "click('restore','\(event.id)')")
            try await waitFor("restore and refresh") {
                controller.events.contains(where: { $0.id == event.id && $0.restored }) && controller.scanner == nil
                    && controller.scan?.items.contains(where: { $0.id == entry.id }) == true
            }
            XCTAssertEqual(FileIdentity(modules.path), entry.identity)
            XCTAssertEqual(try Data(contentsOf: sentinel).count, 4096)
            XCTAssertNil(FileIdentity(receipt.destination))
            try await run(
                controller,
                "click('pin','pnpm');click('mode','list');click('item','\(entry.id)');click('monitor-selection','pnpm');click('save-rule')"
            )
            try await waitFor("rule saved") { controller.rules.count == 1 }
            let rules: [Rule] = try XCTUnwrap(store.read("rules"))
            let rule = try XCTUnwrap(rules.first)
            XCTAssertEqual(rule.storageOwner, name)
            XCTAssertEqual(rule.target, "pnpm")
            XCTAssertNotNil(entry.classification)
            XCTAssertEqual(rule.ownerID, entry.classification?.id)
            XCTAssertFalse(rule.throttle)
            try await run(
                controller,
                "click('edit-rule','\(rule.id)');click('delete-rule','\(rule.id)');click('remove-rule','\(rule.id)')")
            try await waitFor("rule removed") { controller.rules.isEmpty }
            let removed: [Rule] = try XCTUnwrap(store.read("rules"))
            XCTAssertEqual(removed.count, 0)
            XCTAssertEqual(controller.scan?.roots, [workspace.path])
        }
    }
#endif
