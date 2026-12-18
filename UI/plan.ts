import type { Advice, Metric, ProcessRow, Snapshot } from "./schema";
import {
  attrs,
  badge,
  button,
  chip,
  empty,
  esc,
  icon,
  metricIcon,
  metricLabel,
  ownerIcon,
} from "./visual";
import { count, format, percent, size, total } from "./model";
import { labelOwner, t, type MessageKey } from "./i18n";

export const planMetrics: Metric[] = ["storage", "memory", "cpu"];

const signalLabels: Record<string, MessageKey> = {
  growth: "signal.growth",
  surge: "signal.surge",
  "stale-hoard": "signal.staleHoard",
  "package-store": "signal.packageStore",
  simulators: "signal.simulators",
  churn: "signal.churn",
  orphan: "signal.orphan",
  "unused-app": "signal.unusedApp",
  "memory-leak": "signal.memoryLeak",
  "pressure-spike": "signal.pressureSpike",
  "idle-memory": "signal.idleMemory",
  "background-cpu": "signal.backgroundCpu",
  offload: "signal.offload",
  "cloud-offload": "signal.cloudOffload",
  "shared-store": "signal.sharedStore",
  playbook: "signal.playbook",
};

export function trashableItems(a: Advice, s: Snapshot) {
  return (s.scan?.items ?? []).filter((item) => a.itemIDs.includes(item.id));
}

export function offloadableItems(a: Advice, s: Snapshot) {
  if (a.type !== "inspect") return [];
  const items = trashableItems(a, s);
  return items.length > 0 &&
    (a.signal === "offload" ||
      a.signal === "cloud-offload" ||
      items.some((i) => !i.cleanup))
    ? items
    : [];
}

export function adviceProcessRow(
  a: Advice,
  s: Snapshot,
  lower: boolean,
): ProcessRow | undefined {
  if ((a.type !== "memory" && a.type !== "cpu") || !a.owner) return undefined;
  const rows = (s.live?.rows ?? []).filter(
    (row) =>
      row.owner === a.owner && (lower ? row.adjustable && !row.limited : row.terminable),
  );
  return rows.sort((left, right) =>
    lower ? (right.cpu ?? 0) - (left.cpu ?? 0) : right.memory - left.memory,
  )[0];
}

function adviceButtons(a: Advice, s: Snapshot) {
  const type = a.type;
  const inspectable =
    type === "free" ||
    type === "memory" ||
    type === "cpu" ||
    ((type === "storage" || type === "inspect") && (a.itemIDs.length > 0 || !!a.kind));
  const inspect = inspectable
    ? button(
        "advice",
        type === "free"
          ? t("plan.adviceTrace")
          : type === "memory" || type === "cpu"
            ? t("plan.adviceProcess")
            : t("plan.adviceInspect"),
        "ArrowUpRight",
        a.id,
        "",
      )
    : "";
  const trash =
    (type === "storage" || type === "inspect") && trashableItems(a, s).length > 0
      ? button("advice-trash", t("plan.trash"), "Trash2", a.id, "soft red")
      : "";
  const offload =
    offloadableItems(a, s).length > 0
      ? button("advice-offload", t("plan.offload"), "HardDrive", a.id, "soft violet")
      : "";
  const lower =
    type === "cpu" && adviceProcessRow(a, s, true)
      ? button("advice-lower", t("plan.lower"), "Gauge", a.id, "soft orange")
      : "";
  const quit =
    (type === "memory" || type === "cpu") && adviceProcessRow(a, s, false)
      ? button("advice-quit", t("plan.quit"), "Power", a.id, "soft red")
      : "";
  return [inspect, trash, offload, lower, quit].filter(Boolean).join("");
}

function playbookMeta(a: Advice) {
  if (!a.tradeoff && !a.sourceLabel) return "";
  const safeUrl = a.sourceUrl && /^https:\/\//.test(a.sourceUrl) ? a.sourceUrl : "";
  const source = a.sourceLabel
    ? safeUrl
      ? `<a class="rec-source" href="${esc(safeUrl)}" target="_blank" rel="noopener noreferrer">${esc(a.sourceLabel)}${icon("ExternalLink", 12)}</a>`
      : `<span class="rec-source">${esc(a.sourceLabel)}</span>`
    : "";
  return `<div class="rec-meta">${a.tradeoff ? `<span class="rec-tradeoff">${esc(a.tradeoff)}</span>` : ""}${source}</div>`;
}

