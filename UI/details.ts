import type {
  Advice,
  Contents,
  DataItem,
  ExternalStorageKind,
  Filter,
  FilterKey,
  Metric,
  ProcessRow,
  Review,
  Snapshot,
  ViewState,
} from "./schema";
import type { Scope } from "./map";
import { axisIcon, segmentLabel } from "./diagram";
import { memberLabels } from "./grouping";
import type { Datum, Segment, Side } from "./model";
import {
  count,
  dataPoints,
  daysAcross,
  daysAgo,
  idleBins,
  dimensionNames,
  entityNames,
  fixed,
  fmtDate,
  format,
  group,
  percent,
  relative,
  shorten,
  size,
  tail,
  total,
} from "./model";
import {
  attrs,
  badge,
  button,
  chip,
  empty,
  esc,
  glyphButton,
  icon,
  metricLabel,
  ownerIcon,
  shade,
} from "./visual";
import { condition, statusText } from "./pages";

export type Sheet = { title: string; body: string; action?: string; foot?: string; style?: string };
export type Selection = {
  rows: DataItem[];
  processes: ProcessRow[];
  filters: Filter[];
  left: string[];
  right: string[];
  points: Datum[];
  sum: number;
  part: number;
  relativeTo?: string;
  title: string;
  metric: Metric;
};
export function select(c: Scope, v: ViewState, li?: number, ri?: number): Selection {
  const l = li != null ? c.grid.left[li] : null,
    r = ri != null ? c.grid.right[ri] : null;
  const keys = (group?: Segment | null) => (group ? group.members || [group.key] : []);
  const left = keys(l),
    right = keys(r);
  const idsL = new Set(left),
    idsR = new Set(right);
  const points = dataPoints(c.items, c.processes, v).filter(
    (p) => (!left.length || idsL.has(p.left)) && (!right.length || idsR.has(p.right)),
  );
  const ids = new Set(points.map((p) => p.id));
  const rows = c.items.filter((i) => ids.has(i.id));
  const processes = c.processes.filter((i) => ids.has(String(i.pid)));
  const filters: Filter[] = [];
  for (const [node, axis] of [
    [l, v.left],
    [r, v.right],
  ] as const) {
    if (node)
      filters.push(
        node.members
          ? { key: axis, value: segmentLabel(node), members: new Set(node.members) }
          : { key: axis, value: node.key },
      );
  }
  const title = selectionTitle(filters);
  return {
    rows,
    processes,
    filters,
    left,
    right,
    points,
    sum: c.grid.sum,
    part: total(points, (p) => p.value),
    title,
    metric: v.metric,
  };
}
function selectionTitle(filters: Filter[]) {
  return filters.map((f) => (!f.members && f.key === "folder" ? tail(f.value) : f.value)).join(" × ");
}

export function selectAxis(c: Scope, v: ViewState, side: Side): Selection {
  const keys = c.grid[side].flatMap((node) => node.members ?? [node.key]);
  const view = select(c, v);
  const included = new Set(keys);
  const points = view.points.filter((p) => included.has(p[side]));
  const ids = new Set(points.map((p) => p.id));
  return {
    ...view,
    [side]: keys,
    points,
    title: dimensionNames[v[side]] + "　" + count(keys.length) + " 件",
    rows: view.rows.filter((i) => ids.has(i.id)),
    processes: view.processes.filter((p) => ids.has(String(p.pid))),
  };
}

export function splitSelection(lens: Selection, key: string, isLeft: boolean, v: ViewState): Selection {
  const points = lens.points.filter((p) => p[isLeft ? "left" : "right"] === key);
  const ids = new Set(points.map((p) => p.id));
  const left = isLeft ? [key] : lens.left,
    right = isLeft ? lens.right : [key];
  const axis = isLeft ? v.left : v.right;
  const filters = [...lens.filters.filter((f) => f.key !== axis), { key: axis, value: key }];
  if (isLeft) filters.reverse();
  const title = selectionTitle(filters);
  return {
    ...lens,
    filters,
    points,
    rows: lens.rows.filter((i) => ids.has(i.id)),
    processes: lens.processes.filter((i) => ids.has(String(i.pid))),
    left,
    right,
    title,
    part: total(points, (p) => p.value),
  };
}
export function stat(label: string, value: string, small = false) {
  return `<div class="fact ${small ? "small" : ""}"><span>${esc(label)}</span><strong>${esc(value)}</strong></div>`;
}
export function note(text: string, warning = false) {
  return `<div class="note ${warning ? "warn" : ""}">${icon(warning ? "TriangleAlert" : "Info", 16)}<span>${esc(text)}</span></div>`;
}
export function paths(s: Snapshot, path: string) {
  return `<p class="path selectable">${esc(shorten(path, s.home))}</p>`;
}
function infoRow(label: string, value: string) {
  return `<div class="info-row"><span>${esc(label)}</span><b>${esc(value)}</b></div>`;
}
function attribution(item: DataItem | ProcessRow) {
  const c = item.classification;
  if (!c) return note("再スキャンすると判定根拠を表示できます。");
  const values: [string, string | undefined][] = [
    ["所属", entityNames[c.entity]],
    [c.entity === "project" ? "開発環境" : "アプリのカテゴリ", c.category],
    ["ワークスペース", c.workspace],
    ["パッケージ管理", c.manager],
    ["用途", c.purpose],
    ["ディスク", c.volume],
    ["再生成", c.regeneration],
  ];
  return `<section class="attribution">
    <div><strong>分類の根拠</strong>${chip("確度 " + c.confidence, c.confidence === "高" ? "green" : c.confidence === "中" ? "blue" : "")}</div>
    <p>${c.evidence.map(esc).join("　·　")}</p>
    <dl>${values
      .filter(([, v]) => v)
      .map(([key, value]) => `<div><dt>${esc(key)}</dt><dd title="${esc(value)}">${esc(value)}</dd></div>`)
      .join("")}</dl>
  </section>`;
}

