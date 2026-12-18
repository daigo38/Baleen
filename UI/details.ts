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
import { labelCategory, labelConfidence, labelDimensionValue, labelKind, labelOwner, t } from "./i18n";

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
  return filters
    .map((f) =>
      !f.members && f.key === "folder"
        ? tail(f.value)
        : f.members
          ? f.value
          : labelDimensionValue(f.value),
    )
    .join(" × ");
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
    title: t("details.axisTitle", { dim: dimensionNames[v[side]], n: count(keys.length) }),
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
  if (!c) return note(t("details.rescanNote"));
  const values: [string, string | undefined][] = [
    [t("attribution.entity"), labelCategory(entityNames[c.entity])],
    [
      c.entity === "project" ? t("attribution.categoryProject") : t("attribution.categoryApp"),
      c.category ? labelCategory(c.category) : undefined,
    ],
    [t("attribution.workspace"), c.workspace],
    [t("attribution.manager"), c.manager],
    [t("attribution.purpose"), c.purpose ? labelDimensionValue(c.purpose) : undefined],
    [t("attribution.volume"), c.volume],
    [t("attribution.regeneration"), c.regeneration ? labelDimensionValue(c.regeneration) : undefined],
  ];
  return `<section class="attribution">
    <div><strong>${esc(t("attribution.title"))}</strong>${chip(t("attribution.confidence", { value: labelConfidence(c.confidence) }), c.confidence === "高" ? "green" : c.confidence === "中" ? "blue" : "")}</div>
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
  const title = workspace ? c.workspace : labelOwner(item.owner);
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
  return `<section class="linked-resources"><header><b class="truncate">${esc(t("resources.whole", { title }))}</b>
    <span>${s.live ? (rows.length ? esc(t("resources.related", { n: count(rows.length) })) : esc(t("resources.noProcess"))) : esc(t("resources.measuring"))}</span></header>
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
  return `<div class="file-ages"><div class="panel-title"><b>${esc(t("fileAges.title"))}</b><span>${t("fileAges.30plus", { value: `<strong>${size(inactive)}</strong>` })}</span></div>
   ${quantities(bins, sum)}
   <div class="age-legend">${bins.map((b) => `<div><span><i style="background:${b.color}"></i>${esc(b.label)}</span><b>${size(b.value)}</b></div>`).join("")}</div>
 </div>`;
}
function processes(list: ProcessRow[], s: Snapshot, metric: Metric) {
  const value = (p: ProcessRow) => (metric === "cpu" ? p.cpu || 0 : p.memory);
  return [...list]
    .sort((a, b) => value(b) - value(a))
    .map(
      (p) =>
        `<button class="dir-row" ${attrs("process", p.pid + "-" + p.start)}>${ownerIcon(p.owner, s.icons, false, 26)}
      <span class="truncate"><b class="truncate">${esc(p.name)}</b><small>${esc(t("processes.pidRole", { pid: p.pid, role: labelDimensionValue(p.role) }))}</small></span>
      <span>${esc(format(value(p), metric))}</span>${icon("ChevronRight", 14)}</button>`,
    )
    .join("");
}
export function compactRows(list: DataItem[], omitOwner = false) {
  return list
    .map(
      (i) => `<button class="dir-row" ${attrs("item", i.id)}>
  ${badge(i.kind)}
  <span class="truncate"><b class="truncate">${esc(i.name)}</b><small class="truncate">${omitOwner ? "" : esc(labelOwner(i.owner)) + "　·　"}${i.accessed ? esc(t("compact.accessed", { relative: relative(i.accessed) })) : esc(t("compact.noAccess"))}</small></span>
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
      ) => {
        const label = g.members ? g.label : labelDimensionValue(g.label);
        return `<button class="bar-row" data-text="${esc(label + " " + (labels.get(g.key) ?? ""))}" ${attrs(isLeft ? "sub-left" : "sub-right", g.key)}>
      ${axisIcon(key, g.key, s, i)}
      <span><b class="truncate">${esc(shorten(label, s.home))}</b><span class="meter"><i style="width:${Math.min(100, (g.value / max) * 100)}%;--ink:${shade(g.key, i)}"></i></span></span>
      ${labels.has(g.key) ? `<small class="member-category truncate">${esc(labels.get(g.key))}</small>` : ""}
      <strong>${esc(format(g.value, metric))}</strong>${icon("ChevronRight", 14)}</button>`;
      },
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
      ? t("inspect.unknownKind")
      : kind?.endsWith(" 形式")
        ? t("inspect.formatKind")
        : "";
  const bars = showGroup
    ? `<h3 class="detail-title">${esc(t("inspect.byDimension", { dim: dimensionNames[key] }))}</h3>
   ${quantities(
     subgroups.map((g, i) => ({
       value: g.value,
       label: g.members ? g.label : labelDimensionValue(g.label),
       color: color(g, i),
     })),
     sel.part,
   )}
   ${subgroups.length > 10 ? `<label class="search in-panel">${icon("Search", 15)}<input type="search" placeholder="${esc(t("inspect.filterName"))}" id="group-search"></label>` : ""}
   ${memberRows(subgroups, key, labels, s, metric, isLeft)}`
    : "";
  const { last, uses } = owner ? appUse(s, owner) : { last: 0, uses: 0 };
  const recentAccess = rows.reduce((n, i) => Math.max(n, i.accessed || 0), 0);
  const days = daysAcross(rows);
  const usage =
    owner || storage
      ? `<div class="key-values">
    ${storage ? infoRow(t("inspect.lastAccess"), fmtDate(recentAccess)) : ""}
    ${storage && days != null ? infoRow(t("inspect.activeDays"), t("inspect.daysValue", { n: days })) : ""}
    ${last ? infoRow(t("inspect.appLastUse"), fmtDate(last)) : ""}
    ${uses ? infoRow(t("inspect.activations"), t("inspect.countTimes", { n: count(uses) })) : ""}
  </div>`
      : "";
  const list = isGroup
    ? ""
    : storage
      ? compactRows(rows.slice(0, limit), !!owner)
      : processes(procs, s, metric);
  const n = storage ? rows.length : procs.length;
  const add = storage ? rows.filter((i) => i.cleanup) : [];
  const foot = `${allowFocus ? button("focus-map", t("inspect.focusMap"), "Filter", undefined, "primary") : ""}
    ${storage && add.length && !isGroup ? button("add-lens", t("inspect.addLens", { n: add.length }), "Plus") : ""}
    ${!storage && !isGroup && owner ? button("rule-owner", t("inspect.cpuAutomation"), "ShieldCheck", owner) : ""}
    ${storage && !isGroup && scope && (owner || kind) ? button("monitor-selection", t("inspect.monitorStorage"), "Bell", kind || "") : ""}`;
  return {
    title: sel.title,
    style: "wide",
    body: `<div class="facts">
    ${stat(metricLabel[metric], format(sel.part, metric))}${stat(t("inspect.shareTitle", { scope: sel.relativeTo || t("inspect.allShown") }), sel.sum ? percent((100 * sel.part) / sel.sum) : "—")}
    ${stat(storage ? t("inspect.items") : t("inspect.processes"), t("inspect.countItems", { n: count(n) }))}
  </div>
  ${explanation ? `<div class="note">${icon("Info", 15)}<span>${esc(explanation)}</span></div>` : ""}
  ${!isGroup ? related + usage : ""}${storage && !isGroup ? fileAges(rows) : ""}${bars}
  ${
    isGroup
      ? ""
      : `<div class="detail-head"><h3>${esc(storage ? t("inspect.breakdown") : t("inspect.processList"))}</h3></div>
    <div class="dir-list">${list}</div>${storage && rows.length > limit ? button("more-selection", t("inspect.showMore"), "ChevronDown", undefined, "quiet") : ""}`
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
    const status = seen ? t("item.accessedRecord") : t("model.noRecord");
    return `<i class="${seen ? "fill" : ""}" title="${esc(fmtDate(date, false))}　${esc(status)}"></i>`;
  }).join("");
  const isFolder = item.identity?.isDir === true;
  const mayClean = !!item.cleanup;
  const warning = condition(item);
  const action = mayClean
    ? `${button("review-one", t("item.reviewBeforeMove"), "Trash2", item.id, "primary")}${button("basket", t(selected ? "item.basketSelected" : "item.basketAdd"), selected ? "Check" : "Plus", item.id)}`
    : "";
  const details = `<div class="item-lead">${ownerIcon(item.owner, s.icons, false, 42)}
    <span class="truncate"><b class="truncate">${esc(labelOwner(item.owner))}</b><small>${esc(labelKind(item.kind))}</small></span>
    ${chip(labelDimensionValue(mayClean ? "整理可能" : "確認のみ"), mayClean ? "green" : "")}</div>${paths(s, item.path)}
    <div class="inline-buttons">${button("reveal", t("item.revealFinder"), "FolderOpen", item.id, "quiet")}
       ${isFolder ? button("inspect", t("item.folderContents"), "List", item.id, "quiet") : ""}</div>
    <div class="facts">${stat(t("item.onDisk"), size(item.bytes, true))}${stat(t("item.fileCount"), count(item.files))}${stat(t("item.deltaSinceLast"), item.delta != null ? (item.delta > 0 ? "+" : "") + size(item.delta) : t("item.notCompared"))}</div>
    ${item.partial ? note(t("item.warnUnread")) : ""}
    ${item.shared ? note(t("item.sharedNote", { size: size(item.shared) })) : ""}
    ${item.errors ? note(t("item.errorNote", { n: item.errors }), true) : ""}
    ${attribution(item)}${resourceStrip(item, s)}
    <h3 class="detail-title">${esc(t("item.usageClues"))}</h3>
    <div class="key-values">${infoRow(t("inspect.lastAccess"), fmtDate(item.accessed))}
      ${infoRow(t("item.lastModified"), fmtDate(item.modified))}${infoRow(t("inspect.appLastUse"), fmtDate(appLast))}
      ${infoRow(t("inspect.activations"), activations ? t("inspect.countTimes", { n: count(activations) }) : t("model.noRecord"))}
      ${item.useCount != null ? infoRow(t("item.spotlightUses"), t("inspect.countTimes", { n: count(item.useCount) })) : ""}
    </div>
    <div class="day-strip"><div><span>${esc(t("item.recentDays"))}</span><b>${esc(seen ? t("inspect.daysValue", { n: item.days }) : t("model.noRecord"))}</b></div>
      ${item.dayMask != null ? `<div class="activity-days">${activity}</div><div class="activity-scale"><span>${esc(t("item.daysAgo", { n: 29 }))}</span><span>${esc(t("item.scanDay"))}</span></div>` : ""}
      ${seen && item.files > 1 ? `<p>${esc(t("item.recentFiles", { files: count(item.files), recent: count(item.recent) }))}</p>` : ""}
    </div>
    ${item.files > 1 ? fileAges([item]) : ""}
    <h3 class="detail-title">${esc(t("item.impact"))}</h3><p>${esc(warning)}</p>
    ${mayClean && d != null && d < 7 ? note(t("item.recentWarn"), true) : ""}
    <div class="inline-buttons">${button("monitor-selection", t("item.monitor"), "Bell", item.kind, "quiet")}
    ${button("ignore", t(ignored ? "item.restoreSuggestion" : "item.excludeSuggestion"), ignored ? "RotateCcw" : "Minus", item.id, "quiet")}</div>`;
  return { title: item.name, body: details, foot: action };
}
export function folderSheet(contents: Contents, s: Snapshot, limit: number, idle: number): Sheet {
  const item = s.scan?.items.find((i) => i.id === contents.itemID);
  if (!item) return { title: t("folder.detailTitle"), body: empty("Info", t("folder.notFound")) };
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
        `<button class="${idle === days ? "on" : ""}" ${attrs("folder-age", days)}>${esc(days ? t("folder.overDays", { days }) : t("common.all"))}</button>`,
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
        <small>${esc(idle ? t("folder.wholeSize", { size: size(f.bytes) }) : t("folder.lastAccess", { relative: relative(f.accessed) }))}　·　${esc(t("folder.totalFiles", { n: count(f.files) }))}</small></span>
      <span>${size(amount)}</span>${icon(f.directory ? "ChevronRight" : "ArrowUpRight", 14)}
    </button>${glyphButton("reveal-child", t("item.revealFinder"), "FolderOpen", i)}
  </div>`,
    )
    .join("");
  return {
    title: t("folder.contentsTitle"),
    style: "wide",
    body: `<div class="crumbs">${crumbs}</div>
   <div class="panel-title folder-filters"><b>${esc(t("folder.filters"))}</b><div class="segment">${segments}</div></div>
   <div class="facts">${stat(idle ? t("folder.matchingTotal") : t("folder.total"), size(total(data, (r) => r.amount)))}${stat(t("folder.directChildren"), t("inspect.countItems", { n: count(data.length) }))}${stat(t("folder.readErrors"), t("inspect.countItems", { n: contents.skipped }))}</div>
   ${item.partial ? chip(t("folder.onlyKind", { kind: labelKind(item.kind) })) : ""}
   ${rows || empty("Folder", t("folder.empty"))}
   ${limit < data.length ? button("more-folder", t("folder.showMore"), "ChevronDown", undefined, "quiet") : ""}`,
    foot: button("reveal-here", t("folder.showFinder"), "FolderOpen"),
  };
}

export function processSheet(row: ProcessRow, s: Snapshot): Sheet {
  const ago = s.usage.last[row.owner],
    frequency = s.usage.counts[row.owner];
  const key = row.pid + "-" + row.start;
  const limit = s.limits.find((l) => l.pid === row.pid && l.start === row.start);
  const adjust = limit
    ? button("reset", t("process.restorePriority"), "RotateCcw", key, "primary")
    : row.adjustable
      ? button("confirm-lower", t("process.lowerPriority"), "Gauge", key, "primary")
      : "";
  return {
    title: row.name,
    body: `<div class="item-lead">${ownerIcon(row.owner, s.icons, false, 40)}<div class="truncate">
    <b class="truncate">${esc(labelOwner(row.owner))}</b><small>${esc(labelDimensionValue(row.role))}</small></div>${limit ? chip(t("process.priorityAdjusted"), "violet") : ""}</div>
    <div class="facts">${stat(t("process.memoryEstimate"), size(row.memory))}${stat("CPU", percent(row.cpu))}${stat("PID", String(row.pid))}</div>
    <div class="key-values">${infoRow(t("process.started"), fmtDate(Math.floor(row.start / 1e6)))}
      ${infoRow(t("process.parent"), String(row.parent))}${infoRow(t("process.lastForeground"), fmtDate(ago))}
      ${infoRow(t("inspect.activations"), frequency ? t("inspect.countTimes", { n: count(frequency) }) : t("model.noRecord"))}
      ${limit ? infoRow(t("process.restoreAt"), fmtDate(limit.until)) : ""}</div>
    ${attribution(row)}${resourceStrip(row, s)}
    <h3 class="detail-title">${esc(t("process.actions"))}</h3>
    ${!row.terminable && !row.adjustable ? note(t("process.systemNote")) : ""}
    <div class="inline-buttons">${button("rule-owner", t("process.cpuAutomation"), "ShieldCheck", row.owner, "quiet")}
    </div>`,
    foot: adjust + (row.terminable ? button("confirm-quit", t("process.quitApp"), "Power", key) : ""),
  };
}

export function processQuestion(row: ProcessRow, lower: boolean): Sheet {
  const id = row.pid + "-" + row.start;
  return {
    title: lower ? t("processQuestion.lowerTitle") : t("processQuestion.quitTitle"),
    body: `<h3>${esc(labelOwner(row.owner))} · PID ${row.pid}</h3><p class="spaced">${esc(row.name)}　${size(row.memory)}　CPU ${esc(percent(row.cpu))}</p>
    ${note(lower ? t("processQuestion.lowerNote") : t("processQuestion.quitNote"), !lower)}`,
    foot:
      button("back", t("common.cancel")) +
      button(
        lower ? "lower" : "quit",
        lower ? t("processQuestion.lowerButton") : t("processQuestion.quitButton"),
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
   ${line.item.shared ? `<small>${esc(t("review.sharedNote", { size: size(line.item.shared) }))}</small>` : ""}</div>`,
    )
    .join("");
  const submit = review.canProceed
    ? button("trash", t("review.trash"), "Trash2", undefined, "danger")
    : ok.length
      ? button("review-again", t("review.recheckOk", { n: ok.length }), "RefreshCw", undefined, "primary")
      : "";
  return {
    title: t("review.beforeTrash"),
    body: `<div class="facts">${stat(t("review.selectedSize"), size(review.bytes))}${stat(t("review.checked"), t("review.checkedFraction", { ok: ok.length, total: review.lines.length }))}</div>
   ${note(t("review.trashNote"), true)}
   ${rows}${!review.canProceed ? note(t("review.blockedNote"), true) : ""}`,
    foot: button("close", t("common.cancel")) + submit,
  };
}
export function selectionReview(items: DataItem[], s: Snapshot, checked: Set<string>): Sheet {
  const selected = items.filter((x) => checked.has(x.id));
  const bytes = total(selected, (i) => i.bytes);
  const rows = items
    .map(
      (
        i,
      ) => `<div class="check-entry"><input type="checkbox" aria-label="${esc(t("selection.checkAria", { name: i.name }))}" data-check="${i.id}" ${checked.has(i.id) ? "checked" : ""}>
   <button ${attrs("item", i.id)} class="dir-row">${badge(i.kind)}<span class="truncate"><b class="truncate">${esc(labelOwner(i.owner))}　·　${esc(i.name)}</b>
   <small class="truncate">${esc(shorten(i.path, s.home))}</small><small>${esc(t("compact.accessed", { relative: relative(i.accessed) }))}　·　${esc(t("details.lastModifiedRelative", { relative: relative(i.modified) }))}</small></span>
   <span>${size(i.bytes)}</span>${icon("ChevronRight", 14)}</button></div>`,
    )
    .join("");
  return {
    title: t("selection.title"),
    style: "wide",
    body: `<div class="facts">${stat(t("selection.selected"), t("selection.selectedFraction", { n: selected.length, total: items.length }))}${stat(t("selection.size"), size(bytes))}</div>
   <p class="spaced">${esc(items.every((i) => !!i.cleanup) ? t("selection.noteAllClean") : t("selection.noteSome"))}</p>${rows}`,
    foot:
      button("close", t("common.cancel")) +
      (selected.length
        ? button("review-checked", t("selection.reviewChecked"), "ArrowRight", undefined, "primary")
        : ""),
  };
}

