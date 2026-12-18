import type { Metric, Snapshot, ViewState, FilterKey } from "./schema";
import type { Box, Grid, Segment, Side } from "./model";
import { count, dimensionNames, format, layout, percent, shorten, tail, total } from "./model";
import { attrs, badge, esc, icon, ownerIcon, shade } from "./visual";
import { labelCategory, labelDimensionValue, t } from "./i18n";

const leftColors = ["#526ff9", "#9672e7", "#2fbbbe", "#ec9a40", "#ec7094", "#53b788", "#5894e4", "#a2afc7"];
function displayLabel(node: Segment) {
  return node.members ? node.label : labelDimensionValue(node.label);
}
function nameFor(node: Segment, axis: FilterKey, all: Segment[]) {
  const display = displayLabel(node);
  if (node.family === "アプリ" && display !== labelCategory(node.family))
    return t("diagram.appGroup", { name: display });
  if (axis !== "folder" || node.members) return display;
  const parts = display.split("/");
  const same = all.filter((a) => !a.members && a.key !== node.key && tail(displayLabel(a)) === tail(display));
  if (!same.length) return tail(display);
  for (let i = 2; i <= parts.length; i++) {
    const suffix = parts.slice(-i).join("/");
    if (!same.some((a) => displayLabel(a).endsWith("/" + suffix))) return suffix;
  }
  return display;
}
export function axisIcon(key: FilterKey, label: string, s: Snapshot, i: number, sz = 24) {
  if (key === "owner" || key === "project" || key === "workspace" || key === "folder")
    return ownerIcon(label, s.icons, key !== "owner", sz);
  if (key === "volume") return `<span class="kind-icon" style="--ink:var(--blue)">${icon("HardDrive", 16)}</span>`;
  return badge(label, i, sz > 25 ? 16 : 15);
}
export function segmentLabel(node: Segment) {
  if (!node.members) return displayLabel(node);
  const family = node.family ? labelCategory(node.family) : "";
  return family && family !== node.label
    ? t("diagram.segmentFamily", { family, label: node.label, count: count(node.members.length) })
    : t("diagram.segment", { label: node.label, count: count(node.members.length) });
}
function tipFor(node: Segment, data: Grid, metric: Metric, home: string) {
  const value = format(node.value, metric);
  if (node.members) {
    const examples = node.members
      .slice(0, 3)
      .map((k) => shorten(labelDimensionValue(k), home))
      .join(t("diagram.listSep"));
    return `${segmentLabel(node)}　${value}　${percent((100 * node.value) / data.sum)}\n${examples}${node.members.length > 3 ? "…" : ""}`;
  }
  return `${shorten(displayLabel(node), home)}　${value}　${percent((node.value / data.sum) * 100)}`;
}
function cellTip(data: Grid, left: number, right: number, metric: Metric, home: string, v: number) {
  const row = data.left[left],
    col = data.right[right];
  return t("diagram.cellTip", {
    row: shorten(segmentLabel(row), home),
    col: shorten(segmentLabel(col), home),
    value: format(v, metric),
    percent: percent((v / data.sum) * 100),
  });
}
export function viewModes(v: ViewState) {
  const modes = [
    ["flow", "diagram.modeFlow", "Flow"],
    ["matrix", "diagram.modeMatrix", "Grid2x2"],
    ["list", "diagram.modeList", "List"],
  ] as const;
  const toggles = modes
    .map(
      ([m, title, n]) =>
        `<button class="${m === v.mode ? "on" : ""}" aria-pressed="${m === v.mode}" ${attrs("mode", m)}>${icon(n, 15, 1.95)} ${esc(t(title))}</button>`,
    )
    .join("");
  return `<div class="segment" role="group" aria-label="${esc(t("diagram.modeGroupAria"))}">${toggles}</div>`;
}