function suggestion(a: Advice, s: Snapshot) {
  const type = a.type;
  const label = a.signal && signalLabels[a.signal] ? t(signalLabels[a.signal]) : "";
  const kind = type === "storage" || type === "inspect" ? a.kind : "";
  const emblem =
    type === "free"
      ? icon("HardDrive", 23)
      : kind
        ? badge(kind, 0, 21)
        : ownerIcon(a.owner || "", s.icons, false, 34);
  const value = a.bytes ? size(a.bytes) : "";
  const meta = playbookMeta(a);
  const actions = adviceButtons(a, s);
  const simList =
    a.signal === "simulators" && s.simulators?.length
      ? `<div class="sim-list">${[...s.simulators]
          .sort((left, right) => right.bytes - left.bytes || left.name.localeCompare(right.name))
          .map((dev) => {
            const flags =
              (dev.state === "Booted" ? chip(t("plan.simBooted"), "blue") : "") +
              (!dev.available ? chip(t("plan.simUnavailable"), "red") : "");
            return `<div class="sim-row">
            <div class="sim-info"><b>${esc(dev.name)}</b><small>${esc(dev.runtime)}</small>${flags}</div>
            <span class="sim-size">${size(dev.bytes)}</span>
            <div class="sim-actions">${button("sim-erase", t("plan.simErase"), "RotateCcw", dev.udid, "quiet")}${button("sim-delete", t("plan.simDelete"), "Trash2", dev.udid, "quiet")}</div>
          </div>`;
          })
          .join("")}</div>`
      : "";
  const labels =
    label || value
      ? `<div class="rec-labels">${label ? chip(label, type === "storage" ? "blue" : type === "inspect" ? "" : type === "memory" ? "green" : type === "free" ? "orange" : "violet") : ""}${value ? `<b>${value}</b>` : ""}</div>`
      : "";
  return `<article class="recommendation" data-advice-type="${type}">
    <div class="rec-icon">${emblem}</div><div class="rec-body">
      ${labels}
      <h3>${esc(a.title)}</h3><p>${[a.reason, a.next].filter(Boolean).map(esc).join(" ")}</p>
      ${simList}${meta}
      <div class="rec-buttons">${actions}
      ${button("advice-consult", t("plan.consult"), "Sparkles", a.id, "soft")}
      ${button("advice-rule", a.suggestedRule?.label || t("plan.createRule"), "ShieldCheck", a.id, "soft green")}</div>
    </div></article>`;
}

type LiveMetric = Exclude<Metric, "storage">;

function storageTotal(items: Advice[]) {
  const concrete = items.filter((a) => !a.strategic);
  const source = concrete.length ? concrete : items;
  const bytes = total(source, (a) => a.bytes ?? 0);
  const uniqueItems = new Set(source.flatMap((a) => a.itemIDs));
  return { bytes, count: uniqueItems.size || items.length };
}

function memorySavings(s: Snapshot, items: Advice[]) {
  const byOwner = new Map<string, number>();
  let unowned = 0;
  for (const a of items) {
    const liveBytes = a.owner
      ? total(
          (s.live?.rows ?? []).filter((row) => row.owner === a.owner),
          (row) => row.memory,
        )
      : 0;
    const value = a.bytes ?? liveBytes;
    if (a.owner) {
      byOwner.set(a.owner, Math.max(byOwner.get(a.owner) ?? 0, value));
    } else {
      unowned += value;
    }
  }
  const bytes = total([...byOwner.values()], (v) => v) + unowned;
  return { bytes, owners: byOwner.size || items.length };
}

