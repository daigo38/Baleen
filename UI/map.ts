import { dimText } from "./notes";
import { groupedGrid } from "./grouping";
import {
  dataPoints,
  filterItems,
  filterProcesses,
  format,
  grid,
  ranked,
  count,
  percent,
  relative,
  shorten,
  size,
  total,
  fmtDate,
} from "./model";
import type { Grid } from "./model";
import type { DataItem, Live, ProcessRow, Progress, Snapshot, ViewState } from "./schema";
import { attrs, badge, button, chip, empty, esc, glyphButton, icon, metricLabel, ownerIcon } from "./visual";
import { diagram, viewModes } from "./diagram";
import { suggestion, trend } from "./dashboard";
import { labelDimensionValue, labelKind, labelOwner, t } from "./i18n";

export type Scope = { items: DataItem[]; processes: ProcessRow[]; grid: Grid };
export function scope(s: Snapshot, v: ViewState): Scope {
  const items = v.metric === "storage" ? filterItems(s.scan?.items || [], v) : [];
  const processes = v.metric === "storage" ? [] : filterProcesses(s.live?.rows || [], v);
  return chartScope(items, processes, v);
}
export function chartScope(items: DataItem[], processes: ProcessRow[], v: ViewState): Scope {
  const all = dataPoints(items, processes, v);
  // Both charts share one partition. Only the list enumerates individual entries, including zeros.
  if (v.mode === "list") return { items, processes, grid: grid(all) };
  const entries = v.metric === "storage" ? items : processes;
  return {
    items,
    processes,
    grid: groupedGrid(
      all.filter((p) => p.value > 0),
      entries,
      v,
    ),
  };
}
export function bars(v: ViewState, s: Snapshot, showSearch: boolean) {
  const storage = v.metric === "storage";
  const tokens = v.filters.map(
    (f, i) =>
      `<button class="token" ${attrs("remove-filter", i)}>${esc(shorten(f.members ? f.value : labelDimensionValue(f.value), s.home))} ${icon("X", 13)}</button>`,
  );
  if (v.age)
    tokens.push(`<button class="token" ${attrs("age", 0)}>${esc(t("map.tokensAge", { n: v.age }))} ${icon("X", 13)}</button>`);
  if (v.device)
    tokens.push(
      `<button class="token" ${attrs("device", 0)}>${esc(s.scan?.volumes.find((d) => d.device === v.device)?.name)} ${icon("X", 13)}</button>`,
    );
  if (v.cleanupOnly) tokens.push(`<button class="token" ${attrs("eligible")}>${esc(t("map.tokenEligible"))} ${icon("X", 13)}</button>`);
  const search =
    showSearch || v.search
      ? `<label class="search">${icon("Search", 16)}<input type="search" id="search" autocomplete="off" placeholder="${esc(t(storage ? "map.searchStorage" : "map.searchProcess"))}" aria-label="${esc(t("map.searchAria"))}" value="${esc(v.search)}">${glyphButton("close-search", t("map.closeSearch"), "X", undefined, "", 14)}</label>`
      : "";
  if (!tokens.length && !search) return "";
  return `<div class="filter-bar">${search}${tokens.join("")}${tokens.length ? `<button class="link" ${attrs("clear")}>${esc(t("map.clear"))}</button>` : ""}</div>`;
}
function header(v: ViewState, s: Snapshot, g: Grid, showSearch: boolean) {
  const storage = v.metric === "storage";
  const text = storage ? t("map.storageBreakdown") : t("map.processBreakdown");
  const qualifier = v.metric === "memory" ? t("map.estimatedTotal") + " " : v.metric === "cpu" ? t("map.measuredPart") + " " : "";
  const info = storage ? t("map.scopeInfoStorage") : t("map.scopeInfoLive");
  return `<div class="panel-title"><div class="panel-name"><h2>${esc(text)}</h2><button class="tag-total" ${attrs("scope")} data-tip="${esc(info)}">${esc(qualifier)}${esc(format(g.sum, v.metric))} ${icon("Info", 13)}</button>${storage ? `<button class="history-link" ${attrs("changes")}>${icon("ChartSpline", 15)}${esc(t("map.changes"))}</button>` : ""}</div>
    <div class="tool-row">${glyphButton("search", t("map.searchTip"), "Search", undefined, showSearch ? "on" : "")}
    ${storage ? glyphButton("filters", t("map.filtersTip"), "SlidersHorizontal", undefined, v.age || v.device || v.cleanupOnly ? "on" : "") : ""}
    ${viewModes(v)}</div></div>
    ${bars(v, s, showSearch)}`;
}
const sortHead = (label: string, k: string, v: ViewState) =>
  `<button ${attrs("sort", k)} class="${k === v.sort ? "sort-on" : ""}">${esc(label)}${icon(k === v.sort ? (v.reversed ? "ArrowUp" : "ArrowDown") : "ArrowDownUp", 12)}</button>`;