function resourceStrip(item: DataItem | ProcessRow | undefined, s: Snapshot, workspace = false) {
  const c = item?.classification;
  if (!item || !c) return "";
  const reference = workspace ? c.workspaceID : c.id;
  const title = workspace ? c.workspace : item.owner;
  if (!reference || !title) return "";
  const same = (row: DataItem | ProcessRow) =>
    (workspace ? row.classification?.workspaceID : row.classification?.id) === reference;
  const files = (s.scan?.items || []).filter(same);
  const rows = (s.live?.rows || []).filter(same);
  const usage = rows.filter((p) => p.cpu != null);
  const measures: [Metric, string | undefined][] = [
    ["storage", files.length ? size(total(files, (f) => f.bytes)) : undefined],
    ["memory", rows.length ? size(total(rows, (r) => r.memory)) : undefined],
    ["cpu", usage.length ? percent(total(usage, (r) => r.cpu || 0)) : undefined],
  ];
  return `<section class="linked-resources"><header><b class="truncate">${esc(title)} 全体</b>
    <span>${s.live ? (rows.length ? "関連プロセス " + count(rows.length) + " 件" : "関連プロセス未検出") : "計測中"}</span></header>
    <div>${measures
      .map(
        ([metric, value]) => `<button ${attrs("view-resource", title)} data-metric="${metric}"
     data-axis="${workspace ? "workspace" : "owner"}" data-origin="${esc(reference)}" ${value ? "" : "disabled"}>
     <span>${metricLabel[metric]} ${value ? icon("ArrowUpRight", 12) : ""}</span><strong>${value ?? "—"}</strong></button>`,
      )
      .join("")}</div></section>`;
}

function quantities(rows: { value: number; label: string; color: string }[], sum: number) {
  return `<div class="stack${rows.length > 12 ? " continuous" : ""}">${rows.map((r) => `<i style="--ink:${r.color};width:${Math.max(0, (r.value / Math.max(1, sum)) * 100)}%" data-tip="${esc(r.label)}"></i>`).join("")}</div>`;
}
function fileAges(rows: DataItem[]) {
  const bins = idleBins(rows);
  if (!bins.length) return "";
  const inactive = total(rows, (i) => i.inactiveBytes!.atLeast30d);
  const sum = total(rows, (i) => i.bytes);
  return `<div class="file-ages"><div class="panel-title"><b>ファイルごとの最終参照・更新</b><span>30日以上 <strong>${size(inactive)}</strong></span></div>
   ${quantities(bins, sum)}
   <div class="age-legend">${bins.map((b) => `<div><span><i style="background:${b.color}"></i>${b.label}</span><b>${size(b.value)}</b></div>`).join("")}</div>
 </div>`;
}
function processes(list: ProcessRow[], s: Snapshot, metric: Metric) {
  const value = (p: ProcessRow) => (metric === "cpu" ? p.cpu || 0 : p.memory);
  return [...list]
    .sort((a, b) => value(b) - value(a))
    .map(
      (p) =>
        `<button class="dir-row" ${attrs("process", p.pid + "-" + p.start)}>${ownerIcon(p.owner, s.icons, false, 26)}
      <span class="truncate"><b class="truncate">${esc(p.name)}</b><small>PID ${p.pid}　·　${esc(p.role)}</small></span>
      <span>${esc(format(value(p), metric))}</span>${icon("ChevronRight", 14)}</button>`,
    )
    .join("");
}
export function compactRows(list: DataItem[], omitOwner = false) {
  return list
    .map(
      (i) => `<button class="dir-row" ${attrs("item", i.id)}>
  ${badge(i.kind)}
  <span class="truncate"><b class="truncate">${esc(i.name)}</b><small class="truncate">${omitOwner ? "" : esc(i.owner) + "　·　"}${i.accessed ? "最終参照 " + relative(i.accessed) : "参照記録なし"}</small></span>
  <span>${size(i.bytes)}</span>${icon("ChevronRight", 14)}</button>`,
    )
    .join("");
}

function appUse(s: Snapshot, owner: string) {
  const actual = Object.hasOwn(s.usage.last, owner) ? s.usage.last[owner] : 0;
  const last = (s.scan?.items || []).reduce(
    (n, i) => (i.owner === owner ? Math.max(n, i.lastUse || 0) : n),
    actual,
  );
  const uses = Object.hasOwn(s.usage.counts, owner) ? s.usage.counts[owner] : 0;
  return { last, uses };
}

export function memberRows(
  subgroups: Segment[],
  key: FilterKey,
  labels: Map<string, string>,
  s: Snapshot,
  metric: Metric,
  isLeft: boolean,
) {
  const max = subgroups[0]?.value || 1;
  return `<div class="group-list">${subgroups
    .map(
      (
        g,
        i,
      ) => `<button class="bar-row" data-text="${esc(g.label + " " + (labels.get(g.key) ?? ""))}" ${attrs(isLeft ? "sub-left" : "sub-right", g.key)}>
      ${axisIcon(key, g.key, s, i)}
      <span><b class="truncate">${esc(shorten(g.label, s.home))}</b><span class="meter"><i style="width:${Math.min(100, (g.value / max) * 100)}%;--ink:${shade(g.key, i)}"></i></span></span>
      ${labels.has(g.key) ? `<small class="member-category truncate">${esc(labels.get(g.key))}</small>` : ""}
      <strong>${esc(format(g.value, metric))}</strong>${icon("ChevronRight", 14)}</button>`,
    )
    .join("")}</div>`;
}

