import type { DataItem, Filter, FilterKey, Metric, ProcessRow, ViewState } from "./schema";

export const GiB = 2 ** 30,
  MiB = 2 ** 20;
export const now = () => Math.floor(Date.now() / 1000);
export const total = <T>(list: T[], get: (entry: T) => number) => list.reduce((n, e) => n + get(e), 0);
export const latest = (i: DataItem) => Math.max(i.modified || 0, i.accessed || 0, i.lastUse || 0);
export const daysAgo = (n: number | undefined, at = now()) =>
  n ? Math.max(0, Math.floor((at - n) / 86400)) : undefined;
export const shorten = (path: string, home: string) =>
  path.startsWith(home + "/") ? "~" + path.slice(home.length) : path;
export const tail = (path: string) => path.substring(path.lastIndexOf("/") + 1);
export const count = (n: number) => n.toLocaleString("ja-JP");
export const fixed = (n: number, places = 1) =>
  Number(n.toFixed(places)).toLocaleString("ja-JP", { maximumFractionDigits: places });
export const size = (n: number, precise = false) => {
  if (n === 0) return "0 B";
  if (!Number.isFinite(n)) return "—";
  const abs = Math.abs(n);
  const i = Math.max(0, Math.min(4, Math.floor(Math.log(abs) / Math.log(1024))));
  return (
    (n < 0 ? "−" : "") +
    fixed(abs / 1024 ** i, precise ? 2 : i === 0 ? 0 : 1) +
    " " +
    ["B", "KiB", "MiB", "GiB", "TiB"][i]
  );
};
export function percent(v?: number) {
  if (v === undefined || !Number.isFinite(v)) return "—";
  if (v > 0 && v < 0.1) return "<0.1%";
  return fixed(v, 1) + "%";
}
export const format = (n: number, metric: Metric) => (metric === "cpu" ? percent(n) : size(n));
export const fmtTime = (t: number) =>
  new Date(t * 1000).toLocaleTimeString("ja-JP", { hour: "2-digit", minute: "2-digit", hour12: false });
