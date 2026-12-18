import { send } from "./schema";
import { changeAxis, defaultPins, refineFilters, size } from "./model";
import { groupChart, groupSheet, openGroup, type GroupDetail } from "./groupDetail";
import type {
  Contents,
  DataItem,
  Event,
  ExternalStorage,
  ExternalStorageKind,
  Live,
  Metric,
  Mode,
  Page,
  ProcessRow,
  Progress,
  Review,
  Rule,
  RuleAction,
  Snapshot,
  Trigger,
  ViewState,
  Filter,
  FilterKey,
} from "./schema";
import { heading, metrics, progressBar, sidebar, trend } from "./dashboard";
import { changesSheet, type Grouping } from "./history";
import { scope, sections } from "./map";
import type { Scope } from "./map";
import { highlight } from "./diagram";
import { page } from "./pages";
import {
  adviceProcessRow,
  offloadableItems,
  planPage,
  planMetrics,
  trashableItems,
  updatePlanReadings,
} from "./plan";
import { attrs, button, empty, esc, glyphButton, icon } from "./visual";
import {
  axesMenu,
  filterMenu,
  ignoredSheet,
  initialRule,
  pinsSheet,
  readRule,
  ruleFromAdvice,
  ruleSheet,
} from "./forms";
import {
  buildConsultPrompt,
  consultSheet,
  evidenceSheet,
  externalStorageSheet,
  exportSheet,
  folderSheet,
  inspectSelection,
  itemSheet,
  note,
  offloadSheet,
  processQuestion,
  processSheet,
  reviewSheet,
  scopeSheet,
  select,
  selectAxis,
  selectionReview,
  splitSelection,
} from "./details";
import type { Selection, Sheet } from "./details";
import { getLocale, setLocale, t } from "./i18n";

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id)! as T;
const rail = $("rail"),
  top = $("top"),
  meters = $("metrics"),
  board = $("board"),
  scroller = $("scroll"),
  menu = $("menu");
const dialog = $<HTMLDialogElement>("sheet"),
  tip = $("tooltip");
const v: ViewState = {
  page: "map",
  metric: "storage",
  planMetric: "storage",
  mode: "flow",
  left: "owner",
  right: "kind",
  filters: [],
  search: "",
  device: 0,
  cleanupOnly: false,
  age: 0,
  trend: 60,
  swapCurve: false,
  limit: 70,
  sort: "bytes",
  reversed: false,
  collapsed: false,
  frozen: false,
};
let s: Snapshot, scopeData: Scope, progress: Progress | undefined;
let recent: Live[] = [];
let showSearch = false,
  hovering = false,
  composing = false;
let review: Review | undefined;
let checked = new Set<string>(),
  selection: DataItem[] = [];
let externalStorageKind: ExternalStorageKind = "ssd";
let offloadStorageId = "";
let pendingOffloadItems: DataItem[] = [];
const basket = new Set<string>();
const rawItems = () => s.scan?.items || [];
const byID = (id: string) => rawItems().find((i) => i.id === id);
type Layer =
  | { name: "changes"; by: Grouping; limit: number }
  | { name: "group"; detail: GroupDetail; scroll?: { top: number; left: number } }
  | { name: "selection"; lens: Selection; view: ViewState; limit: number }
  | { name: "item"; item: DataItem }
  | { name: "process"; row: ProcessRow }
  | { name: "folder"; contents: Contents; limit: number; idle: number }
  | { name: "rule"; rule: Rule }
  | { name: "external-storage" }
  | { name: "offload" }
  | {
      name: "review" | "waiting" | "acting" | "browsing" | "choose" | "ignored" | "pins" | "generic";
      sheet?: Sheet;
    };
const layers: Layer[] = [];
let timer = 0,
  resize = 0;