export function inspectSelection(sel: Selection, s: Snapshot, v: ViewState, limit = 50): Sheet {
  const { rows, processes: procs, metric, points, left, right } = sel;
  const storage = metric === "storage";
  const exact = sel.filters.filter((f) => !f.members);
  const project = exact.find((f) => f.key === "project" && f.value !== "プロジェクト外")?.value;
  const owner = exact.find((f) => f.key === "owner")?.value ?? project;
  const space = !owner && exact.find((f) => f.key === "workspace" && f.value !== "ワークスペース外");
  const kind = exact.find((f) => f.key === "kind")?.value;
  const scope =
    !v.filters.some((f) => f.members) &&
    sel.filters.every((f) => !f.members && ["owner", "kind", "project"].includes(f.key));
  const related = owner || space ? resourceStrip(rows[0] || procs[0], s, !!space) : "";
  const isLeft = left.length > 1 || (!left.length && right.length === 1);
  const subgroups = group(points, isLeft ? "left" : "right");
  const key = isLeft ? v.left : v.right;
  const isGroup = left.length > 1 || right.length > 1;
  const allowFocus = sel.filters.some(
    (f) =>
      !v.filters.some(
        (g) =>
          g.key === f.key &&
          g.value === f.value &&
          (!f.members
            ? !g.members
            : f.members.size === g.members?.size && [...f.members].every((k) => g.members?.has(k))),
      ),
  );
  const color = (g: Segment, i: number) => shade(g.key, i);
  const showGroup = isGroup || ((!left.length || !right.length) && subgroups.length > 1);
  const labels = memberLabels(storage ? rows : procs, key);
  const explanation =
    kind === "その他のファイル"
      ? "ファイル名、拡張子、保存場所から種類を特定できなかったファイルです。"
      : kind?.endsWith(" 形式")
        ? "拡張子ごとに集計しています。ファイルの用途は未判定です。"
        : "";
  const bars = showGroup
    ? `<h3 class="detail-title">${dimensionNames[key]}別</h3>
   ${quantities(
     subgroups.map((g, i) => ({ value: g.value, label: g.label, color: color(g, i) })),
     sel.part,
   )}
   ${subgroups.length > 10 ? `<label class="search in-panel">${icon("Search", 15)}<input type="search" placeholder="名前で絞り込み" id="group-search"></label>` : ""}
   ${memberRows(subgroups, key, labels, s, metric, isLeft)}`
    : "";
  const { last, uses } = owner ? appUse(s, owner) : { last: 0, uses: 0 };
  const recentAccess = rows.reduce((n, i) => Math.max(n, i.accessed || 0), 0);
  const days = daysAcross(rows);
  const usage =
    owner || storage
      ? `<div class="key-values">
    ${storage ? infoRow("最終アクセス", fmtDate(recentAccess)) : ""}
    ${storage && days != null ? infoRow("参照日数（30日間）", days + " 日") : ""}
    ${last ? infoRow("アプリの最終利用", fmtDate(last)) : ""}
    ${uses ? infoRow("前面にした回数（30日間）", count(uses) + " 回") : ""}
  </div>`
      : "";
  const list = isGroup
    ? ""
    : storage
      ? compactRows(rows.slice(0, limit), !!owner)
      : processes(procs, s, metric);
  const n = storage ? rows.length : procs.length;
  const add = storage ? rows.filter((i) => i.cleanup) : [];
  const foot = `${allowFocus ? button("focus-map", "マップで絞り込む", "Filter", undefined, "primary") : ""}
    ${storage && add.length && !isGroup ? button("add-lens", "整理に追加（" + add.length + " 件）", "Plus") : ""}
    ${!storage && !isGroup && owner ? button("rule-owner", "CPU オートメーション", "ShieldCheck", owner) : ""}
    ${storage && !isGroup && scope && (owner || kind) ? button("monitor-selection", "容量を監視", "Bell", kind || "") : ""}`;
  return {
    title: sel.title,
    style: "wide",
    body: `<div class="facts">
    ${stat(metricLabel[metric], format(sel.part, metric))}${stat((sel.relativeTo || "表示全体") + "に占める割合", sel.sum ? percent((100 * sel.part) / sel.sum) : "—")}
    ${stat(storage ? "項目" : "プロセス", count(n) + " 件")}
  </div>
  ${explanation ? `<div class="note">${icon("Info", 15)}<span>${explanation}</span></div>` : ""}
  ${!isGroup ? related + usage : ""}${storage && !isGroup ? fileAges(rows) : ""}${bars}
  ${
    isGroup
      ? ""
      : `<div class="detail-head"><h3>${storage ? "項目の内訳" : "プロセス"}</h3></div>
    <div class="dir-list">${list}</div>${storage && rows.length > limit ? button("more-selection", "さらに表示", "ChevronDown", undefined, "quiet") : ""}`
  }`,
    foot,
  };
}
export function itemSheet(item: DataItem, s: Snapshot, selected: boolean): Sheet {
  const { last: appLast, uses: activations } = appUse(s, item.owner);
  const seen = !!item.accessed;
  const d = daysAgo(item.accessed);
  const ignored = s.settings.ignore.includes(item.id);
  const activity = Array.from({ length: 30 }, (_, i) => {
    const seen = ((item.dayMask || 0) & (1 << (29 - i))) !== 0;
    const date = (s.scan?.at || 0) - (29 - i) * 86400;
    return `<i class="${seen ? "fill" : ""}" title="${fmtDate(date, false)}　${seen ? "参照記録あり" : "記録なし"}"></i>`;
  }).join("");
  const isFolder = item.identity?.isDir === true;
  const mayClean = !!item.cleanup;
  const warning = condition(item);
  const action = mayClean
    ? `${button("review-one", "移動前に確認", "Trash2", item.id, "primary")}${button("basket", selected ? "選択を解除" : "整理に追加", selected ? "Check" : "Plus", item.id)}`
    : "";
  const details = `<div class="item-lead">${ownerIcon(item.owner, s.icons, false, 42)}
    <span class="truncate"><b class="truncate">${esc(item.owner)}</b><small>${esc(item.kind)}</small></span>
    ${chip(mayClean ? "整理可能" : "確認のみ", mayClean ? "green" : "")}</div>${paths(s, item.path)}
    <div class="inline-buttons">${button("reveal", "Finder で表示", "FolderOpen", item.id, "quiet")}
       ${isFolder ? button("inspect", "フォルダの内訳", "List", item.id, "quiet") : ""}</div>
    <div class="facts">${stat("ディスク上の容量", size(item.bytes, true))}${stat("ファイル数", count(item.files))}${stat("前回からの増減", item.delta != null ? (item.delta > 0 ? "+" : "") + size(item.delta) : "未比較")}</div>
    ${item.partial ? note("この種類に該当するファイルだけを集計しています。内訳でも同じ条件を使います。") : ""}
    ${item.shared ? note("複数の場所から参照されるファイルがあります（延べ " + size(item.shared) + "）。共有分の割り当て容量は、最初に見つけた場所で一度だけ計上します。") : ""}
    ${item.errors ? note("読み取れない項目が " + item.errors + " 件あります。", true) : ""}
    ${attribution(item)}${resourceStrip(item, s)}
    <h3 class="detail-title">利用の手がかり</h3>
    <div class="key-values">${infoRow("最終アクセス", fmtDate(item.accessed))}
      ${infoRow("最終更新", fmtDate(item.modified))}${infoRow("アプリの最終利用", fmtDate(appLast))}
      ${infoRow("前面にした回数（30日間）", activations ? count(activations) + " 回" : "記録なし")}
      ${item.useCount != null ? infoRow("Spotlight の利用回数", count(item.useCount) + " 回") : ""}
    </div>
    <div class="day-strip"><div><span>直近30日の参照日数</span><b>${seen ? item.days + " 日" : "記録なし"}</b></div>
      ${item.dayMask != null ? `<div class="activity-days">${activity}</div><div class="activity-scale"><span>29日前</span><span>計測日</span></div>` : ""}
      ${seen && item.files > 1 ? `<p>${count(item.files)} ファイル中、${count(item.recent)} 件に直近30日の参照記録</p>` : ""}
    </div>
    ${item.files > 1 ? fileAges([item]) : ""}
    <h3 class="detail-title">整理した場合の影響</h3><p>${esc(warning)}</p>
    ${mayClean && d != null && d < 7 ? note("最近参照されています。作業中のプロジェクトなら残してください。", true) : ""}
    <div class="inline-buttons">${button("monitor-selection", "この容量を監視", "Bell", item.kind, "quiet")}
    ${button("ignore", ignored ? "提案に戻す" : "提案から除外", ignored ? "RotateCcw" : "Minus", item.id, "quiet")}</div>`;
  return { title: item.name, body: details, foot: action };
}
export function folderSheet(contents: Contents, s: Snapshot, limit: number, idle: number): Sheet {
  const item = s.scan?.items.find((i) => i.id === contents.itemID);
  if (!item) return { title: "フォルダの詳細", body: empty("Info", "元の項目は見つかりませんでした。") };
  const parts = contents.components;
  const crumbs = [tail(item.path), ...parts]
    .map((label, i) => `<button ${attrs("crumb", i)}>${esc(label)}</button>`)
    .join(icon("ChevronRight", 12));
  const data = contents.rows
    .map((f, i) => ({
      f,
      i,
      amount:
        idle === 30
          ? f.inactiveBytes.atLeast30d
          : idle === 90
            ? f.inactiveBytes.atLeast90d
            : idle === 180
              ? f.inactiveBytes.atLeast180d
              : f.bytes,
    }))
    .filter((r) => !idle || r.amount > 0)
    .sort((a, b) => b.amount - a.amount);
  const max = data[0]?.amount || 1;
  const segments = [0, 30, 90, 180]
    .map(
      (days) =>
        `<button class="${idle === days ? "on" : ""}" ${attrs("folder-age", days)}>${days ? days + "日以上" : "すべて"}</button>`,
    )
    .join("");
  const rows = data
    .slice(0, limit)
    .map(
      ({ f, i, amount }) => `<div class="dir-row child">
    <button class="file-link" ${attrs(f.directory ? "child" : "reveal-child", i)}>
      ${f.directory ? ownerIcon("", {}, true, 23) : icon("File", 20)}
      <span class="truncate"><b class="truncate" data-tip="${esc(f.name)}">${esc(f.name)}</b>
        <span class="meter"><i style="width:${(100 * amount) / max}%;--ink:var(--blue)"></i></span>
        <small>${idle ? "全体 " + size(f.bytes) : "最終参照 " + relative(f.accessed)}　·　全 ${count(f.files)} ファイル</small></span>
      <span>${size(amount)}</span>${icon(f.directory ? "ChevronRight" : "ArrowUpRight", 14)}
    </button>${glyphButton("reveal-child", "Finder で表示", "FolderOpen", i)}
  </div>`,
    )
    .join("");
  return {
    title: "フォルダの内訳",
    style: "wide",
    body: `<div class="crumbs">${crumbs}</div>
   <div class="panel-title folder-filters"><b>最終参照・更新から</b><div class="segment">${segments}</div></div>
   <div class="facts">${stat(idle ? "該当するファイルの合計" : "合計", size(total(data, (r) => r.amount)))}${stat("直下の項目", count(data.length) + " 件")}${stat("読み取りエラー", contents.skipped + " 件")}</div>
   ${item.partial ? chip(item.kind + " のみ") : ""}
   ${rows || empty("Folder", "このフォルダに表示できる項目はありません。")}
   ${limit < data.length ? button("more-folder", "さらに表示", "ChevronDown", undefined, "quiet") : ""}`,
    foot: button("reveal-here", "Finder で表示", "FolderOpen"),
  };
}