function axes(view: ViewState, data: Grid, pager: string, members?: ChartOptions["members"]) {
  const control = (side: Side) => {
    const axis = dimensionNames[view[side]];
    const n = total(data[side], (s) => s.members?.length ?? 1);
    const expand =
      members?.side === side
        ? `<button class="member-mode" ${attrs("member-mode")} data-tip="${esc(t(members.individual ? "diagram.memberTipGroup" : "diagram.memberTipIndividual", { axis }))}">${icon(members.individual ? "Layers" : "List", 14)}${esc(t(members.individual ? "diagram.memberGroup" : "diagram.memberIndividual"))}</button>`
        : "";
    return `<div class="axis-control ${side}">
      <button ${attrs("axis", side)} aria-label="${esc(t("diagram.axisAria", { side: t(side === "left" ? "diagram.left" : "diagram.right"), axis }))}">${esc(axis)}${icon("ChevronDown", 14)}</button>
      ${n > 1 ? `<button class="axis-count" ${attrs("axis-list", side)} aria-label="${esc(t("diagram.axisListAria", { axis, n: count(n) }))}" data-tip="${esc(t("diagram.axisListTip", { axis }))}">${esc(t("diagram.allCount", { n: count(n) }))}${icon("ChevronRight", 12)}</button>` : ""}
      ${expand}
    </div>`;
  };
  return `<div class="axes">${control("left")}${pager}${control("right")}</div>`;
}

function tint(node: Segment, side: Side, index: number) {
  return node.members
    ? shade(node.label, index)
    : side === "left"
      ? leftColors[index % leftColors.length]
      : shade(node.key, index);
}

type ChartOptions = {
  idPrefix?: string;
  fullGrid?: Grid;
  controls?: string;
  height?: number;
  members?: { side: Side; individual: boolean };
};

export function diagram(grid: Grid, snap: Snapshot, view: ViewState, options: ChartOptions = {}) {
  const content =
    view.mode === "matrix"
      ? matrix(grid, snap, view, options.height)
      : { body: flow(grid, snap, view, options), controls: [] };
  const inline = !options.controls && content.controls.length === 1;
  const controls = (options.controls ?? "") + (inline ? "" : content.controls.join(""));
  return `${axes(view, options.fullGrid ?? grid, inline ? content.controls[0] : "", options.members)}${controls ? `<div class="chart-controls">${controls}</div>` : ""}${content.body}`;
}

// Use the same identity, badge and click target for a flow node and its matrix header.
function axisNode(data: Grid, snap: Snapshot, view: ViewState, side: Side, i: number, size: number) {
  const node = data[side][i];
  const color = tint(node, side, i);
  const amount = format(node.value, view.metric);
  const symbol = node.members
    ? badge(node.family ?? node.label, i, 16)
    : axisIcon(view[side], node.key, snap, i, size);
  const name = `<span class="node-title truncate">${esc(nameFor(node, view[side], data[side]))}</span>`;
  const countBadge = node.members
    ? `<span class="node-count">${count(node.members.length)}${icon("ChevronRight", 10, 2.2)}</span>`
    : "";
  const target = `aria-label="${esc(segmentLabel(node) + " " + amount)}" data-${side}="${i}" ${attrs("node", side + i)} data-tip="${esc(tipFor(node, data, view.metric, snap.home))}"`;
  const content =
    view.mode === "matrix" && side === "right"
      ? `<span class="column-symbol">${symbol}${countBadge}</span>${name}`
      : symbol + name + countBadge;
  return { content, target, color, amount, classes: side + (node.members ? " group-node" : "") };
}

