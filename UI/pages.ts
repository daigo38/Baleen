import type { Rule, RuleAction, Snapshot, Page, Settings, DataItem, Trigger } from "./schema";
import { attrs, button, chip, empty, esc, glyphButton, icon, pressureLabel } from "./visual";
import type { Icon } from "./visual";
import { fmtDate, now, relative, shorten, size } from "./model";

export function toggle(key: string, on: boolean, label: string, value?: string) {
  return `<button role="switch" aria-label="${esc(label)}" aria-checked="${on}" class="switch ${on ? "on" : ""}" ${attrs(key, value)}><i></i></button>`;
}
export function settingLine(title: string, desc: string, input: string) {
  return `<div class="config-line"><div><h3>${esc(title)}</h3>${desc ? `<p>${esc(desc)}</p>` : ""}</div>${input}</div>`;
}
export function optionList(
  choices: (string | number)[],
  value: string | number,
  format: (n: string | number) => string = String,
) {
  return choices
    .map((n) => `<option value="${esc(n)}" ${value === n ? "selected" : ""}>${esc(format(n))}</option>`)
    .join("");
}
export function ageSelector(settings: Settings) {
  return `<select data-setting="age" aria-label="整理を提案するまでの日数">${optionList([7, 14, 30, 60, 90, 180], settings.age, (n) => n + "日以上")}</select>`;
}
const triggerIcons: Record<Trigger, Icon> = {
  storage: "Layers",
  free: "HardDrive",
  memoryFree: "MemoryStick",
  pressure: "Gauge",
  cpu: "Cpu",
  memoryDelta: "ChartSpline",
  freeDelta: "ArrowDown",
  storageDelta: "ArrowUp",
  schedule: "Clock",
};
function triggerSummary(r: Rule) {
  const window = r.windowMinutes ?? (r.trigger === "memoryDelta" ? 15 : 60);
  switch (r.trigger) {
    case "storage":
      return `${[r.storageOwner, r.target].filter(Boolean).join(" の ") || "スキャン対象の合計"} が ${r.threshold} GiB 以上`;
    case "free":
      return `内蔵ディスクの空きが ${r.threshold} GiB 以下`;
    case "memoryFree":
      return `メモリ残量が ${r.threshold} GiB 以下（${r.seconds}秒）`;
    case "pressure":
      return `メモリの警告・危険が ${r.seconds} 秒続いたとき`;
    case "cpu":
      return `${r.target || "Mac 全体"} の CPU 使用率が ${r.threshold}% 以上で ${r.seconds} 秒続いたとき`;
    case "memoryDelta":
      return r.target
        ? `直近${window}分で ${r.target} のメモリ使用量が ${r.threshold} GiB 以上増加`
        : `直近${window}分でメモリ使用量が ${r.threshold} GiB 以上増加`;
    case "freeDelta":
      return `直近${window}分で内蔵ディスクの空きが ${r.threshold} GiB 以上減少`;
    case "storageDelta":
      return `${[r.storageOwner, r.target].filter(Boolean).join(" の ") || "スキャン対象の合計"} が前回のスキャンから ${r.threshold} GiB 以上増加`;
    case "schedule":
      if (r.scheduleKind === "interval") return `${r.intervalMinutes ?? 60}分ごと`;
      return `毎日 ${String(r.scheduleHour ?? 0).padStart(2, "0")}:${String(r.scheduleMinute ?? 0).padStart(2, "0")}`;
  }
}
function processTarget(r: Rule) {
  return (
    r.actionTarget ||
    (r.trigger === "cpu" || r.trigger === "memoryDelta" ? r.target : "") ||
    ""
  );
}
function actionSummary(r: Rule) {
  switch (r.action) {
    case "throttle": {
      const target = processTarget(r);
      return target ? `${target} を背面で優先度を下げる` : "背面で優先度を下げる";
    }
    case "quit": {
      const target = processTarget(r);
      return target ? `${target} を通常終了` : "アプリを通常終了";
    }
    case "trash": {
      const subject =
        r.actionOwner && r.actionTarget
          ? `${r.actionOwner} の ${r.actionTarget}`
          : r.actionOwner || r.actionTarget || "整理対象";
      return `${subject}をゴミ箱へ移動`;
    }
    case "delete": {
      const subject =
        r.actionOwner && r.actionTarget
          ? `${r.actionOwner} の ${r.actionTarget}`
          : r.actionOwner || r.actionTarget || "整理対象";
      return `${subject}を完全に削除`;
    }
    case "command": {
      const line = (r.actionCommand || "")
        .split(/\r?\n/)
        .map((text) => text.trim())
        .find((text) => text && !text.startsWith("#!"));
      if (!line) return "コードを実行";
      return line.length > 48 ? line.slice(0, 48) + "…" : line;
    }
    default:
      return "通知して履歴に記録";
  }
}
export function describeRule(r: Rule) {
  return `${triggerSummary(r)} → ${actionSummary(r)}`;
}
const templateDefs: [Trigger, RuleAction, string][] = [
  ["schedule", "trash", "定期クリーンアップ"],
  ["memoryFree", "quit", "メモリ残量でアプリを停止"],
  ["memoryDelta", "notify", "メモリ増加量を検知"],
  ["freeDelta", "trash", "ディスク急減で自動整理"],
  ["storage", "trash", "容量上限でゴミ箱へ移動"],
  ["cpu", "throttle", "CPU 高負荷を背面で抑制"],
];
function rulePage(s: Snapshot) {
  const templates = templateDefs
    .map(
      ([type, action, name]) =>
        `<button class="rule-template" ${attrs("new-trigger", type)} data-rule-action="${action}">
    <span class="symbol ${type}">${icon(triggerIcons[type], 20)}</span><span><b>${name}</b></span>${icon("Plus", 16)}
  </button>`,
    )
    .join("");
  const active = s.rules
    .map(
      (rule) => `<div class="rule-row">
    <span class="symbol ${rule.trigger}">${icon(triggerIcons[rule.trigger], 20)}</span>
    <button ${attrs("edit-rule", rule.id)}><strong>${esc(describeRule(rule))}</strong>
    <small>${rule.last ? "前回 " + fmtDate(rule.last) : "まだ検出されていません"}</small></button>
    ${glyphButton("edit-rule", "編集", "Settings2", rule.id)}${toggle("toggle-rule", rule.enabled, "オートメーションを有効にする", rule.id)}
  </div>`,
    )
    .join("");
  return `<section class="panel"><div class="panel-title"><h2>マイオートメーション</h2></div>
  ${active || empty("ShieldCheck", "オートメーションを作成", "設定した条件に当てはまると、指定したアクションを実行します。")}
  <div class="subnote">${icon("Info", 14)}Strata の起動中に監視・実行します。</div></section>
  <div class="group-title"><h2>テンプレート</h2></div><div class="rule-templates">${templates}</div>
  <section class="panel">${monitorSettings(s.settings)}</section>`;
}
function monitorSettings(v: Settings) {
  return (
    settingLine(
      "macOS に通知する",
      "同じ条件の通知は、いったん解消してから最短10分後に再開します。",
      toggle("setting", v.notify, "macOS に通知する", "notify"),
    ) +
    settingLine(
      "容量を再計測する間隔",
      "容量オートメーションが有効なときに、スキャンを繰り返します。",
      `<select data-setting="interval" aria-label="再計測の間隔">${optionList([30, 60, 180, 360, 720, 1440], v.interval, (n) => (Number(n) >= 60 ? Number(n) / 60 + "時間" : n + "分"))}</select>`,
    )
  );
}
function historyPage(s: Snapshot) {
  const symbol: Record<string, Icon> = {
    lower: "Gauge",
    quit: "Power",
    reset: "RotateCcw",
    trash: "Trash2",
    restore: "Undo2",
    "sim-erase": "RotateCcw",
    "sim-delete": "Trash2",
    alert: "Bell",
    rule: "ShieldCheck",
    command: "CodeXml",
    delete: "Trash2",
    purge: "Trash2",
  };
  const limits = s.limits
    .map((i) =>
      settingLine(
        i.owner + " · " + i.name,
        "PID " + i.pid + "　残り約 " + Math.max(0, Math.ceil((i.until - now()) / 60)) + " 分",
        button("reset", "優先度を戻す", "RotateCcw", i.pid + "-" + i.start),
      ),
    )
    .join("");
  const events = s.events
    .map(
      (e) => `<article class="event">
    <span class="symbol ${e.failed ? "red" : ""}">${icon(symbol[e.action] || "History", 17)}</span><div class="event-text">
      <b>${esc(e.target)}</b><p>${esc(e.message)} ${e.bytes ? size(e.bytes) : ""}</p>
      ${e.record ? `<small class="selectable">${esc(shorten(e.record.source, s.home))}</small>` : ""}
    </div><div class="event-end"><small>${fmtDate(e.at)}</small>
    ${e.purged ? chip("削除済み") : e.record && !e.restored ? button("restore", "元に戻す", "Undo2", e.id, "soft") + button("purge", "完全に削除…", "Trash2", e.id, "quiet red") : e.restored ? chip("復元済み", "green") : ""}</div>
  </article>`,
    )
    .join("");
  return `${limits ? `<section class="panel"><div class="panel-title"><h2>優先度を調整中</h2></div>${limits}</section>` : ""}
  <section class="panel"><div class="panel-title"><h2>操作と検出の履歴</h2>${chip(s.events.length + " 件")}</div>
    ${events || empty("History", "まだ履歴はありません", "整理した項目の復元やオートメーションの結果を、ここで確認できます。")}</section>`;
}
function settingsPage(s: Snapshot) {
  const a = s.settings;
  const selected = a.automaticSelection ?? s.scan?.automaticFolders ?? [];
  const known = [...new Set([...(s.scan?.discoveredFolders ?? []), ...selected])].sort();
  const roots = known
    .map((path) =>
      settingLine(
        shorten(path, s.home),
        s.scan?.unavailable.includes(path)
          ? "読み取れません。場所とアクセス権を確認してください。"
          : "",
        toggle("automatic-folder", selected.includes(path), shorten(path, s.home) + " をスキャン", path),
      ),
    )
    .join("");
  const linked = (s.scan?.linkedFolders ?? [])
    .map(
      (group) =>
        `<div class="linked-list">${settingLine(
          group.folder,
          "対象外のリンク先があります",
          button("linked-folders", group.targets.length + " 件を追加", "Plus", group.id),
        )}
      <details><summary>リンク先を確認</summary><ul class="path-list selectable">${group.targets.map((path) => `<li>${esc(path)}</li>`).join("")}</ul></details></div>`,
    )
    .join("");
  const fields = a.folders
    .map((path) =>
      settingLine(
        shorten(path, s.home),
        s.scan?.unavailable.includes(path) ? "接続先またはアクセス権を確認してください。" : "",
        button("remove-folder", "対象から外す", "Minus", path, "quiet"),
      ),
    )
    .join("");
  const storages = a.externalStorages ?? [];
  const storageRows = storages.length
    ? storages
        .map((st) =>
          settingLine(
            st.name,
            (st.kind === "cloud" ? "クラウド" : "外付け SSD") + "　·　" + shorten(st.path, s.home),
            `<div class="inline-buttons"><label class="storage-symlink"><input type="checkbox" data-action="toggle-external-storage-symlink" data-value="${esc(st.id)}" ${st.symlink ? "checked" : ""}>元の場所にシンボリックリンクを残す</label>${button("remove-external-storage", "解除", "Minus", st.id, "quiet")}</div>`,
          ),
        )
        .join("")
    : settingLine(
        "未登録",
        "外付け SSD やクラウド同期フォルダを登録すると、最適化プランから退避できます。",
        "",
      );
  const update = s.update ?? { status: "idle" as const, message: "" };
  const updateBusy = update.status === "checking" || update.status === "downloading";
  const updateButtons =
    (updateBusy
      ? `<button class="button" disabled>${icon("RefreshCw", 15)}アップデートを確認</button>`
      : button("check-update", "アップデートを確認", "RefreshCw")) +
    (update.status === "available"
      ? button("install-update", "今すぐアップデートして再起動", "Download", undefined, "primary")
      : "");
  return `<section class="panel"><div class="panel-title"><h2>スキャンの範囲</h2>${button("scope", "対象を確認", "List")}</div>
   ${roots}
   ${settingLine("追加フォルダ", "", button("add-folder", "フォルダを追加", "FolderPlus"))}
   ${fields}
   ${linked}
   ${settingLine("整理を提案するまでの日数", "参照と更新の両方がない期間で判定します。", ageSelector(a))}
   ${a.ignore.length ? settingLine("提案から除外した項目", a.ignore.length + " 件", button("ignored", "除外を管理", "List")) : ""}
 </section>
 <section class="panel"><div class="panel-title"><h2>外部ストレージ</h2>${button("external-storage-sheet", "追加・管理", "FolderPlus")}</div>
   ${storageRows}
 </section>
 <section class="panel"><div class="panel-title"><h2>計測と通知</h2></div>
   ${settingLine("メニューバーにメモリ使用率を表示", "ウインドウを閉じている間も計測を続けます。", toggle("setting", a.menu, "メニューバーに表示", "menu"))}
   ${s.guardAvailable ? settingLine("Memory Guard の履歴を使う", "この Mac にあるメモリとディスクの空き容量の記録を使います。", toggle("setting", a.guardHistory, "Memory Guard を使う", "guardHistory")) : ""}
   ${monitorSettings(a)}
 </section>
 <section class="panel"><div class="panel-title"><h2>アップデート</h2>${update.status === "available" && update.version ? chip("v" + update.version, "green") : ""}</div>
   ${settingLine("Strata v" + s.appVersion, update.message ?? "", `<div class="inline-buttons">${updateButtons}</div>`)}
   ${update.status === "available" && update.notes ? `<p class="footnote">${esc(update.notes).replaceAll("\n", "<br>")}</p>` : ""}
   ${settingLine("起動時にアップデートを確認", "", toggle("setting", a.autoUpdate, "起動時にアップデートを確認", "autoUpdate"))}
 </section>
 <section class="panel"><div class="panel-title"><h2>この Mac 内のデータ</h2></div>
   ${settingLine("AI 用のレポート", "", button("export", "AI に渡す", "Braces"))}
   <p class="footnote">計測結果と設定は ${esc(s.storePath)} に保存します。アプリを前面にした回数は約30日、負荷の記録は24時間分を保持します。ファイルの本文、プロセスの起動引数、環境変数は収集しません。</p>
 </section>`;
}
export function page(name: Exclude<Page, "map" | "plan">, s: Snapshot) {
  if (name === "rules") return rulePage(s);
  if (name === "settings") return settingsPage(s);
  if (name === "history") return historyPage(s);
  return "";
}
export function condition(item: DataItem) {
  return item.cleanup === "dependencies"
    ? "次に使う前に依存パッケージを再インストールします。"
    : item.cleanup === "build"
      ? "ビルドで再生成します。ローカルだけの成果物が含まれていないか確認してください。"
      : item.cleanup === "derived"
        ? "次のビルドと索引の作成に時間がかかります。"
        : item.cleanup === "cache"
          ? "再取得や再生成が必要になる場合があります。"
          : "復元方法を一律に判断できないため、Strata での移動は対象外です。";
}
export function statusText(s: Snapshot) {
  const live = s.live;
  return live ? `${pressureLabel[live.pressure]}　·　最終計測 ${relative(live.at)}` : "計測中";
}