export function processSheet(row: ProcessRow, s: Snapshot): Sheet {
  const ago = s.usage.last[row.owner],
    frequency = s.usage.counts[row.owner];
  const key = row.pid + "-" + row.start;
  const limit = s.limits.find((l) => l.pid === row.pid && l.start === row.start);
  const adjust = limit
    ? button("reset", "優先度を戻す", "RotateCcw", key, "primary")
    : row.adjustable
      ? button("confirm-lower", "優先度を下げる", "Gauge", key, "primary")
      : "";
  return {
    title: row.name,
    body: `<div class="item-lead">${ownerIcon(row.owner, s.icons, false, 40)}<div class="truncate">
    <b class="truncate">${esc(row.owner)}</b><small>${esc(row.role)}</small></div>${limit ? chip("優先度を調整中", "violet") : ""}</div>
    <div class="facts">${stat("メモリ推定値", size(row.memory))}${stat("CPU", percent(row.cpu))}${stat("PID", String(row.pid))}</div>
    <div class="key-values">${infoRow("起動日時", fmtDate(Math.floor(row.start / 1e6)))}
      ${infoRow("親プロセス", String(row.parent))}${infoRow("最後に前面にした日時", fmtDate(ago))}
      ${infoRow("前面にした回数（30日間）", frequency ? count(frequency) + " 回" : "記録なし")}
      ${limit ? infoRow("優先度を戻す時刻", fmtDate(limit.until)) : ""}</div>
    ${attribution(row)}${resourceStrip(row, s)}
    <h3 class="detail-title">このプロセスへの操作</h3>
    ${!row.terminable && !row.adjustable ? note("システムや管理対象外のプロセスは確認のみです。関連するアプリやツールから操作してください。") : ""}
    <div class="inline-buttons">${button("rule-owner", "CPU のオートメーション", "ShieldCheck", row.owner, "quiet")}
    </div>`,
    foot: adjust + (row.terminable ? button("confirm-quit", "アプリを終了", "Power", key) : ""),
  };
}