function flow(grid: Grid, snap: Snapshot, view: ViewState, options: ChartOptions) {
  const height =
    grid.left.length <= 4 && grid.right.length <= 4
      ? 232
      : Math.max(328, Math.min(460, Math.round(window.innerHeight * 0.416)));
  const f = layout(grid, options.height ?? height);
  function nodes(side: "left" | "right", values: Box[]) {
    return values
      .map((n, i) => {
        const { content, target, color, amount, classes } = axisNode(grid, snap, view, side, i, f.dense ? 25 : 29);
        return `<button class="node ${classes}" style="--y:${n.y + n.h / 2}px;--h:${n.h}px;--ink:${color}" ${target}>
        <span class="stem"></span><span class="node-inner">${content}<span class="node-value">${esc(amount)}</span></span>
      </button>`;
      })
      .join("");
  }
  const gradients: string[] = [];
  const ribbons = f.bands
    .map((b, i) => {
      const l = grid.left[b.left],
        r = grid.right[b.right];
      const c1 = tint(l, "left", b.left),
        c2 = tint(r, "right", b.right);
      const gid = (options.idPrefix ?? "") + "band" + i;
      gradients.push(
        `<linearGradient id="${gid}" x1="0" y1="0" x2="1" y2="0"><stop stop-color="${c1}" stop-opacity=".63"/><stop offset=".48" stop-color="${c2}" stop-opacity=".48"/><stop offset="1" stop-color="${c2}" stop-opacity=".7"/></linearGradient>`,
      );
      const curve = `M0 ${b.from} C443 ${b.from} 557 ${b.to} 1000 ${b.to} V${b.to + b.h} C557 ${b.to + b.h} 443 ${b.from + b.h} 0 ${b.from + b.h} Z`;
      const mid = `M0 ${b.from + b.h / 2} C443 ${b.from + b.h / 2} 557 ${b.to + b.h / 2} 1000 ${b.to + b.h / 2}`;
      const tooltip = cellTip(grid, b.left, b.right, view.metric, snap.home, b.value);
      const hit =
        b.h < 8
          ? `<path d="${mid}" stroke="transparent" stroke-width="6" fill="none" vector-effect="non-scaling-stroke" pointer-events="stroke"/>`
          : "";
      return {
        h: b.h,
        svg: `<g class="ribbon" role="button" tabindex="0" aria-label="${esc(tooltip)}" data-left="${b.left}" data-right="${b.right}" ${attrs("cell", b.left + "-" + b.right)} data-tip="${esc(tooltip)}">
      <path d="${curve}" fill="url(#${gid})"/>${hit}</g>`,
      };
    })
    .sort((a, b) => b.h - a.h);
  return `<div class="flow${f.dense ? " dense" : ""}" style="height:${f.height}px">
      <div class="nodes">${nodes("left", f.left)}</div>
      <svg class="ribbons" role="group" aria-label="${esc(t("diagram.breakdownAria", { metric: t(view.metric === "storage" ? "diagram.capacity" : "diagram.usage") }))}" width="100%" height="${f.height}" viewBox="0 0 1000 ${f.height}" preserveAspectRatio="none">
        <defs>${gradients.join("")}</defs>${ribbons.map((r) => r.svg).join("")}
      </svg>
      <div class="nodes">${nodes("right", f.right)}</div>
    </div>`;
}
export function pageRange(n: number, page: number, size: number) {
  const pages = Math.ceil(n / size);
  const current = Math.max(0, Math.min(pages - 1, page));
  const start = current * size;
  return { current, pages, start, end: Math.min(start + size, n) };
}

export function pageControls(
  side: Side | "members",
  name: string,
  length: number,
  { pages, current }: ReturnType<typeof pageRange>,
  size: number,
) {
  if (pages <= 1) return "";
  const button = (forward: boolean) => {
    const next = current + (forward ? 1 : -1);
    return `<button ${attrs("chart-page", next)} data-axis="${side}" aria-label="${esc(t(forward ? "diagram.pageNext" : "diagram.pagePrev", { name }))}" ${next < 0 || next >= pages ? "disabled" : ""}>${icon(forward ? "ChevronRight" : "ChevronLeft", 14)}</button>`;
  };
  const options = Array.from({ length: pages }, (_, i) => {
    const { start, end } = pageRange(length, i, size);
    return `<option value="${i}" ${i === current ? "selected" : ""}>${count(start + 1)}–${count(end)} / ${count(length)}</option>`;
  }).join("");
  return `<div class="chart-pager ${side}"><b>${esc(name)}</b>${button(false)}
        <select data-page-axis="${side}" aria-label="${esc(t("diagram.pageSelectAria", { name }))}">${options}</select>${button(true)}</div>`;
}