export const fmtDate = (t?: number, time = true) => {
  if (!t) return "記録なし";
  const d = new Date(t * 1000);
  return `${d.getFullYear()}/${d.getMonth() + 1}/${d.getDate()}${time ? " " + fmtTime(t) : ""}`;
};
export function relative(t?: number) {
  if (!t) return "記録なし";
  const elapsed = now() - t;
  if (elapsed < 0) return fmtDate(t, false);
  if (elapsed < 60) return "1分以内";
  if (elapsed < 3600) return Math.floor(elapsed / 60) + "分前";
  if (elapsed < 86400) return Math.floor(elapsed / 3600) + "時間前";
  if (elapsed >= 86400 * 365) return fmtDate(t, false);
  return daysAgo(t) + "日前";
}
function ageLabel(t?: number) {
  const d = daysAgo(t);
  if (d === undefined) return "記録なし";
  return d < 1
    ? "24時間以内"
    : d < 7
      ? "1〜6日前"
      : d < 30
        ? "7〜29日前"
        : d < 90
          ? "30〜89日前"
          : d < 180
            ? "90〜179日前"
            : "180日以上前";
}
function dayLabel(i: DataItem) {
  if (!i.accessed) return "記録なし";
  return !i.days
    ? "0日"
    : i.days === 1
      ? "1日"
      : i.days < 4
        ? "2〜3日"
        : i.days < 8
          ? "4〜7日"
          : i.days < 15
            ? "8〜14日"
            : "15日以上";
}
export function defaultPins(items: DataItem[], chosen?: string[]) {
  if (chosen) return chosen;
  const bytes = new Map<string, number>();
  for (const item of items) {
    if (item.bytes > 0) bytes.set(item.kind, (bytes.get(item.kind) || 0) + item.bytes);
  }
  const priority = ["pnpm", "キャッシュ", "ビルド"].filter((k) => bytes.has(k));
  const biggest = [...bytes.keys()].sort((a, b) => bytes.get(b)! - bytes.get(a)! || a.localeCompare(b));
  return [...new Set([...priority, ...biggest])].slice(0, 3);
}
export const entityNames = {
  project: "プロジェクト",
  application: "アプリ",
  tool: "ツール",
  folder: "フォルダ",
  process: "プロセス",
  system: "システム",
} as const;
export function dimension(item: DataItem | ProcessRow, key: FilterKey) {
  const c = item.classification;
  if (key === "owner") return item.owner;
  if (key === "entity") return c ? entityNames[c.entity] : "未判定";
  if (key === "project") return c?.entity === "project" ? item.owner : "プロジェクト外";
  if (key === "workspace") return c?.workspace ?? "ワークスペース外";
  if (key === "manager") return c?.manager ?? "対象外・不明";
  if (key === "volume") return c?.volume ?? "不明";
  if (key === "confidence") return c?.confidence ?? "未判定";
  if ("role" in item) return item.role;
  if (key === "purpose") return c?.purpose ?? item.kind;
  if (key === "regeneration") return c?.regeneration ?? "未確認";
  if (key === "age") return ageLabel(item.accessed);
  if (key === "frequency") return dayLabel(item);
  if (key === "safety") return item.cleanup ? "整理可能" : "確認のみ";
  if (key === "folder") return item.folder;
  return item.kind;
}
export const dimensionNames: Record<FilterKey, string> = {
  owner: "アプリ・プロジェクト",
  project: "プロジェクト",
  workspace: "ワークスペース",
  folder: "フォルダ",
  volume: "ディスク",
  entity: "所属の種類",
  kind: "データの種類",
  manager: "パッケージ管理",
  purpose: "データの用途",
  age: "最終アクセス",
  frequency: "参照日数（30日間）",
  safety: "整理の可否",
  regeneration: "再生成の方法",
  role: "プロセスの種類",
  confidence: "分類の確度",
};
export function axisOptions(metric: Metric, side: "left" | "right"): FilterKey[] {
  const origin: FilterKey[] = ["owner", "workspace", "project", "entity"];
  const attributes: FilterKey[] =
    metric === "storage"
      ? ["kind", "purpose", "manager", "age", "frequency", "safety", "regeneration", "confidence"]
      : ["role", "manager", "confidence"];
  if (metric === "storage") origin.push("folder", "volume");
  return side === "left" ? [...origin, ...attributes] : [...attributes, ...origin];
}
function matchesText(item: DataItem | ProcessRow, q: string) {
  const c = item.classification;
  const fields = [
    item.owner,
    item.name,
    c?.workspace,
    c?.category,
    c?.manager,
    c?.purpose,
    c?.volume,
    ...(c ? [entityNames[c.entity], ...c.evidence] : []),
    ...("kind" in item ? [item.kind, item.path] : [item.role, String(item.pid)]),
  ];
  return fields.some((v) => v?.normalize().toLowerCase().includes(q));
}
export function refineFilters(current: Filter[], next: Filter[]): Filter[] {
  return [...current.filter((old) => !next.some((f) => f.key === old.key)), ...next];
}
export function changeAxis(view: ViewState, side: Side, key: FilterKey) {
  const other = side === "left" ? "right" : "left";
  if (view[other] === key) view[other] = view[side];
  view[side] = key;
  view.chartPage = undefined;
}
function matchesFilter(item: DataItem | ProcessRow, f: Filter) {
  if (f.members) return f.members.has(dimension(item, f.key));
  if (f.id && f.key === "owner") return item.classification?.id === f.id;
  if (f.id && f.key === "workspace") return item.classification?.workspaceID === f.id;
  return dimension(item, f.key) === f.value;
}
export function filterItems(all: DataItem[], state: ViewState): DataItem[] {
  const q = state.search.trim().normalize().toLowerCase();
  return all.filter((i) => {
    if (state.device && state.device !== i.device) return false;
    if (state.cleanupOnly && !i.cleanup) return false;
    if (state.age && (!latest(i) || (daysAgo(latest(i)) || 0) < state.age)) return false;
    if (q && !matchesText(i, q)) return false;
    return state.filters.every((f) => matchesFilter(i, f));
  });
}
export function filterProcesses(rows: ProcessRow[], state: ViewState) {
  const q = state.search.trim().normalize().toLowerCase();
  return rows.filter((row) => (!q || matchesText(row, q)) && state.filters.every((f) => matchesFilter(row, f)));
}
export type Datum = { id: string; left: string; right: string; value: number };
export function dataPoints(items: DataItem[], processes: ProcessRow[], state: ViewState): Datum[] {
  if (state.metric === "storage")
    return items.map((i) => ({
      id: i.id,
      left: dimension(i, state.left),
      right: dimension(i, state.right),
      value: i.bytes,
    }));
  return processes.map((row) => ({
    id: String(row.pid),
    left: dimension(row, state.left),
    right: dimension(row, state.right),
    value: state.metric === "cpu" ? row.cpu || 0 : row.memory,
  }));
}
export type Side = "left" | "right";
export type Segment = {
  key: string;
  label: string;
  value: number;
  count: number;
  members?: string[];
  family?: string;
};
export type Cell = { left: number; right: number; value: number; count: number };
export type Grid = { left: Segment[]; right: Segment[]; cells: Cell[]; sum: number };
export function group(items: Datum[], side: "left" | "right"): Segment[] {
  const groups = new Map<string, Segment>();
  for (const item of items) {
    const k = item[side];
    const entry = groups.get(k) || { key: k, label: k, value: 0, count: 0 };
    entry.value += item.value;
    entry.count++;
    groups.set(k, entry);
  }
  return [...groups.values()].sort((a, b) => b.value - a.value || a.key.localeCompare(b.key));
}
// Every leaf must have exactly one parent on each axis. A group position is never a fallback.
export function grid(points: Datum[], left = group(points, "left"), right = group(points, "right")): Grid {
  const index = (segments: Segment[]) => {
    const positions = new Map<string, number>();
    for (const [i, g] of segments.entries())
      for (const key of g.members ?? [g.key]) {
        if (positions.has(key)) throw new Error("Overlapping axis groups");
        positions.set(key, i);
      }
    return positions;
  };
  const li = index(left),
    ri = index(right),
    cells = new Map<string, Cell>();
  for (const p of points) {
    const l = li.get(p.left),
      r = ri.get(p.right);
    if (l === undefined || r === undefined) throw new Error("Missing axis group");
    const id = l + "_" + r;
    const cell = cells.get(id) || { left: l, right: r, count: 0, value: 0 };
    cell.value += p.value;
    cell.count++;
    cells.set(id, cell);
  }
  return {
    left,
    right,
    cells: [...cells.values()].sort((a, b) => a.left - b.left || a.right - b.right),
    sum: total(points, (p) => p.value),
  };
}