export function processQuestion(row: ProcessRow, lower: boolean): Sheet {
  const id = row.pid + "-" + row.start;
  return {
    title: lower ? "優先度を10分間下げますか？" : "アプリを終了しますか？",
    body: `<h3>${esc(row.owner)} · PID ${row.pid}</h3><p class="spaced">${esc(row.name)}　${size(row.memory)}　CPU ${esc(percent(row.cpu))}</p>
    ${note(lower ? "このプロセスの CPU・ディスク・通信の優先度を下げます。10分後または Strata 終了時に戻します。実行履歴から手動でも戻せます。" : "未保存の作業がないことを確認してください。アプリ全体に通常終了を依頼します。強制終了はしません。", !lower)}`,
    foot:
      button("back", "キャンセル") +
      button(
        lower ? "lower" : "quit",
        lower ? "10分間下げる" : "通常終了",
        lower ? "Gauge" : "Power",
        id,
        lower ? "primary" : "danger",
      ),
  };
}

export function reviewSheet(review: Review, s: Snapshot): Sheet {
  const ok = review.lines.filter((l) => !l.block);
  const rows = review.lines
    .map(
      (line) => `<div class="review-line"><div>
   ${icon(line.block ? "TriangleAlert" : "CircleCheck", 17)}<strong>${esc(line.item.name)}</strong><span>${size(line.item.bytes)}</span></div>
   ${paths(s, line.item.path)}<p class="${line.block ? "red" : ""}">${esc(line.block || line.warning)}</p>
   ${line.item.shared ? `<small>共有ファイルを含みます（延べ ${size(line.item.shared)}）。</small>` : ""}</div>`,
    )
    .join("");
  const submit = review.canProceed
    ? button("trash", "ゴミ箱へ移動", "Trash2", undefined, "danger")
    : ok.length
      ? button("review-again", ok.length + " 件だけ再確認", "RefreshCw", undefined, "primary")
      : "";
  return {
    title: "ゴミ箱へ移動する前に",
    body: `<div class="facts">${stat("選択した容量", size(review.bytes))}${stat("確認済み", ok.length + " / " + review.lines.length + " 件")}</div>
   ${note("ゴミ箱に移動してもディスクの空き容量は増えません。内容を確認し、必要な項目は実行履歴から元に戻せます。", true)}
   ${rows}${!review.canProceed ? note("確認できない項目があります。このままでは移動できません。", true) : ""}`,
    foot: button("close", "キャンセル") + submit,
  };
}
export function selectionReview(items: DataItem[], s: Snapshot, checked: Set<string>): Sheet {
  const selected = items.filter((x) => checked.has(x.id));
  const bytes = total(selected, (i) => i.bytes);
  const rows = items
    .map(
      (
        i,
      ) => `<div class="check-entry"><input type="checkbox" aria-label="${esc(i.name)}を選択" data-check="${i.id}" ${checked.has(i.id) ? "checked" : ""}>
   <button ${attrs("item", i.id)} class="dir-row">${badge(i.kind)}<span class="truncate"><b class="truncate">${esc(i.owner)}　·　${esc(i.name)}</b>
   <small class="truncate">${esc(shorten(i.path, s.home))}</small><small>最終参照 ${relative(i.accessed)}　·　最終更新 ${relative(i.modified)}</small></span>
   <span>${size(i.bytes)}</span>${icon("ChevronRight", 14)}</button></div>`,
    )
    .join("");
  return {
    title: "整理する項目を選択",
    style: "wide",
    body: `<div class="facts">${stat("選択中", selected.length + " / " + items.length + " 件")}${stat("容量", size(bytes))}</div>
   <p class="spaced">${items.every((i) => !!i.cleanup) ? "再生成や再ダウンロードの手間が生じます。使う予定のある項目は選択を外してください。" : "使う予定のある項目は選択を外してください。ゴミ箱に移動した項目は実行履歴から元に戻せます。"}</p>${rows}`,
    foot:
      button("close", "キャンセル") +
      (selected.length
        ? button("review-checked", "変更・使用状況を確認", "ArrowRight", undefined, "primary")
        : ""),
  };
}

function storageKindLabel(kind: ExternalStorageKind) {
  return kind === "cloud" ? "クラウド" : "外付け SSD";
}
function storageKindTone(kind: ExternalStorageKind) {
  return kind === "cloud" ? "violet" : "blue";
}
function storageIcon(kind: ExternalStorageKind) {
  return icon(kind === "cloud" ? "Cloud" : "HardDrive", 18);
}

