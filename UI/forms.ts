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
import { labelDimensionValue, labelKind, labelOwner, t, type MessageKey } from "./i18n";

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
    title: t("pins.title"),
    body: !options.length
      ? t("pins.empty")
      : `<div class="pins-edit">${options
          .map(
            ([k, n]) =>
              `<button ${attrs("pin-toggle", k)}>${badge(k)}<span>${esc(labelKind(k))}</span><small>${size(n)}</small>${icon(pins.includes(k) ? "Check" : "Plus", 16)}</button>`,
          )
          .join("")}</div>`,
    foot:
      (s.settings.pins ? button("auto-pins", t("pins.auto"), "RotateCcw") : "") +
      button("close", t("pins.done"), undefined, undefined, "primary"),
  };
}
export function ignoredSheet(s: Snapshot): Sheet {
  const items = new Map((s.scan?.items || []).map((i) => [i.id, i]));
  return {
    title: t("ignored.title"),
    body:
      s.settings.ignore
        .map((id) => {
          const item = items.get(id);
          return settingLine(
            item ? labelOwner(item.owner) + " · " + item.name : t("ignored.previous"),
            item ? size(item.bytes) : t("ignored.missing"),
            button("ignore", t("ignored.restore"), "RotateCcw", id, "quiet"),
          );
        })
        .join("") || note(t("ignored.none")),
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
        `<button ${attrs("axis-set", key)} data-axis="${position}" class="menu-option ${key === v[position] ? "on" : ""}"><span>${esc(dimensionNames[key])}</span>${key === v[position] ? icon("Check", 15) : key === other ? esc(t("axes.swap")) : ""}</button>`,
    )
    .join("");
}
export function filterMenu(v: ViewState, s: Snapshot) {
  const volume = s.scan?.volumes || [];
  return `${
    volume.length > 1
      ? `<div class="menu-title">${esc(t("filter.disk"))}</div>${menuEntry("device", t("common.all"), 0, !v.device)}
   ${volume.map((d) => menuEntry("device", d.name, d.device, v.device === d.device)).join("")}<hr>`
      : ""
  }
   <div class="menu-title">${esc(t("filter.ageTitle"))}</div>
   ${[0, 7, 14, 30, 60, 90, 180].map((n) => menuEntry("age", n ? t("filter.ageDays", { n }) : t("common.all"), n, n === v.age)).join("")}
   <hr>${menuEntry("eligible", t("filter.eligible"), "", v.cleanupOnly)}`;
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
    ? `<button type="button" class="combo-option" data-action="combo-pick" data-combo-target="${id}" data-value="" data-text="${esc(t("combo.all"))}">${esc(t("combo.all"))}</button>`
    : "";
  const options = choices
    .map((name) => {
      const display = labelDimensionValue(name);
      return `<button type="button" class="combo-option" data-action="combo-pick" data-combo-target="${id}" data-value="${esc(name)}" data-text="${esc(display)}">${esc(display)}</button>`;
    })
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
        ["free", t("form.conditionFree")],
        ["freeDelta", t("form.conditionFreeDelta")],
        ["storage", t("form.conditionStorage")],
        ["storageDelta", t("form.conditionStorageDelta")],
      ];
    return [
      ["storage", t("form.conditionStorage")],
      ["storageDelta", t("form.conditionStorageShort")],
    ];
  }
  if (category === "memory") {
    if (!target)
      return [
        ["pressure", t("form.conditionPressure")],
        ["memoryFree", t("form.conditionMemoryFree")],
        ["memoryDelta", t("form.conditionMemoryDelta")],
      ];
    return [["memoryDelta", t("form.conditionMemoryDelta")]];
  }
  if (category === "cpu") return [["cpu", t("form.conditionCpu")]];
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
          ? t("rule.ofJoin", { a: labelOwner(r.actionOwner), b: labelKind(r.actionTarget) })
          : r.actionOwner
            ? labelOwner(r.actionOwner)
            : r.actionTarget
              ? labelKind(r.actionTarget)
              : t("rule.defaultSubject");
      const days = r.actionMinAgeDays ?? 7;
      return `#!/bin/zsh\n${t("script.targetComment", { subject, days })}\n${t("script.exampleComment")}\necho "$STRATA_RULE_TITLE: $STRATA_MESSAGE"`;
    }
    case "delete": {
      const subject =
        r.actionOwner && r.actionTarget
          ? t("rule.ofJoin", { a: labelOwner(r.actionOwner), b: labelKind(r.actionTarget) })
          : r.actionOwner
            ? labelOwner(r.actionOwner)
            : r.actionTarget
              ? labelKind(r.actionTarget)
              : t("rule.defaultSubject");
      const days = r.actionMinAgeDays ?? 7;
      return `#!/bin/zsh\n${t("script.deleteComment", { subject, days })}\n${t("script.deleteWarn")}\necho "$STRATA_RULE_TITLE: $STRATA_MESSAGE"`;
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
  const trigger: Trigger = allowed.some(([key]) => key === r.trigger) ? r.trigger : fallback;
  const kindTrigger = trigger === "storage" || trigger === "storageDelta";
  const appTrigger = trigger === "cpu" || trigger === "memoryDelta";
  const timed = trigger === "memoryFree" || trigger === "pressure" || trigger === "cpu";
  const windowed = trigger === "memoryDelta" || trigger === "freeDelta";
  const cpu = trigger === "cpu";

  const categoryTabs: [RuleCategory, MessageKey][] = [
    ["schedule", "form.categorySchedule"],
    ["storage", "form.categoryStorage"],
    ["memory", "form.categoryMemory"],
    ["cpu", "form.categoryCpu"],
  ];
  const categoryLine = `<input type="hidden" id="rule-category" value="${category}"><div class="segment rule-tabs" role="tablist" aria-label="${esc(t("form.categoryAria"))}">${categoryTabs
    .map(
      ([key, labelKey]) =>
        `<button type="button" role="tab" aria-selected="${key === category}" class="${key === category ? "on" : ""}" ${attrs("rule-category", key)}>${esc(t(labelKey))}</button>`,
    )
    .join("")}</div>`;

  let targetLines = "";
  if (category === "schedule") {
    targetLines = settingLine(
      t("form.schedule"),
      "",
      `<select id="rule-schedule-kind" aria-label="${esc(t("form.scheduleKind"))}">${optionList(
        ["daily", "interval"],
        scheduleKind,
        (n) => (String(n) === "daily" ? t("form.daily") : t("form.interval")),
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
        t("form.appProject"),
        "",
        searchableCombo("rule-storage-owner", t("form.appProject"), r.storageOwner || "", owners, t("combo.all")),
      ) +
      settingLine(
        t("form.dataKind"),
        "",
        `<select id="rule-target" aria-label="${esc(t("form.target"))}">${optionList(
          ["", ...kinds],
          r.target || "",
          (n) => (String(n) ? labelKind(String(n)) : t("combo.all")),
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
      t("form.target"),
      "",
      searchableCombo("rule-target", t("form.target"), r.target || "", choices, t("combo.all")),
    );
  }
  const conditionLine =
    category === "schedule"
      ? ""
      : settingLine(
          t("form.condition"),
          "",
          `<select id="rule-condition" aria-label="${esc(t("form.condition"))}">${allowed
            .map(
              ([key, label]) =>
                `<option value="${key}" ${key === trigger ? "selected" : ""}>${esc(label)}</option>`,
            )
            .join("")}</select>`,
        );

  const thresholdTitle =
    trigger === "free" || trigger === "memoryFree"
      ? t("form.thresholdFree")
      : trigger === "cpu"
        ? t("form.thresholdCpu")
        : trigger === "memoryDelta" || trigger === "storageDelta"
          ? t("form.thresholdIncrease")
          : trigger === "freeDelta"
            ? t("form.thresholdDecrease")
            : t("form.thresholdStorage");
  const thresholdLine =
    trigger !== "pressure" && trigger !== "schedule"
      ? settingLine(
          thresholdTitle,
          "",
          `<div class="number"><input type="number" id="rule-threshold" min="0.1" max="${cpu ? 100 : 1000000}" step="0.1" required aria-label="${esc(t("form.thresholdAria"))}" value="${r.threshold}"><span>${cpu ? "%" : "GiB"}</span></div>`,
        )
      : "";
  const duration = timed
    ? settingLine(
        t("form.duration"),
        trigger === "pressure" ? t("form.pressureDurationDesc") : "",
        `<select id="rule-seconds" aria-label="${esc(t("form.durationAria"))}">${optionsFor(
          [30, 60, 120, 300, 600, 1800],
          r.seconds ?? 60,
          (n) => (Number(n) >= 60 ? t("unit.minutes", { n: Number(n) / 60 }) : t("unit.seconds", { n })),
        )}</select>`,
      )
    : "";
  const windowLine = windowed
    ? settingLine(
        t("form.window"),
        "",
        `<select id="rule-window" aria-label="${esc(t("form.windowAria"))}">${optionsFor(
          [5, 15, 30, 60, 360, 1440],
          r.windowMinutes ?? (trigger === "memoryDelta" ? 15 : 60),
          (n) => (Number(n) < 60 ? t("unit.minutes", { n }) : t("unit.hours", { n: Number(n) / 60 })),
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
            t("form.runAt"),
            "",
            `<div class="schedule-time"><select id="rule-schedule-hour" aria-label="${esc(t("form.runHourAria"))}">${optionList(
              Array.from({ length: 24 }, (_, i) => i),
              hour,
              (n) => t("form.hourOption", { n: String(n).padStart(2, "0") }),
            )}</select><select id="rule-schedule-minute" aria-label="${esc(t("form.runMinuteAria"))}">${optionList(
              Array.from({ length: 60 }, (_, i) => i),
              minute,
              (n) => t("form.minuteOption", { n: String(n).padStart(2, "0") }),
            )}</select></div>`,
          )
        : settingLine(
            t("form.runInterval"),
            "",
            `<select id="rule-interval" aria-label="${esc(t("form.runIntervalAria"))}">${optionsFor(
              [15, 30, 60, 180, 360, 720, 1440],
              r.intervalMinutes ?? 60,
              (n) => (Number(n) >= 60 ? t("unit.hours", { n: Number(n) / 60 }) : t("unit.minutes", { n })),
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
  if (kindTrigger) current = t("form.current", { value: size(actual) });
  else if (trigger === "free" || trigger === "freeDelta")
    current = live ? t("form.current", { value: size(live.free) }) : "";
  else if (trigger === "memoryFree")
    current = live ? t("form.current", { value: size(Math.max(0, live.physical - live.used)) }) : "";
  else if (trigger === "pressure")
    current = live ? t("form.current", { value: pressureLabel[live.pressure] }) : "";
  else if (trigger === "cpu")
    current = live?.cpu != null ? t("form.current", { value: live.cpu.toFixed(1) + "%" }) : "";
  else if (trigger === "memoryDelta") current = live ? t("form.current", { value: size(live.used) }) : "";

  const actionModeTabs = `<input type="hidden" id="rule-action-mode" value="${mode}"><div class="segment" role="tablist" aria-label="${esc(t("form.actionModeAria"))}">${(
    [
      ["gui", t("form.gui")],
      ["command", t("form.code")],
    ] as const
  )
    .map(
      ([key, label]) =>
        `<button type="button" role="tab" aria-selected="${key === mode}" class="${key === mode ? "on" : ""}" ${attrs("rule-action-mode", key)}>${esc(label)}</button>`,
    )
    .join("")}</div>`;

  const actionLabels: [RuleAction, string][] = [
    ["notify", t("form.actionNotify")],
    ["throttle", t("form.actionThrottle")],
    ["quit", t("form.actionQuit")],
    ["trash", t("form.actionTrash")],
    ["delete", t("form.actionDelete")],
  ];
  const guiAction: RuleAction = action === "command" ? "notify" : action;
  const actionLine = settingLine(
    t("form.action"),
    "",
    `<select id="rule-action" aria-label="${esc(t("form.action"))}">${actionLabels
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
    const label = guiAction === "throttle" ? t("form.actionTargetThrottle") : t("form.actionTargetQuit");
    actionDetail = settingLine(
      label,
      "",
      searchableCombo("rule-action-target", label, selected, list, t("form.searchApp")),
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
        t("form.appProject"),
        "",
        searchableCombo("rule-action-owner", t("form.appProject"), r.actionOwner || "", actionOwners, t("combo.all")),
      ) +
      settingLine(
        t("form.dataKind"),
        "",
        `<select id="rule-action-target" aria-label="${esc(t("form.dataKind"))}">${optionList(
          ["", ...actionKinds],
          r.actionTarget || "",
          (n) => (String(n) ? labelKind(String(n)) : t("combo.all")),
        )}</select>`,
      ) +
      settingLine(
        t("form.unusedPeriod"),
        "",
        `<select id="rule-action-age" aria-label="${esc(t("form.unusedAria"))}">${optionList(
          [0, 7, 14, 30, 60, 90],
          r.actionMinAgeDays ?? 7,
          (n) => (Number(n) === 0 ? t("form.unusedNone") : t("form.unusedDays", { n })),
        )}</select>`,
      );
  }
  const deleteWarning =
    guiAction === "delete" ? note(t("form.deleteWarning")) : "";

  const codeEditor = `<div class="code-editor-wrap">
    <textarea id="rule-action-command" class="code-editor" rows="7" spellcheck="false" aria-label="${esc(t("form.codeAria"))}">${esc(
      r.actionCommand ?? "",
    )}</textarea>
    <p class="code-hint">$STRATA_RULE_TITLE / $STRATA_MESSAGE / $STRATA_TARGET / $STRATA_OWNER</p>
  </div>`;
  const actionBody =
    mode === "command"
      ? codeEditor
      : `${actionLine}${actionDetail}${deleteWarning}`;

  const footer =
    (exists ? button("delete-rule", t("form.delete"), "Trash2", r.id, "quiet") : "") +
    button("close", t("common.cancel")) +
    button("save-rule", exists ? t("form.save") : t("form.addAutomation"), "Check", undefined, "primary");
  return {
    title: exists ? t("form.editAutomation") : t("form.createAutomation"),
    body: `<div id="rule-form">
  <section class="rule-section">
    <h3 class="rule-section-title">${esc(t("form.trigger"))}</h3>
    ${categoryLine}${targetLines}${conditionLine}${thresholdLine}${duration}${windowLine}${scheduleLines}
    ${current ? `<div class="form-stat">${chip(current, "blue")}</div>` : ""}
  </section>
  <section class="rule-section">
    <div class="rule-section-head">
      <h3 class="rule-section-title">${esc(t("form.action"))}</h3>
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
