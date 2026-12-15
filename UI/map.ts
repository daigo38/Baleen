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
      `<button class="token" ${attrs("remove-filter", i)}>${esc(shorten(f.value, s.home))} ${icon("X", 13)}</button>`,
  );
  if (v.age)
    tokens.push(`<button class="token" ${attrs("age", 0)}>${v.age}日以上参照・更新なし ${icon("X", 13)}</button>`);
  if (v.device)
    tokens.push(
      `<button class="token" ${attrs("device", 0)}>${esc(s.scan?.volumes.find((d) => d.device === v.device)?.name)} ${icon("X", 13)}</button>`,
    );
  if (v.cleanupOnly) tokens.push(`<button class="token" ${attrs("eligible")}>整理可能 ${icon("X", 13)}</button>`);
  const search =
    showSearch || v.search
      ? `<label class="search">${icon("Search", 16)}<input type="search" id="search" autocomplete="off" placeholder="${storage ? "名前・パス・種類を検索" : "名前・PID を検索"}" aria-label="検索" value="${esc(v.search)}">${glyphButton("close-search", "検索を閉じる", "X", undefined, "", 14)}</label>`
      : "";
  if (!tokens.length && !search) return "";
  return `<div class="filter-bar">${search}${tokens.join("")}${tokens.length ? `<button class="link" ${attrs("clear")}>解除</button>` : ""}</div>`;
}
function header(v: ViewState, s: Snapshot, g: Grid, showSearch: boolean) {
  const storage = v.metric === "storage";
  const text = storage ? "容量の内訳" : "プロセスの内訳";
  const qualifier = v.metric === "memory" ? "推定合計 " : v.metric === "cpu" ? "計測分 " : "";
  const footprint = v.metric === "memory" ? `<span class="footprint-note">圧縮・スワップ分を含む</span>` : "";
  const info = storage ? "スキャン範囲と集計方法" : "使用量の読み方";
  return `<div class="panel-title"><div class="panel-name"><h2>${text}</h2><button class="tag-total" ${attrs("scope")} data-tip="${info}">${qualifier}${esc(format(g.sum, v.metric))} ${icon("Info", 13)}</button>${footprint}${storage ? `<button class="history-link" ${attrs("changes")}>${icon("ChartSpline", 15)}容量の推移</button>` : ""}</div>
    <div class="tool-row">${glyphButton("search", "検索　⌘F", "Search", undefined, showSearch ? "on" : "")}
    ${storage ? glyphButton("filters", "条件を絞り込む", "SlidersHorizontal", undefined, v.age || v.device || v.cleanupOnly ? "on" : "") : ""}
    ${viewModes(v)}</div></div>
    ${bars(v, s, showSearch)}`;
}
const sortHead = (label: string, k: string, v: ViewState) =>
  `<button ${attrs("sort", k)} class="${k === v.sort ? "sort-on" : ""}">${label}${icon(k === v.sort ? (v.reversed ? "ArrowUp" : "ArrowDown") : "ArrowDownUp", 12)}</button>`;