export function externalStorageSheet(
  s: Snapshot,
  kind: ExternalStorageKind,
  pendingCount = 0,
): Sheet {
  const registered = s.settings.externalStorages ?? [];
  const registeredPaths = new Set(registered.map((st) => st.path));
  const candidates = (s.detectedStorages ?? []).filter(
    (d) => d.kind === kind && !registeredPaths.has(d.path),
  );
  const registeredRows = registered
    .map(
      (st) => `<div class="storage-row">
      <span class="storage-icon ${st.kind === "cloud" ? "cloud" : ""}">${storageIcon(st.kind)}</span>
      <div class="truncate"><b class="truncate">${esc(st.name)}</b><small class="selectable truncate">${esc(shorten(st.path, s.home))}</small></div>
      ${chip(storageKindLabel(st.kind), storageKindTone(st.kind))}
      ${glyphButton("remove-external-storage", "登録を解除", "X", st.id)}
      <label class="storage-symlink"><input type="checkbox" data-action="toggle-external-storage-symlink" data-value="${esc(st.id)}" ${st.symlink ? "checked" : ""}>元の場所にシンボリックリンクを残す</label>
    </div>`,
    )
    .join("");
  const candidateRows = candidates
    .map(
      (d) => `<div class="storage-row">
      <span class="storage-icon ${d.kind === "cloud" ? "cloud" : ""}">${storageIcon(d.kind)}</span>
      <div class="truncate"><b class="truncate">${esc(d.name)}</b><small class="selectable truncate">${esc(shorten(d.path, s.home))}</small></div>
      ${d.kind === "cloud" ? chip(d.supportsEvict ? "オンライン解放対応" : "同期フォルダ", d.supportsEvict ? "green" : "") : ""}
      ${d.free != null ? `<small class="storage-free">空き ${esc(size(d.free))}</small>` : ""}
      <button class="button" data-action="register-detected-storage" data-value="${esc(d.path)}" data-kind="${d.kind}" data-name="${esc(d.name)}">登録</button>
    </div>`,
    )
    .join("");
  const guide =
    kind === "ssd"
      ? {
          title: "外付け SSD のおすすめ構成",
          points: [
            "AI モデル・仮想マシン・シミュレータ・動画素材など、大容量で高速アクセスしたいデータに最適",
            "APFS フォーマット・USB4 / Thunderbolt 接続の SSD を推奨",
            "接続済みの SSD フォルダを登録すると、ワンクリックで退避できます",
          ],
        }
      : {
          title: "クラウドストレージのおすすめ構成",
          points: [
            "写真・書類・過去アーカイブなど、複数端末から参照したいデータに最適",
            "iCloud Drive・Google Drive・Dropbox・OneDrive の FileProvider（ストリーミング / オンラインのみ）同期フォルダを推奨",
            "移動後、アップロード完了とローカル複製の解放（ダウンロードを削除）で内蔵 SSD の空きが増えます",
          ],
        };
  const body = `${
    pendingCount > 0
      ? note(
          `選択した ${pendingCount} 件を退避するには、先に外部ストレージ（SSD またはクラウド）を登録してください。`,
        )
      : ""
  }
  ${
    registeredRows
      ? `<h3 class="detail-title">登録済みの外部ストレージ</h3><div class="storage-list">${registeredRows}</div>`
      : ""
  }
  <div class="segment storage-tabs" role="tablist" aria-label="外部ストレージの種類">
    <button class="${kind === "ssd" ? "on" : ""}" data-action="external-storage-tab" data-value="ssd" aria-pressed="${kind === "ssd"}">${icon("HardDrive", 15)}外付け SSD</button>
    <button class="${kind === "cloud" ? "on" : ""}" data-action="external-storage-tab" data-value="cloud" aria-pressed="${kind === "cloud"}">${icon("Cloud", 15)}クラウド</button>
  </div>
  <section class="storage-guide">
    <h3>${icon(kind === "cloud" ? "Cloud" : "HardDrive", 17)}${esc(guide.title)}</h3>
    <ul>${guide.points.map((point) => `<li>${esc(point)}</li>`).join("")}</ul>
  </section>
  ${
    candidateRows
      ? `<h3 class="detail-title">検出された${esc(storageKindLabel(kind))}</h3><div class="storage-list">${candidateRows}</div>`
      : kind === "cloud"
        ? note(
            "この Mac でクラウド同期フォルダが未検出です。iCloud Drive を有効にするか、Google Drive / Dropbox / OneDrive の同期フォルダを作成して下から選択してください。",
          )
        : ""
  }`;
  return {
    title: "外部ストレージ設定",
    body,
    foot:
      button("close", "閉じる") +
      button(
        "pick-external-storage",
        kind === "ssd" ? "SSD のフォルダを選んで登録" : "クラウドフォルダを選んで登録",
        "FolderPlus",
        kind,
        "primary",
      ),
  };
}