function matrix(data: Grid, snap: Snapshot, view: ViewState, height?: number) {
  // Keep a 12-member selection together even in a small window. Extra rows can scroll.
  const rowCount = height == null ? 16 : Math.max(12, Math.floor((height - 143) / 32));
  const columns = window.innerWidth < 1180 ? 6 : window.innerWidth < 1360 ? 7 : 8;
  const ranges = {
    left: pageRange(data.left.length, view.chartPage?.left ?? 0, rowCount),
    right: pageRange(data.right.length, view.chartPage?.right ?? 0, columns),
  };
  const controls = (side: Side) =>
    pageControls(
      side,
      t(side === "left" ? "diagram.rows" : "diagram.columns"),
      data[side].length,
      ranges[side],
      side === "left" ? rowCount : columns,
    );
  const max = data.cells.reduce((n, c) => Math.max(n, c.value), 1e-12);
  const byCell = new Map(data.cells.map((c) => [c.left * data.right.length + c.right, c]));
  const header = (side: Side, i: number) => {
    const { content, target, color, classes } = axisNode(data, snap, view, side, i, 24);
    return `<button class="matrix-label ${classes}" style="--ink:${color}" ${target}>${content}</button>`;
  };
  const rows = data.left.slice(ranges.left.start, ranges.left.end);
  const cols = data.right.slice(ranges.right.start, ranges.right.end);
  const body = rows
    .map((row, index) => {
      const i = index + ranges.left.start;
      const cells = cols
        .map((col, offset) => {
          const j = offset + ranges.right.start;
          const c = byCell.get(i * data.right.length + j);
          if (!c) return '<td class="no-cell">·</td>';
          const amt = Math.round(9 + 63 * Math.sqrt(c.value / max));
          return `<td><button class="cell" ${attrs("cell", i + "-" + j)} data-left="${i}" data-right="${j}" style="--ink:${tint(col, "right", j)};--pct:${amt}%" data-tip="${esc(cellTip(data, i, j, view.metric, snap.home, c.value))}">${esc(format(c.value, view.metric))}</button></td>`;
        })
        .join("");
      return `<tr><th scope="row">${header("left", i)}</th>${cells}<td class="sum">${esc(format(row.value, view.metric))}</td></tr>`;
    })
    .join("");
  const compact = rows.length > (height ? Math.floor((height - 106) / 39) : 10);
  return {
    controls: [controls("left"), controls("right")].filter(Boolean),
    body: `<div class="table-scroll"><table class="matrix${compact ? " compact" : ""}">
    <thead><tr><th></th>${cols.map((_, i) => `<th scope="col">${header("right", i + ranges.right.start)}</th>`).join("")}<th>${esc(ranges.right.pages > 1 ? t("diagram.allColumns") : t("diagram.total"))}</th></tr></thead>
    <tbody>${body}</tbody><tfoot><tr><th>${esc(ranges.left.pages > 1 ? t("diagram.allRows") : t("diagram.total"))}</th>${cols.map((col) => `<td>${esc(format(col.value, view.metric))}</td>`).join("")}<td>${esc(format(data.sum, view.metric))}</td></tr></tfoot>
  </table></div>`,
  };
}
export function highlight(target?: Element | null) {
  const region = target?.closest(".flow,.matrix");
  const link = target?.closest<HTMLElement>("[data-left],[data-right]");
  const left = link?.dataset.left,
    right = link?.dataset.right;
  document
    .querySelectorAll<HTMLElement>(".flow [data-left],.flow [data-right],.matrix [data-left],.matrix [data-right]")
    .forEach((el) => {
      if (!region?.contains(el)) {
        el.classList.remove("dim", "lit");
        return;
      }
      const l = el.dataset.left,
        r = el.dataset.right;
      const off = (left != null && l != null && left !== l) || (right != null && r != null && right !== r);
      el.classList.toggle("dim", off);
      el.classList.toggle(
        "lit",
        !!link && !off && ((left != null && l === left) || (right != null && r === right)),
      );
    });
}