function applyStaticLabels() {
  rail.setAttribute("aria-label", t("aria.nav"));
  meters.setAttribute("aria-label", t("aria.resources"));
}
function render() {
  if (!s) return;
  document.body.classList.toggle("collapsed", v.collapsed);
  applyStaticLabels();
  rail.innerHTML = sidebar(s, v);
  top.innerHTML = heading(s, v, progress);
  $("progress").innerHTML = progressBar(progress);
  meters.innerHTML = v.page === "map" ? metrics(s, v) : "";
  renderBody();
}
function renderBody() {
  if (!s || composing) return;
  const field = document.activeElement as HTMLInputElement;
  const focus = field?.id === "search";
  const offset = focus ? field.selectionStart : null;
  const position = scroller.scrollTop;
  const slide = board.querySelector(".table-scroll")?.scrollLeft || 0;
  if (v.page === "map") {
    scopeData = scope(s, v);
    board.innerHTML = sections(s, v, scopeData, basket, showSearch, recent, progress);
  } else if (v.page === "plan") {
    const focusedTab = field?.matches('[role="tab"]');
    board.innerHTML = planPage(s, v.planMetric);
    if (focusedTab) $("plan-tab-" + v.planMetric)?.focus({ preventScroll: true });
  } else board.innerHTML = page(v.page, s);
  if (focus && $("search")) {
    const input = $<HTMLInputElement>("search");
    input.focus({ preventScroll: true });
    input.setSelectionRange(offset, offset);
  }
  const target = board.querySelector(".table-scroll");
  if (target) target.scrollLeft = slide;
  scroller.scrollTop = position;
}
function currentMap() {
  const active = layer();
  return active?.name === "group" ? active.detail.view : v;
}
function refreshMap() {
  if (layer()?.name === "group") drawSheet();
  else renderBody();
}
function setChartPage(side: string | undefined, page: number) {
  if (side !== "members" && side !== "left" && side !== "right") return;
  const view = currentMap();
  // Member pages determine the data in both charts. Row and column pages only move the table viewport.
  view.chartPage = side === "members" ? { members: page } : { ...view.chartPage, [side]: page };
  refreshMap();
}
function clear() {
  v.chartPage = undefined;
  v.search = "";
  v.filters = [];
  v.cleanupOnly = false;
  v.device = 0;
  v.age = 0;
  v.limit = 70;
  showSearch = false;
}
function navigate(name: Page, plan?: Metric) {
  if (dialog.open) closeSheet();
  if (name === "plan") v.planMetric = plan ?? (v.page === "map" ? v.metric : v.planMetric);
  if (v.frozen && name !== "map" && recent.length) s.live = recent.at(-1);
  v.page = name;
  if (name !== "map") v.frozen = false;
  scroller.scrollTop = 0;
  render();
}
function metric(metric: Metric, filters: Filter[] = [], list = false) {
  clear();
  v.metric = metric;
  v.swapCurve = metric === "memory" && !filters.length && s.guardPoints.length > 1 && s.samples.length < 2;
  v.trend =
    v.swapCurve || (metric === "memory" && filters.some((f) => f.key === "owner") && s.guardPoints.length > 1)
      ? 86400
      : 60;
  v.mode = list ? "list" : "flow";
  v.sort = metric === "storage" ? "bytes" : metric;
  v.left = "owner";
  v.right = metric === "storage" ? "kind" : "role";
  v.reversed = false;
  v.frozen = false;
  v.filters = filters;
  if (recent.length) s.live = recent.at(-1);
  navigate("map");
}
function toast(text: string, failure = false) {
  const el = $("toast");
  el.className = failure ? "on error" : "on";
  el.textContent = text;
  window.clearTimeout(timer);
  timer = window.setTimeout(() => (el.className = ""), failure ? 7200 : 3900);
}
function hideMenu() {
  tip.className = "";
  menu.className = "";
  menu.replaceChildren();
}
function popover(anchor: HTMLElement, content: string) {
  const rect = anchor.getBoundingClientRect();
  menu.innerHTML = content;
  menu.className = "on";
  const x = Math.min(
    window.innerWidth - menu.offsetWidth - 15,
    Math.max(12, rect.left + rect.width / 2 - menu.offsetWidth / 2),
  );
  const y =
    rect.bottom + 8 + menu.offsetHeight < window.innerHeight - 10
      ? rect.bottom + 8
      : Math.max(10, rect.top - 8 - menu.offsetHeight);
  menu.style.left = x + "px";
  menu.style.top = y + "px";
  menu.querySelector<HTMLElement>(".on,button")?.focus({ preventScroll: true });
}
function layer() {
  return layers.at(-1);
}
function sheetData(l: Layer): Sheet {
  switch (l.name) {
    case "changes":
      return changesSheet(s, l.by, l.limit);
    case "group":
      return groupSheet(l.detail, s);
    case "selection":
      return inspectSelection(l.lens, s, l.view, l.limit);
    case "item":
      return itemSheet(l.item, s, basket.has(l.item.id));
    case "process":
      return processSheet(l.row, s);
    case "folder":
      return folderSheet(l.contents, s, l.limit, l.idle);
    case "pins":
      return pinsSheet(s);
    case "ignored":
      return ignoredSheet(s);
    case "rule":
      return ruleSheet(s, l.rule);
    case "choose":
      return selectionReview(selection, s, checked);
    case "review":
      return reviewSheet(review!, s);
    case "external-storage":
      return externalStorageSheet(s, externalStorageKind, pendingOffloadItems.length);
    case "offload":
      return offloadSheet(selection, s, checked, offloadStorageId);
    default:
      return l.sheet!;
  }
}
function drawSheet(preserve = false) {
  const current = layer();
  if (!current) return;
  hideMenu();
  const field = document.activeElement as HTMLInputElement;
  const editing = current.name === "group" && field?.id === "detail-search";
  const selectionStart = editing ? field.selectionStart : null;
  const selectionEnd = editing ? field.selectionEnd : null;
  const info = sheetData(current);
  const y = preserve ? $("sheet-body")?.scrollTop || 0 : 0;
  const x = preserve ? dialog.querySelector(".table-scroll")?.scrollLeft || 0 : 0;
  if (dialog.contains(menu)) document.body.append(menu, tip);
  const back = layers.length > 1 && current.name !== "acting" && current.name !== "review";
  const parent = layers.at(-2);
  const fromGroup = parent?.name === "group" && (current.name === "group" || current.name === "selection");
  const returnButton = fromGroup
    ? `<button class="parent-link" ${attrs("back")} aria-label="${esc(t("main.returnTo", { title: parent.detail.source.title }))}">${icon("ChevronLeft", 16)}<span class="truncate">${esc(parent.detail.source.title)}</span></button><span class="path-divider">/</span>`
    : back
      ? glyphButton("back", t("main.back"), "ChevronLeft")
      : "";
  const controls = current.name !== "acting" ? glyphButton("close", t("common.close"), "X") : "";
  dialog.className = info.style || "";
  dialog.setAttribute("aria-labelledby", "sheet-title");
  dialog.innerHTML = `<div class="sheet-top">${returnButton}<h2 id="sheet-title">${esc(info.title)}</h2>${info.action ?? ""}${controls}</div>
    <div id="sheet-body">${info.body}</div>${info.foot ? `<div class="sheet-foot">${info.foot}</div>` : ""}`;
  // WebKit makes the rest of the document inert while a modal is open.
  if (current.name === "group") dialog.append(menu, tip);
  if (!dialog.open) dialog.showModal();
  const scroll = current.name === "group" ? current.scroll : undefined;
  $("sheet-body").scrollTop = scroll?.top ?? y;
  const table = dialog.querySelector(".table-scroll");
  if (table) table.scrollLeft = scroll?.left ?? x;
  if (current.name === "group") current.scroll = undefined;
  if (editing) {
    const input = $<HTMLInputElement>("detail-search");
    input.focus({ preventScroll: true });
    input.setSelectionRange(selectionStart, selectionEnd);
  }
}
function push(l: Layer) {
  const parent = layer();
  if (parent?.name === "group")
    parent.scroll = {
      top: $("sheet-body").scrollTop,
      left: dialog.querySelector(".table-scroll")?.scrollLeft ?? 0,
    };
  layers.push(l);
  drawSheet();
}
function openSelection(lens: Selection, view: ViewState, fromPage = false) {
  const parent = layer();
  if (parent?.name === "group")
    lens.relativeTo = fromPage
      ? t("main.scopePage")
      : parent.detail.query.trim()
        ? t("main.scopeSearch")
        : t("main.scopeParent");
  if (lens.filters.some((f) => f.members)) push({ name: "group", detail: openGroup(lens, view) });
  else push({ name: "selection", lens, view, limit: 40 });
}
function info(sheet: Sheet) {
  push({ name: "generic", sheet });
}
function closeSheet(cancelReview = true) {
  if (layer()?.name === "acting") return;
  if (layers.some((l) => l.name === "browsing")) send("stop-inspect");
  if (cancelReview && layers.some((l) => l.name === "review" || l.name === "waiting")) send("cancel-review");
  layers.length = 0;
  hideMenu();
  if (dialog.contains(menu)) document.body.append(menu, tip);
  dialog.close();
  dialog.replaceChildren();
  review = undefined;
  pendingOffloadItems = [];
  offloadStorageId = "";
  hovering = false;
  highlight();
}
function back() {
  if (layer()?.name === "acting") return;
  if (layers.length <= 1) {
    closeSheet();
    return;
  }
  if (layer()?.name === "browsing") send("stop-inspect");
  if (layer()?.name === "review" || layer()?.name === "waiting") send("cancel-review");
  layers.pop();
  drawSheet();
}
function busy(message: string, stage: "acting" | "waiting" | "browsing") {
  push({
    name: stage,
    sheet: {
      title: message,
      body: `<div class="loading">${empty("LoaderCircle", message, stage === "waiting" ? t("main.loadingCheck") : "")}</div>`,
    },
  });
}
function startReview(ids: string[]) {
  if (!ids.length) return;
  if (progress) {
    info({ title: t("main.measuring"), body: note(t("main.waitScan")) });
    return;
  }
  busy(t("main.reviewWaiting"), "waiting");
  send("review", { ids });
}
function choose(list: DataItem[]) {
  if (!list.length) {
    toast(t("main.notFoundItems"), true);
    return;
  }
  checked = new Set(list.map((i) => i.id));
  selection = list;
  push({ name: "choose" });
}
function openFolder(id: string, components: string[]) {
  busy(t("main.inspectWait"), "browsing");
  send("inspect", { id, components });
}
function openRule(
  trigger: Trigger = "storage",
  target: string = "",
  owner?: string,
  action?: RuleAction,
) {
  push({ name: "rule", rule: initialRule(trigger, target, rawItems(), owner, action) });
}
const ruleSelectIds = new Set([
  "rule-category",
  "rule-condition",
  "rule-target",
  "rule-storage-owner",
  "rule-schedule-kind",
  "rule-action-mode",
  "rule-action",
  "rule-action-target",
  "rule-action-owner",
  "rule-action-age",
  "rule-window",
  "rule-interval",
]);
function setSearch() {
  if (v.page !== "map") navigate("map");
  showSearch = true;
  renderBody();
  $("search")?.focus();
}
function toggleBasket(id: string) {
  const i = byID(id);
  if (!i?.cleanup) return;
  if (basket.has(id)) basket.delete(id);
  else basket.add(id);
  renderBody();
  if (layer()?.name === "item") drawSheet(true);
}
function alertProcess(key: string, lower: boolean) {
  const l = layer();
  if (l?.name !== "process" || key !== l.row.pid + "-" + l.row.start) return;
  info(processQuestion(l.row, lower));
}
function doProcess(key: string, action: string) {
  const [pid, start] = key.split("-").map(Number);
  busy(t("main.processing"), "acting");
  send(action, { pid, start });
}
function findAdvice(id: string) {
  return (
    s.plans[v.planMetric].find((a) => a.id === id) ??
    Object.values(s.plans)
      .flat()
      .find((a) => a.id === id)
  );
}
function preferredStorage(storages: ExternalStorage[], signal?: string) {
  if (signal === "cloud-offload")
    return storages.find((st) => st.kind === "cloud") ?? storages[0];
  if (signal === "offload") return storages.find((st) => st.kind === "ssd") ?? storages[0];
  return storages[0];
}
function continuePendingOffload(addedId = "") {
  const storages = s.settings.externalStorages ?? [];
  if (!pendingOffloadItems.length || !storages.length) return;
  selection = pendingOffloadItems;
  checked = new Set(selection.map((i) => i.id));
  pendingOffloadItems = [];
  offloadStorageId = storages.find((st) => st.id === addedId)?.id ?? storages[0].id;
  const active = layer();
  if (active?.name === "external-storage") {
    layers[layers.length - 1] = { name: "offload" };
    drawSheet();
  } else push({ name: "offload" });
}
function copyText(text: string, message = t("main.copied")) {
  if (!text) return;
  const native = !!(window.ipc?.postMessage || window.webkit?.messageHandlers?.host?.postMessage);
  if (native) {
    send("copy", { text });
  } else if (navigator.clipboard?.writeText) {
    navigator.clipboard
      .writeText(text)
      .then(() => toast(message))
      .catch(() => toast(t("main.copyFailed"), true));
  } else {
    toast(t("main.copyFailed"), true);
  }
}
function copyAdviceCommand(id: string) {
  const item = findAdvice(id);
  if (!item?.command) return;
  copyText(item.command, t("main.copiedCommand"));
}
function copyConsultPrompt(id: string) {
  const item = findAdvice(id);
  if (!item) return;
  copyText(buildConsultPrompt(item, s), t("main.copiedPrompt"));
}
function confirmAdviceProcess(id: string, lower: boolean) {
  const item = findAdvice(id);
  if (!item) return;
  const row = adviceProcessRow(item, s, lower);
  if (row) info(processQuestion(row, lower));
}
function handleAdvice(id: string, rule = false) {
  const item = findAdvice(id);
  if (!item) return;
  if (rule) {
    push({ name: "rule", rule: ruleFromAdvice(item, rawItems()) });
    return;
  }
  if (item.type === "free") {
    push({ name: "changes", by: "owner", limit: 24 });
    return;
  }
  if (item.type === "storage" || item.type === "inspect") {
    const matches = item.itemIDs
      .map(byID)
      .filter((i): i is DataItem => !!i);
    if (matches.length > 1) {
      if (matches.every((i) => i.owner === matches[0].owner)) {
        const first = matches[0];
        metric(
          "storage",
          [{ key: "owner", value: first.owner, id: first.classification?.id }],
          true,
        );
      } else if (item.kind) {
        metric("storage", [{ key: "kind", value: item.kind }], true);
      } else {
        push({ name: "item", item: matches[0] });
      }
    } else if (matches[0]) {
      push({ name: "item", item: matches[0] });
    } else if (item.kind) {
      metric("storage", [{ key: "kind", value: item.kind }], true);
    }
    return;
  }
  const active = s.live?.rows.some((p) => p.owner === item.owner);
  metric(
    item.type,
    item.owner && (active || item.type === "memory") ? [{ key: "owner", value: item.owner }] : [],
    true,
  );
  if (item.type === "memory" && item.owner && !active) {
    v.trend = 86400;
    renderBody();
  }
}
function selectPlan(name: Metric, focus = false) {
  if (v.page !== "plan" || !planMetrics.includes(name)) return;
  v.planMetric = name;
  renderBody();
  top.innerHTML = heading(s, v, progress);
  scroller.scrollTop = 0;
  if (focus) $("plan-tab-" + name).focus({ preventScroll: true });
}

