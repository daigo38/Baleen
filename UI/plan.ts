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

export const planMetrics: Metric[] = ["storage", "memory", "cpu"];

const signalLabels: Record<string, string> = {
  growth: "増加を検知",
  surge: "急増を検知",
  "stale-hoard": "古いデータの蓄積",
  "package-store": "パッケージキャッシュ",
  simulators: "シミュレータ",
  churn: "繰り返し再生成",
  orphan: "孤立データ",
  "unused-app": "未使用アプリ",
  "memory-leak": "メモリの増加傾向",
  "pressure-spike": "圧迫直前の急増",
  "idle-memory": "メモリ保持",
  "background-cpu": "背景のCPU使用",
  offload: "外付け退避",
  "cloud-offload": "クラウド化",
  "shared-store": "共有ストア化",
  playbook: "軽量化レシピ",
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
          ? "推移を見る"
          : type === "memory" || type === "cpu"
            ? "プロセスを確認"
            : "対象を確認",
        "ArrowUpRight",
        a.id,
        "",
      )
    : "";
  const trash =
    (type === "storage" || type === "inspect") && trashableItems(a, s).length > 0
      ? button("advice-trash", "ゴミ箱へ移動", "Trash2", a.id, "soft red")
      : "";
  const offload =
    offloadableItems(a, s).length > 0
      ? button("advice-offload", "外部ストレージに退避", "HardDrive", a.id, "soft violet")
      : "";
  const lower =
    type === "cpu" && adviceProcessRow(a, s, true)
      ? button("advice-lower", "優先度を下げる", "Gauge", a.id, "soft orange")
      : "";
  const quit =
    (type === "memory" || type === "cpu") && adviceProcessRow(a, s, false)
      ? button("advice-quit", "通常終了", "Power", a.id, "soft red")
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
  const label = a.signal ? signalLabels[a.signal] || "" : "";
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
              (dev.state === "Booted" ? chip("起動中", "blue") : "") +
              (!dev.available ? chip("利用不可", "red") : "");
            return `<div class="sim-row">
            <div class="sim-info"><b>${esc(dev.name)}</b><small>${esc(dev.runtime)}</small>${flags}</div>
            <span class="sim-size">${size(dev.bytes)}</span>
            <div class="sim-actions">${button("sim-erase", "データを削除", "RotateCcw", dev.udid, "quiet")}${button("sim-delete", "デバイスを削除", "Trash2", dev.udid, "quiet")}</div>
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
      ${button("advice-consult", "AI に相談", "Sparkles", a.id, "soft")}
      ${button("advice-rule", a.suggestedRule?.label || "オートメーションを作成", "ShieldCheck", a.id, "soft green")}</div>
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
      if (!s.scan) return ["—", "未スキャン"];
      if (!items.length) return ["0 B", "削減対象なし"];
      const { bytes } = storageTotal(items);
      return [bytes > 0 ? "−" + size(bytes) : "0 B", bytes > 0 ? "削減見込み" : "見直し対象"];
    }
    case "memory": {
      if (!live) return ["—", "計測中"];
      if (!items.length) return ["0 B", "削減対象なし"];
      const { bytes } = memorySavings(s, items);
      return [bytes > 0 ? "−" + size(bytes) : "0 B", bytes > 0 ? "削減見込み" : "見直し対象"];
    }
    case "cpu": {
      if (live?.cpu == null) return ["—", "計測中"];
      if (!items.length) return ["0%", "削減対象なし"];
      const { value } = cpuSavings(s, items);
      return [value > 0 ? "−" + percent(value) : "0%", value > 0 ? "削減見込み" : "見直し対象"];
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
  return `<div class="plan-tabs" role="tablist" aria-label="最適化の対象">
    ${planMetrics
      .map(
        (m) => `<button class="plan-tab ${m}" id="plan-tab-${m}" role="tab"
       aria-controls="plan-content" aria-selected="${selected === m}" tabindex="${selected === m ? 0 : -1}" ${attrs("plan-tab", m)}>
      <span class="plan-tab-title">${icon(metricIcon[m], 18, 2)}${metricLabel[m]}
        <span class="plan-total">提案 ${count(groups[m].length)} 件</span>
      </span>
      <span class="plan-reading">${readings(s, m, groups[m])}</span>
    </button>`,
      )
      .join("")}
  </div>`;
}

function storagePlan(s: Snapshot, grouped: Advice[]) {
  return `<section class="panel plan-panel">
    <div class="panel-title"><h2>ストレージの最適化</h2></div>
    ${
      grouped.length
        ? grouped.map((a) => suggestion(a, s)).join("")
        : s.scan
          ? empty("CircleCheck", "現在、提案はありません", "")
          : empty("HardDrive", "スキャンが終わると提案が表示されます")
    }
  </section>
  ${s.settings.ignore.length ? `<section class="panel"><div class="panel-title"><h2>提案から除外した項目</h2>${button("ignored", count(s.settings.ignore.length) + " 件を管理", "List")}</div></section>` : ""}`;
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
        ? "計測中です"
        : "現在、使用量を確認できるプロセスはありません",
    );
  }
  return rows
    .map(
      (g) => `<button class="plan-owner" ${attrs("plan-owner", g.name)}
    ${g.id ? `data-origin="${esc(g.id)}"` : ""}>
    ${ownerIcon(g.name, s.icons, g.project, 25)}
    <span class="truncate">${esc(g.name)}</span><small>${count(g.processes)} プロセス</small>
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
    ? `<button class="link" ${attrs("evidence")}>${measured ? `24時間の警告・危険　${count(high)} / ${count(measured)} 回（${esc(percent((high / measured) * 100))}）` : "24時間の計測記録"} ${icon("ChevronRight", 14)}</button>`
    : `<button class="link" ${attrs("metric", "cpu")}>使用率の推移を見る ${icon("ArrowUpRight", 15)}</button>`;
  const ready = memory ? s.live?.pressure && s.live.pressure !== "unknown" : s.live?.cpu != null;
  const watch = button(
    "new-trigger",
    memory ? "メモリの圧迫を監視" : "CPU の高負荷を監視",
    "ShieldCheck",
    memory ? "pressure" : "cpu",
    "soft green",
  );
  const advice = items.length
    ? items.map((a) => suggestion(a, s)).join("")
    : empty(
        ready ? "CircleCheck" : metricIcon[metric],
        ready ? "現在、提案はありません" : "計測データを待っています",
        "",
        watch,
      );
  return `<section class="panel plan-panel">
      <div class="panel-title"><h2>${memory ? "メモリの最適化" : "CPU の最適化"}</h2>${action}</div>
      ${advice}
    </section>
    <section class="panel plan-usage">
      <div class="panel-title"><h2>${memory ? "メモリ使用量の上位" : "CPU 使用率の上位"}</h2>
        <button class="link" ${attrs("plan-all")}>プロセス一覧 ${icon("ArrowUpRight", 15)}</button></div>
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