function cpuSavings(s: Snapshot, items: Advice[]) {
  const byOwner = new Map<string, number>();
  for (const a of items) {
    if (!a.owner) continue;
    const liveCpu = total(
      (s.live?.rows ?? []).filter((row) => row.owner === a.owner),
      (row) => row.cpu ?? 0,
    );
    byOwner.set(a.owner, Math.max(byOwner.get(a.owner) ?? 0, liveCpu));
  }
  const value = Math.min(
    100,
    total([...byOwner.values()], (v) => v),
  );
  return { value, owners: byOwner.size || items.length };
}

function summary(s: Snapshot, metric: Metric, items: Advice[]) {
  const live = s.live;
  switch (metric) {
    case "storage": {
      if (!s.scan) return ["—", t("plan.noScan")];
      if (!items.length) return ["0 B", t("plan.noTargets")];
      const { bytes } = storageTotal(items);
      return [bytes > 0 ? "−" + size(bytes) : "0 B", bytes > 0 ? t("plan.expectedSaving") : t("plan.reviewTargets")];
    }
    case "memory": {
      if (!live) return ["—", t("plan.measuring")];
      if (!items.length) return ["0 B", t("plan.noTargets")];
      const { bytes } = memorySavings(s, items);
      return [bytes > 0 ? "−" + size(bytes) : "0 B", bytes > 0 ? t("plan.expectedSaving") : t("plan.reviewTargets")];
    }
    case "cpu": {
      if (live?.cpu == null) return ["—", t("plan.measuring")];
      if (!items.length) return ["0%", t("plan.noTargets")];
      const { value } = cpuSavings(s, items);
      return [value > 0 ? "−" + percent(value) : "0%", value > 0 ? t("plan.expectedSaving") : t("plan.reviewTargets")];
    }
  }
}

function readings(s: Snapshot, metric: Metric, items: Advice[]) {
  const [amount, caption] = summary(s, metric, items);
  const [whole, unit] = amount.replace("%", " %").split(" ");
  return `<strong>${esc(whole)}${unit ? `<small>${esc(unit)}</small>` : ""}</strong>
    <span class="plan-caption">${esc(caption)}</span>`;
}

function tabs(s: Snapshot, selected: Metric, groups: Record<Metric, Advice[]>) {
  return `<div class="plan-tabs" role="tablist" aria-label="${esc(t("plan.targetsAria"))}">
    ${planMetrics
      .map(
        (m) => `<button class="plan-tab ${m}" id="plan-tab-${m}" role="tab"
       aria-controls="plan-content" aria-selected="${selected === m}" tabindex="${selected === m ? 0 : -1}" ${attrs("plan-tab", m)}>
      <span class="plan-tab-title">${icon(metricIcon[m], 18, 2)}${esc(metricLabel[m])}
        <span class="plan-total">${esc(t("plan.suggestionsCount", { n: count(groups[m].length) }))}</span>
      </span>
      <span class="plan-reading">${readings(s, m, groups[m])}</span>
    </button>`,
      )
      .join("")}
  </div>`;
}

function storagePlan(s: Snapshot, grouped: Advice[]) {
  return `<section class="panel plan-panel">
    <div class="panel-title"><h2>${esc(t("plan.storagePlan"))}</h2></div>
    ${
      grouped.length
        ? grouped.map((a) => suggestion(a, s)).join("")
        : s.scan
          ? empty("CircleCheck", t("plan.noSuggestionsNow"), "")
          : empty("HardDrive", t("plan.scanForSuggestions"))
    }
  </section>
  ${s.settings.ignore.length ? `<section class="panel"><div class="panel-title"><h2>${esc(t("plan.ignoredTitle"))}</h2>${button("ignored", t("plan.manageIgnored", { n: count(s.settings.ignore.length) }), "List")}</div></section>` : ""}`;
}

type OwnerUsage = { name: string; id?: string; value: number; processes: number; project: boolean };
export function planRanking(rows: ProcessRow[], metric: LiveMetric) {
  const totals = new Map<string, OwnerUsage>();
  for (const row of rows) {
    const value = row[metric];
    if (value == null || !Number.isFinite(value)) continue;
    const id = row.classification?.id;
    const key = id ?? "name:" + row.owner;
    const group = totals.get(key) ?? {
      name: row.owner,
      id,
      value: 0,
      processes: 0,
      project: row.classification?.entity === "project",
    };
    group.value += value;
    group.processes++;
    totals.set(key, group);
  }
  return [...totals.values()]
    .filter((g) => g.value > 0)
    .sort((a, b) => b.value - a.value || a.name.localeCompare(b.name))
    .slice(0, 5);
}