function storageKindLabel(kind: ExternalStorageKind) {
  return kind === "cloud" ? t("storage.cloud") : t("storage.ssd");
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
      ${glyphButton("remove-external-storage", t("external.unregister"), "X", st.id)}
      <label class="storage-symlink"><input type="checkbox" data-action="toggle-external-storage-symlink" data-value="${esc(st.id)}" ${st.symlink ? "checked" : ""}>${esc(t("settings.keepSymlink"))}</label>
    </div>`,
    )
    .join("");
  const candidateRows = candidates
    .map(
      (d) => `<div class="storage-row">
      <span class="storage-icon ${d.kind === "cloud" ? "cloud" : ""}">${storageIcon(d.kind)}</span>
      <div class="truncate"><b class="truncate">${esc(d.name)}</b><small class="selectable truncate">${esc(shorten(d.path, s.home))}</small></div>
      ${d.kind === "cloud" ? chip(t(d.supportsEvict ? "external.onlineEvict" : "external.syncFolder"), d.supportsEvict ? "green" : "") : ""}
      ${d.free != null ? `<small class="storage-free">${esc(t("external.free", { size: size(d.free) }))}</small>` : ""}
      <button class="button" data-action="register-detected-storage" data-value="${esc(d.path)}" data-kind="${d.kind}" data-name="${esc(d.name)}">${esc(t("external.register"))}</button>
    </div>`,
    )
    .join("");
  const guide =
    kind === "ssd"
      ? {
          title: t("external.ssdTitle"),
          points: [t("external.ssdPoint1"), t("external.ssdPoint2"), t("external.ssdPoint3")],
        }
      : {
          title: t("external.cloudTitle"),
          points: [t("external.cloudPoint1"), t("external.cloudPoint2"), t("external.cloudPoint3")],
        };
  const body = `${
    pendingCount > 0 ? note(t("external.pendingNote", { n: pendingCount })) : ""
  }
  ${
    registeredRows
      ? `<h3 class="detail-title">${esc(t("external.registeredTitle"))}</h3><div class="storage-list">${registeredRows}</div>`
      : ""
  }
  <div class="segment storage-tabs" role="tablist" aria-label="${esc(t("external.kindAria"))}">
    <button class="${kind === "ssd" ? "on" : ""}" data-action="external-storage-tab" data-value="ssd" aria-pressed="${kind === "ssd"}">${icon("HardDrive", 15)}${esc(t("storage.ssd"))}</button>
    <button class="${kind === "cloud" ? "on" : ""}" data-action="external-storage-tab" data-value="cloud" aria-pressed="${kind === "cloud"}">${icon("Cloud", 15)}${esc(t("storage.cloud"))}</button>
  </div>
  <section class="storage-guide">
    <h3>${icon(kind === "cloud" ? "Cloud" : "HardDrive", 17)}${esc(guide.title)}</h3>
    <ul>${guide.points.map((point) => `<li>${esc(point)}</li>`).join("")}</ul>
  </section>
  ${
    candidateRows
      ? `<h3 class="detail-title">${esc(t("external.detected", { kind: storageKindLabel(kind) }))}</h3><div class="storage-list">${candidateRows}</div>`
      : kind === "cloud"
        ? note(t("external.cloudMissing"))
        : ""
  }`;
  return {
    title: t("external.title"),
    body,
    foot:
      button("close", t("common.close")) +
      button(
        "pick-external-storage",
        kind === "ssd" ? t("external.pickSsd") : t("external.pickCloud"),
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
    ? note(t("offload.noStorage"))
    : storages.length === 1
      ? `<div class="offload-target">
          <span class="storage-icon ${target.kind === "cloud" ? "cloud" : ""}">${storageIcon(target.kind)}</span>
          <div class="truncate"><b class="truncate">${esc(t("offload.destination", { name: target.name }))}</b><small class="selectable truncate">${esc(shorten(target.path, s.home))}</small></div>
          ${target.symlink ? chip(t("offload.keepLink"), "blue") : ""}
          ${chip(storageKindLabel(target.kind), storageKindTone(target.kind))}
          ${button("external-storage-sheet", t("offload.changeSettings"), "Settings2", undefined, "quiet")}
        </div>`
      : `<div class="detail-head"><h3>${esc(t("offload.destinationTitle"))}</h3>${button("external-storage-sheet", t("offload.manage"), "Settings2", undefined, "quiet")}</div>
        <div class="storage-choices">${storages
          .map(
            (st) => `<button class="storage-choice ${st.id === target?.id ? "on" : ""}" data-action="select-offload-storage" data-value="${st.id}" aria-pressed="${st.id === target?.id}">
              <span class="storage-icon ${st.kind === "cloud" ? "cloud" : ""}">${storageIcon(st.kind)}</span>
              <span class="truncate"><b class="truncate">${esc(st.name)}</b><small class="selectable truncate">${esc(shorten(st.path, s.home))}</small></span>
              ${st.symlink ? chip(t("offload.keepLink"), "blue") : ""}
              ${chip(storageKindLabel(st.kind), storageKindTone(st.kind))}
            </button>`,
          )
          .join("")}</div>`;
  const rows = items
    .map(
      (i) => `<div class="check-entry"><input type="checkbox" aria-label="${esc(t("selection.checkAria", { name: i.name }))}" data-check="${i.id}" ${checked.has(i.id) ? "checked" : ""}>
   <button ${attrs("item", i.id)} class="dir-row">${badge(i.kind)}<span class="truncate"><b class="truncate">${esc(labelOwner(i.owner))}　·　${esc(i.name)}</b>
   <small class="truncate">${esc(shorten(i.path, s.home))}</small><small>${esc(t("compact.accessed", { relative: relative(i.accessed) }))}　·　${esc(t("details.lastModifiedRelative", { relative: relative(i.modified) }))}</small></span>
   <span>${size(i.bytes)}</span>${icon("ChevronRight", 14)}</button></div>`,
    )
    .join("");
  const submit =
    target && selected.length
      ? button("run-offload", t("offload.run", { name: target.name }), "HardDrive", undefined, "primary")
      : "";
  return {
    title: t("offload.title"),
    style: "wide",
    body: `${destination}
   <div class="facts">${stat(t("selection.selected"), t("selection.selectedFraction", { n: selected.length, total: items.length }))}${stat(t("selection.size"), size(bytes))}</div>
   ${note(
     target?.kind === "cloud"
       ? target.symlink
         ? t("offload.noteCloudLink")
         : t("offload.noteCloud")
       : target?.symlink
         ? t("offload.noteSsdLink")
         : t("offload.noteSsd"),
   )}
   ${rows}`,
    foot: button("close", t("common.cancel")) + submit,
  };
}

export function scopeSheet(s: Snapshot, v: ViewState, selected: DataItem[]): Sheet {
  const scan = s.scan,
    live = s.live;
  if (v.metric === "storage") {
    if (!scan)
      return { title: t("scope.scanScope"), body: empty("HardDrive", t("scope.notReady")) };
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
        { label: t("scope.target"), value: all, color: "var(--blue)" },
        { label: t("scope.other"), value: other, color: "#a7b1c6" },
        { label: t("scope.free"), value: actual, color: "var(--track)" },
      ],
      d.total,
    )}
    <div class="key-values">${infoRow(t("scope.scannedSize"), size(all))}${infoRow(t("scope.otherSize"), size(other))}${infoRow(t("scope.freeSize"), size(actual))}</div></div>`;
      })
      .join("");
    const folders = scan.roots.map((path) => `<li>${esc(shorten(path, s.home))}</li>`).join("");
    return {
      title: t("scope.scanScope"),
      body: `<p>${esc(t("scope.scannedAt", { date: fmtDate(scan.at), seconds: fixed(scan.elapsed / 1000) }))}</p>
   ${disks}
   <div class="facts">${stat(t("scope.currentFilter"), size(total(selected, (i) => i.bytes)))}${stat(t("scope.scannedFiles"), count(scan.files))}${stat(t("scope.readErrors"), count(scan.skipped))}</div>
   ${note(t("scope.hardlinkNote"))}
   <p class="spaced">${esc(t("scope.linksNote", { n: count(scan.links) }))}</p>
   ${scan.unavailable.length ? note(t("scope.unavailable", { paths: scan.unavailable.map((path) => shorten(path, s.home)).join("、") }), true) : ""}
   <details><summary>${esc(t("scope.roots", { n: scan.roots.length }))}</summary><ul class="path-list selectable">${folders}</ul></details>`,
      foot:
        button("page", t("scope.openSettings"), "Settings", "settings") +
        button("add-folder", t("scope.addFolder"), "FolderPlus", undefined, "primary"),
    };
  }
  return {
    title: t("scope.readingTitle"),
    body: `<h3>${esc(t("scope.memoryHeading"))}</h3><p class="spaced">${esc(t("scope.memoryBody"))}</p>
   <h3>${esc(t("scope.cpuHeading"))}</h3><p class="spaced">${esc(t("scope.cpuBody"))}</p>
   ${note(t("scope.skippedNote", { n: live?.skipped ?? 0 }))}
   <p class="spaced">${esc(t("scope.samplingBody"))}</p>
   <p>${esc(t("scope.classificationBody"))}</p>`,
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
      return `<tr><td><button class="link truncate" ${attrs("historical-owner", g.owner)}>${esc(labelOwner(g.owner))}</button></td><td>${a ? size(a) : "—"}</td><td>${b ? size(b) : "—"}</td>
   <td class="${d && d > 0 ? "orange" : ""}">${d != null ? (d > 0 ? "+" : "") + size(d) : "—"}</td>
   <td title="${esc(fmtDate(g.peakAt))}">${size(g.peak)}</td></tr>`;
    })
    .join("");
  return {
    title: t("evidence.title"),
    style: "wide",
    body: `<p>${esc(t("evidence.source", { status: statusText(s), source: e.source }))}</p>
   <div class="facts">${stat(t("evidence.normal"), t("evidence.times", { n: count(e.normal) }))}${stat(t("evidence.warning"), t("evidence.times", { n: count(e.warning) }))}${stat(t("evidence.critical"), t("evidence.times", { n: count(e.critical) }))}</div>
   ${
     rows
       ? `<h3 class="detail-title">${esc(t("evidence.tableTitle"))}</h3>
   <table class="evidence"><thead><tr><th>${esc(t("evidence.app"))}</th><th>${esc(t("evidence.normal"))}</th><th>${esc(t("evidence.warnCritical"))}</th><th>${esc(t("evidence.diff"))}</th><th>${esc(t("evidence.peak"))}</th></tr></thead>
   <tbody>${rows}</tbody></table>`
       : empty("ChartSpline", t("evidence.collecting"))
   }
   ${note(t("evidence.note"))}`,
    foot: button("new-trigger", t("evidence.monitor"), "ShieldCheck", "pressure", "primary"),
  };
}
function consultSubject(a: Advice) {
  return a.owner ? labelOwner(a.owner) : a.kind ? labelKind(a.kind) : a.title;
}

