import type { Rule, RuleAction, Snapshot, Page, Settings, DataItem, Trigger } from "./schema";
import { attrs, button, chip, empty, esc, glyphButton, icon, pressureLabel } from "./visual";
import type { Icon } from "./visual";
import { fmtDate, now, relative, shorten, size } from "./model";
import { labelKind, labelOwner, t, type MessageKey } from "./i18n";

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
  return `<select data-setting="age" aria-label="${esc(t("pages.ageAria"))}">${optionList([7, 14, 30, 60, 90, 180], settings.age, (n) => t("pages.daysPlus", { n }))}</select>`;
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
function subjectLabel(owner?: string, target?: string) {
  const parts = [owner ? labelOwner(owner) : "", target ? labelKind(target) : ""].filter(Boolean);
  return parts.length === 2
    ? t("rule.ofJoin", { a: parts[0], b: parts[1] })
    : parts[0] || t("rule.scanTotal");
}
function triggerSummary(r: Rule) {
  const window = r.windowMinutes ?? (r.trigger === "memoryDelta" ? 15 : 60);
  switch (r.trigger) {
    case "storage":
      return t("rule.trigStorage", { subject: subjectLabel(r.storageOwner, r.target), threshold: r.threshold });
    case "free":
      return t("rule.trigFree", { threshold: r.threshold });
    case "memoryFree":
      return t("rule.trigMemoryFree", { threshold: r.threshold, seconds: r.seconds });
    case "pressure":
      return t("rule.trigPressure", { seconds: r.seconds });
    case "cpu":
      return t("rule.trigCpu", {
        target: r.target ? labelOwner(r.target) : t("rule.wholeMac"),
        threshold: r.threshold,
        seconds: r.seconds,
      });
    case "memoryDelta":
      return r.target
        ? t("rule.trigMemoryDeltaTarget", {
            window,
            target: labelOwner(r.target),
            threshold: r.threshold,
          })
        : t("rule.trigMemoryDelta", { window, threshold: r.threshold });
    case "freeDelta":
      return t("rule.trigFreeDelta", { window, threshold: r.threshold });
    case "storageDelta":
      return t("rule.trigStorageDelta", {
        subject: subjectLabel(r.storageOwner, r.target),
        threshold: r.threshold,
      });
    case "schedule":
      if (r.scheduleKind === "interval") return t("rule.trigInterval", { n: r.intervalMinutes ?? 60 });
      return t("rule.trigDaily", {
        time:
          String(r.scheduleHour ?? 0).padStart(2, "0") +
          ":" +
          String(r.scheduleMinute ?? 0).padStart(2, "0"),
      });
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
      return target
        ? t("rule.actThrottleTarget", { target: labelOwner(target) })
        : t("rule.actThrottle");
    }
    case "quit": {
      const target = processTarget(r);
      return target ? t("rule.actQuitTarget", { target: labelOwner(target) }) : t("rule.actQuit");
    }
    case "trash": {
      const subject =
        r.actionOwner && r.actionTarget
          ? t("rule.ofJoin", { a: labelOwner(r.actionOwner), b: labelKind(r.actionTarget) })
          : r.actionOwner
            ? labelOwner(r.actionOwner)
            : r.actionTarget
              ? labelKind(r.actionTarget)
              : t("rule.defaultSubject");
      return t("rule.actTrash", { subject });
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
      return t("rule.actDelete", { subject });
    }
    case "command": {
      const line = (r.actionCommand || "")
        .split(/\r?\n/)
        .map((text) => text.trim())
        .find((text) => text && !text.startsWith("#!"));
      if (!line) return t("rule.actCommand");
      return line.length > 48 ? line.slice(0, 48) + "…" : line;
    }
    default:
      return t("rule.actNotify");
  }
}
export function describeRule(r: Rule) {
  return `${triggerSummary(r)} → ${actionSummary(r)}`;
}
const templateDefs: [Trigger, RuleAction, MessageKey][] = [
  ["schedule", "trash", "rule.tplCleanup"],
  ["memoryFree", "quit", "rule.tplMemoryQuit"],
  ["memoryDelta", "notify", "rule.tplMemoryDelta"],
  ["freeDelta", "trash", "rule.tplFreeDelta"],
  ["storage", "trash", "rule.tplStorage"],
  ["cpu", "throttle", "rule.tplCpu"],
];
function rulePage(s: Snapshot) {
  const templates = templateDefs
    .map(
      ([type, action, name]) =>
        `<button class="rule-template" ${attrs("new-trigger", type)} data-rule-action="${action}">
    <span class="symbol ${type}">${icon(triggerIcons[type], 20)}</span><span><b>${esc(t(name))}</b></span>${icon("Plus", 16)}
  </button>`,
    )
    .join("");
  const active = s.rules
    .map(
      (rule) => `<div class="rule-row">
    <span class="symbol ${rule.trigger}">${icon(triggerIcons[rule.trigger], 20)}</span>
    <button ${attrs("edit-rule", rule.id)}><strong>${esc(describeRule(rule))}</strong>
    <small>${rule.last ? t("rules.lastRun", { date: fmtDate(rule.last) }) : t("rules.never")}</small></button>
    ${glyphButton("edit-rule", t("rules.edit"), "Settings2", rule.id)}${toggle("toggle-rule", rule.enabled, t("rules.enableAria"), rule.id)}
  </div>`,
    )
    .join("");
  return `<section class="panel"><div class="panel-title"><h2>${t("rules.mine")}</h2></div>
  ${active || empty("ShieldCheck", t("rules.emptyTitle"), t("rules.emptyDetail"))}
  <div class="subnote">${icon("Info", 14)}${t("rules.note")}</div></section>
  <div class="group-title"><h2>${t("rules.templates")}</h2></div><div class="rule-templates">${templates}</div>
  <section class="panel">${monitorSettings(s.settings)}</section>`;
}
function monitorSettings(v: Settings) {
  return (
    settingLine(
      t("rules.notifyTitle"),
      t("rules.notifyDesc"),
      toggle("setting", v.notify, t("rules.notifyTitle"), "notify"),
    ) +
    settingLine(
      t("rules.intervalTitle"),
      t("rules.intervalDesc"),
      `<select data-setting="interval" aria-label="${esc(t("rules.intervalAria"))}">${optionList([30, 60, 180, 360, 720, 1440], v.interval, (n) => (Number(n) >= 60 ? t("unit.hours", { n: Number(n) / 60 }) : t("unit.minutes", { n })))}</select>`,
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
        labelOwner(i.owner) + " · " + i.name,
        t("history.pidRemaining", {
          pid: i.pid,
          minutes: Math.max(0, Math.ceil((i.until - now()) / 60)),
        }),
        button("reset", t("history.restorePriority"), "RotateCcw", i.pid + "-" + i.start),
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
    ${e.purged ? chip(t("history.purgedChip")) : e.record && !e.restored ? button("restore", t("history.restore"), "Undo2", e.id, "soft") + button("purge", t("history.purge"), "Trash2", e.id, "quiet red") : e.restored ? chip(t("history.restoredChip"), "green") : ""}</div>
  </article>`,
    )
    .join("");
  return `${limits ? `<section class="panel"><div class="panel-title"><h2>${t("history.adjusting")}</h2></div>${limits}</section>` : ""}
  <section class="panel"><div class="panel-title"><h2>${t("history.eventsTitle")}</h2>${chip(t("history.eventsCount", { n: s.events.length }))}</div>
    ${events || empty("History", t("history.emptyTitle"), t("history.emptyDetail"))}</section>`;
}
function languageLabel(value: string) {
  switch (value) {
    case "en":
      return t("settings.languageEn");
    case "zh":
      return t("settings.languageZh");
    case "ja":
      return t("settings.languageJa");
    default:
      return t("settings.languageAuto");
  }
}
function settingsPage(s: Snapshot) {
  const a = s.settings;
  const selected = a.automaticSelection ?? s.scan?.automaticFolders ?? [];
  const known = [...new Set([...(s.scan?.discoveredFolders ?? []), ...selected])].sort();
  const roots = known
    .map((path) =>
      settingLine(
        shorten(path, s.home),
        s.scan?.unavailable.includes(path) ? t("settings.unreadable") : "",
        toggle(
          "automatic-folder",
          selected.includes(path),
          t("settings.scanPath", { path: shorten(path, s.home) }),
          path,
        ),
      ),
    )
    .join("");
  const linked = (s.scan?.linkedFolders ?? [])
    .map(
      (group) =>
        `<div class="linked-list">${settingLine(
          group.folder,
          t("settings.linkedMissing"),
          button("linked-folders", t("settings.addCount", { n: group.targets.length }), "Plus", group.id),
        )}
      <details><summary>${t("settings.showLinks")}</summary><ul class="path-list selectable">${group.targets.map((path) => `<li>${esc(path)}</li>`).join("")}</ul></details></div>`,
    )
    .join("");
  const fields = a.folders
    .map((path) =>
      settingLine(
        shorten(path, s.home),
        s.scan?.unavailable.includes(path) ? t("settings.checkPath") : "",
        button("remove-folder", t("settings.removeFolder"), "Minus", path, "quiet"),
      ),
    )
    .join("");
  const storages = a.externalStorages ?? [];
  const storageRows = storages.length
    ? storages
        .map((st) =>
          settingLine(
            st.name,
            (st.kind === "cloud" ? t("storage.cloud") : t("storage.ssd")) + "　·　" + shorten(st.path, s.home),
            `<div class="inline-buttons"><label class="storage-symlink"><input type="checkbox" data-action="toggle-external-storage-symlink" data-value="${esc(st.id)}" ${st.symlink ? "checked" : ""}>${t("settings.keepSymlink")}</label>${button("remove-external-storage", t("settings.removeStorage"), "Minus", st.id, "quiet")}</div>`,
          ),
        )
        .join("")
    : settingLine(t("settings.noStorage"), t("settings.noStorageDesc"), "");
  const update = s.update ?? { status: "idle" as const, message: "" };
  const updateBusy = update.status === "checking" || update.status === "downloading";
  const updateButtons =
    (updateBusy
      ? `<button class="button" disabled>${icon("RefreshCw", 15)}${t("settings.checkUpdate")}</button>`
      : button("check-update", t("settings.checkUpdate"), "RefreshCw")) +
    (update.status === "available"
      ? button("install-update", t("settings.updateNow"), "Download", undefined, "primary")
      : "");
  return `<section class="panel"><div class="panel-title"><h2>${t("settings.scanScope")}</h2>${button("scope", t("settings.checkScope"), "List")}</div>
   ${roots}
   ${settingLine(t("settings.addFolderTitle"), "", button("add-folder", t("settings.addFolder"), "FolderPlus"))}
   ${fields}
   ${linked}
   ${settingLine(t("settings.ageTitle"), t("settings.ageDesc"), ageSelector(a))}
   ${a.ignore.length ? settingLine(t("settings.ignoredTitle"), t("settings.ignoredCount", { n: a.ignore.length }), button("ignored", t("settings.manageIgnored"), "List")) : ""}
 </section>
 <section class="panel"><div class="panel-title"><h2>${t("settings.externalTitle")}</h2>${button("external-storage-sheet", t("settings.addManage"), "FolderPlus")}</div>
   ${storageRows}
 </section>
 <section class="panel"><div class="panel-title"><h2>${t("settings.measureTitle")}</h2></div>
   ${settingLine(t("settings.menuTitle"), t("settings.menuDesc"), toggle("setting", a.menu, t("settings.menuToggle"), "menu"))}
   ${s.guardAvailable ? settingLine(t("settings.guardTitle"), t("settings.guardDesc"), toggle("setting", a.guardHistory, t("settings.guardToggle"), "guardHistory")) : ""}
   ${monitorSettings(a)}
   ${settingLine(t("settings.languageTitle"), t("settings.languageDesc"), `<select data-language aria-label="${esc(t("settings.languageAria"))}">${optionList(["auto", "en", "zh", "ja"], a.language ?? "auto", (n) => languageLabel(String(n)))}</select>`)}
 </section>
 <section class="panel"><div class="panel-title"><h2>${t("settings.updateTitle")}</h2>${update.status === "available" && update.version ? chip("v" + update.version, "green") : ""}</div>
   ${settingLine("Baleen v" + s.appVersion, update.message ?? "", `<div class="inline-buttons">${updateButtons}</div>`)}
   ${update.status === "available" && update.notes ? `<p class="footnote">${esc(update.notes).replaceAll("\n", "<br>")}</p>` : ""}
   ${settingLine(t("settings.checkAtLaunch"), "", toggle("setting", a.autoUpdate, t("settings.checkAtLaunchToggle"), "autoUpdate"))}
 </section>
 <section class="panel"><div class="panel-title"><h2>${t("settings.localDataTitle")}</h2></div>
   ${settingLine(t("settings.aiReport"), "", button("export", t("dash.export"), "Braces"))}
   <p class="footnote">${t("settings.localDataNote", { path: s.storePath })}</p>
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
    ? t("condition.dependencies")
    : item.cleanup === "build"
      ? t("condition.build")
      : item.cleanup === "derived"
        ? t("condition.derived")
        : item.cleanup === "cache"
          ? t("condition.cache")
          : t("condition.other");
}
export function statusText(s: Snapshot) {
  const live = s.live;
  return live
    ? t("status.live", { pressure: pressureLabel[live.pressure], relative: relative(live.at) })
    : t("status.measuring");
}