function usageRows(s: Snapshot, metric: LiveMetric) {
  const rows = planRanking(s.live?.rows ?? [], metric);
  if (!rows.length) {
    return empty(
      metricIcon[metric],
      !s.live || (metric === "cpu" && s.live.cpu == null)
        ? t("plan.measuringNow")
        : t("plan.noUsageProcesses"),
    );
  }
  return rows
    .map(
      (g) => `<button class="plan-owner" ${attrs("plan-owner", g.name)}
    ${g.id ? `data-origin="${esc(g.id)}"` : ""}>
    ${ownerIcon(g.name, s.icons, g.project, 25)}
    <span class="truncate">${esc(labelOwner(g.name))}</span><small>${esc(t("plan.processes", { n: count(g.processes) }))}</small>
    <span class="plan-track" aria-hidden="true"><i style="width:${(100 * g.value) / rows[0].value}%"></i></span>
    <b>${esc(format(g.value, metric))}</b>${icon("ChevronRight", 15)}
  </button>`,
    )
    .join("");
}

function livePlan(s: Snapshot, metric: LiveMetric, items: Advice[]) {
  const memory = metric === "memory";
  const high = s.evidence.critical + s.evidence.warning;
  const measured = high + s.evidence.normal;
  const action = memory
    ? `<button class="link" ${attrs("evidence")}>${esc(measured ? t("plan.warn24", { high: count(high), total: count(measured), percent: percent((high / measured) * 100) }) : t("plan.record24"))} ${icon("ChevronRight", 14)}</button>`
    : `<button class="link" ${attrs("metric", "cpu")}>${esc(t("plan.cpuTrend"))} ${icon("ArrowUpRight", 15)}</button>`;
  const ready = memory ? s.live?.pressure && s.live.pressure !== "unknown" : s.live?.cpu != null;
  const watch = button(
    "new-trigger",
    memory ? t("plan.watchMemory") : t("plan.watchCpu"),
    "ShieldCheck",
    memory ? "pressure" : "cpu",
    "soft green",
  );
  const advice = items.length
    ? items.map((a) => suggestion(a, s)).join("")
    : empty(
        ready ? "CircleCheck" : metricIcon[metric],
        ready ? t("plan.noSuggestionsNow") : t("plan.waitingData"),
        "",
        watch,
      );
  return `<section class="panel plan-panel">
      <div class="panel-title"><h2>${esc(t(memory ? "plan.memoryPlan" : "plan.cpuPlan"))}</h2>${action}</div>
      ${advice}
    </section>
    <section class="panel plan-usage">
      <div class="panel-title"><h2>${esc(t(memory ? "plan.topMemory" : "plan.topCpu"))}</h2>
        <button class="link" ${attrs("plan-all")}>${esc(t("plan.allProcesses"))} ${icon("ArrowUpRight", 15)}</button></div>
      <div class="plan-rows">${usageRows(s, metric)}</div>
    </section>`;
}

export function planPage(s: Snapshot, selected: Metric) {
  const groups = s.plans;
  return (
    tabs(s, selected, groups) +
    `<div id="plan-content" class="${selected}" role="tabpanel" aria-labelledby="plan-tab-${selected}">
      ${selected === "storage" ? storagePlan(s, groups.storage) : livePlan(s, selected, groups[selected])}
    </div>`
  );
}

// Keep the tab controls and the user's current click target stable as samples arrive.
export function updatePlanReadings(board: HTMLElement, s: Snapshot, selected: Metric) {
  for (const metric of ["memory", "cpu"] as const) {
    const node = board.querySelector("#plan-tab-" + metric + " .plan-reading");
    if (node) node.innerHTML = readings(s, metric, s.plans[metric]);
  }
  const rows = board.querySelector(".plan-rows");
  if (selected !== "storage" && rows && !rows.matches(":hover,:focus-within"))
    rows.innerHTML = usageRows(s, selected);
}
