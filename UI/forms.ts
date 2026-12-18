import { attrs, button, chip, esc, icon, badge, pressureLabel } from "./visual";
import { axisOptions, defaultPins, dimensionNames, GiB, size, total } from "./model";
import { optionList, settingLine } from "./pages";
import type {
  Advice,
  DataItem,
  Rule,
  RuleAction,
  ScheduleKind,
  Snapshot,
  SuggestedRule,
  Trigger,
  ViewState,
} from "./schema";
import type { Sheet } from "./details";
import { note } from "./details";

export function categories(s: Snapshot) {
  const grouped = new Map<string, number>();
  for (const item of s.scan?.items || []) grouped.set(item.kind, (grouped.get(item.kind) || 0) + item.bytes);
  for (const key of s.settings.pins || []) if (!grouped.has(key)) grouped.set(key, 0);
  return [...grouped].sort((a, b) => b[1] - a[1]);
}
export function pinsSheet(s: Snapshot): Sheet {
  const options = categories(s);
  const pins = defaultPins(s.scan?.items || [], s.settings.pins);
  return {
    title: "よく見る種類をピン留め",
    body: !options.length
      ? "スキャンが終わると、ここから種類を選べます。"
      : `<div class="pins-edit">${options
          .map(
            ([k, n]) =>
              `<button ${attrs("pin-toggle", k)}>${badge(k)}<span>${esc(k)}</span><small>${size(n)}</small>${icon(pins.includes(k) ? "Check" : "Plus", 16)}</button>`,
          )
          .join("")}</div>`,
    foot:
      (s.settings.pins ? button("auto-pins", "自動選択に戻す", "RotateCcw") : "") +
      button("close", "完了", undefined, undefined, "primary"),
  };
}
export function ignoredSheet(s: Snapshot): Sheet {
  const items = new Map((s.scan?.items || []).map((i) => [i.id, i]));
  return {
    title: "提案から除外した項目",
    body:
      s.settings.ignore
        .map((id) => {
          const item = items.get(id);
          return settingLine(
            item ? item.owner + " · " + item.name : "以前の項目",
            item ? size(item.bytes) : "現在のスキャン範囲にはありません。",
            button("ignore", "提案に戻す", "RotateCcw", id, "quiet"),
          );
        })
        .join("") || note("除外した項目はありません。"),
  };
}
export function menuEntry(action: string, name: string, value: string | number, on: boolean) {
  return `<button ${attrs(action, value)} class="menu-option ${on ? "on" : ""}"><span>${esc(name)}</span>${on ? icon("Check", 15) : ""}</button>`;
}
export function axesMenu(side: string, v: ViewState) {
  const position = side === "left" ? "left" : "right";
  const other = position === "left" ? v.right : v.left;
  return axisOptions(v.metric, position)
    .map(
      (key) =>
        `<button ${attrs("axis-set", key)} data-axis="${position}" class="menu-option ${key === v[position] ? "on" : ""}"><span>${dimensionNames[key]}</span>${key === v[position] ? icon("Check", 15) : key === other ? "入れ替え" : ""}</button>`,
    )
    .join("");
}
export function filterMenu(v: ViewState, s: Snapshot) {
  const volume = s.scan?.volumes || [];
  return `${
    volume.length > 1
      ? `<div class="menu-title">ディスク</div>${menuEntry("device", "すべて", 0, !v.device)}
   ${volume.map((d) => menuEntry("device", d.name, d.device, v.device === d.device)).join("")}<hr>`
      : ""
  }
   <div class="menu-title">最後の参照と更新</div>
   ${[0, 7, 14, 30, 60, 90, 180].map((n) => menuEntry("age", n ? n + " 日以上前" : "すべて", n, n === v.age)).join("")}
   <hr>${menuEntry("eligible", "整理できる項目だけ", "", v.cleanupOnly)}`;
}
export function storageSize(items: DataItem[], target: string, owner?: string) {
  return total(
    items.filter((i) => (!target || i.kind === target) && (!owner || i.owner === owner)),
    (i) => i.bytes,
  );
}
function optionsFor(
  choices: (string | number)[],
  value: string | number,
  format?: (n: string | number) => string,
) {
  const list = choices.some((n) => String(n) === String(value)) ? choices : [...choices, value];
  return optionList(list, value, format);
}
function searchableCombo(
  id: string,
  label: string,
  value: string,
  choices: string[],
  placeholder: string,
  allowAll = true,
) {
  const allOption = allowAll
    ? `<button type="button" class="combo-option" data-action="combo-pick" data-combo-target="${id}" data-value="" data-text="すべて">すべて</button>`
    : "";
  const options = choices
    .map(
      (name) =>
        `<button type="button" class="combo-option" data-action="combo-pick" data-combo-target="${id}" data-value="${esc(name)}" data-text="${esc(name)}">${esc(name)}</button>`,
    )
    .join("");
  return `<div class="combo" data-combo="${id}"><input type="search" class="combo-input" id="${id}" aria-label="${esc(label)}" placeholder="${esc(placeholder)}" value="${esc(value)}" autocomplete="off"><div class="combo-menu" hidden>${allOption}${options}</div></div>`;
}
function defaultThreshold(
  t: Trigger,
  target: string,
  items: DataItem[] = [],
  owner?: string,
) {
  if (t === "storage") {
    const bytes = storageSize(items, target, owner);
    return bytes > 0 ? Math.max(0.1, Math.ceil((bytes / GiB) * 12) / 10) : 5;
  }
  if (t === "free") return 30;
  if (t === "memoryFree") return 2;
  if (t === "pressure") return 1;
  if (t === "cpu") return target ? 10 : 80;
  if (t === "memoryDelta") return target ? 1 : 2;
  if (t === "freeDelta") return 5;
  if (t === "storageDelta") return 2;
  return 1;
}
export function initialRule(
  t: Trigger,
  target: string,
  items: DataItem[],
  owner?: string,
  action: RuleAction = "notify",
): Rule {
  const threshold = defaultThreshold(t, target, items, owner);
  const kindTrigger = t === "storage" || t === "storageDelta";
  const appTrigger = t === "cpu" || t === "memoryDelta";
  const rule: Rule = {
    id: crypto.randomUUID(),
    trigger: t,
    target,
    storageOwner: kindTrigger && owner ? owner : undefined,
    threshold,
    seconds: 60,
    enabled: true,
    action,
  };
  if (t === "memoryDelta") rule.windowMinutes = 15;
  if (t === "freeDelta") rule.windowMinutes = 60;
  if (t === "schedule") {
    rule.scheduleKind = "daily";
    rule.scheduleHour = 3;
    rule.scheduleMinute = 0;
    rule.intervalMinutes = 60;
  }
  if (action === "trash" || action === "delete") {
    rule.actionMinAgeDays = 7;
    if (kindTrigger && target) rule.actionTarget = target;
    if (owner) rule.actionOwner = owner;
  } else if (action === "throttle" || action === "quit") {
    if (appTrigger && target) rule.actionTarget = target;
    else if (owner) rule.actionTarget = owner;
  }
  return rule;
}
export function ruleFromSuggested(suggested: SuggestedRule, items: DataItem[]): Rule {
  const t = suggested.trigger;
  const kindTrigger = t === "storage" || t === "storageDelta";
  const appTrigger = t === "cpu" || t === "memoryDelta";
  const target = kindTrigger || appTrigger ? suggested.target : "";
  const owner = kindTrigger ? suggested.owner : undefined;
  const rule = initialRule(t, target, items, owner, suggested.action);
  rule.trigger = t;
  rule.action = suggested.action;
  if (suggested.threshold !== undefined) rule.threshold = suggested.threshold;
  if (suggested.windowMinutes !== undefined) rule.windowMinutes = suggested.windowMinutes;
  if (kindTrigger) {
    rule.target = suggested.target;
    rule.storageOwner = suggested.owner || undefined;
  } else if (appTrigger) {
    rule.target = suggested.target;
    rule.storageOwner = undefined;
  } else {
    rule.target = "";
    rule.storageOwner = undefined;
  }
  rule.actionTarget = undefined;
  rule.actionOwner = undefined;
  rule.actionOwnerID = undefined;
  rule.actionMinAgeDays = undefined;
  if (suggested.action === "trash" || suggested.action === "delete") {
    rule.actionMinAgeDays = suggested.actionMinAgeDays ?? 30;
    if (suggested.target) rule.actionTarget = suggested.target;
    if (suggested.owner) rule.actionOwner = suggested.owner;
  } else if (suggested.action === "throttle" || suggested.action === "quit") {
    const process = suggested.target || suggested.owner || "";
    if (process) rule.actionTarget = process;
  }
  if (t === "schedule") {
    rule.scheduleKind = "daily";
    rule.scheduleHour = 3;
    rule.scheduleMinute = 0;
    rule.intervalMinutes = 60;
  }
  if (t === "memoryDelta" || t === "freeDelta") {
    rule.windowMinutes = suggested.windowMinutes ?? (t === "memoryDelta" ? 15 : 60);
  }
  return rule;
}
export function ruleFromAdvice(item: Advice, items: DataItem[]): Rule {
  if (item.suggestedRule) {
    const merged: SuggestedRule = {
      ...item.suggestedRule,
      target: item.suggestedRule.target || (item.type === "memory" || item.type === "cpu" ? item.owner || "" : item.kind || ""),
      owner: item.suggestedRule.owner ?? (item.type === "inspect" || item.type === "storage" ? item.owner : undefined),
    };
    return ruleFromSuggested(merged, items);
  }
  if (item.command) {
    const rule = initialRule("schedule", "", items, undefined, "command");
    rule.actionCommand = `#!/bin/zsh\n${item.command}`;
    return rule;
  }
  if (item.type === "free") return initialRule("free", "", items);
  if (item.type === "cpu") return initialRule("cpu", item.owner || "", items, undefined, "throttle");
  if (item.type === "memory") {
    return item.owner
      ? initialRule("memoryDelta", item.owner, items)
      : initialRule("pressure", "", items);
  }
  return initialRule("storage", item.kind || "", items, item.owner);
}
export type RuleCategory = "schedule" | "storage" | "memory" | "cpu";
export type ActionMode = "gui" | "command";