function click(action: string, value: string, el: HTMLElement) {
  const l = layer();
  hideMenu();
  if (["age", "eligible", "device", "remove-filter", "focus-map", "close-search"].includes(action))
    v.chartPage = undefined;
  switch (action) {
    case "collapse":
      v.collapsed = !v.collapsed;
      render();
      break;
    case "page":
      navigate(value as Page);
      break;
    case "plan-tab":
      selectPlan(value as Metric, el.matches(":focus-visible"));
      break;
    case "plan-all":
      metric(v.planMetric, [], true);
      break;
    case "plan-owner":
      metric(v.planMetric, [{ key: "owner", value, id: el.dataset.origin }], true);
      break;
    case "metric":
      metric(value as Metric);
      break;
    case "chart-page":
      setChartPage(el.dataset.axis, Number(value));
      break;
    case "mode": {
      const view = currentMap();
      view.mode = value as Mode;
      view.limit = 70;
      refreshMap();
      if (l?.name === "group") dialog.querySelector<HTMLElement>(".segment .on")?.focus({ preventScroll: true });
      else if (scroller.scrollTop > 300) board.querySelector(".breakdown")?.scrollIntoView({ block: "start" });
      break;
    }
    case "scan":
      send("scan");
      break;
    case "cancel-scan":
      send("cancel-scan");
      break;
    case "pin":
      metric("storage", [{ key: "kind", value }]);
      break;
    case "clear":
      clear();
      render();
      break;
    case "close":
      closeSheet();
      break;
    case "back":
      back();
      break;
    case "freeze":
      v.frozen = !v.frozen;
      if (!v.frozen && recent.length) s.live = recent.at(-1);
      render();
      break;
    case "curve":
      v.swapCurve = value === "swap";
      v.trend = v.swapCurve && s.guardPoints.length > 1 ? 86400 : 60;
      renderBody();
      break;
    case "period":
      v.trend = Number(value);
      renderBody();
      break;
    case "historical-owner":
      metric("memory", [{ key: "owner", value }], true);
      v.trend = 86400;
      renderBody();
      break;
    case "changes":
      push({ name: "changes", by: "owner", limit: 24 });
      break;
    case "group-change":
      if (l?.name === "changes") {
        l.by = value as Grouping;
        l.limit = 24;
        drawSheet();
      }
      break;
    case "more-changes":
      if (l?.name === "changes") {
        l.limit = Infinity;
        drawSheet(true);
      }
      break;
    case "view-change":
      if (l?.name === "changes") metric("storage", [{ key: l.by, value }]);
      break;
    case "scope":
      info(
        scopeSheet(
          s,
          v.page === "map" ? v : { ...v, metric: "storage" },
          v.page === "map" ? scopeData.items : rawItems(),
        ),
      );
      break;
    case "evidence":
      info(evidenceSheet(s));
      break;
    case "export":
      info(
        exportSheet(
          v.page !== "map"
            ? rawItems().length
            : v.metric === "storage"
              ? scopeData.items.length
              : scopeData.processes.length,
          v.page === "map" ? v.metric : "storage",
          v.page === "map" ? [v.left, v.right] : undefined,
          v.page === "plan" ? v.planMetric : undefined,
        ),
      );
      break;
    case "do-export":
      send("export", {
        format: value,
        ...(v.page === "plan" ? { plan: v.planMetric } : {}),
        ...(v.page !== "map"
          ? {}
          : v.metric === "storage"
            ? { ids: scopeData.items.map((i) => i.id), axes: [v.left, v.right] }
            : {
                processes: scopeData.processes.map((p) => p.pid + "-" + p.start),
                metric: v.metric,
                axes: [v.left, v.right],
              }),
      });
      break;
    case "search":
      setSearch();
      break;
    case "close-search":
      showSearch = false;
      v.search = "";
      renderBody();
      break;
    case "filters":
      popover(el, filterMenu(v, s));
      break;
    case "axis":
      popover(el, axesMenu(value, currentMap()));
      break;
    case "axis-set":
      changeAxis(currentMap(), el.dataset.axis === "left" ? "left" : "right", value as FilterKey);
      refreshMap();
      break;
    case "device":
      v.device = Number(value);
      renderBody();
      break;
    case "age":
      v.age = Number(value);
      renderBody();
      break;
    case "eligible":
      v.cleanupOnly = !v.cleanupOnly;
      renderBody();
      break;
    case "remove-filter":
      v.filters.splice(Number(value), 1);
      render();
      break;
    case "sort":
      v.reversed = v.sort === value ? !v.reversed : false;
      v.sort = value;
      renderBody();
      break;
    case "more":
      v.limit += 100;
      renderBody();
      break;
    case "axis-list":
    case "node":
    case "cell": {
      const detail = l?.name === "group" ? groupChart(l.detail) : undefined;
      const data = detail?.data ?? scopeData,
        view = detail?.view ?? v;
      if (action === "axis-list") {
        const all = detail?.page;
        if (value === "left" || value === "right")
          openSelection(selectAxis(all?.all ?? data, all?.view ?? view, value), all?.view ?? view);
      } else {
        const left = el.dataset.left == null ? undefined : Number(el.dataset.left);
        const right = el.dataset.right == null ? undefined : Number(el.dataset.right);
        openSelection(select(data, view, left, right), view, !!detail?.page);
      }
      break;
    }
    case "sub-left":
    case "sub-right":
      if (l?.name === "group") {
        const { data, view, listSide } = groupChart(l.detail);
        const idx = data.grid[listSide].findIndex((n) => n.key === value);
        if (idx >= 0)
          openSelection(
            select(data, view, listSide === "left" ? idx : undefined, listSide === "right" ? idx : undefined),
            view,
          );
      } else if (l?.name === "selection")
        openSelection(splitSelection(l.lens, value, action === "sub-left", l.view), l.view);
      break;
    case "member-mode":
      if (l?.name === "group") {
        l.detail.individual = !l.detail.individual;
        l.detail.view.chartPage = undefined;
        drawSheet();
        dialog.querySelector<HTMLElement>('[data-action="member-mode"]')?.focus({ preventScroll: true });
      }
      break;
    case "reset-detail-search":
      if (l?.name === "group") {
        l.detail.query = "";
        l.detail.view.chartPage = undefined;
        drawSheet();
        $("detail-search").focus({ preventScroll: true });
      }
      break;
    case "focus-map":
      if (l?.name === "selection" || l?.name === "group") {
        if (l.name === "group") {
          const chart = groupChart(l.detail);
          v.filters = (chart.page ?? chart).view.filters;
          v.left = l.detail.view.left;
          v.right = l.detail.view.right;
        } else {
          v.filters = refineFilters(l.view.filters, l.lens.filters);
          v.left = l.view.left;
          v.right = l.view.right;
        }
        closeSheet();
        scroller.scrollTop = 0;
        render();
      }
      break;
    case "view-resource": {
      const key = el.dataset.axis === "workspace" ? "workspace" : "owner";
      const id = el.dataset.origin;
      const name = el.dataset.metric;
      if (id && (name === "memory" || name === "cpu" || name === "storage")) metric(name, [{ key, value, id }]);
      break;
    }
    case "more-selection":
      if (l?.name === "selection") {
        l.limit += 100;
        drawSheet(true);
      }
      break;
    case "item": {
      const item = byID(value);
      if (item) push({ name: "item", item });
      break;
    }
    case "reveal":
      send("reveal", { id: value });
      break;
    case "inspect":
      openFolder(value, []);
      break;
    case "folder-age":
      if (l?.name === "folder") {
        l.idle = Number(value);
        l.limit = 80;
        drawSheet();
      }
      break;
    case "more-folder":
      if (l?.name === "folder") {
        l.limit += 100;
        drawSheet(true);
      }
      break;
    case "child":
    case "reveal-child":
    case "crumb":
    case "reveal-here": {
      if (l?.name !== "folder") return;
      const c = l.contents;
      const components =
        action === "crumb"
          ? c.components.slice(0, Number(value))
          : action === "reveal-here"
            ? c.components
            : [...c.components, c.rows[Number(value)].name];
      if (action.startsWith("reveal")) send("reveal", { id: c.itemID, components });
      else {
        if (action === "crumb") {
          const match = layers.findIndex(
            (item) => item.name === "folder" && item.contents.components.length === components.length,
          );
          if (match >= 0) {
            layers.splice(match + 1);
            drawSheet();
            break;
          }
        }
        openFolder(c.itemID, components);
      }
      break;
    }
    case "basket":
      toggleBasket(value);
      break;
    case "add-lens":
      if (l?.name === "selection") {
        l.lens.rows.filter((i) => i.cleanup).forEach((i) => basket.add(i.id));
        closeSheet();
        renderBody();
      }
      break;
    case "clear-basket":
      basket.clear();
      renderBody();
      break;
    case "review-basket":
      choose(rawItems().filter((i) => basket.has(i.id)));
      break;
    case "candidates": {
      const ids = new Set(s.plans.storage.filter((a) => a.type === "storage").flatMap((a) => a.itemIDs));
      choose(scopeData.items.filter((i) => ids.has(i.id)));
      break;
    }
    case "sim-erase":
    case "sim-delete": {
      const dev = (s.simulators || []).find((d) => d.udid === value);
      if (!dev) break;
      const erase = action === "sim-erase";
      const detail = t("main.simDetail", { name: dev.name, runtime: dev.runtime, size: size(dev.bytes) });
      const body = erase
        ? t("main.simEraseBody", { detail }) + (dev.state === "Booted" ? t("main.simEraseBooted") : "")
        : t("main.simDeleteBody", { detail });
      info({
        title: erase ? t("main.simEraseTitle") : t("main.simDeleteTitle"),
        body: note(body, true),
        foot:
          button("back", t("common.cancel")) +
          (erase
            ? button("do-sim-erase", t("plan.simErase"), "RotateCcw", dev.udid, "soft")
            : button("do-sim-delete", t("plan.simDelete"), "Trash2", dev.udid, "danger")),
      });
      break;
    }
    case "do-sim-erase":
    case "do-sim-delete": {
      const dev = (s.simulators || []).find((d) => d.udid === value);
      if (!dev) break;
      closeSheet();
      busy(t("main.simProcessing"), "acting");
      send(action === "do-sim-erase" ? "sim-erase" : "sim-delete", {
        udid: dev.udid,
        name: dev.name,
        bytes: dev.bytes,
        booted: dev.state === "Booted",
      });
      break;
    }
    case "review-one":
      startReview([value]);
      break;
    case "review-checked":
      startReview([...checked]);
      break;
    case "review-again":
      if (review) {
        const ids = review.lines.filter((x) => !x.block).map((x) => x.item.id);
        back();
        startReview(ids);
      }
      break;
    case "trash":
      if (review?.canProceed && l?.name === "review") {
        busy(t("main.trashing"), "acting");
        send("trash", { ids: review.lines.map((x) => x.item.id) });
      }
      break;
    case "purge":
      send("purge", { id: value });
      break;
    case "restore":
      busy(t("main.restoring"), "acting");
      send("restore", { id: value });
      break;
    case "advice":
    case "advice-rule":
      handleAdvice(value, action === "advice-rule");
      break;
    case "advice-consult": {
      const item = findAdvice(value);
      if (item) info(consultSheet(item, s));
      break;
    }
    case "copy-command":
      copyAdviceCommand(value);
      break;
    case "copy-consult":
      copyConsultPrompt(value);
      break;
    case "advice-trash": {
      const item = findAdvice(value);
      if (!item) break;
      choose(trashableItems(item, s));
      break;
    }
    case "advice-offload": {
      const item = findAdvice(value);
      if (!item) break;
      const items = offloadableItems(item, s);
      if (!items.length) break;
      const storages = s.settings.externalStorages ?? [];
      if (!storages.length) {
        pendingOffloadItems = items;
        externalStorageKind = item.signal === "cloud-offload" ? "cloud" : "ssd";
        push({ name: "external-storage" });
      } else {
        pendingOffloadItems = [];
        selection = items;
        checked = new Set(items.map((i) => i.id));
        offloadStorageId = preferredStorage(storages, item.signal)?.id ?? storages[0].id;
        push({ name: "offload" });
      }
      break;
    }
    case "advice-quit":
      confirmAdviceProcess(value, false);
      break;
    case "advice-lower":
      confirmAdviceProcess(value, true);
      break;
    case "process": {
      const rows = l?.name === "selection" ? l.lens.processes : scopeData.processes;
      const row = rows.find((p) => p.pid + "-" + p.start === value);
      if (row) push({ name: "process", row });
      break;
    }
    case "confirm-lower":
    case "confirm-quit":
      alertProcess(value, action === "confirm-lower");
      break;
    case "lower":
    case "quit":
    case "reset":
      doProcess(value, action);
      break;
    case "monitor-selection": {
      const owner =
        l?.name === "selection"
          ? l.lens.filters.find((f) => f.key === "owner" || (f.key === "project" && f.value !== "プロジェクト外"))
              ?.value
          : l?.name === "item"
            ? l.item.owner
            : v.filters.find((f) => f.key === "owner")?.value;
      openRule("storage", value, owner);
      break;
    }
    case "new-rule":
      openRule("storage", value || "キャッシュ");
      break;
    case "new-trigger": {
      const trigger = value as Trigger;
      const action = (el.dataset.ruleAction as RuleAction | undefined) || undefined;
      openRule(trigger, trigger === "storage" ? "キャッシュ" : "", undefined, action);
      break;
    }
    case "rule-owner":
      openRule("cpu", value);
      break;
    case "edit-rule":
    case "toggle-rule": {
      const rule = s.rules.find((r) => r.id === value);
      if (!rule) break;
      if (action === "edit-rule") push({ name: "rule", rule: { ...rule } });
      else send("rule", { rule: { ...rule, enabled: !rule.enabled } });
      break;
    }
    case "combo-pick": {
      const targetId = el.dataset.comboTarget;
      if (targetId && l?.name === "rule") {
        const input = document.getElementById(targetId) as HTMLInputElement | null;
        if (input) input.value = value;
        el.closest(".combo-menu")?.setAttribute("hidden", "");
        const current = readRule(l.rule, rawItems());
        if (current) {
          l.rule = current;
          drawSheet();
        }
      }
      break;
    }
    case "rule-category":
    case "rule-action-mode":
      if (l?.name === "rule") {
        const input = document.getElementById(action) as HTMLInputElement | null;
        if (input) input.value = value;
        const current = readRule(l.rule, rawItems());
        if (current) {
          l.rule = current;
          drawSheet();
        }
      }
      break;
    case "save-rule":
      if (l?.name === "rule") {
        const rule = readRule(l.rule, rawItems());
        if (rule) send("rule", { rule });
      }
      break;
    case "delete-rule":
      info({
        title: t("main.deleteRuleTitle"),
        body: note(t("main.deleteRuleBody")),
        foot: button("back", t("common.cancel")) + button("remove-rule", t("main.deleteRuleConfirm"), "Trash2", value, "danger"),
      });
      break;
    case "remove-rule":
      send("remove-rule", { id: value });
      break;
    case "setting":
      send("setting", { id: value, value: el.getAttribute("aria-checked") !== "true" });
      break;
    case "check-update":
      send("check-update");
      break;
    case "install-update":
      send("install-update");
      break;
    case "add-folder":
      closeSheet();
      send("add-folder");
      break;
    case "external-storage-sheet":
      pendingOffloadItems = [];
      push({ name: "external-storage" });
      break;
    case "external-storage-tab":
      externalStorageKind = value === "cloud" ? "cloud" : "ssd";
      drawSheet(true);
      break;
    case "pick-external-storage":
      send("add-external-storage", { kind: value === "cloud" ? "cloud" : "ssd" });
      break;
    case "register-detected-storage":
      send("add-external-storage", {
        kind: el.dataset.kind || "ssd",
        name: el.dataset.name || "",
        path: value,
      });
      break;
    case "remove-external-storage":
      send("remove-external-storage", { id: value });
      break;
    case "toggle-external-storage-symlink":
      break;
    case "select-offload-storage":
      offloadStorageId = value;
      drawSheet(true);
      break;
    case "run-offload": {
      const ids = [...checked];
      if (!ids.length || !offloadStorageId) break;
      busy(t("main.offloading"), "acting");
      send("offload", { ids, storageId: offloadStorageId });
      break;
    }
    case "automatic-folder":
    case "linked-folders":
    case "remove-folder":
      send("setting", { id: action, value });
      break;
    case "pins":
      push({ name: "pins" });
      break;
    case "auto-pins":
      send("setting", { id: action });
      break;
    case "pin-toggle": {
      const pins = defaultPins(s.scan?.items || [], s.settings.pins);
      send("setting", {
        id: "pins",
        value: pins.includes(value) ? pins.filter((p) => p !== value) : [...pins, value],
      });
      break;
    }
    case "ignore":
      send("setting", { id: "ignore", value });
      break;
    case "ignored":
      push({ name: "ignored" });
      break;
  }
}

