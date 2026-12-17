import { attrs, button, chip, esc, icon, badge, pressureLabel } from "./visual";
import { axisOptions, defaultPins, dimensionNames, GiB, size, total } from "./model";
import { optionList, settingLine } from "./pages";
import type {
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
export function initialRule(
  t: Trigger,
  target: string,
  items: DataItem[],
  owner?: string,
  action: RuleAction = "notify",
): Rule {
  const bytes = t === "storage" ? storageSize(items, target, owner) : 0;
  const threshold =
    t === "storage"
      ? Math.max(0.1, Math.ceil((bytes / GiB) * 12) / 10)
      : t === "free"
        ? 30
        : t === "memoryFree"
          ? 2
          : t === "pressure"
            ? 1
            : t === "cpu"
              ? target
                ? 5
                : 80
              : t === "memoryDelta"
                ? target
                  ? 1
                  : 2
                : t === "freeDelta"
                  ? 5
                  : 1;
  const rule: Rule = {
    id: crypto.randomUUID(),
    trigger: t,
    target,
    storageOwner: (t === "storage" || t === "storageDelta") && owner ? owner : undefined,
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
  if (action === "trash") rule.actionMinAgeDays = 7;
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
  if (suggested.action === "trash") {
    rule.actionMinAgeDays = suggested.actionMinAgeDays ?? 30;
    if (!kindTrigger) {
      if (suggested.target) rule.actionTarget = suggested.target;
      if (suggested.owner) rule.actionOwner = suggested.owner;
    }
  } else if (suggested.action === "throttle" || suggested.action === "quit") {
    if (!appTrigger) {
      const process = suggested.target || suggested.owner || "";
      if (process) rule.actionTarget = process;
    }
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
export function ruleSheet(s: Snapshot, r: Rule): Sheet {
  const t = r.trigger;
  const action: RuleAction = r.action ?? "notify";
  const exists = s.rules.some((existing) => existing.id === r.id);
  const kindTrigger = t === "storage" || t === "storageDelta";
  const appTrigger = t === "cpu" || t === "memoryDelta";
  const timed = t === "memoryFree" || t === "pressure" || t === "cpu";
  const windowed = t === "memoryDelta" || t === "freeDelta";
  const cpu = t === "cpu";
  const triggerGroups: [string, [Trigger, string][]][] = [
    [
      "残量・使用量",
      [
        ["memoryFree", "メモリ残量"],
        ["free", "内蔵ディスクの空き"],
        ["pressure", "メモリプレッシャー"],
        ["cpu", "CPU 使用率"],
        ["storage", "アプリ・種類別の容量"],
      ],
    ],
    [
      "変化量",
      [
        ["memoryDelta", "メモリの増加量"],
        ["freeDelta", "ディスク空きの減少量"],
        ["storageDelta", "容量の増加量"],
      ],
    ],
    ["時間", [["schedule", "時間スケジュール"]]],
  ];
  const trigger = settingLine(
    "トリガー",
    "",
    `<select id="rule-trigger" aria-label="トリガー">${triggerGroups
      .map(
        ([label, options]) =>
          `<optgroup label="${esc(label)}">${options
            .map(
              ([key, name]) =>
                `<option value="${key}" ${key === t ? "selected" : ""}>${esc(name)}</option>`,
            )
            .join("")}</optgroup>`,
      )
      .join("")}</select>`,
  );
  const owners = kindTrigger
    ? [
        ...new Set(
          [
            ...(s.scan?.items || []).map((i) => i.owner),
            ...(r.storageOwner ? [r.storageOwner] : []),
          ].filter(Boolean),
        ),
      ].sort((a, b) => a.localeCompare(b))
    : [];
  const ownerLine = kindTrigger
    ? settingLine(
        "アプリ・プロジェクト",
        "",
        `<select id="rule-storage-owner" aria-label="アプリ・プロジェクト">${optionList(
          ["", ...owners],
          r.storageOwner || "",
          (n) => String(n) || "すべて",
        )}</select>`,
      )
    : "";
  let targetLine = "";
  if (kindTrigger) {
    const kinds = [
      ...new Set([...categories(s).map(([k]) => k), ...(r.target ? [r.target] : [])]),
    ].filter(Boolean);
    targetLine = settingLine(
      "データの種類",
      "",
      `<select id="rule-target" aria-label="データの種類">${optionList(
        ["", ...kinds],
        r.target || "",
        (n) => String(n) || "すべての種類",
      )}</select>`,
    );
  } else if (appTrigger) {
    const candidates = new Set<string>();
    for (const row of s.live?.rows || []) {
      if (row.adjustable || row.terminable || row.memory > 100 * 2 ** 20) candidates.add(row.owner);
    }
    if (r.target) candidates.add(r.target);
    const choices = [...candidates].sort((a, b) => a.localeCompare(b));
    targetLine = settingLine(
      "アプリ・プロジェクト",
      "",
      `<select id="rule-target" aria-label="対象">${optionList(
        ["", ...choices],
        r.target || "",
        (n) => String(n) || "Mac 全体",
      )}</select>`,
    );
  }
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
          cpu ? "Mac 全体を 100% とします。" : "",
          `<div class="number"><input type="number" id="rule-threshold" min="0.1" max="${cpu ? 100 : 1000000}" step="0.1" required aria-label="しきい値" value="${r.threshold}"><span>${cpu ? "%" : "GiB"}</span></div>`,
        )
      : "";
  const duration = timed
    ? settingLine(
        "継続時間",
        t === "pressure"
          ? "macOS が警告・危険と判定した時間です。"
          : t === "memoryFree"
            ? "残量が少ない状態が続いた時間です。"
            : "",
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
        "直近のこの期間と比べて増減を判定します。",
        `<select id="rule-window" aria-label="比較期間">${optionsFor(
          [5, 15, 30, 60, 360, 1440],
          r.windowMinutes ?? (t === "memoryDelta" ? 15 : 60),
          (n) => (Number(n) < 60 ? `${n}分` : `${Number(n) / 60}時間`),
        )}</select>`,
      )
    : "";
  let scheduleLines = "";
  if (t === "schedule") {
    const scheduleKind: ScheduleKind = r.scheduleKind ?? "daily";
    const hour = String(r.scheduleHour ?? 3).padStart(2, "0");
    const minute = String(r.scheduleMinute ?? 0).padStart(2, "0");
    const kindLine = settingLine(
      "スケジュール",
      "",
      `<select id="rule-schedule-kind" aria-label="スケジュールの種類">${optionList(
        ["daily", "interval"],
        scheduleKind,
        (n) => (String(n) === "daily" ? "毎日 指定時刻" : "一定間隔ごと"),
      )}</select>`,
    );
    const detail =
      scheduleKind === "daily"
        ? settingLine(
            "実行する時刻",
            "",
            `<input type="time" id="rule-time" aria-label="実行する時刻" value="${hour}:${minute}">`,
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
    scheduleLines = kindLine + detail;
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
  if (kindTrigger) current = "対象の合計は " + size(actual) + " です。";
  else if (t === "free" || t === "freeDelta")
    current = live ? "現在の空きは " + size(live.free) + " です。" : "";
  else if (t === "memoryFree")
    current = live
      ? "現在のメモリ残量は " + size(Math.max(0, live.physical - live.used)) + " です。"
      : "";
  else if (t === "pressure")
    current = live ? "現在のメモリプレッシャーは " + pressureLabel[live.pressure] + " です。" : "";
  else if (t === "cpu")
    current = live?.cpu != null ? "現在の CPU 使用率は " + live.cpu.toFixed(1) + "% です。" : "";
  else if (t === "memoryDelta")
    current = live ? "現在のメモリ使用量は " + size(live.used) + " です。" : "";
  const actionLabels: [RuleAction, string][] = [
    ["notify", "通知して履歴に記録"],
    ["throttle", "背面で優先度を下げる（10分間）"],
    ["quit", "アプリを通常終了する"],
    ["trash", "整理対象をゴミ箱へ移動する"],
  ];
  const actionLine = settingLine(
    "アクション",
    "",
    `<select id="rule-action" aria-label="アクション">${actionLabels
      .map(
        ([key, label]) =>
          `<option value="${key}" ${key === action ? "selected" : ""}>${esc(label)}</option>`,
      )
      .join("")}</select>`,
  );
  let actionDetail = "";
  if (action === "throttle" || action === "quit") {
    const choices = new Set<string>();
    for (const row of s.live?.rows || []) {
      if (action === "throttle" ? row.adjustable : row.terminable) choices.add(row.owner);
    }
    if (r.actionTarget) choices.add(r.actionTarget);
    if (r.target) choices.add(r.target);
    const list = [...choices].sort((a, b) => a.localeCompare(b));
    const selected = r.actionTarget || (appTrigger ? r.target : "") || "";
    const label = action === "throttle" ? "対象のアプリ・プロジェクト" : "終了するアプリ";
    actionDetail = settingLine(
      label,
      "",
      `<select id="rule-action-target" aria-label="${esc(label)}">${optionList(
        ["", ...list],
        selected,
        (n) => String(n) || "アプリを選択",
      )}</select>`,
    );
  } else if (action === "trash") {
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
        `<select id="rule-action-owner" aria-label="アプリ・プロジェクト">${optionList(
          ["", ...actionOwners],
          r.actionOwner || "",
          (n) => String(n) || "すべて",
        )}</select>`,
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
        "最後の参照と更新がこの期間以上前の項目だけを移動します。",
        `<select id="rule-action-age" aria-label="未使用期間">${optionList(
          [0, 7, 14, 30, 60, 90],
          r.actionMinAgeDays ?? 7,
          (n) => (Number(n) === 0 ? "指定なし（すべて）" : `${n}日以上`),
        )}</select>`,
      );
  }
  const actionPolicies: Record<RuleAction, string> = {
    notify: "履歴に記録し通知します（設定で通知が有効な場合）。",
    throttle: "背面にある対象プロセスの優先度を最大10分間下げます。前面に戻ると自動解除します。",
    quit: "背面にあるアプリに通常終了を依頼します。前面で使用中は終了しません。",
    trash:
      "キャッシュ・ビルド出力など再生成できる安全な項目だけをゴミ箱へ移動します。履歴から復元できます。",
  };
  const footer =
    (exists ? button("delete-rule", "削除", "Trash2", r.id, "quiet") : "") +
    button("close", "キャンセル") +
    button("save-rule", exists ? "保存" : "ルールを追加", "Check", undefined, "primary");
  return {
    title: exists ? "予防ルールを編集" : "予防ルールを作成",
    body: `<div id="rule-form">
  <section class="rule-section">
    <h3 class="rule-section-title">トリガー（きっかけ）</h3>
    ${trigger}${ownerLine}${targetLine}${thresholdLine}${duration}${windowLine}${scheduleLines}
    ${current ? `<div class="form-stat">${chip(current, "blue")}</div>` : ""}
  </section>
  <section class="rule-section">
    <h3 class="rule-section-title">アクション（実行すること）</h3>
    ${actionLine}${actionDetail}
    ${note(actionPolicies[action])}
  </section>
  <p class="footnote">Strata の起動中に監視します。${kindTrigger ? "容量の再計測は " + s.settings.interval + " 分ごとです。" : ""}</p>
</div>`,
    foot: footer,
  };
}
export function readRule(r: Rule) {
  const threshold = document.getElementById("rule-threshold") as HTMLInputElement | null;
  const seconds = document.getElementById("rule-seconds") as HTMLSelectElement | null;
  const target = document.getElementById("rule-target") as HTMLSelectElement | null;
  const storageOwner = document.getElementById("rule-storage-owner") as HTMLSelectElement | null;
  const windowEl = document.getElementById("rule-window") as HTMLSelectElement | null;
  const scheduleKindEl = document.getElementById("rule-schedule-kind") as HTMLSelectElement | null;
  const time = document.getElementById("rule-time") as HTMLInputElement | null;
  const interval = document.getElementById("rule-interval") as HTMLSelectElement | null;
  const actionEl = document.getElementById("rule-action") as HTMLSelectElement | null;
  const actionTarget = document.getElementById("rule-action-target") as HTMLSelectElement | null;
  const actionOwner = document.getElementById("rule-action-owner") as HTMLSelectElement | null;
  const actionAge = document.getElementById("rule-action-age") as HTMLSelectElement | null;
  if (threshold && !threshold.reportValidity()) return undefined;
  const trigger = r.trigger;
  const kindTrigger = trigger === "storage" || trigger === "storageDelta";
  const appTrigger = trigger === "cpu" || trigger === "memoryDelta";
  const next: Rule = {
    ...r,
    threshold: threshold ? threshold.valueAsNumber : r.threshold,
    seconds: seconds ? Number(seconds.value) : r.seconds,
    target: target ? target.value : kindTrigger || appTrigger ? r.target : "",
    storageOwner: kindTrigger
      ? storageOwner
        ? storageOwner.value || undefined
        : r.storageOwner
      : undefined,
    windowMinutes:
      trigger === "memoryDelta" || trigger === "freeDelta"
        ? windowEl
          ? Number(windowEl.value)
          : r.windowMinutes
        : undefined,
  };
  if (trigger === "schedule") {
    const scheduleKind: ScheduleKind =
      (scheduleKindEl?.value as ScheduleKind | undefined) ?? r.scheduleKind ?? "daily";
    next.scheduleKind = scheduleKind;
    if (time?.value) {
      const [hour, minute] = time.value.split(":").map(Number);
      if (Number.isFinite(hour) && Number.isFinite(minute)) {
        next.scheduleHour = hour;
        next.scheduleMinute = minute;
      }
    } else {
      next.scheduleHour = r.scheduleHour ?? 3;
      next.scheduleMinute = r.scheduleMinute ?? 0;
    }
    next.intervalMinutes = interval ? Number(interval.value) : r.intervalMinutes ?? 60;
  } else {
    next.scheduleKind = undefined;
    next.scheduleHour = undefined;
    next.scheduleMinute = undefined;
    next.intervalMinutes = undefined;
  }
  const action: RuleAction = (actionEl?.value as RuleAction | undefined) ?? r.action ?? "notify";
  next.action = action;
  next.actionTarget = undefined;
  next.actionOwner = undefined;
  next.actionOwnerID = undefined;
  next.actionMinAgeDays = undefined;
  if (action === "throttle" || action === "quit") {
    const fallback = appTrigger ? r.target : "";
    const value = actionTarget ? actionTarget.value : r.actionTarget ?? "";
    if (!r.actionTarget && value === fallback) {
      next.actionTarget = undefined;
      next.actionOwnerID = undefined;
    } else {
      next.actionTarget = value || undefined;
      next.actionOwnerID = value && value === r.actionTarget ? r.actionOwnerID : undefined;
    }
  } else if (action === "trash") {
    const value = actionTarget ? actionTarget.value : r.actionTarget ?? "";
    const owner = actionOwner ? actionOwner.value : r.actionOwner ?? "";
    next.actionTarget = value || undefined;
    next.actionOwner = owner || undefined;
    next.actionMinAgeDays = actionAge ? Number(actionAge.value) : r.actionMinAgeDays ?? 7;
    next.actionOwnerID =
      value === (r.actionTarget ?? "") && owner === (r.actionOwner ?? "")
        ? r.actionOwnerID
        : undefined;
  }
  if (next.target !== r.target || next.storageOwner !== r.storageOwner) next.ownerID = undefined;
  if (!appTrigger) next.ownerID = undefined;
  return next;
}