export function triggerCategory(trigger: Trigger): RuleCategory {
  switch (trigger) {
    case "schedule":
      return "schedule";
    case "storage":
    case "free":
    case "storageDelta":
    case "freeDelta":
      return "storage";
    case "memoryFree":
    case "pressure":
    case "memoryDelta":
      return "memory";
    case "cpu":
      return "cpu";
  }
}

export function conditionOptions(
  category: RuleCategory,
  owner = "",
  target = "",
): [Trigger, string][] {
  if (category === "storage") {
    if (!owner && !target)
      return [
        ["free", "残量"],
        ["freeDelta", "残量の変化"],
        ["storage", "容量"],
        ["storageDelta", "容量の変化"],
      ];
    return [
      ["storage", "容量"],
      ["storageDelta", "変化"],
    ];
  }
  if (category === "memory") {
    if (!target)
      return [
        ["pressure", "圧迫状態"],
        ["memoryFree", "残量"],
        ["memoryDelta", "変化"],
      ];
    return [["memoryDelta", "変化"]];
  }
  if (category === "cpu") return [["cpu", "使用率"]];
  return [];
}

function scriptProcessTarget(r: Rule) {
  const target =
    r.actionTarget || (r.trigger === "cpu" || r.trigger === "memoryDelta" ? r.target : "");
  return target || "$STRATA_TARGET";
}