export function consultSearchUrl(a: Advice) {
  return `https://www.google.com/search?q=${encodeURIComponent(t("consult.searchQuery", { subject: consultSubject(a) }))}`;
}

export function buildConsultPrompt(a: Advice, s: Snapshot) {
  const owner = consultSubject(a);
  const category =
    a.kind
      ? labelKind(a.kind)
      : a.type === "memory" || a.type === "cpu"
        ? metricLabel[a.type]
        : metricLabel.storage;
  const observed = a.bytes
    ? t("consult.observedValue", { title: a.title, size: size(a.bytes) })
    : a.title;
  return [
    t("consult.promptIntro"),
    "",
    t("consult.promptApp", { owner }),
    t("consult.promptMac", { mac: s.chip || s.computer || "Mac" }),
    t("consult.promptCategory", { category }),
    t("consult.promptObserved", { observed }),
    t("consult.promptReason", { reason: a.reason }),
    "",
    t("consult.promptAsk", { owner }),
  ].join("\n");
}

export function consultSheet(a: Advice, s: Snapshot): Sheet {
  const prompt = buildConsultPrompt(a, s);
  const search = consultSearchUrl(a);
  return {
    title: t("consult.sheetTitle", { subject: consultSubject(a) }),
    body: `<pre class="consult-prompt selectable">${esc(prompt)}</pre>
    <div class="consult-actions">${button("copy-consult", t("consult.copyPrompt"), "Copy", a.id, "primary")}<a class="button quiet" href="${esc(search)}" target="_blank" rel="noopener noreferrer">${icon("Search", 15)}${esc(t("consult.webSearch"))}${icon("ExternalLink", 12)}</a></div>`,
  };
}
export function exportSheet(countItems: number, metric: Metric, axes?: [string, string], plan?: Metric): Sheet {
  const command = plan
    ? "strata report --plan " + plan
    : (metric === "storage" ? "strata report" : "strata live") + (axes ? " --group-by " + axes.join(",") : "");
  const formats = [
    ["text", t("export.textTitle"), t("export.textDetail")],
    ["json", t("export.jsonTitle"), t("export.jsonDetail")],
    ["file", t("export.fileTitle"), t("export.fileDetail")],
  ] as const;
  return {
    title: t("export.title"),
    body: `<p class="spaced">${
      plan
        ? esc(t("export.planIntro", { metric: metricLabel[plan] }))
        : esc(
            (metric === "storage"
              ? t("export.storageIntro", { n: count(countItems) })
              : t("export.processIntro", { n: count(countItems) })) + t("export.suffix"),
          )
    }</p>
   ${formats.map(([value, name, detail]) => `<button class="export-row" ${attrs("do-export", value)}><span class="symbol">${icon(value === "file" ? "Download" : value === "json" ? "Braces" : "Clipboard", 20)}</span><span><strong>${esc(name)}</strong><small>${esc(detail)}</small></span>${icon("ChevronRight", 16)}</button>`).join("")}
   ${note(t("export.note"))}
   <h3 class="detail-title">${esc(t("export.localAi"))}</h3><code class="selectable">${esc(command)}</code>`,
  };
}
