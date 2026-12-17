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
  pressureLabel,
} from "./visual";
import { count, format, percent, size, total } from "./model";
import { ageSelector } from "./pages";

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

function liveRow(a: Advice, s: Snapshot, predicate: (row: ProcessRow) => boolean) {
  if (a.type !== "memory" && a.type !== "cpu") return undefined;
  const rows = (s.live?.rows ?? []).filter(
    (row) => row.owner === a.owner && predicate(row),
  );
  if (!rows.length) return undefined;
  return [...rows].sort((left, right) =>
    a.type === "cpu"
      ? (right.cpu ?? 0) - (left.cpu ?? 0)
      : right.memory - left.memory,
  )[0];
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

export function needsConsult(a: Advice): boolean {
  return (
    a.type !== "storage" &&
    a.type !== "free" &&
    !a.strategic &&
    a.signal !== "playbook" &&
    !a.command &&
    !a.sourceUrl &&
    !!a.owner
  );
}

function suggestion(a: Advice, s: Snapshot) {
  const type = a.type;
  const label =
    (a.signal && signalLabels[a.signal]) ||
    (type === "free"
      ? "空き容量"
      : type === "storage"
        ? "ゴミ箱へ移動"
        : type === "inspect"
          ? "内訳を確認"
          : type === "memory"
            ? "メモリ"
            : "CPU");
  const kind = type === "storage" || type === "inspect" ? a.kind : "";
  const emblem =
    type === "free"
      ? icon("HardDrive", 23)
      : kind
        ? badge(kind, 0, 21)
        : ownerIcon(a.owner || "", s.icons, false, 34);
  const bundled = type === "inspect" && a.itemIDs.length > 1;
  const text =
    type === "free"
      ? "推移を見る"
      : type === "storage" || bundled
        ? "対象を確認"
        : type === "inspect"
          ? "詳細を見る"
          : "プロセスを確認";
  const glyph = type === "storage" || bundled ? "List" : "ArrowUpRight";
  const value = a.bytes ? size(a.bytes) : "";
  const command = a.command
    ? `<div class="rec-command"><code>${esc(a.command)}</code>${button("copy-command", "コピー", "Copy", a.id, "quiet")}</div>`
    : "";
  const meta = playbookMeta(a);
  const quitRow =
    a.signal === "idle-memory" ? liveRow(a, s, (row) => row.terminable) : undefined;
  const lowerRow =
    a.signal === "background-cpu" || a.id === "load"
      ? liveRow(a, s, (row) => row.adjustable && !row.limited)
      : undefined;
  const direct = quitRow
    ? button("advice-quit", "通常終了", "Power", a.id, "soft")
    : lowerRow
      ? button("advice-lower", "優先度を下げる", "Gauge", a.id, "soft")
      : "";
  return `<article class="recommendation" data-advice-type="${type}">
    <div class="rec-icon">${emblem}</div><div class="rec-body">
      <div class="rec-labels">${chip(label, type === "storage" ? "blue" : type === "inspect" ? "" : type === "memory" ? "green" : type === "free" ? "orange" : "violet")}${value ? `<b>${value}</b>` : ""}</div>
      <h3>${esc(a.title)}</h3><p>${esc(a.reason)} ${esc(a.next)}</p>
      ${command}${meta}
      <div class="rec-buttons">${button("advice", text, glyph, a.id, "soft")}
      ${direct}
      ${needsConsult(a) ? button("advice-consult", "対処法を調べる / AI に相談", "Sparkles", a.id, "quiet") : ""}
      ${button("advice-rule", a.suggestedRule?.label || "予防ルールを作成", "ShieldCheck", a.id, "quiet")}</div>
    </div></article>`;
}

type LiveMetric = Exclude<Metric, "storage">;

function summary(s: Snapshot, metric: Metric, candidates: Advice[]) {
  const live = s.live;
  switch (metric) {
    case "storage":
      return [
        s.scan ? size(total(candidates, (a) => a.bytes ?? 0)) : "—",
        s.scan ? "整理候補 " + count(total(candidates, (a) => a.itemIDs.length)) + " 件" : "未スキャン",
      ];
    case "memory":
      return [live ? size(live.used) : "—", live ? pressureLabel[live.pressure] : "計測中"];
    case "cpu":
      return [percent(live?.cpu), live?.cpu == null ? "計測中" : count(live.cores.length) + " コア"];
  }
}

function readings(s: Snapshot, metric: Metric, candidates: Advice[]) {
  const [amount, caption] = summary(s, metric, candidates);
  const [whole, unit] = amount.replace("%", " %").split(" ");
  return `<strong>${esc(whole)}${unit ? `<small>${esc(unit)}</small>` : ""}</strong>
    <span class="plan-caption">${metric === "memory" && s.live ? `<span class="pressure ${s.live.pressure}" title="メモリプレッシャー">${esc(caption)}</span>` : esc(caption)}</span>`;
}

function tabs(s: Snapshot, selected: Metric, groups: Record<Metric, Advice[]>, candidates: Advice[]) {
  return `<div class="plan-tabs" role="tablist" aria-label="最適化の対象">
    ${planMetrics
      .map(
        (m) => `<button class="plan-tab ${m}" id="plan-tab-${m}" role="tab"
       aria-controls="plan-content" aria-selected="${selected === m}" tabindex="${selected === m ? 0 : -1}" ${attrs("plan-tab", m)}>
      <span class="plan-tab-title">${icon(metricIcon[m], 18, 2)}${metricLabel[m]}
        <span class="plan-total">提案 ${count(groups[m].length)} 件</span>
      </span>
      <span class="plan-reading">${readings(s, m, candidates)}</span>
    </button>`,
      )
      .join("")}
  </div>`;
}

function storagePlan(s: Snapshot, grouped: Advice[], candidates: Advice[]) {
  const n = total(candidates, (a) => a.itemIDs.length);
  const strategic = grouped.filter((a) => a.strategic);
  const checks = grouped.filter((a) => a.type !== "storage" && !a.strategic);
  return `${
    strategic.length
      ? `<section class="panel plan-panel">
    <div class="panel-title"><h2>全体の方針</h2>${chip("構造的な見直し")}</div>
    ${strategic.map((a) => suggestion(a, s)).join("")}
  </section>`
      : ""
  }<section class="panel plan-panel">
    <div class="panel-title"><div class="panel-name"><h2>ストレージの整理候補</h2>${ageSelector(s.settings)}</div>
      ${
        n
          ? button("candidates-all", count(n) + " 件をまとめて確認", "List", undefined, "primary")
          : s.scan
            ? button("eligible-all", "整理できる項目を見る", "List")
            : ""
      }</div>
    ${
      candidates.length
        ? candidates.map((a) => suggestion(a, s)).join("")
        : s.scan
          ? empty("CircleCheck", "条件に合う整理候補はありません", "日数を変えると、対象を再計算します。")
          : empty("HardDrive", "スキャンが終わると整理候補が表示されます")
    }
    ${n ? `<div class="subnote">${icon("Info", 14)}移動先はゴミ箱です。空き容量を増やすには、実行履歴で対象を確認してから完全に削除してください。</div>` : ""}
  </section>
  ${
    checks.length
      ? `<section class="panel plan-panel">
    <div class="panel-title"><h2>容量の確認と予防</h2>${chip("整理候補には含みません")}</div>
    ${checks.map((a) => suggestion(a, s)).join("")}
  </section>`
      : ""
  }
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
    "soft",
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
      <div class="subnote">${icon("Info", 14)}${memory ? "圧縮・スワップを含む推定値です。合計が物理メモリを超えることがあります。" : "Mac 全体を 100% とした直近の使用率です。"}</div>
    </section>`;
}

export function planPage(s: Snapshot, selected: Metric) {
  const groups = s.plans;
  const candidates = groups.storage.filter((a) => a.type === "storage");
  return (
    tabs(s, selected, groups, candidates) +
    `<div id="plan-content" class="${selected}" role="tabpanel" aria-labelledby="plan-tab-${selected}">
      ${selected === "storage" ? storagePlan(s, groups.storage, candidates) : livePlan(s, selected, groups[selected])}
    </div>`
  );
}

// Keep the tab controls and the user's current click target stable as samples arrive.
export function updatePlanReadings(board: HTMLElement, s: Snapshot, selected: Metric) {
  for (const metric of ["memory", "cpu"] as const) {
    const node = board.querySelector("#plan-tab-" + metric + " .plan-reading");
    if (node) node.innerHTML = readings(s, metric, []);
  }
  const rows = board.querySelector(".plan-rows");
  if (selected !== "storage" && rows && !rows.matches(":hover,:focus-within"))
    rows.innerHTML = usageRows(s, selected);
}