export function offloadSheet(
  items: DataItem[],
  s: Snapshot,
  checked: Set<string>,
  selectedStorageId: string,
): Sheet {
  const storages = s.settings.externalStorages ?? [];
  const target = storages.find((st) => st.id === selectedStorageId) ?? storages[0];
  const selected = items.filter((x) => checked.has(x.id));
  const bytes = total(selected, (i) => i.bytes);
  const destination = !target
    ? note("外部ストレージが登録されていません。先に設定から登録してください。")
    : storages.length === 1
      ? `<div class="offload-target">
          <span class="storage-icon ${target.kind === "cloud" ? "cloud" : ""}">${storageIcon(target.kind)}</span>
          <div class="truncate"><b class="truncate">退避先: ${esc(target.name)}</b><small class="selectable truncate">${esc(shorten(target.path, s.home))}</small></div>
          ${target.symlink ? chip("リンク維持", "blue") : ""}
          ${chip(storageKindLabel(target.kind), storageKindTone(target.kind))}
          ${button("external-storage-sheet", "設定を変更", "Settings2", undefined, "quiet")}
        </div>`
      : `<div class="detail-head"><h3>退避先</h3>${button("external-storage-sheet", "管理", "Settings2", undefined, "quiet")}</div>
        <div class="storage-choices">${storages
          .map(
            (st) => `<button class="storage-choice ${st.id === target?.id ? "on" : ""}" data-action="select-offload-storage" data-value="${st.id}" aria-pressed="${st.id === target?.id}">
              <span class="storage-icon ${st.kind === "cloud" ? "cloud" : ""}">${storageIcon(st.kind)}</span>
              <span class="truncate"><b class="truncate">${esc(st.name)}</b><small class="selectable truncate">${esc(shorten(st.path, s.home))}</small></span>
              ${st.symlink ? chip("リンク維持", "blue") : ""}
              ${chip(storageKindLabel(st.kind), storageKindTone(st.kind))}
            </button>`,
          )
          .join("")}</div>`;
  const rows = items
    .map(
      (i) => `<div class="check-entry"><input type="checkbox" aria-label="${esc(i.name)}を選択" data-check="${i.id}" ${checked.has(i.id) ? "checked" : ""}>
   <button ${attrs("item", i.id)} class="dir-row">${badge(i.kind)}<span class="truncate"><b class="truncate">${esc(i.owner)}　·　${esc(i.name)}</b>
   <small class="truncate">${esc(shorten(i.path, s.home))}</small><small>最終参照 ${relative(i.accessed)}　·　最終更新 ${relative(i.modified)}</small></span>
   <span>${size(i.bytes)}</span>${icon("ChevronRight", 14)}</button></div>`,
    )
    .join("");
  const submit =
    target && selected.length
      ? button("run-offload", `${target.name} に退避`, "HardDrive", undefined, "primary")
      : "";
  return {
    title: "外部ストレージに退避",
    style: "wide",
    body: `${destination}
   <div class="facts">${stat("選択中", selected.length + " / " + items.length + " 件")}${stat("容量", size(bytes))}</div>
   ${note(
     target?.kind === "cloud"
       ? target.symlink
         ? "クラウド同期フォルダの「Strata Offload」へ移動し、元の場所にシンボリックリンクを残します。アップロード完了後にローカル複製が解放されると内蔵 SSD の空き容量が増えます。"
         : "クラウド同期フォルダの「Strata Offload」へ移動し、対応サービスではローカル複製の解放を試みます。アップロード完了後にローカル複製が解放されると内蔵 SSD の空き容量が増えます。"
       : target?.symlink
         ? "外付け SSD の「Strata Offload」フォルダへ移動し、元の場所にシンボリックリンクを残します（SSD 接続中は元のパスのまま参照できます）。"
         : "外付け SSD の「Strata Offload」フォルダへ移動します。移動後は元の場所から削除され、すぐに内蔵 SSD の空き容量が増えます。",
   )}
   ${rows}`,
    foot: button("close", "キャンセル") + submit,
  };
}

export function scopeSheet(s: Snapshot, v: ViewState, selected: DataItem[]): Sheet {
  const scan = s.scan,
    live = s.live;
  if (v.metric === "storage") {
    if (!scan)
      return { title: "スキャンの範囲", body: empty("HardDrive", "最初のスキャンが終わると表示されます。") };
    const disks = scan.volumes
      .map((d) => {
        const all = total(
          scan.items.filter((i) => i.device === d.device),
          (i) => i.bytes,
        );
        const actual = d.root === "/" && live ? live.free : d.free;
        const used = d.total - actual,
          other = Math.max(0, used - all);
        return `<div class="disk-info"><h3>${esc(d.name)}</h3>
    ${quantities(
      [
        { label: "対象", value: all, color: "var(--blue)" },
        { label: "スキャン対象外・システム分", value: other, color: "#a7b1c6" },
        { label: "空き", value: actual, color: "var(--track)" },
      ],
      d.total,
    )}
    <div class="key-values">${infoRow("スキャンした容量", size(all))}${infoRow("対象外・システムなどの差分", size(other))}${infoRow("空き容量", size(actual))}</div></div>`;
      })
      .join("");
    const folders = scan.roots.map((path) => `<li>${esc(shorten(path, s.home))}</li>`).join("");
    return {
      title: "スキャンの範囲",
      body: `<p>${fmtDate(scan.at)} に計測　·　${fixed(scan.elapsed / 1000)} 秒</p>
   ${disks}
   <div class="facts">${stat("現在の絞り込み", size(total(selected, (i) => i.bytes)))}${stat("スキャンしたファイル", count(scan.files))}${stat("読み取りエラー", count(scan.skipped))}</div>
   ${note("ディスク上の割り当て容量を集計し、ハードリンクは一度だけ計上します。APFS の複製やスナップショットの影響で、合計と実際の使用量には差が出ます。")}
   <p class="spaced">シンボリックリンクや別のマウント先など ${count(scan.links)} 件を除外しました。下記の範囲でも保護領域や未対応のアプリデータは対象外です。</p>
   ${scan.unavailable.length ? note("未接続または読み取り不可　" + scan.unavailable.map((path) => shorten(path, s.home)).join("、"), true) : ""}
   <details><summary>スキャンの起点（${scan.roots.length} 件）</summary><ul class="path-list selectable">${folders}</ul></details>`,
      foot:
        button("page", "設定を開く", "Settings", "settings") +
        button("add-folder", "フォルダを追加", "FolderPlus", undefined, "primary"),
    };
  }
  return {
    title: "計測値の読み方",
    body: `<h3>メモリ</h3><p class="spaced">Mac 全体の値はアプリ使用分の推定値と固定・圧縮メモリの合計です。プロセス別の推定値には、圧縮済みやスワップに退避したページも含まれます。合計が物理メモリを超える場合があります。</p>
   <h3>CPU</h3><p class="spaced">すべてのコアを使い切った状態を 100% とします。各プロセスの CPU 時間の差を経過時間とコア数で割ります。起動直後や終了したプロセスの分は総量と一致しません。</p>
   ${note("今回読み取れなかったプロセスは " + (live?.skipped ?? 0) + " 件です。保護されたプロセスは操作できません。")}
   <p class="spaced">ウインドウ表示中は約3秒ごとに計測します。閉じている間は、オートメーションかメニューバーが有効な場合に約10秒ごとに計測します。グラフの空白は記録のない時間です。</p>
   <p>プロセスは実行ファイルや作業フォルダから分類した推定値です。前面にした回数は Strata の起動中に記録します。</p>`,
  };
}
export function evidenceSheet(s: Snapshot): Sheet {
  const e = s.evidence;
  const rows = [...e.groups]
    .filter((g) => g.peak >= 256 * 2 ** 20)
    .slice(0, 15)
    .map((g) => {
      const a = g.normalMedian,
        b = g.warningMedian,
        d = a && b ? b - a : undefined;
      return `<tr><td><button class="link truncate" ${attrs("historical-owner", g.owner)}>${esc(g.owner)}</button></td><td>${a ? size(a) : "—"}</td><td>${b ? size(b) : "—"}</td>
   <td class="${d && d > 0 ? "orange" : ""}">${d != null ? (d > 0 ? "+" : "") + size(d) : "—"}</td>
   <td title="${esc(fmtDate(g.peakAt))}">${size(g.peak)}</td></tr>`;
    })
    .join("");
  return {
    title: "24時間のメモリプレッシャー",
    style: "wide",
    body: `<p>${esc(statusText(s))}　·　記録元 ${esc(e.source)}</p>
   <div class="facts">${stat("正常", count(e.normal) + " 回")}${stat("警告", count(e.warning) + " 回")}${stat("危険", count(e.critical) + " 回")}</div>
   ${
     rows
       ? `<h3 class="detail-title">状態別のメモリ使用量の中央値</h3>
   <table class="evidence"><thead><tr><th>アプリ</th><th>正常</th><th>警告・危険</th><th>差分</th><th>最大</th></tr></thead>
   <tbody>${rows}</tbody></table>`
       : empty("ChartSpline", "記録を収集中です。")
   }
   ${note("上位に記録された回だけで集計し、各状態で3回未満のときは中央値を表示しません。警告時の増加だけで原因は特定できません。")}`,
    foot: button("new-trigger", "警告を監視", "ShieldCheck", "pressure", "primary"),
  };
}
function consultSubject(a: Advice) {
  return a.owner || a.kind || a.title;
}