export function itemTable(items: DataItem[], v: ViewState, s: Snapshot, basket: Set<string>, take: number) {
  const sorted = ranked(items, v.sort, v.reversed);
  const list = sorted.slice(0, take);
  const more = sorted.length - take;
  return `<div class="table-scroll"><table class="details storage-details">
    <thead><tr><th>${sortHead("アプリ・項目", "owner", v)}</th><th>種類</th><th>${sortHead("容量", "bytes", v)}</th>
      <th data-tip="30日以上、参照も更新もないファイルの合計">${sortHead("30日以上", "idle", v)}</th>
      <th>${sortHead("増減", "delta", v)}</th><th>${sortHead("最終参照", "accessed", v)}</th>
      <th data-tip="${esc(dimText.frequency)}">${sortHead("参照日数", "days", v)}</th><th>整理</th></tr></thead>
    <tbody>${list
      .map(
        (item) => `<tr ${attrs("item", item.id)} tabindex="0" class="clickable">
      <td><div class="cell-name">${ownerIcon(item.owner, s.icons, false, 27)}
      <div class="truncate"><b class="truncate">${esc(item.owner)}</b><small class="truncate" data-tip="${esc(shorten(item.path, s.home))}">${esc(item.name)}</small></div></div></td>
      <td><div class="row-kind">${badge(item.kind, 0, 14)}<span class="truncate">${esc(item.kind)}</span></div></td>
      <td class="num">${size(item.bytes)}</td><td class="num muted">${item.inactiveBytes ? size(item.inactiveBytes.atLeast30d) : "—"}</td><td class="num ${item.delta ? "change" : ""}">${item.delta == null ? "—" : (item.delta > 0 ? "+" : "") + size(item.delta)}</td>
      <td data-tip="${esc(fmtDate(item.accessed))}">${relative(item.accessed)}</td><td><span class="days">${item.accessed ? item.days + "日" : "—"}</span></td>
      <td>${item.cleanup ? glyphButton("basket", basket.has(item.id) ? "候補から外す" : "整理する項目に追加", basket.has(item.id) ? "CircleCheck" : "CirclePlus", item.id, basket.has(item.id) ? "on" : "") : `<span class="muted" data-tip="確認のみ">${icon("LockKeyhole", 14)}</span>`}</td></tr>`,
      )
      .join("")}
    </tbody></table></div>${more > 0 ? `<div class="more">${button("more", "さらに表示（残り " + count(more) + " 件）", "ChevronDown", undefined, "quiet")}</div>` : ""}`;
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
    <td><div class="cell-name">${ownerIcon(p.owner, s.icons, false, 26)}<div class="truncate"><b class="truncate">${esc(p.owner)}</b><small class="truncate">${esc(p.name)}</small></div></div></td>
    <td>${esc(p.role)}</td><td class="muted">${p.pid}</td><td class="num">${size(p.memory)}</td><td class="num">${esc(percent(p.cpu))}</td>
    <td>${p.limited ? chip("抑制中", "violet") : p.terminable || p.adjustable ? icon("ChevronRight", 16) : `<span class="muted">${icon("LockKeyhole", 13)}</span>`}</td></tr>`,
    )
    .join("");
  return `<div class="table-scroll"><table class="details processes"><thead><tr><th>${sortHead("アプリ・プロセス", "owner", v)}</th><th>種類</th><th>PID</th><th>${sortHead("メモリ", "memory", v)}</th><th>${sortHead("CPU", "cpu", v)}</th><th>操作</th></tr></thead><tbody>${rows}</tbody></table></div>${more > 0 ? `<div class="more">${button("more", "さらに表示（残り " + count(more) + " 件）", "ChevronDown", undefined, "quiet")}</div>` : ""}`;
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
    progress ? "使用量を計測中" : "表示するデータを準備中",
    progress ? "ファイルの内容を開かずに容量と利用状況を調べています。" : "",
    storage && !progress ? button("scan", "スキャンを開始", "RefreshCw", undefined, "primary") : "",
  );
  const none = empty("Search", "条件に合う項目がありません", "", button("clear", "絞り込みを解除"));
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
    ? `<button ${attrs("scope")} class="scope-link">${icon("HardDrive", 14)} ${s.scan?.volumes.length === 1 ? esc(s.scan.volumes[0].name) : "スキャンの範囲"} <i>·</i> ${count(countItems)} 項目 ${icon("ChevronRight", 12)}</button>`
    : `<button ${attrs("scope")} class="scope-link">${icon("Activity", 14)} ${count(countItems)} プロセス ${icon("ChevronRight", 12)}</button>`;
  const missing = s.scan?.linkedFolders?.reduce((n, g) => n + g.targets.length, 0) || 0;
  const scopeNote =
    storage && missing
      ? `<button class="external-note" ${attrs("page", "settings")} data-tip="設定から外部ボリュームのリンク先を追加できます。">外部のリンク先 ${missing} 件は対象外 ${icon("ArrowUpRight", 13)}</button>`
      : "";
  const hint =
    mode === "flow"
      ? "帯や項目を選ぶと内訳を表示"
      : mode === "matrix"
        ? "行・列・セルを選んで内訳を表示"
        : "項目を選ぶと詳細を表示";
  return `${trend(s, v, recent)}
  <section class="panel breakdown"><div id="map-head">${header(v, s, g, showSearch)}</div>
    <div id="graphic">${chart}${guide}${!pending && countItems ? `<div class="plot-footer"><div class="plot-info">${footer}${scopeNote}</div><span class="hint">${icon("MousePointer2", 13)}${hint}</span></div>` : ""}</div>
  </section>
  ${pending ? "" : suggestion(s, storage ? c.items : [], v)}
  ${listable ? `<section class="panel ranking"><div class="panel-title"><h2>${storage ? "容量の大きい項目" : metricLabel[v.metric] + " 使用量の上位"}</h2><button class="link" ${attrs("mode", "list")}>一覧を表示 ${icon("ArrowRight", 14)}</button></div>${table()}</section>` : ""}
  ${
    basket.size
      ? `<div class="basket"><span>${basket.size} 件を選択 <i>·</i> ${size(
          total(
            (s.scan?.items || []).filter((i) => basket.has(i.id)),
            (i) => i.bytes,
          ),
        )}</span>${button("clear-basket", "解除", undefined, undefined, "ghost")}${button("review-basket", "内容を確認", "ArrowRight", undefined, "primary")}</div>`
      : ""
  }`;
}
