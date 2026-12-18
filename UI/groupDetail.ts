import type { FilterKey, Snapshot, ViewState } from "./schema";
import {
  count,
  dataPoints,
  dimension,
  dimensionNames,
  format,
  group,
  percent,
  refineFilters,
  type Side,
} from "./model";
import { memberLabels } from "./grouping";
import { chartScope, type Scope } from "./map";
import { memberRows, type Selection, type Sheet } from "./details";
import { diagram, viewModes, pageControls, pageRange } from "./diagram";
import { button, empty, esc, icon, metricLabel } from "./visual";
import { t } from "./i18n";

// A detail keeps the rows the user actually picked, including the measurement for live processes.
// It has separate axes, paging and search. Only the explicit focus action changes the main map.
export type GroupDetail = {
  source: Selection;
  view: ViewState;
  axis: FilterKey;
  labels: Map<string, string>;
  query: string;
  individual: boolean;
};
const memberPageSize = 12;
type Page = { all: Scope; view: ViewState; length: number; range: ReturnType<typeof pageRange> };
export type GroupChart = { data: Scope; view: ViewState; listSide: Side; canExpand: boolean; page?: Page };

export function openGroup(source: Selection, parent: ViewState): GroupDetail {
  const axis = source.left.length > 1 ? parent.left : parent.right;
  return {
    source,
    axis,
    labels: memberLabels(source.metric === "storage" ? source.rows : source.processes, axis),
    view: {
      ...parent,
      mode: parent.mode === "matrix" ? "matrix" : "flow",
      chartPage: undefined,
      filters: refineFilters(parent.filters, source.filters),
    },
    query: "",
    individual: false,
  };
}

export function groupChart(detail: GroupDetail): GroupChart {
  const { source, axis, labels } = detail;
  const view = { ...detail.view };
  // The list always enumerates the original group's members, even after changing diagram axes.
  if (view.mode === "list" && view.left !== axis && view.right !== axis) view.left = axis;
  const listSide = view.right === axis ? "right" : "left";
  const query = detail.query.trim().normalize().toLowerCase();
  let items = source.rows,
    processes = source.processes;
  if (query) {
    const matches = new Set<string>();
    for (const row of view.metric === "storage" ? items : processes) {
      const name = dimension(row, axis);
      if ((name + " " + (labels.get(name) ?? "")).normalize().toLowerCase().includes(query)) matches.add(name);
    }
    view.filters = refineFilters(view.filters, [
      {
        key: axis,
        value: t("group.filterSearch", {
          dim: dimensionNames[axis],
          query: detail.query.trim(),
          n: count(matches.size),
        }),
        members: matches,
      },
    ]);
    items = items.filter((row) => matches.has(dimension(row, axis)));
    processes = processes.filter((row) => matches.has(dimension(row, axis)));
  }
  const data = chartScope(items, processes, view);
  // Expanding is a separate decision from switching charts. When there is only
  // one family, paging through names avoids repeatedly opening the same group.
  const onAxis = view.mode !== "list" && view[listSide] === axis;
  const canExpand = onAxis && data.grid[listSide].filter((g) => g.members).length >= 2;
  if (onAxis && (!canExpand || detail.individual)) {
    const leaves = group(
      dataPoints(items, processes, view).filter((p) => p.value > 0),
      listSide,
    );
    if (leaves.length > memberPageSize) {
      const range = pageRange(leaves.length, view.chartPage?.members ?? 0, memberPageSize);
      const members = new Set(leaves.slice(range.start, range.end).map((s) => s.key));
      const value = t("group.rangeValue", {
        dim: dimensionNames[axis],
        start: count(range.start + 1),
        end: count(range.end),
        total: count(leaves.length),
      });
      const shown = { ...view, filters: refineFilters(view.filters, [{ key: axis, value, members }]) };
      const subset = chartScope(
        items.filter((r) => members.has(dimension(r, axis))),
        processes.filter((r) => members.has(dimension(r, axis))),
        shown,
      );
      return {
        view: shown,
        data: subset,
        listSide,
        canExpand,
        page: { all: data, view, length: leaves.length, range },
      };
    }
  }
  return { view, data, listSide, canExpand };
}

export function groupSheet(detail: GroupDetail, s: Snapshot): Sheet {
  const { view, data, listSide, canExpand, page } = groupChart(detail);
  const { source, axis, labels } = detail;
  const grid = data.grid;
  const storage = view.metric === "storage";
  const all = page?.all ?? data;
  const n = storage ? all.items.length : all.processes.length;
  const paging = page
    ? `${pageControls("members", t("diagram.membersRange"), page.length, page.range, memberPageSize)}
    <span class="page-total">${t("group.pageTotal", { value: `<b>${esc(format(grid.sum, view.metric))}</b>` })}</span>`
    : "";
  const placeholder =
    axis === "owner" || axis === "project"
      ? t("group.searchName")
      : t("group.searchAxis", { axis: dimensionNames[axis] });
  // Leave room for the fixed group title, controls and axis labels.
  const height = Math.min(562, window.innerHeight - (window.innerHeight <= 760 ? 186 : 220)) - (paging ? 56 : 0);
  const content = !grid.sum
    ? empty("Search", t("group.empty"), "", button("reset-detail-search", t("group.clearSearch")))
    : view.mode !== "list"
      ? diagram(grid, s, view, {
          idPrefix: "detail-",
          fullGrid: all.grid,
          controls: paging,
          height,
          members: canExpand ? { side: listSide, individual: detail.individual } : undefined,
        })
      : `<div class="member-heading"><span>${esc(t("group.memberCount", { dim: dimensionNames[axis], n: count(grid[listSide].length) }))}</span><span>${esc(metricLabel[view.metric])}</span></div>
      ${memberRows(grid[listSide], axis, labels, s, view.metric, listSide === "left")}`;
  const scope = source.relativeTo || t("group.overall");
  return {
    title: source.title,
    style: "group-detail",
    body: `<div class="detail-controls">
      <div class="detail-totals" aria-live="polite">
        <strong>${esc(format(all.grid.sum, view.metric))}</strong>
        <span>${esc(t("group.share", { scope, percent: percent(source.sum ? (all.grid.sum / source.sum) * 100 : 0) }))}</span>
        <span>${esc(t(storage ? "group.countItems" : "group.countProcesses", { n: count(n) }))}</span>
      </div>
      <label class="search">${icon("Search", 15)}<input type="search" autocomplete="off" id="detail-search" aria-label="${esc(placeholder)}" placeholder="${esc(placeholder)}" value="${esc(detail.query)}"></label>
      ${viewModes(view)}
    </div>
    <div class="detail-chart breakdown">${content}</div>`,
    action: grid.sum ? button("focus-map", t("group.focusMap"), "Filter", undefined, "primary") : "",
  };
}