export function consultSearchUrl(a: Advice) {
  return `https://www.google.com/search?q=${encodeURIComponent(`macOS ${consultSubject(a)} 軽量化 OR メモリ OR キャッシュ 削減`)}`;
}

export function buildConsultPrompt(a: Advice, s: Snapshot) {
  const owner = consultSubject(a);
  const category =
    a.kind || (a.type === "memory" || a.type === "cpu" ? metricLabel[a.type] : metricLabel.storage);
  const observed = `${a.title}${a.bytes ? `（${size(a.bytes)}）` : ""}`;
  return [
    "次の Mac で、アプリの負荷や容量を減らす方法を調べてください。",
    "",
    `- アプリ: ${owner}`,
    `- Mac: ${s.chip || s.computer || "Mac"}`,
    `- カテゴリ: ${category}`,
    `- 観測された状況: ${observed}`,
    `- 根拠: ${a.reason}`,
    "",
    `${owner} について、macOS で安全にディスク・メモリ・CPU の使用量を減らす方法、軽量な代替アプリやおすすめの設定、安全に実行できる具体的な CLI コマンド、実行時の注意点やトレードオフを教えてください。`,
  ].join("\n");
}

export function consultSheet(a: Advice, s: Snapshot): Sheet {
  const prompt = buildConsultPrompt(a, s);
  const search = consultSearchUrl(a);
  return {
    title: `${consultSubject(a)} の対処法を調べる`,
    body: `<pre class="consult-prompt selectable">${esc(prompt)}</pre>
    <div class="consult-actions">${button("copy-consult", "プロンプトをコピー", "Copy", a.id, "primary")}<a class="button quiet" href="${esc(search)}" target="_blank" rel="noopener noreferrer">${icon("Search", 15)}Web で対処法を検索${icon("ExternalLink", 12)}</a></div>`,
  };
}
export function exportSheet(countItems: number, metric: Metric, axes?: [string, string], plan?: Metric): Sheet {
  const command = plan
    ? "strata report --plan " + plan
    : (metric === "storage" ? "strata report" : "strata live") + (axes ? " --group-by " + axes.join(",") : "");
  const formats = [
    ["text", "概要をコピー", "アプリ別・種類別の上位と提案を日本語でコピーします。"],
    ["json", "AI 用 JSON をコピー", "容量の内訳、使用状況、提案と対象 ID を上位30件まで含めます。"],
    ["file", "JSON ファイルに保存", "各項目のパスを含む詳細レポートを保存します。"],
  ] as const;
  return {
    title: "AI に渡す",
    body: `<p class="spaced">${
      plan
        ? `提案は「${metricLabel[plan]}」に絞ります。スキャンしたストレージの内訳と Mac 全体のメモリ・CPU の状況も含めます。`
        : (metric === "storage"
            ? `選択中の ${count(countItems)} 件の内訳と集計`
            : `選択した ${count(countItems)} プロセスの最新値・両軸の集計と全スキャン結果`) +
          "に、Mac 全体のメモリ・CPU の状況を加えます。"
    }</p>
   ${formats.map(([value, name, detail]) => `<button class="export-row" ${attrs("do-export", value)}><span class="symbol">${icon(value === "file" ? "Download" : value === "json" ? "Braces" : "Clipboard", 20)}</span><span><strong>${name}</strong><small>${detail}</small></span>${icon("ChevronRight", 16)}</button>`).join("")}
   ${note("外部には送信しません。アプリ名やプロジェクト名などが含まれます。共有前に内容を確認してください。")}
   <h3 class="detail-title">ローカルの AI から使う</h3><code class="selectable">${esc(command)}</code>`,
  };
}