document.addEventListener("mousedown", (event) => {
  if ((event.target as Element).closest(".combo-option")) event.preventDefault();
});
document.addEventListener("click", (event) => {
  const targetEl = event.target as Element;
  if (!targetEl.closest(".combo")) {
    dialog.querySelectorAll<HTMLElement>(".combo-menu").forEach((m) => (m.hidden = true));
  }
  const link = targetEl.closest<HTMLAnchorElement>('a[href^="https://"]');
  if (link) {
    const native = !!(window.ipc?.postMessage || window.webkit?.messageHandlers?.host?.postMessage);
    if (native) {
      event.preventDefault();
      send("open-url", { url: link.href });
      return;
    }
  }
  const elem = (event.target as Element).closest<HTMLElement>("[data-action]");
  if (elem && !elem.hasAttribute("disabled")) click(elem.dataset.action!, elem.dataset.value || "", elem);
  else if (!menu.contains(event.target as Element)) hideMenu();
});
dialog.addEventListener("click", (e) => {
  if (e.target !== dialog) return;
  const b = dialog.getBoundingClientRect();
  if (e.clientX < b.left || e.clientX > b.right || e.clientY < b.top || e.clientY > b.bottom) closeSheet();
});
dialog.addEventListener("cancel", (e) => {
  e.preventDefault();
  if (menu.classList.contains("on")) hideMenu();
  else back();
});
document.addEventListener("keydown", (event) => {
  const target = event.target as HTMLElement;
  if (
    v.page === "plan" &&
    target.matches('[role="tab"]') &&
    ["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)
  ) {
    event.preventDefault();
    const current = planMetrics.indexOf(v.planMetric);
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? planMetrics.length - 1
          : (current + (event.key === "ArrowRight" ? 1 : -1) + planMetrics.length) % planMetrics.length;
    selectPlan(planMetrics[next], true);
    return;
  }
  if (event.key === "Escape" && !dialog.open) {
    if (menu.classList.contains("on")) hideMenu();
    else if (showSearch) {
      v.search = "";
      showSearch = false;
      renderBody();
    } else if (v.filters.length) {
      clear();
      render();
    }
  }
  if (event.key === "Enter" || event.key === " ") {
    const row = target.closest<HTMLElement>(".clickable,.ribbon");
    if (row && row === target) {
      event.preventDefault();
      click(row.dataset.action!, row.dataset.value || "", row);
    }
  }
  if (menu.classList.contains("on") && ["ArrowDown", "ArrowUp"].includes(event.key)) {
    event.preventDefault();
    const entries = [...menu.querySelectorAll<HTMLElement>("button")];
    const n = (entries.indexOf(target) + (event.key === "ArrowDown" ? 1 : -1) + entries.length) % entries.length;
    entries[n]?.focus();
  }
});
document.addEventListener("compositionstart", () => {
  composing = true;
});
document.addEventListener("compositionend", (e) => {
  composing = false;
  const input = e.target as HTMLInputElement;
  if (input.id === "search") renderBody();
  if (input.id === "detail-search") updateDetailSearch(input.value);
});
function updateDetailSearch(query: string) {
  const l = layer();
  if (l?.name !== "group") return;
  l.detail.query = query;
  l.detail.view.chartPage = undefined;
  if (!composing) drawSheet();
}
document.addEventListener("input", (event) => {
  const el = event.target as HTMLInputElement;
  if (el.id === "search") {
    v.chartPage = undefined;
    v.search = el.value;
    v.limit = 70;
    if (!composing) renderBody();
  }
  if (el.id === "detail-search") updateDetailSearch(el.value);
  if (el.id === "group-search") {
    const needle = el.value.toLowerCase().normalize();
    dialog.querySelectorAll<HTMLElement>("[data-text]").forEach((node) => {
      node.hidden = !node.dataset.text?.normalize().toLowerCase().includes(needle);
    });
  }
  if (el.classList.contains("combo-input")) {
    const menuEl = el.parentElement?.querySelector<HTMLElement>(".combo-menu");
    if (menuEl) {
      const needle = el.value.trim().toLowerCase().normalize();
      menuEl.querySelectorAll<HTMLElement>(".combo-option").forEach((opt) => {
        const text = (opt.dataset.text || "").toLowerCase().normalize();
        opt.hidden = !!needle && !text.includes(needle);
      });
      menuEl.hidden = false;
    }
  }
});
document.addEventListener("focusin", (event) => {
  const el = event.target as HTMLElement;
  if (!el.classList?.contains("combo-input")) return;
  dialog.querySelectorAll<HTMLElement>(".combo-menu").forEach((m) => (m.hidden = true));
  const menuEl = el.parentElement?.querySelector<HTMLElement>(".combo-menu");
  if (menuEl) {
    const needle = (el as HTMLInputElement).value.trim().toLowerCase().normalize();
    menuEl.querySelectorAll<HTMLElement>(".combo-option").forEach((opt) => {
      const text = (opt.dataset.text || "").toLowerCase().normalize();
      opt.hidden = !!needle && !text.includes(needle);
    });
    menuEl.hidden = false;
  }
});
document.addEventListener("change", (event) => {
  const el = event.target as HTMLInputElement,
    l = layer();
  if (el.dataset.pageAxis) {
    setChartPage(el.dataset.pageAxis, Number(el.value));
    return;
  }
  if (el.dataset.action === "toggle-external-storage-symlink") {
    send("toggle-external-storage-symlink", { id: el.dataset.value, symlink: el.checked });
    return;
  }
  const id = el.dataset.check;
  if (id) {
    if (el.checked) checked.add(id);
    else checked.delete(id);
    drawSheet(true);
    return;
  }
  if (el.dataset.language) {
    send("setting", { key: "language", value: el.value });
    return;
  }
  if (el.dataset.setting) {
    send("setting", { id: el.dataset.setting, value: Number(el.value) });
    return;
  }
  if (l?.name === "rule" && ruleSelectIds.has(el.id)) {
    const current = readRule(l.rule, rawItems());
    if (current) {
      l.rule = current;
      drawSheet();
    }
    return;
  }
});
document.addEventListener("mouseover", (e) => {
  const target = e.target as Element;
  const region = target.closest(".flow,.matrix,.details");
  if (!region && !hovering) return;
  hovering = !!region;
  highlight(target);
});
dialog.addEventListener("mouseover", (event) => {
  const el = event.target as Element;
  const track = el.closest(".history-series");
  for (const item of dialog.querySelectorAll<HTMLElement>(".readout")) {
    const time = track?.contains(item) ? el.getAttribute("data-reading") : null;
    item.textContent = time || item.dataset.default || "";
  }
});
document.addEventListener("mousemove", (e) => {
  const target = (e.target as Element).closest<HTMLElement>("[data-tip]");
  if (!target || menu.classList.contains("on") || (dialog.open && !dialog.contains(tip))) {
    tip.classList.remove("on");
    return;
  }
  tip.textContent = target.dataset.tip || "";
  tip.className = "on";
  tip.style.left = Math.max(8, Math.min(e.clientX + 13, window.innerWidth - tip.offsetWidth - 12)) + "px";
  tip.style.top =
    (e.clientY > window.innerHeight - tip.offsetHeight - 30 ? e.clientY - tip.offsetHeight - 12 : e.clientY + 18) +
    "px";
});
document.addEventListener("mouseleave", () => {
  hovering = false;
  highlight();
  tip.className = "";
});
scroller.addEventListener("scroll", () => {
  hideMenu();
  hovering = false;
});
dialog.addEventListener(
  "scroll",
  (event) => {
    if (!menu.contains(event.target as Node)) hideMenu();
  },
  true,
);
window.addEventListener("resize", () => {
  hideMenu();
  clearTimeout(resize);
  resize = window.setTimeout(() => {
    renderBody();
    if (layer()?.name === "group") drawSheet(true);
  }, 120);
});
function complete() {
  if (layer()?.name === "acting") layers.pop();
  closeSheet();
}
window.strataEvent = (e: Event) => {
  if (!s && e.type !== "init" && e.type !== "failure" && e.type !== "message") return;
  switch (e.type) {
    case "init":
      s = e.payload;
      if (e.payload.locale) setLocale(e.payload.locale);
      render();
      break;
    case "sample":
      recent = recent.filter((p) => p.at >= e.payload.at - 65);
      recent.push(e.payload);
      if (!v.frozen || v.metric === "storage") {
        s.live = e.payload;
        if (v.page === "plan" && !dialog.open) updatePlanReadings(board, s, v.planMetric);
        if (v.page === "map") {
          meters.innerHTML = metrics(s, v);
          if (v.metric !== "storage" && !dialog.open && document.activeElement?.id !== "search") {
            if (hovering) {
              const chart = board.querySelector(".trend");
              if (chart) chart.outerHTML = trend(s, v, recent);
            } else renderBody();
          }
        }
      }
      break;
    case "progress":
      progress = e.payload ?? undefined;
      $("progress").innerHTML = progressBar(progress);
      top.innerHTML = heading(s, v, progress);
      if (!s.scan) renderBody();
      break;
    case "scan":
      s.scan = e.payload;
      for (const id of basket) if (!byID(id)?.cleanup) basket.delete(id);
      if (v.device && !s.scan.volumes.some((d) => d.device === v.device)) v.device = 0;
      if (layer()?.name === "review") {
        closeSheet();
        toast(t("main.scanChanged"));
      }
      render();
      break;
    case "refresh": {
      if (!("simulators" in e.payload)) delete s.simulators;
      const localeChanged = !!e.payload.locale && e.payload.locale !== getLocale();
      if (e.payload.locale) setLocale(e.payload.locale);
      if (localeChanged) applyStaticLabels();
      Object.assign(s, e.payload);
      const active = layer();
      if (
        active?.name === "external-storage" &&
        pendingOffloadItems.length > 0 &&
        (s.settings.externalStorages ?? []).length > 0
      ) {
        continuePendingOffload();
      } else if (
        localeChanged &&
        active &&
        !["acting", "waiting", "browsing", "group", "selection", "folder", "rule", "review", "choose"].includes(active.name)
      ) {
        drawSheet(true);
      } else if (
        active &&
        ["pins", "item", "ignored", "external-storage", "offload"].includes(active.name)
      ) {
        drawSheet(true);
      }
      if (v.page !== "map" || !v.frozen) render();
      break;
    }
    case "update":
      s.update = e.payload;
      if (v.page === "settings") renderBody();
      break;
    case "failure":
      if (layer()?.name === "acting" || layer()?.name === "waiting" || layer()?.name === "browsing") layers.pop();
      info({ title: t("main.failedTitle"), body: note(e.payload, true), foot: button("close", t("common.close")) });
      break;
    case "message":
      toast(e.payload);
      break;
    case "purging":
      busy(t("main.purging"), "acting");
      break;
    case "inspect-item": {
      const item = byID(e.payload);
      if (item) {
        closeSheet();
        push({ name: "item", item });
      }
      break;
    }
    case "inspect-process":
      closeSheet();
      push({ name: "process", row: e.payload });
      break;
    case "reviewing":
      closeSheet(false);
      busy(t("main.reviewWaiting"), "waiting");
      break;
    case "review":
      if (layer()?.name === "waiting") {
        layers.pop();
        review = e.payload;
        push({ name: "review" });
      }
      break;
    case "contents":
      if (layer()?.name === "browsing") {
        layers.pop();
        const parent = layer();
        push({
          name: "folder",
          contents: e.payload,
          limit: 80,
          idle: parent?.name === "folder" ? parent.idle : 0,
        });
      }
      break;
    case "external-storage-added": {
      const payload = e.payload;
      const addedId =
        typeof payload === "string"
          ? payload
          : payload && typeof payload === "object"
            ? payload.storageId ?? payload.id ?? ""
            : "";
      if (layer()?.name === "external-storage") {
        if (pendingOffloadItems.length) continuePendingOffload(addedId);
        else drawSheet(true);
      }
      break;
    }
    case "done":
      complete();
      if (e.payload.page) navigate(e.payload.page);
      else render();
      toast(e.payload.message);
      break;
    case "show-plan":
      navigate("plan", e.payload);
      break;
    case "navigate":
      if (e.payload === "search" && layer()?.name === "group") {
        hideMenu();
        const input = $<HTMLInputElement>("detail-search");
        input.focus({ preventScroll: true });
        input.select();
        break;
      }
      if (dialog.open) closeSheet();
      if (e.payload === "search") setSearch();
      else navigate(e.payload as Page);
      break;
  }
};
window.addEventListener("error", (e) => {
  const loc = e.filename ? ` (${e.filename.split("/").pop()}:${e.lineno}:${e.colno})` : "";
  send("ui-error", { error: `${e.message || "Unknown error"}${loc}` });
});
send("ready");