export function generateActionScript(r: Rule): string {
  const action: RuleAction = r.action ?? "notify";
  switch (action) {
    case "quit":
      return `#!/bin/zsh\nosascript -e 'tell application "${scriptProcessTarget(r)}" to quit'`;
    case "throttle":
      return `#!/bin/zsh\npids=$(pgrep -i "${scriptProcessTarget(r)}") && [ -n "$pids" ] && renice +10 -p $pids`;
    case "trash": {
      const subject =
        r.actionOwner && r.actionTarget
          ? `${r.actionOwner} の ${r.actionTarget}`
          : r.actionOwner || r.actionTarget || "整理対象";
      const days = r.actionMinAgeDays ?? 7;
      return `#!/bin/zsh\n# 対象: ${subject}（${days}日以上未更新）\n# 例: 必要に応じて掃除コマンドやスクリプトへ書き換えてください\necho "$STRATA_RULE_TITLE: $STRATA_MESSAGE"`;
    }
    case "delete": {
      const subject =
        r.actionOwner && r.actionTarget
          ? `${r.actionOwner} の ${r.actionTarget}`
          : r.actionOwner || r.actionTarget || "整理対象";
      const days = r.actionMinAgeDays ?? 7;
      return `#!/bin/zsh\n# 対象: ${subject}（${days}日以上未更新・完全削除）\n# 注意: 復元できないため削除先パスを確認してから実行してください\necho "$STRATA_RULE_TITLE: $STRATA_MESSAGE"`;
    }
    case "command":
      return r.actionCommand ?? "";
    case "notify":
    default:
      return '#!/bin/zsh\nosascript -e "display notification \\"$STRATA_MESSAGE\\" with title \\"Strata\\" subtitle \\"$STRATA_RULE_TITLE\\""';
  }
}