export function itemTable(items: DataItem[], v: ViewState, s: Snapshot, basket: Set<string>, take: number) {
  const sorted = ranked(items, v.sort, v.reversed);
  const list = sorted.slice(0, take);
  const more = sorted.length - take;
  return `<div class="table-scroll"><table class="details storage-details">
    <thead><tr><th>${sortHead(t("map.sortAppItem"), "owner", v)}</th><th>${esc(t("map.kind"))}</th><th>${sortHead(t("map.capacity"), "bytes", v)}</th>
      <th data-tip="${esc(t("map.sort30Tip"))}">${sortHead(t("map.sort30"), "idle", v)}</th>
      <th>${sortHead(t("map.sortDelta"), "delta", v)}</th><th>${sortHead(t("map.sortAccessed"), "accessed", v)}</th>
      <th data-tip="${esc(dimText.frequency)}">${sortHead(t("map.sortDays"), "days", v)}</th><th>${esc(t("map.sortCleanup"))}</th></tr></thead>
    <tbody>${list
      .map(
        (item) => `<tr ${attrs("item", item.id)} tabindex="0" class="clickable">
      <td><div class="cell-name">${ownerIcon(item.owner, s.icons, false, 27)}
      <div class="truncate"><b class="truncate">${esc(labelOwner(item.owner))}</b><small class="truncate" data-tip="${esc(shorten(item.path, s.home))}">${esc(item.name)}</small></div></div></td>
      <td><div class="row-kind">${badge(item.kind, 0, 14)}<span class="truncate">${esc(labelKind(item.kind))}</span></div></td>
      <td class="num">${size(item.bytes)}</td><td class="num muted">${item.inactiveBytes ? size(item.inactiveBytes.atLeast30d) : "—"}</td><td class="num ${item.delta ? "change" : ""}">${item.delta == null ? "—" : (item.delta > 0 ? "+" : "") + size(item.delta)}</td>
      <td data-tip="${esc(fmtDate(item.accessed))}">${esc(relative(item.accessed))}</td><td><span class="days">${item.accessed ? esc(t("map.daysCount", { n: item.days })) : "—"}</span></td>
      <td>${item.cleanup ? glyphButton("basket", t(basket.has(item.id) ? "map.removeCandidate" : "map.addCandidate"), basket.has(item.id) ? "CircleCheck" : "CirclePlus", item.id, basket.has(item.id) ? "on" : "") : `<span class="muted" data-tip="${esc(t("map.reviewOnlyTip"))}">${icon("LockKeyhole", 14)}</span>`}</td></tr>`,
      )
      .join("")}
    </tbody></table></div>${more > 0 ? `<div class="more">${button("more", t("map.more", { n: count(more) }), "ChevronDown", undefined, "quiet")}</div>` : ""}`;
}
export function processTable(items: ProcessRow[], v: ViewState, s: Snapshot, take: number) {
  const data = [...items].sort((a, b) => {
    const value = (row: ProcessRow) => (v.sort === "cpu" ? row.cpu || 0 : row.memory);
    return (v.reversed ? -1 : 1) * (v.sort === "owner" ? a.owner.localeCompare(b.owner) : value(b) - value(a));
  });
  const more = data.length - take;
  const rows = data
    .slice(0, take)
    .map(
      (p) => `<tr class="clickable" ${attrs("process", p.pid + "-" + p.start)} tabindex="0">
    <td><div class="cell-name">${ownerIcon(p.owner, s.icons, false, 26)}<div class="truncate"><b class="truncate">${esc(labelOwner(p.owner))}</b><small class="truncate">${esc(p.name)}</small></div></div></td>
    <td>${esc(labelDimensionValue(p.role))}</td><td class="muted">${p.pid}</td><td class="num">${size(p.memory)}</td><td class="num">${esc(percent(p.cpu))}</td>
    <td>${p.limited ? chip(t("map.limited"), "violet") : p.terminable || p.adjustable ? icon("ChevronRight", 16) : `<span class="muted">${icon("LockKeyhole", 13)}</span>`}</td></tr>`,
    )
    .join("");
  return `<div class="table-scroll"><table class="details processes"><thead><tr><th>${sortHead(t("map.sortAppProcess"), "owner", v)}</th><th>${esc(t("map.kind"))}</th><th>PID</th><th>${sortHead(metricLabel.memory, "memory", v)}</th><th>${sortHead(metricLabel.cpu, "cpu", v)}</th><th>${esc(t("map.operate"))}</th></tr></thead><tbody>${rows}</tbody></table></div>${more > 0 ? `<div class="more">${button("more", t("map.more", { n: count(more) }), "ChevronDown", undefined, "quiet")}</div>` : ""}`;
}
export function sections(
  s: Snapshot,
  v: ViewState,
  c: Scope,
  basket: Set<string>,
  showSearch: boolean,
  recent: Live[],
  progress?: Progress,
) {
  const storage = v.metric === "storage";
  const countItems = storage ? c.items.length : c.processes.length;
  const g = c.grid,
    mode = v.mode;
  const pending = (storage && !s.scan) || (!storage && (!s.live || (v.metric === "cpu" && s.live?.cpu == null)));
  const loading = empty(
    progress ? "LoaderCircle" : "ChartSpline",
    progress ? t("map.loadingMeasure") : t("map.loadingPrepare"),
    progress ? t("map.loadingDetail") : "",
    storage && !progress ? button("scan", t("map.startScan"), "RefreshCw", undefined, "primary") : "",
  );
  const none = empty("Search", t("map.noMatch"), "", button("clear", t("map.clearFilters")));
  const fallback = g.sum === 0 && countItems > 0 && !pending;
  const table = () =>
    storage
      ? itemTable(c.items, v, s, basket, mode === "list" || fallback ? v.limit : 8)
      : processTable(c.processes, v, s, mode === "list" || fallback ? v.limit : 8);
  const hintKey = [v.right, v.left].find((k) => Object.hasOwn(dimText, k)) as keyof typeof dimText | undefined;
  const guide =
    hintKey && mode !== "list" && (storage || hintKey !== "manager")
      ? `<div class="subnote">${icon("Info", 13)}${esc(dimText[hintKey])}</div>`
      : "";
  const chart = pending ? loading : !countItems ? none : mode === "list" || fallback ? table() : diagram(g, s, v);
  const listable = mode !== "list" && countItems > 0 && !fallback && !pending;
  const footer = storage
    ? `<button ${attrs("scope")} class="scope-link">${icon("HardDrive", 14)} ${s.scan?.volumes.length === 1 ? esc(s.scan.volumes[0].name) : esc(t("map.scanScope"))} <i>·</i> ${esc(t("map.itemCount", { n: count(countItems) }))} ${icon("ChevronRight", 12)}</button>`
    : `<button ${attrs("scope")} class="scope-link">${icon("Activity", 14)} ${esc(t("map.processCount", { n: count(countItems) }))} ${icon("ChevronRight", 12)}</button>`;
  const missing = s.scan?.linkedFolders?.reduce((n, g) => n + g.targets.length, 0) || 0;
  const scopeNote =
    storage && missing
      ? `<button class="external-note" ${attrs("page", "settings")} data-tip="${esc(t("map.externalTip"))}">${esc(t("map.externalNote", { n: missing }))} ${icon("ArrowUpRight", 13)}</button>`
      : "";
  return `${trend(s, v, recent)}
  <section class="panel breakdown"><div id="map-head">${header(v, s, g, showSearch)}</div>
    <div id="graphic">${chart}${guide}${!pending && countItems ? `<div class="plot-footer"><div class="plot-info">${footer}${scopeNote}</div></div>` : ""}</div>
  </section>
  ${pending ? "" : suggestion(s, storage ? c.items : [], v)}
  ${listable ? `<section class="panel ranking"><div class="panel-title"><h2>${esc(storage ? t("map.topCapacity") : t("map.topUsage", { metric: metricLabel[v.metric] }))}</h2><button class="link" ${attrs("mode", "list")}>${esc(t("map.showList"))} ${icon("ArrowRight", 14)}</button></div>${table()}</section>` : ""}
  ${
    basket.size
      ? `<div class="basket"><span>${esc(t("map.basketSelected", { n: basket.size }))} <i>·</i> ${size(
          total(
            (s.scan?.items || []).filter((i) => basket.has(i.id)),
            (i) => i.bytes,
          ),
        )}</span>${button("clear-basket", t("map.clear"), undefined, undefined, "ghost")}${button("review-basket", t("map.reviewContents"), "ArrowRight", undefined, "primary")}</div>`
      : ""
  }`;
}
