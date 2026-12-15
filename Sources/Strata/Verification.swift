#if DEBUG
    import AppKit
    import StrataCore
    import WebKit

    // Exercise the packaged WebKit interface in an offscreen window. All mutations are disabled in this mode.
    extension StrataApp {
        func verifyWindow() {
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [self] in
                sample()
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [self] in runCheck(0) }
            }
        }
        private func runCheck(_ index: Int) {
            var checks: [(String, String)] = [
                ("map", "assertN('.node',4)"),
                (
                    "groupDetail",
                    """
                    const g=document.querySelector('.group-node.left')
                    if(g){
                      g.click()
                      assertN('#sheet .flow .node.left',2)
                      assertN('#sheet .flow .ribbon',2)
                      assertN('#sheet .segment [data-action=mode]',3)
                      const ids=[...document.querySelectorAll('.ribbons [id]')].map(b=>b.id)
                      if(ids.length!==new Set(ids).size) throw new Error('Repeated ribbon gradients')
                      document.querySelector('#sheet .node').dispatchEvent(new MouseEvent('mouseover',{bubbles:true}))
                      if(document.querySelector('#board .node.dim'))throw new Error('Detail hover leaked into main map')
                      document.querySelector('#sheet-body').dispatchEvent(new MouseEvent('mouseover',{bubbles:true}))
                      assertN('#sheet [data-action=focus-map]',1)
                      if(document.querySelector('#sheet [data-action=add-lens]')) throw new Error('Group cannot authorize actions')
                    }
                    """
                ),
                (
                    "groupAxis",
                    """
                    if(document.querySelector('.group-detail')){
                      click('axis','right',true)
                      assertN('#sheet #menu.on .menu-option',2)
                      click('axis-set','purpose',true)
                      if(!document.querySelector('#sheet .axis-control.right').textContent.includes('データの用途')) throw new Error('Local axes')
                      if(!document.querySelector('#board .axis-control.right').textContent.includes('データの種類')) throw new Error('Main axes changed')
                    }
                    """
                ),
                (
                    "groupSub",
                    """
                    if(document.querySelector('.group-detail')){
                      click('axis','right',true)
                      click('axis-set','kind',true)
                      document.querySelector('#sheet .group-node.left')?.click()
                    }
                    """
                ),
                (
                    "groupNext",
                    """
                    const next=document.querySelector('#sheet .chart-pager.members button:not([disabled])')
                    if(next){
                      next.click()
                      if(+document.querySelector('#sheet .chart-pager.members select').value!==1)throw new Error('Flow page')
                      click('node','left0',true)
                      assertN('#sheet .dir-row',1)
                      click('back',null,true)
                      if(+document.querySelector('#sheet .chart-pager.members select').value!==1)throw new Error('Lost flow page')
                    }
                    """
                ),
                (
                    "groupNextMatrix",
                    "if(document.querySelector('#sheet .chart-pager.members'))compareCharts(true)"
                ),
                (
                    "groupSearch",
                    """
                    if(document.querySelector('#sheet [data-action=back]'))click('back',null,true)
                    if(document.querySelector('.group-detail')){
                      const first=document.querySelector('#sheet .node.left .node-title').textContent
                      document.getElementById('detail-search').focus()
                      input('detail-search',first)
                      if(document.activeElement.id!=='detail-search')throw new Error('Group search lost focus')
                      assertN('#sheet .node.left',1)
                    }
                    """
                ),
                (
                    "groupEmpty",
                    """
                    if(document.querySelector('.group-detail')){
                      input('detail-search','__no_strata_result__')
                      assertN('#sheet .empty',1)
                      if(document.querySelector('#sheet [data-action=focus-map]'))throw new Error('Empty detail focus')
                    }
                    """
                ),
                ("groupReset", "if(document.querySelector('.group-detail'))click('reset-detail-search',null,true)"),
                (
                    "groupMatrix",
                    "if(document.querySelector('.group-detail'))compareCharts(true)"
                ),
                (
                    "groupMatrixPage",
                    """
                    const next=document.querySelector('#sheet .chart-pager.right button:not([disabled])')
                    if(next){
                      next.click()
                      const group=document.querySelector('#sheet .matrix .group-node')
                      if(group){
                        const name=group.querySelector('.node-title').textContent
                        group.click()
                        if(!document.querySelector('#sheet .matrix'))throw new Error('Nested matrix changed view')
                        click('back',null,true)
                        if(+document.querySelector('#sheet .chart-pager.right select').value!==1)throw new Error('Lost column page')
                        if(document.querySelector('#sheet .matrix .group-node .node-title').textContent!==name)throw new Error('Changed group')
                      }
                    }
                    """
                ),
                (
                    "individualMatrix",
                    """
                    if(document.querySelector('#sheet .member-mode')){
                      click('member-mode',null,true)
                      if(document.querySelector('#sheet .matrix-label.group-node.left'))throw new Error('Members stayed grouped')
                      assertN('#sheet .matrix-label.left',12)
                      const pager=document.querySelector('#sheet .chart-pager.members')
                      if(!pager)throw new Error('Missing member pages')
                      pager.querySelector('button:not(:disabled)').click()
                      if(+document.querySelector('#sheet .chart-pager.members select').value!==1)throw new Error('Member page not advanced')
                    }
                    """
                ),
                (
                    "individualFlow",
                    """
                    if(document.querySelector('#sheet .member-mode')){
                      const first=document.querySelector('#sheet .matrix-label.left').dataset.tip
                      click('mode','flow',true)
                      if(document.querySelector('#sheet .node.left').dataset.tip!==first)throw new Error('Individual selection lost')
                    }
                    """
                ),
                (
                    "regroupedMatrix",
                    """
                    if(document.querySelector('#sheet .member-mode')){
                      compareCharts(true)
                      click('member-mode',null,true)
                      assertN('#sheet .matrix-label.left.group-node',2)
                      if(document.querySelector('#sheet .chart-pager.members'))throw new Error('Member page leaked into overview')
                    }
                    """
                ),
                (
                    "groupList",
                    "if(document.querySelector('.group-detail')){click('mode','list',true);assertN('#sheet .bar-row',2)}"
                ),
                (
                    "groupFlow",
                    """
                    if(document.querySelector('.group-detail')){
                      const body=document.querySelector('#sheet-body')
                      body.scrollTop=120
                      const y=body.scrollTop
                      click('sub-left',null,true)
                      assertN('#sheet .dir-row',1)
                      click('back',null,true)
                      if(document.querySelector('#sheet-body').scrollTop!==y) throw new Error('List scroll position lost')
                      click('mode','flow',true)
                    }
                    """
                ),
                (
                    "groupFocus",
                    "if(document.querySelector('#sheet[open]')){click('focus-map',null,true);assertN('.token',1);assertN('.node',2)}"
                ),
                (
                    "allKinds",
                    "if(document.querySelector('.token'))click('clear');click('axis-list','right');assertN('#sheet .bar-row',2)"
                ),
                (
                    "findKind",
                    """
                    if(document.getElementById('group-search')){
                      input('group-search','pnpm')
                      assertN('#sheet .bar-row:not([hidden])',1)
                      const hidden=document.querySelector('#sheet .bar-row[hidden]')
                      if(!hidden||hidden.getClientRects().length) throw new Error('Group search did not hide unrelated entries')
                    }
                    """
                ),
                ("kindFromList", "click('sub-right','pnpm',true);assertN('#sheet .dir-row',1)"),
                ("allOwners", "click('close',null,true);click('axis-list','left');assertN('#sheet .bar-row',2)"),
                ("groupReturn", "click('close',null,true);assertN('.flow',1)"),
                ("changes", "click('changes');assertN('.history-series',2)"),
                ("changesKind", "if(document.querySelector('.change-entry'))click('group-change','kind',true)"),
                ("node", "click('close',null,true);click('node','left0'); assertN('#sheet .bar-row',1)"),
                ("subnode", "click('sub-right');assertN('#sheet .dir-row',1)"),
                (
                    "intersectionRule",
                    "click('monitor-selection',null,true);assertN('#rule-storage-owner',1);if(!document.querySelector('#rule-storage-owner').value||!document.querySelector('#rule-target').value)throw new Error('Missing scope')"
                ),
                ("item", "click('back',null,true);click('item',null,true);assertN('.day-strip',1)"),
                ("mapFocus", "click('back',null,true);click('focus-map',null,true);assertN('.token',2)"),
                ("matrix", "click('clear');compareCharts();assertN('.cell',3)"),
                (
                    "matrixNext",
                    """
                    const next=document.querySelector('.chart-pager.right [data-action=chart-page]:not([disabled])')
                    if(next){
                      next.click()
                      const head=document.querySelector('.matrix thead [data-right]')
                      if(!(Number(head?.dataset.right)>0)) throw new Error('Did not advance to next column')
                      const cell=document.querySelector('.matrix .cell')
                      if(cell){
                        if(+cell.dataset.right<+head.dataset.right) throw new Error('Incorrect cell index')
                        cell.click()
                        assertN('#sheet .dir-row, #sheet .matrix .cell',1)
                        click('close',null,true)
                      }
                    }
                    """
                ),
                (
                    "matrixRows",
                    """
                    const next=document.querySelector('.chart-pager.left [data-action=chart-page]:not([disabled])')
                    if(next){
                      next.click()
                      const head=document.querySelector('.matrix tbody th [data-left]')
                      if(!(Number(head?.dataset.left)>0)) throw new Error('Did not advance to next row')
                      head.click()
                      assertN('#sheet .bar-row, #sheet .dir-row, #sheet .matrix .cell',1)
                      click('close',null,true)
                    }
                    """
                ),
                (
                    "matrixReturn",
                    """
                    const position=document.querySelector('.matrix thead [data-right]').dataset.right
                    click('mode','flow')
                    click('mode','matrix')
                    if(document.querySelector('.matrix thead [data-right]').dataset.right!==position) throw new Error('Lost column page')
                    for(const side of ['left','right']){
                      const pager=document.querySelector('.chart-pager.'+side+' select')
                      if(pager){
                        pager.value='0'
                        pager.dispatchEvent(new Event('change',{bubbles:true}))
                      }
                    }
                    assertN('.cell',3)
                    """
                ),
                ("matrixDetail", "click('cell');assertN('#sheet[open]',1)"),
                ("pnpm", "click('close',null,true);click('mode','flow');click('pin','pnpm');assertN('.node',1)"),
                ("purpose", "click('axis','right');click('axis-set','purpose');assertN('.node.right',1)"),
                ("workspace", "click('axis','left');click('axis-set','workspace');assertN('.node.left',1)"),
                (
                    "workspaceDetail",
                    "click('node','left0');assertN('.linked-resources',1);assertN('.bar-row,.dir-row',1)"
                ),
                ("workspaceMatrix", "click('close',null,true);click('mode','matrix');assertN('.cell',1)"),
                ("manager", "click('axis','left');click('axis-set','manager');assertN('.cell',1)"),
                (
                    "swapped",
                    "click('axis','left');click('axis-set','purpose');if(!document.querySelector('.axis-control.right [data-action=axis]')?.innerText.includes('パッケージ管理'))throw new Error('Axes did not swap')"
                ),
                (
                    "packageDetails",
                    "click('cell');click('item',null,true);assertN('.attribution',1);assertN('.linked-resources button',3)"
                ),
                ("linkedResource", "click('view-resource',null,true);assertN('.token',1);assertN('.node',1)"),
                ("pinned", "click('pin','pnpm')"),
                ("list", "click('mode','list');assertN('.details tr',2)"),
                ("details", "click('item');assertN('.day-strip',1)"),
                ("folder", "click('inspect',null,true)"),
                ("oldFiles", "click('folder-age','30',true);assertN('.folder-filters',1)"),
                ("filterMenu", "click('close',null,true);click('filters');assertN('.menu-option',3)"),
                ("search", "click('search');input('search','pnpm');assertN('.details tr',2)"),
                (
                    "frequency",
                    "click('clear');click('mode','flow');click('axis','right');click('axis-set','frequency');assertN('.node',2)"
                ),
                ("folders", "click('axis','left');click('axis-set','folder')"),
                (
                    "volume",
                    "click('axis','left');click('axis-set','volume');click('axis','right');click('axis-set','confidence');assertN('.node.right',2)"
                ),
                ("regeneration", "click('axis','right');click('axis-set','regeneration');assertN('.node.right',2)"),
                (
                    "workspaceOwners",
                    "click('axis','left');click('axis-set','workspace');click('axis','right');click('axis-set','owner');assertN('.node.right',2)"
                ),
                ("memory", "click('metric','memory');assertN('.plot',1)"),
                ("memoryMatrix", "compareCharts()"),
                (
                    "memoryGroups",
                    "click('mode','flow');click('axis','left');click('axis-set','entity');click('axis','right');click('axis-set','confidence');assertN('.node',2)"
                ),
                (
                    "memoryGroupDetail",
                    "click('node','left0');click('focus-map',null,true);assertN('.token',1);click('clear');click('metric','memory')"
                ),
                ("evidence", "click('evidence');assertN('#sheet .facts',1)"),
                ("historical", "click('historical-owner',null,true);assertN('.plot path',1)"),
                ("cpu", "click('metric','cpu')"),
                ("cpuMatrix", "if(document.querySelector('#board .flow')){compareCharts();click('mode','flow')}"),
                ("cpuWorkspace", "click('axis','left');click('axis-set','workspace');assertN('.node',1)"),
                ("process", "click('mode','list');click('process');assertN('#sheet .facts',1)"),
                (
                    "planCPU",
                    "click('close',null,true);click('page','plan');assertN('[role=tab]',3);assertN('#plan-tab-cpu[aria-selected=true]',1);assertN('#plan-content.cpu .plan-owner',1);if(document.querySelector('.recommendation:not([data-advice-type=cpu])'))throw new Error('Non-CPU advice')"
                ),
                (
                    "planCPURule",
                    "click(document.querySelector('#plan-content [data-action=advice-rule]')?'advice-rule':'new-trigger');if(document.getElementById('rule-trigger').value!=='cpu')throw new Error('Wrong CPU trigger')"
                ),
                (
                    "planCPUList",
                    "click('close',null,true);click('plan-owner');assertN('.token',1);assertN('.processes tbody tr',1)"
                ),
                (
                    "planMemory",
                    "click('page','plan');click('plan-tab','memory');assertN('#plan-tab-memory[aria-selected=true]',1);assertN('#plan-content.memory .plan-owner',1);if(document.querySelector('.recommendation:not([data-advice-type=memory])'))throw new Error('Non-memory advice')"
                ),
                (
                    "planExport",
                    "click('export');assertN('.export-row',3);if(document.querySelector('#sheet code').textContent!=='strata report --plan memory')throw new Error('Incorrect plan export')"
                ),
                (
                    "planMemoryRule",
                    "click('close',null,true);click(document.querySelector('#plan-content [data-action=advice-rule]')?'advice-rule':'new-trigger');if(document.getElementById('rule-trigger').value!=='pressure')throw new Error('Wrong memory trigger')"
                ),
                ("planMemoryEvidence", "click('close',null,true);click('evidence');assertN('#sheet .facts',1)"),
                ("planMemoryList", "click('close',null,true);click('plan-all');assertN('.processes tbody tr',1)"),
                (
                    "plan",
                    "click('page','plan');assertN('#plan-tab-memory[aria-selected=true]',1);click('plan-tab','storage');assertN('#plan-content.storage .recommendation[data-advice-type=storage]',1);assertN('[data-action=candidates-all]',1)"
                ),
                ("choose", "click('candidates-all');assertN('.check-entry',1)"),
                ("review", "click('review-checked',null,true)"),
                (
                    "rules",
                    "assertN('.review-line',1);click('close',null,true);click('page','rules');assertN('.rule-template',4)"
                ),
                ("ruleSheet", "click('new-trigger','storage');assertN('#rule-trigger',1)"),
                ("ruleCPU", "input('rule-trigger','cpu');assertN('#rule-seconds',1)"),
                ("history", "click('close',null,true);click('page','history')"),
                ("settings", "click('page','settings');assertN('.config-line',3)"),
                ("export", "click('export');assertN('.export-row',3)"),
                ("pins", "click('close',null,true);click('pins');assertN('.pins-edit button',5)"),
                ("small", "click('close',null,true);click('page','map');click('metric','storage')"),
                ("smallGroup", "document.querySelector('#board .group-node.left')?.click()"),
                ("smallGroupMatrix", "if(document.querySelector('.group-detail'))compareCharts(true)"),
                ("smallIndividual", "document.querySelector('#sheet .member-mode')?.click()"),
                (
                    "smallSwapped",
                    """
                    if(document.querySelector('#sheet .member-mode')){
                      const foot=document.querySelector('#sheet .matrix tfoot')
                      if(foot.getBoundingClientRect().bottom>document.getElementById('sheet-body').getBoundingClientRect().bottom)
                        throw new Error('Small member matrix obscures its totals')
                      click('axis','right',true)
                      click('axis-set','owner',true)
                      assertN('#sheet .axis-control.right .member-mode',1)
                      click('mode','flow',true)
                      compareCharts(true)
                    }
                    """
                ),
                (
                    "smallMatrix",
                    "if(document.querySelector('.group-detail'))click('close',null,true);click('mode','matrix')"
                ),
                ("planSmall", "click('page','plan');click('plan-tab','memory')"),
                (
                    "planKey",
                    "const tab=document.getElementById('plan-tab-memory');tab.focus();tab.dispatchEvent(new KeyboardEvent('keydown',{key:'ArrowRight',bubbles:true}));assertN('#plan-tab-cpu[aria-selected=true]',1);if(document.activeElement.id!=='plan-tab-cpu')throw new Error('Tab did not receive keyboard focus')"
                ),
                ("planReturn", "click('page','map')"),
                ("dark", "click('mode','flow')"),
                ("darkGroup", "document.querySelector('#board .group-node.left')?.click()"),
                ("darkGroupMatrix", "if(document.querySelector('.group-detail'))compareCharts(true)"),
                (
                    "darkList",
                    "if(document.querySelector('.group-detail'))click('close',null,true);click('mode','list')"
                ),
                ("planDark", "click('page','plan');click('plan-tab','cpu')"),
                ("planReturnDark", "click('page','map')"),
                ("linkedPlan", "assertN('#plan-tab-memory[aria-selected=true]',1);assertN('#plan-content.memory',1)"),
                ("linkedPlanBack", "click('page','map')"),
                ("linkedItem", "assertN('#sheet[open] .day-strip',1)"),
                (
                    "linkedProcess",
                    "assertN('#sheet[open] .item-lead',1);if(!document.querySelector('#sheet-body').innerText.includes('PID'))throw new Error('Process not selected')"
                ),
                ("linkedReview", "assertN('#sheet[open]',1)"),
                ("linkedReviewResult", "assertN('#sheet[open] .review-line',1);click('close',null,true)"),
            ]
            if CommandLine.arguments.contains("--quick") { checks = Array(checks.prefix(1)) }
            guard index < checks.count else {
                print("Window verification complete")
                NSApp.terminate(nil)
                return
            }
            let (name, script) = checks[index]
            var navigation: AppRequest?
            if name == "linkedPlan" { navigation = .plan(.memory) }
            if name == "linkedItem", let item = scan?.items.first { navigation = .item(item.id) }
            if name == "linkedProcess", let row = live?.rows.first(where: { $0.pid == getpid() }) {
                navigation = .process(row.pid, row.start)
            }
            if name == "linkedReview", let item = scan?.items.first(where: { $0.cleanup != nil }) {
                navigation = .review([item.id])
            }
            if let url = navigation?.url { application(NSApp, open: [url]) }
            if name == "small" { window.setContentSize(NSSize(width: 965, height: 670)) }
            if name == "dark" {
                window.setContentSize(NSSize(width: 1310, height: 850))
                NSApp.appearance = NSAppearance(named: .darkAqua)
            }
            let code = """
                (function(){
                  function assertN(selector,n) {
                    if(document.querySelectorAll(selector).length<n)throw new Error('Expected '+n+' elements matching '+selector)
                  }
                  function input(id,value) {
                    const field = document.getElementById(id)
                    if (!field) throw new Error(id+' missing')
                    field.value=value
                    field.dispatchEvent(new Event(field.tagName==='SELECT'?'change':'input',{bubbles:true}))
                  }
                  function click(action,value,inSheet) {
                    const el = (inSheet ? document.querySelector('#sheet') : document).querySelector('[data-action="'+action+'"]'+(value==null?'':'[data-value="'+value+'"]'))
                    if(!el)throw new Error(action+" "+value)
                    el.click()
                  }
                  function compareCharts(inSheet=false) {
                    const root=document.querySelector(inSheet?'#sheet':'#board')
                    const signature=el=>[el.dataset.tip,el.getAttribute('aria-label'),el.querySelector('.node-title')?.textContent,
                      el.querySelector('.node-count')?.textContent,el.style.getPropertyValue('--ink')].join('|')
                    const nodes=new Map([...root.querySelectorAll('.flow .node')].map(el=>[el.dataset.value,signature(el)]))
                    const links=new Map([...root.querySelectorAll('.flow .ribbon')].map(el=>[el.dataset.value,el.dataset.tip]))
                    if(!nodes.size || !links.size)throw new Error('Empty chart to compare')
                    const pageTotal=root.querySelector('.page-total')?.textContent
                    click('mode','matrix',inSheet)
                    const pager=side=>root.querySelector('.chart-pager.'+side+' select')
                    const set=(side,i)=>{
                      const select=pager(side)
                      if(!select||+select.value===i)return
                      select.value=i
                      select.dispatchEvent(new Event('change',{bubbles:true}))
                    }
                    const rows=pager('left')?.length||1, cols=pager('right')?.length||1
                    const found=new Set()
                    for(let i=0;i<rows;i++)for(let j=0;j<cols;j++){
                      set('left',i)
                      set('right',j)
                      if(root.querySelector('.page-total')?.textContent!==pageTotal)throw new Error('Different member range')
                      for(const el of root.querySelectorAll('.matrix th button')){
                        if(nodes.get(el.dataset.value)!==signature(el))throw new Error('Different label, group or total at '+el.dataset.value)
                        found.add(el.dataset.value)
                      }
                      for(const cell of root.querySelectorAll('.matrix .cell')){
                        if(links.get(cell.dataset.value)!==cell.dataset.tip || !cell.dataset.tip.includes(cell.textContent))
                          throw new Error('Different cell at '+cell.dataset.value)
                        links.delete(cell.dataset.value)
                      }
                    }
                    if(found.size!==nodes.size || links.size)throw new Error('Matrix is missing nodes or ribbons')
                    set('left',0)
                    set('right',0)
                  }
                  \(script)
                  if(document.querySelector('#scroll').scrollWidth>document.querySelector('#scroll').clientWidth+1)
                     throw new Error('Content exceeds window width')
                  // Resizing the offscreen window pauses WebKit's animation clock at the first frame.
                  const modal=document.querySelector('#sheet[open]')
                  if(document.hidden && modal) {
                    for(const animation of modal.getAnimations()) if(animation.animationName==='appear')animation.finish()
                    if(getComputedStyle(modal).opacity==='0')throw new Error('Hidden dialog in snapshot')
                  }
                  const detail=document.querySelector('dialog.group-detail #sheet-body')
                  if(detail && detail.scrollWidth>detail.clientWidth+1)throw new Error('Group exceeds dialog width')
                  return [document.body.clientWidth,document.body.clientHeight,document.querySelectorAll('.node').length,document.querySelectorAll('.ribbon').length]
                })()
                """
            web.evaluateJavaScript(code) { [self] value, error in
                if let error {
                    print("Test failed", name, (error as NSError).userInfo["WKJavaScriptExceptionMessage"] ?? "")
                    exit(5)
                }
                print("Checked", name, value ?? "")
                DispatchQueue.main.asyncAfter(
                    deadline: .now() + (["folder", "review", "linkedReview"].contains(name) ? 1.3 : 0.23)
                ) { [self] in
                    let options = WKSnapshotConfiguration()
                    options.snapshotWidth = NSNumber(value: Int(web.bounds.width) / Int(window.backingScaleFactor))
                    web.takeSnapshot(with: options) { [self] image, error in
                        guard error == nil, let data = image?.tiffRepresentation,
                            let rep = NSBitmapImageRep(data: data),
                            let png = rep.representation(using: .png, properties: [:])
                        else {
                            print("No screenshot")
                            exit(7)
                        }
                        let dir = project.appendingPathComponent(".build/verification")
                        try! FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                        try! png.write(to: dir.appendingPathComponent(name + ".png"))
                        runCheck(index + 1)
                    }
                }
            }
        }
    }
#endif