export function withRuleActionMode(r: Rule, mode: ActionMode): Rule {
  if (mode === "command") {
    if (r.action === "command" && r.actionCommand && r.actionCommand.trim()) return r;
    const base: Rule = r.action === "command" ? { ...r, action: "notify" } : r;
    const script =
      r.action === "command" && r.actionCommand ? r.actionCommand : generateActionScript(base);
    return { ...r, action: "command", actionCommand: script };
  }
  return { ...r, action: r.action === "command" ? "notify" : r.action, actionCommand: undefined };
}

function domElement<T extends HTMLElement>(id: string): T | null {
  if (typeof document === "undefined") return null;
  return (document.getElementById(id) as T | null) ?? null;
}

export function ruleSheet(s: Snapshot, r: Rule): Sheet {
  const exists = s.rules.some((existing) => existing.id === r.id);
  const category: RuleCategory = triggerCategory(r.trigger);
  const action: RuleAction = r.action ?? "notify";
  const mode: ActionMode = action === "command" ? "command" : "gui";
  const scheduleKind: ScheduleKind = r.scheduleKind ?? "daily";

  const sameStorageOwner = category === "storage" ? r.storageOwner ?? "" : "";
  const sameStorageTarget = category === "storage" ? r.target ?? "" : "";
  const appTarget = category === "memory" || category === "cpu" ? r.target ?? "" : "";
  const conditionOwner = category === "storage" ? sameStorageOwner : "";
  const conditionTarget =
    category === "storage"
      ? sameStorageTarget
      : category === "memory" || category === "cpu"
        ? appTarget
        : "";
  const allowed = conditionOptions(category, conditionOwner, conditionTarget);
  const fallback: Trigger =
    category === "schedule"
      ? "schedule"
      : category === "storage"
        ? "storage"
        : category === "memory"
          ? appTarget
            ? "memoryDelta"
            : "pressure"
          : "cpu";
  const t: Trigger = allowed.some(([key]) => key === r.trigger) ? r.trigger : fallback;
  const kindTrigger = t === "storage" || t === "storageDelta";
  const appTrigger = t === "cpu" || t === "memoryDelta";
  const timed = t === "memoryFree" || t === "pressure" || t === "cpu";
  const windowed = t === "memoryDelta" || t === "freeDelta";
  const cpu = t === "cpu";

  const categoryTabs: [RuleCategory, string][] = [
    ["schedule", "定期実行"],
    ["storage", "ストレージ"],
    ["memory", "メモリ"],
    ["cpu", "CPU"],
  ];
  const categoryLine = `<input type="hidden" id="rule-category" value="${category}"><div class="segment rule-tabs" role="tablist" aria-label="カテゴリ">${categoryTabs
    .map(
      ([key, label]) =>
        `<button type="button" role="tab" aria-selected="${key === category}" class="${key === category ? "on" : ""}" ${attrs("rule-category", key)}>${esc(label)}</button>`,
    )
    .join("")}</div>`;

  let targetLines = "";
  if (category === "schedule") {
    targetLines = settingLine(
      "スケジュール",
      "",
      `<select id="rule-schedule-kind" aria-label="スケジュールの種類">${optionList(
        ["daily", "interval"],
        scheduleKind,
        (n) => (String(n) === "daily" ? "毎日" : "一定間隔"),
      )}</select>`,
    );
  } else if (category === "storage") {
    const owners = [
      ...new Set(
        [
          ...(s.scan?.items || []).map((i) => i.owner),
          ...(r.storageOwner ? [r.storageOwner] : []),
        ].filter(Boolean),
      ),
    ].sort((a, b) => a.localeCompare(b));
    const kinds = [
      ...new Set([...categories(s).map(([k]) => k), ...(r.target ? [r.target] : [])]),
    ]
      .filter(Boolean)
      .sort((a, b) => a.localeCompare(b));
    targetLines =
      settingLine(
        "アプリ・プロジェクト",
        "",
        searchableCombo("rule-storage-owner", "アプリ・プロジェクト", r.storageOwner || "", owners, "すべて"),
      ) +
      settingLine(
        "データの種類",
        "",
        `<select id="rule-target" aria-label="対象">${optionList(
          ["", ...kinds],
          r.target || "",
          (n) => String(n) || "すべて",
        )}</select>`,
      );
  } else {
    const candidates = new Set<string>();
    for (const row of s.live?.rows || []) {
      if (row.adjustable || row.terminable || row.memory > 100 * 2 ** 20) candidates.add(row.owner);
    }
    if (r.target) candidates.add(r.target);
    const choices = [...candidates].sort((a, b) => a.localeCompare(b));
    targetLines = settingLine(
      "対象",
      "",
      searchableCombo("rule-target", "対象", r.target || "", choices, "すべて"),
    );
  }
  const conditionLine =
    category === "schedule"
      ? ""
      : settingLine(
          "条件",
          "",
          `<select id="rule-condition" aria-label="条件">${allowed
            .map(
              ([key, label]) =>
                `<option value="${key}" ${key === t ? "selected" : ""}>${esc(label)}</option>`,
            )
            .join("")}</select>`,
        );

  const thresholdTitle =
    t === "free" || t === "memoryFree"
      ? "この容量以下"
      : t === "cpu"
        ? "この使用率以上"
        : t === "memoryDelta" || t === "storageDelta"
          ? "この増加量以上"
          : t === "freeDelta"
            ? "この減少量以上"
            : "この容量以上";
  const thresholdLine =
    t !== "pressure" && t !== "schedule"
      ? settingLine(
          thresholdTitle,
          "",
          `<div class="number"><input type="number" id="rule-threshold" min="0.1" max="${cpu ? 100 : 1000000}" step="0.1" required aria-label="しきい値" value="${r.threshold}"><span>${cpu ? "%" : "GiB"}</span></div>`,
        )
      : "";
  const duration = timed
    ? settingLine(
        "継続時間",
        t === "pressure" ? "macOS が警告・危険と判定した時間です。" : "",
        `<select id="rule-seconds" aria-label="継続時間">${optionsFor(
          [30, 60, 120, 300, 600, 1800],
          r.seconds ?? 60,
          (n) => (Number(n) >= 60 ? Number(n) / 60 + "分" : n + "秒"),
        )}</select>`,
      )
    : "";
  const windowLine = windowed
    ? settingLine(
        "比較期間",
        "",
        `<select id="rule-window" aria-label="比較期間">${optionsFor(
          [5, 15, 30, 60, 360, 1440],
          r.windowMinutes ?? (t === "memoryDelta" ? 15 : 60),
          (n) => (Number(n) < 60 ? `${n}分` : `${Number(n) / 60}時間`),
        )}</select>`,
      )
    : "";
  let scheduleLines = "";
  if (category === "schedule") {
    const hour = r.scheduleHour ?? 3;
    const minute = r.scheduleMinute ?? 0;
    const detail =
      scheduleKind === "daily"
        ? settingLine(
            "実行する時刻",
            "",
            `<div class="schedule-time"><select id="rule-schedule-hour" aria-label="実行する時">${optionList(
              Array.from({ length: 24 }, (_, i) => i),
              hour,
              (n) => String(n).padStart(2, "0") + "時",
            )}</select><select id="rule-schedule-minute" aria-label="実行する分">${optionList(
              Array.from({ length: 60 }, (_, i) => i),
              minute,
              (n) => String(n).padStart(2, "0") + "分",
            )}</select></div>`,
          )
        : settingLine(
            "実行する間隔",
            "",
            `<select id="rule-interval" aria-label="実行する間隔">${optionsFor(
              [15, 30, 60, 180, 360, 720, 1440],
              r.intervalMinutes ?? 60,
              (n) => (Number(n) >= 60 ? `${Number(n) / 60}時間` : `${n}分`),
            )}</select>`,
          );
    scheduleLines = detail;
  }
  const live = s.live;
  const actual = kindTrigger
    ? r.ownerID
      ? storageSize(
          (s.scan?.items || []).filter((i) => i.classification?.id === r.ownerID),
          r.target,
        )
      : storageSize(s.scan?.items || [], r.target, r.storageOwner)
    : 0;
  let current = "";
  if (kindTrigger) current = "現在 " + size(actual);
  else if (t === "free" || t === "freeDelta")
    current = live ? "現在 " + size(live.free) : "";
  else if (t === "memoryFree")
    current = live ? "現在 " + size(Math.max(0, live.physical - live.used)) : "";
  else if (t === "pressure")
    current = live ? "現在 " + pressureLabel[live.pressure] : "";
  else if (t === "cpu")
    current = live?.cpu != null ? "現在 " + live.cpu.toFixed(1) + "%" : "";
  else if (t === "memoryDelta") current = live ? "現在 " + size(live.used) : "";

  const actionModeTabs = `<input type="hidden" id="rule-action-mode" value="${mode}"><div class="segment" role="tablist" aria-label="アクション設定">${(
    [
      ["gui", "GUI"],
      ["command", "コード"],
    ] as const
  )
    .map(
      ([key, label]) =>
        `<button type="button" role="tab" aria-selected="${key === mode}" class="${key === mode ? "on" : ""}" ${attrs("rule-action-mode", key)}>${esc(label)}</button>`,
    )
    .join("")}</div>`;

  const actionLabels: [RuleAction, string][] = [
    ["notify", "通知して履歴に記録"],
    ["throttle", "背面で優先度を下げる"],
    ["quit", "アプリを通常終了する"],
    ["trash", "整理対象をゴミ箱へ移動する"],
    ["delete", "整理対象を完全に削除する"],
  ];
  const guiAction: RuleAction = action === "command" ? "notify" : action;
  const actionLine = settingLine(
    "アクション",
    "",
    `<select id="rule-action" aria-label="アクション">${actionLabels
      .map(
        ([key, label]) =>
          `<option value="${key}" ${key === guiAction ? "selected" : ""}>${esc(label)}</option>`,
      )
      .join("")}</select>`,
  );
  let actionDetail = "";
  if (guiAction === "throttle" || guiAction === "quit") {
    const choices = new Set<string>();
    for (const row of s.live?.rows || []) {
      if (guiAction === "throttle" ? row.adjustable : row.terminable) choices.add(row.owner);
    }
    if (r.actionTarget) choices.add(r.actionTarget);
    if (r.target) choices.add(r.target);
    const list = [...choices].sort((a, b) => a.localeCompare(b));
    const selected = r.actionTarget || (appTrigger ? r.target : "") || "";
    const label = guiAction === "throttle" ? "対象のアプリ・プロジェクト" : "終了するアプリ";
    actionDetail = settingLine(
      label,
      "",
      searchableCombo("rule-action-target", label, selected, list, "アプリを検索"),
    );
  } else if (guiAction === "trash" || guiAction === "delete") {
    const actionOwners = [
      ...new Set(
        [
          ...(s.scan?.items || []).map((i) => i.owner),
          ...(s.live?.rows || []).map((row) => row.owner),
          ...(r.actionOwner ? [r.actionOwner] : []),
        ].filter(Boolean),
      ),
    ].sort((a, b) => a.localeCompare(b));
    const actionKinds = [
      ...new Set([...categories(s).map(([k]) => k), ...(r.actionTarget ? [r.actionTarget] : [])]),
    ].filter(Boolean);
    actionDetail =
      settingLine(
        "アプリ・プロジェクト",
        "",
        searchableCombo("rule-action-owner", "アプリ・プロジェクト", r.actionOwner || "", actionOwners, "すべて"),
      ) +
      settingLine(
        "データの種類",
        "",
        `<select id="rule-action-target" aria-label="データの種類">${optionList(
          ["", ...actionKinds],
          r.actionTarget || "",
          (n) => String(n) || "すべて",
        )}</select>`,
      ) +
      settingLine(
        "未使用期間",
        "",
        `<select id="rule-action-age" aria-label="未使用期間">${optionList(
          [0, 7, 14, 30, 60, 90],
          r.actionMinAgeDays ?? 7,
          (n) => (Number(n) === 0 ? "指定なし" : `${n}日以上`),
        )}</select>`,
      );
  }
  const deleteWarning =
    guiAction === "delete"
      ? note("ゴミ箱を経由せず直接削除します。実行履歴から復元できません。")
      : "";

  const codeEditor = `<div class="code-editor-wrap">
    <textarea id="rule-action-command" class="code-editor" rows="7" spellcheck="false" aria-label="コード">${esc(
      r.actionCommand ?? "",
    )}</textarea>
    <p class="code-hint">$STRATA_RULE_TITLE / $STRATA_MESSAGE / $STRATA_TARGET / $STRATA_OWNER</p>
  </div>`;
  const actionBody =
    mode === "command"
      ? codeEditor
      : `${actionLine}${actionDetail}${deleteWarning}`;

  const footer =
    (exists ? button("delete-rule", "削除", "Trash2", r.id, "quiet") : "") +
    button("close", "キャンセル") +
    button("save-rule", exists ? "保存" : "オートメーションを追加", "Check", undefined, "primary");
  return {
    title: exists ? "オートメーションを編集" : "オートメーションを作成",
    body: `<div id="rule-form">
  <section class="rule-section">
    <h3 class="rule-section-title">トリガー</h3>
    ${categoryLine}${targetLines}${conditionLine}${thresholdLine}${duration}${windowLine}${scheduleLines}
    ${current ? `<div class="form-stat">${chip(current, "blue")}</div>` : ""}
  </section>
  <section class="rule-section">
    <div class="rule-section-head">
      <h3 class="rule-section-title">アクション</h3>
      ${actionModeTabs}
    </div>
    ${actionBody}
  </section>
</div>`,
    foot: footer,
  };
}
export function readRule(r: Rule, items: DataItem[] = []): Rule | undefined {
  const threshold = domElement<HTMLInputElement>("rule-threshold");
  if (
    threshold &&
    typeof threshold.reportValidity === "function" &&
    !threshold.reportValidity()
  )
    return undefined;
  const seconds = domElement<HTMLSelectElement>("rule-seconds");
  const categoryEl = domElement<HTMLSelectElement>("rule-category");
  const ownerEl = domElement<HTMLSelectElement>("rule-storage-owner");
  const targetEl = domElement<HTMLSelectElement>("rule-target");
  const conditionEl = domElement<HTMLSelectElement>("rule-condition");
  const scheduleKindEl = domElement<HTMLSelectElement>("rule-schedule-kind");
  const hourEl = domElement<HTMLSelectElement>("rule-schedule-hour");
  const minuteEl = domElement<HTMLSelectElement>("rule-schedule-minute");
  const intervalEl = domElement<HTMLSelectElement>("rule-interval");
  const windowEl = domElement<HTMLSelectElement>("rule-window");
  const actionModeEl = domElement<HTMLSelectElement>("rule-action-mode");
  const actionEl = domElement<HTMLSelectElement>("rule-action");
  const actionCommandEl = domElement<HTMLTextAreaElement>("rule-action-command");
  const actionTargetEl = domElement<HTMLSelectElement>("rule-action-target");
  const actionOwnerEl = domElement<HTMLSelectElement>("rule-action-owner");
  const actionAgeEl = domElement<HTMLSelectElement>("rule-action-age");

  const next: Rule = { ...r };
  const prevCategory = triggerCategory(r.trigger);
  const requestedCategory = categoryEl?.value as RuleCategory | undefined;
  const category: RuleCategory =
    requestedCategory && ["schedule", "storage", "memory", "cpu"].includes(requestedCategory)
      ? requestedCategory
      : prevCategory;
  const sameCategory = category === prevCategory;

  next.trigger = r.trigger;
  next.target = r.target;
  next.storageOwner = r.storageOwner;
  next.windowMinutes = r.windowMinutes;
  next.scheduleKind = r.scheduleKind;
  next.scheduleHour = r.scheduleHour;
  next.scheduleMinute = r.scheduleMinute;
  next.intervalMinutes = r.intervalMinutes;
  next.ownerID = r.ownerID;

  if (category === "schedule") {
    const scheduleKind: ScheduleKind =
      (scheduleKindEl?.value as ScheduleKind | undefined) ?? r.scheduleKind ?? "daily";
    next.trigger = "schedule";
    next.target = "";
    next.storageOwner = undefined;
    next.ownerID = undefined;
    next.scheduleKind = scheduleKind;
    const hour = hourEl ? Number(hourEl.value) : r.scheduleHour ?? 3;
    const minute = minuteEl ? Number(minuteEl.value) : r.scheduleMinute ?? 0;
    next.scheduleHour = Number.isFinite(hour) ? hour : r.scheduleHour ?? 3;
    next.scheduleMinute = Number.isFinite(minute) ? minute : r.scheduleMinute ?? 0;
    next.intervalMinutes = intervalEl
      ? Number(intervalEl.value)
      : r.intervalMinutes ?? 60;
    next.windowMinutes = undefined;
  } else {
    next.scheduleKind = undefined;
    next.scheduleHour = undefined;
    next.scheduleMinute = undefined;
    next.intervalMinutes = undefined;
    if (category === "storage") {
      const owner = sameCategory && ownerEl ? ownerEl.value : "";
      const target = sameCategory && targetEl ? targetEl.value : "";
      const allowed = conditionOptions("storage", owner, target).map(([key]) => key);
      const requested = conditionEl?.value as Trigger | undefined;
      const trigger: Trigger =
        requested && allowed.includes(requested) ? requested : "storage";
      next.trigger = trigger;
      const kindTrigger = trigger === "storage" || trigger === "storageDelta";
      next.storageOwner = kindTrigger && owner ? owner : undefined;
      next.target = kindTrigger ? target : "";
    } else if (category === "memory") {
      const target = sameCategory && targetEl ? targetEl.value : "";
      const allowed = conditionOptions("memory", "", target).map(([key]) => key);
      const requested = conditionEl?.value as Trigger | undefined;
      const fallback: Trigger = target ? "memoryDelta" : "pressure";
      next.trigger = requested && allowed.includes(requested) ? requested : fallback;
      next.target = target;
      next.storageOwner = undefined;
    } else {
      const target = sameCategory && targetEl ? targetEl.value : "";
      next.trigger = "cpu";
      next.target = target;
      next.storageOwner = undefined;
    }
    if (next.target !== r.target || next.storageOwner !== r.storageOwner) next.ownerID = undefined;
    const appTargetTrigger = next.trigger === "cpu" || next.trigger === "memoryDelta";
    if (!appTargetTrigger) next.ownerID = undefined;
  }

  const triggerChanged = next.trigger !== r.trigger;
  const thresholdValue = threshold
    ? Number.isFinite(threshold.valueAsNumber)
      ? threshold.valueAsNumber
      : Number(threshold.value)
    : r.threshold;
  next.threshold = triggerChanged
    ? defaultThreshold(next.trigger, next.target, items, next.storageOwner)
    : Number.isFinite(thresholdValue)
      ? thresholdValue
      : r.threshold;
  next.seconds = seconds ? Number(seconds.value) : r.seconds;
  if (next.trigger === "memoryDelta" || next.trigger === "freeDelta") {
    next.windowMinutes = windowEl
      ? Number(windowEl.value)
      : r.windowMinutes ?? (next.trigger === "memoryDelta" ? 15 : 60);
  } else {
    next.windowMinutes = undefined;
  }

  const mode: ActionMode = actionModeEl
    ? actionModeEl.value === "command"
      ? "command"
      : "gui"
    : r.action === "command"
      ? "command"
      : "gui";
  const guiAction: RuleAction = actionEl
    ? (actionEl.value as RuleAction)
    : r.action && r.action !== "command"
      ? r.action
      : "notify";
  const guiCandidate: Rule = {
    ...next,
    action: guiAction,
    actionCommand: undefined,
    actionTarget: undefined,
    actionOwner: undefined,
    actionOwnerID: undefined,
    actionMinAgeDays: undefined,
  };
  if (guiAction === "throttle" || guiAction === "quit") {
    const inherited =
      next.trigger === "cpu" || next.trigger === "memoryDelta"
        ? next.target
        : next.storageOwner || "";
    const value = actionTargetEl
      ? actionTargetEl.value.trim()
      : r.actionTarget || inherited;
    guiCandidate.actionTarget = value || undefined;
    guiCandidate.actionOwnerID =
      value && value === r.actionTarget ? r.actionOwnerID : undefined;
  } else if (guiAction === "trash" || guiAction === "delete") {
    const inheritedTarget =
      next.trigger === "storage" || next.trigger === "storageDelta" ? next.target : "";
    const inheritedOwner =
      next.trigger === "storage" || next.trigger === "storageDelta"
        ? next.storageOwner || ""
        : "";
    const value = actionTargetEl
      ? actionTargetEl.value.trim()
      : r.actionTarget || inheritedTarget;
    const owner = actionOwnerEl
      ? actionOwnerEl.value.trim()
      : r.actionOwner || inheritedOwner;
    guiCandidate.actionTarget = value || undefined;
    guiCandidate.actionOwner = owner || undefined;
    guiCandidate.actionMinAgeDays = actionAgeEl
      ? Number(actionAgeEl.value)
      : r.actionMinAgeDays ?? 7;
    guiCandidate.actionOwnerID =
      value === (r.actionTarget ?? "") && owner === (r.actionOwner ?? "")
        ? r.actionOwnerID
        : undefined;
  }

  if (mode === "command") {
    let command: string;
    if (actionCommandEl) command = actionCommandEl.value;
    else if (r.action === "command" && r.actionCommand !== undefined) command = r.actionCommand;
    else command = generateActionScript(guiCandidate);
    return {
      ...guiCandidate,
      action: "command",
      actionCommand: command,
      actionTarget: undefined,
      actionOwner: undefined,
      actionOwnerID: undefined,
      actionMinAgeDays: undefined,
    };
  }
  return { ...guiCandidate, action: guiAction, actionCommand: undefined };
}