export type Box = Segment & { y: number; h: number };
export type Band = Cell & { from: number; to: number; h: number };
export type Flow = { left: Box[]; right: Box[]; bands: Band[]; height: number; dense: boolean };

export function layout(data: Grid, height: number): Flow {
  // One scale for both axes and every ribbon. Minimum label space never inflates a small value.
  const longest = Math.max(data.left.length, data.right.length);
  const dense = longest >= 11;
  const gap = dense ? 7 : 10,
    minimum = dense ? 30 : 39;
  height = Math.max(height, longest * minimum + Math.min(68, longest * 3.5));
  const packed = (groups: Segment[], scale: number) =>
    total(groups, (g) => Math.max(minimum, g.value * scale + gap));
  let lo = 0,
    hi = height / Math.max(data.sum, Number.EPSILON);
  for (let i = 0; i < 42; i++) {
    const mid = (lo + hi) / 2;
    if (Math.max(packed(data.left, mid), packed(data.right, mid)) > height) hi = mid;
    else lo = mid;
  }
  if (Math.max(data.left.length, data.right.length) <= 3)
    lo = Math.min(lo, (height * 0.64) / Math.max(data.sum, Number.EPSILON));
  const position = (groups: Segment[]) => {
    const spare = (height - packed(groups, lo)) / Math.max(1, groups.length);
    let y = 0;
    return groups.map((g) => {
      const h = g.value * lo,
        box = Math.max(minimum, h + gap) + spare;
      const node = { ...g, y: y + (box - h) / 2, h };
      y += box;
      return node;
    });
  };
  const left = position(data.left),
    right = position(data.right),
    l = left.map((n) => n.y),
    r = right.map((n) => n.y);
  const bands = data.cells
    .filter((c) => c.value > 0)
    .map((c) => {
      const h = c.value * lo;
      const band = { ...c, from: l[c.left], to: r[c.right], h };
      l[c.left] += h;
      r[c.right] += h;
      return band;
    });
  return { left, right, bands, height, dense };
}
export function ranked(items: DataItem[], sort: string, reverse: boolean): DataItem[] {
  const value = (i: DataItem) =>
    sort === "days"
      ? i.days
      : sort === "accessed"
        ? i.accessed || 0
        : sort === "delta"
          ? (i.delta ?? -Infinity)
          : sort === "idle"
            ? (i.inactiveBytes?.atLeast30d ?? -Infinity)
            : sort === "modified"
              ? i.modified || 0
              : i.bytes;
  return [...items].sort(
    (a, b) =>
      (reverse ? -1 : 1) *
      (sort === "owner" ? a.owner.localeCompare(b.owner) : value(b) - value(a) || b.bytes - a.bytes),
  );
}

export function daysAcross(items: DataItem[]) {
  if (!items.some((i) => i.accessed) || items.some((i) => i.dayMask == null)) return undefined;
  let mask = items.reduce((bits, i) => bits | (i.dayMask || 0), 0);
  let n = 0;
  while (mask) {
    mask &= mask - 1;
    n++;
  }
  return n;
}

export function idleBins(items: DataItem[]) {
  if (!items.length || items.some((i) => !i.inactiveBytes)) return [];
  const size = total(items, (i) => i.bytes);
  const week = total(items, (i) => i.inactiveBytes!.atLeast7d);
  const month = total(items, (i) => i.inactiveBytes!.atLeast30d);
  const quarter = total(items, (i) => i.inactiveBytes!.atLeast90d);
  const half = total(items, (i) => i.inactiveBytes!.atLeast180d);
  const unknown = total(items, (i) => i.inactiveBytes!.unknown);
  return [
    { label: "7日未満", value: size - week - unknown, color: "#32b8b1" },
    { label: "7〜29日", value: week - month, color: "#679df4" },
    { label: "30〜89日", value: month - quarter, color: "#5969ec" },
    { label: "90〜179日", value: quarter - half, color: "#9566dc" },
    { label: "180日以上", value: half, color: "#d279ae" },
    { label: "不明", value: unknown, color: "#a4acb9" },
  ].filter((b) => b.value > 0);
}
