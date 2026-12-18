import { expect, test } from "bun:test";
import {
  axisOptions,
  changeAxis,
  refineFilters,
  filterItems,
  filterProcesses,
  dataPoints,
  defaultPins,
  daysAcross,
  daysAgo,
  idleBins,
  dimension,
  grid,
  layout,
  now,
  ranked,
  size,
  total,
  type Datum,
} from "./model";
import { select, selectAxis, splitSelection } from "./details";
import { groupedGrid } from "./grouping";
import { groupChart, openGroup } from "./groupDetail";
import { chartScope } from "./map";
import { pageRange } from "./diagram";
import { diskPoints } from "./history";
import {
  conditionOptions,
  generateActionScript,
  initialRule,
  readRule,
  ruleFromSuggested,
  ruleSheet,
  withRuleActionMode,
} from "./forms";
import { describeRule } from "./pages";
import { sidebar } from "./dashboard";
import { attrs, badge, esc, ownerIcon } from "./visual";
import type { DataItem, Point, ProcessRow, Rule, Snapshot, ViewState } from "./schema";

const base: ViewState = {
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
const entry = (owner: string, kind: string, bytes: number): DataItem => ({
  id: owner + "-" + kind,
  owner,
  kind,
  bytes,
  name: kind,
  folder: "/Dev/" + owner,
  path: "/Dev/" + owner + "/" + kind,
  device: 1,
  files: 1,
  shared: 0,
  logical: bytes,
  days: 2,
  recent: 1,
  errors: 0,
  partial: false,
});

test("sidebar marks Settings with a dot only when an update is available", () => {
  const snapshot: Snapshot = {
    home: "",
    storePath: "",
    guardAvailable: false,
    chip: "",
    computer: "Mac",
    appVersion: "1.0.0",
    update: { status: "idle" },
    settings: { age: 30, ignore: [], folders: [], guardHistory: false, interval: 60, notify: true, menu: false, autoUpdate: true },
    rules: [],
    usage: { last: {}, counts: {} },
    plans: { storage: [], memory: [], cpu: [] },
    events: [],
    limits: [],
    samples: [],
    guardPoints: [],
    evidence: { normal: 0, warning: 0, critical: 0, groups: [], source: "Baleen" },
    icons: {},
  };
  expect(sidebar(snapshot, base)).not.toContain('class="nav-dot"');
  const available = sidebar(
    { ...snapshot, update: { status: "available", version: "2.0.0", message: "Version v2.0.0 is available." } },
    base,
  );
  expect(available).toContain('class="nav-dot"');
  expect(available).toContain('aria-label="設定、アップデートがあります"');
});

test("the exact grid keeps every distinct value and conserves every intersection", () => {
  for (const [m, n] of [
    [1, 1],
    [2, 13],
    [7, 5],
    [12, 3],
    [31, 39],
  ]) {
    const points: Datum[] = [];
    for (let a = 0; a < m; a++)
      for (let b = 0; b < n; b++) {
        points.push({
          left: "app" + a,
          right: "class" + b,
          value: a + b ? (a + 1) * (b + 2) : 1e12,
          id: a + "-" + b,
        });
      }
    const g = grid(points);
    expect(g.sum).toBe(total(points, (p) => p.value));
    expect(total(g.cells, (c) => c.count)).toBe(points.length);
    expect(total(g.cells, (c) => c.value)).toBe(g.sum);
    const f = layout(g, 328);
    for (const key of ["left", "right"] as const) {
      const nodes = f[key];
      expect(nodes.length).toBe(key === "left" ? m : n);
      for (const [index, node] of nodes.entries()) {
        expect(node.y).toBeGreaterThanOrEqual(0);
        expect(node.h).toBeGreaterThan(0);
        expect(node.y + node.h).toBeLessThanOrEqual(f.height + 0.0001);
        if (index > 0) expect(node.y).toBeGreaterThan(nodes[index - 1].y + nodes[index - 1].h);
        const bands = f.bands.filter((b) => b[key] === index);
        expect(total(bands, (b) => b.h)).toBeCloseTo(node.h, 7);
        expect(total(bands, (b) => b.value)).toBe(node.value);
      }
    }
  }
});

test("a right-hand category, its project and their intersection are distinct scopes", () => {
  const items = [
    entry("Mail", "pnpm", 43),
    entry("Mail", "ログ", 4),
    entry("Web", "pnpm", 34),
    entry("Web", "キャッシュ", 8),
  ];
  const c = { items, processes: [], grid: grid(dataPoints(items, [], base)) };
  const across = select(c, base, undefined, 0);
  expect(across.part).toBe(77);
  expect(select(c, base, 0).part).toBe(47);
  const one = select(c, base, 0, 0);
  expect(one.part).toBe(43);
  expect(filterItems(items, { ...base, filters: one.filters })).toEqual(one.rows);
  expect(splitSelection(across, "Mail", true, base).rows).toEqual(one.rows);
});

test("drill-down on two semantic groups keeps the other group and narrows exactly", () => {
  const items = Array.from({ length: 21 }, (_, i) => entry("App" + i, "F" + i + " 形式", 100 - i));
  const c = { items, processes: [], grid: groupedGrid(dataPoints(items, [], base), items, base) };
  const l = c.grid.left.findIndex((g) => g.members);
  const r = c.grid.right.findIndex((g) => g.members);
  const folded = select(c, base, l, r);
  expect(folded.rows.length).toBe(14);
  expect(folded.title).toContain("拡張子別");
  expect(filterItems(items, { ...base, filters: folded.filters })).toEqual(folded.rows);
  const partial = splitSelection(folded, "App7", true, base);
  expect(partial.filters.find((f) => f.key === "kind")?.members?.size).toBe(14);
  const single = splitSelection(partial, "F7 形式", false, base);
  expect(single.part).toBe(93);
  expect(single.rows).toEqual([items[7]]);
  expect(filterItems(items, { ...base, filters: single.filters })).toEqual(single.rows);
  expect(selectAxis(c, base, "left").left).toHaveLength(21);
});

test("matrix pagination never drops, aliases or repeats an axis key", () => {
  for (const n of [1, 7, 8, 12, 13, 131, 907]) {
    for (const size of [6, 7, 8, 10]) {
      const keys = Array.from({ length: n }, (_, i) => i);
      const pages = pageRange(n, 0, size).pages;
      const visited = Array.from({ length: pages }, (_, page) => {
        const r = pageRange(n, page, size);
        return keys.slice(r.start, r.end);
      }).flat();
      expect(visited).toEqual(keys);
      expect(pageRange(n, 1000, size).end).toBe(n);
    }
  }
});

test("age and frequency never turn unknown timestamps or recent writes into old evidence", () => {
  const old = now() - 31 * 86400;
  const empty = entry("A", "npm", 3);
  const inactive = { ...entry("B", "npm", 12), accessed: old, modified: old, days: 0 };
  const recent = { ...entry("C", "npm", 4), accessed: old, modified: now() };
  const used = { ...entry("D", "npm", 6), accessed: old, modified: old, lastUse: now() };
  expect(filterItems([empty, inactive, recent, used], { ...base, age: 30 })).toEqual([inactive]);
  expect(dimension(empty, "frequency")).toBe("記録なし");
  expect(dimension(inactive, "frequency")).toBe("0日");
  expect(dimension({ ...inactive, days: 19 }, "frequency")).toBe("15日以上");
  expect(daysAgo(now() + 1)).toBe(0);
  expect(daysAgo(undefined)).toBeUndefined();
});

test("search normalizes macOS Unicode, device and cleanup filters compose, and sort preserves source order", () => {
  const a = { ...entry("ガイド".normalize("NFD"), "npm", 12), cleanup: "cache" as const, delta: -4 };
  const b = { ...entry("ガイド2", "pnpm", 5), device: 2, delta: 11 };
  const all = [a, b, entry("ガイド3", "Git", 30)];
  expect(filterItems(all, { ...base, search: "ガイド", device: 1, cleanupOnly: true })).toEqual([a]);
  expect(ranked(all, "delta", false)[0]).toBe(b);
  expect(all[0]).toBe(a);
  expect(size(2 ** 40)).toBe("1 TiB");
  expect(size(-(2 ** 20))).toBe("−1 MiB");
});

test("process maps track memory and CPU separately across process roles", () => {
  const first: ProcessRow = {
    pid: 10,
    parent: 1,
    start: 123,
    name: "Child",
    owner: "A",
    role: "GPU",
    memory: 300,
    cpu: 2,
    adjustable: false,
    terminable: false,
    limited: false,
  };
  const rows = [
    first,
    { ...first, pid: 11, owner: "B", cpu: 4, memory: 100 },
    { ...first, pid: 12, role: "Renderer", cpu: 3, memory: 110 },
  ];
  const view: ViewState = { ...base, metric: "cpu" };
  expect(filterProcesses(rows, { ...view, filters: [{ key: "role", value: "GPU" }] })).toHaveLength(2);
  const cpu = grid(dataPoints([], rows, view));
  expect(cpu.sum).toBe(9);
  expect(select({ items: [], processes: rows, grid: cpu }, view, 0, 0).processes).toEqual([first]);
  expect(grid(dataPoints([], rows, { ...view, metric: "memory" })).sum).toBe(510);
});

test("history ignores old and future points and prefers Baleen for coincident samples", () => {
  const at = 200000;
  const point = (delta: number, swap: number): Point => ({
    at: at + delta,
    swap,
    pressure: "normal",
    cpuTop: {},
    memoryTop: {},
  });
  const result = diskPoints(
    { guardPoints: [point(-30, 7), point(-86401, 8), point(1, 2)], samples: [point(-30, 4), point(-70, 10)] },
    at,
  );
  expect(result.map((p) => p.swap)).toEqual([10, 4]);
});

test("a proposed storage rule is based only on the target category and defaults to notify", () => {
  const rule = initialRule("storage", "pnpm", [entry("A", "pnpm", 2 ** 30), entry("B", "npm", 12 * 2 ** 30)]);
  expect(rule.threshold).toBe(1.2);
  expect(rule.action).toBe("notify");
  expect(rule.storageOwner).toBeUndefined();
  expect(initialRule("cpu", "A", []).action).toBe("notify");
});
test("rule defaults cover free space, memory, deltas, CPU and schedules", () => {
  expect(initialRule("free", "", [])).toMatchObject({ threshold: 30, seconds: 60, action: "notify" });
  expect(initialRule("memoryFree", "", [])).toMatchObject({ threshold: 2, seconds: 60 });
  expect(initialRule("pressure", "", [])).toMatchObject({ threshold: 1, seconds: 60 });
  expect(initialRule("cpu", "", [])).toMatchObject({ threshold: 80, seconds: 60 });
  expect(initialRule("cpu", "A", [])).toMatchObject({ threshold: 10, seconds: 60 });
  expect(initialRule("memoryDelta", "", [])).toMatchObject({ threshold: 2, windowMinutes: 15 });
  expect(initialRule("memoryDelta", "A", [])).toMatchObject({ threshold: 1, windowMinutes: 15 });
  expect(initialRule("freeDelta", "", [])).toMatchObject({ threshold: 5, windowMinutes: 60 });
  expect(initialRule("storageDelta", "キャッシュ", [], "A")).toMatchObject({
    threshold: 2,
    storageOwner: "A",
  });
  expect(initialRule("schedule", "", [])).toMatchObject({
    threshold: 1,
    scheduleKind: "daily",
    scheduleHour: 3,
    scheduleMinute: 0,
    intervalMinutes: 60,
  });
});
test("trash actions default to seven-day minimum age and keep explicit actions", () => {
  const trash = initialRule("schedule", "", [], undefined, "trash");
  expect(trash.action).toBe("trash");
  expect(trash.actionMinAgeDays).toBe(7);
  const remove = initialRule("schedule", "", [], undefined, "delete");
  expect(remove.action).toBe("delete");
  expect(remove.actionMinAgeDays).toBe(7);
  const quit = initialRule("memoryFree", "", [], undefined, "quit");
  expect(quit.action).toBe("quit");
  expect(quit.actionMinAgeDays).toBeUndefined();
});

test("suggested delete rules keep target, owner and minimum age", () => {
  const suggested = ruleFromSuggested(
    {
      trigger: "schedule",
      target: "pnpm",
      owner: "App",
      action: "delete",
      label: "古い依存を完全に削除",
      actionMinAgeDays: 45,
    },
    [],
  );
  expect(suggested).toMatchObject({
    trigger: "schedule",
    action: "delete",
    actionTarget: "pnpm",
    actionOwner: "App",
    actionMinAgeDays: 45,
  });
});
test("suggested rules become prefilled rules for each trigger and action", () => {
  const schedule = ruleFromSuggested(
    {
      trigger: "schedule",
      target: "",
      action: "trash",
      label: "古い成果物を定期整理",
      actionMinAgeDays: 30,
    },
    [],
  );
  expect(schedule).toMatchObject({
    trigger: "schedule",
    action: "trash",
    target: "",
    actionMinAgeDays: 30,
    scheduleKind: "daily",
    scheduleHour: 3,
    scheduleMinute: 0,
    intervalMinutes: 60,
  });
  expect(schedule.storageOwner).toBeUndefined();
  expect(schedule.actionTarget).toBeUndefined();
  expect(schedule.threshold).toBeGreaterThanOrEqual(0);

  const free = ruleFromSuggested(
    {
      trigger: "freeDelta",
      target: "",
      action: "notify",
      label: "空き容量の急減を監視",
      threshold: 5,
      windowMinutes: 60,
    },
    [],
  );
  expect(free).toMatchObject({
    trigger: "freeDelta",
    action: "notify",
    threshold: 5,
    windowMinutes: 60,
    target: "",
  });
  expect(free.actionTarget).toBeUndefined();

  const memory = ruleFromSuggested(
    {
      trigger: "memoryDelta",
      target: "Browser",
      action: "notify",
      label: "メモリ急増を監視",
      threshold: 2,
      windowMinutes: 30,
    },
    [],
  );
  expect(memory).toMatchObject({
    trigger: "memoryDelta",
    target: "Browser",
    threshold: 2,
    windowMinutes: 30,
    action: "notify",
  });
  expect(memory.storageOwner).toBeUndefined();

  const cpu = ruleFromSuggested(
    {
      trigger: "cpu",
      target: "Worker",
      action: "throttle",
      label: "高負荷を自動制限",
      threshold: 10,
    },
    [],
  );
  expect(cpu).toMatchObject({
    trigger: "cpu",
    target: "Worker",
    threshold: 10,
    action: "throttle",
    actionTarget: "Worker",
  });

  const storageDelta = ruleFromSuggested(
    {
      trigger: "storageDelta",
      target: "Python",
      owner: "uv",
      action: "notify",
      label: "キャッシュ増加を監視",
      threshold: 2,
      windowMinutes: 1440,
    },
    [],
  );
  expect(storageDelta).toMatchObject({
    trigger: "storageDelta",
    target: "Python",
    storageOwner: "uv",
    threshold: 2,
    windowMinutes: 1440,
  });

  const storage = ruleFromSuggested(
    {
      trigger: "storage",
      target: "シミュレータ",
      action: "notify",
      label: "シミュレータ容量を監視",
      threshold: 17.3,
    },
    [],
  );
  expect(storage).toMatchObject({
    trigger: "storage",
    target: "シミュレータ",
    threshold: 17.3,
    action: "notify",
  });

  const quit = ruleFromSuggested(
    {
      trigger: "pressure",
      target: "",
      owner: "Idle",
      action: "quit",
      label: "圧迫時に自動終了",
    },
    [],
  );
  expect(quit).toMatchObject({
    trigger: "pressure",
    target: "",
    action: "quit",
    actionTarget: "Idle",
  });
  expect(quit.storageOwner).toBeUndefined();

  const churn = ruleFromSuggested(
    {
      trigger: "schedule",
      target: "pnpm",
      owner: "App",
      action: "trash",
      label: "定期整理ルールを作成",
      actionMinAgeDays: 30,
    },
    [],
  );
  expect(churn).toMatchObject({
    trigger: "schedule",
    target: "",
    action: "trash",
    actionTarget: "pnpm",
    actionOwner: "App",
    actionMinAgeDays: 30,
  });
});
test("rule descriptions show both trigger and action", () => {
  const base: Rule = {
    id: "r",
    trigger: "schedule",
    target: "",
    threshold: 1,
    seconds: 60,
    enabled: true,
    action: "trash",
    scheduleKind: "daily",
    scheduleHour: 3,
    scheduleMinute: 0,
    actionTarget: "キャッシュ",
  };
  expect(describeRule(base)).toBe("毎日 03:00 → キャッシュをゴミ箱へ移動");
  expect(describeRule({ ...base, action: "delete" })).toBe("毎日 03:00 → キャッシュを完全に削除");
  expect(
    describeRule({
      ...base,
      action: "delete",
      actionOwner: "App",
      actionTarget: "pnpm",
    }),
  ).toBe("毎日 03:00 → App の pnpmを完全に削除");
  expect(
    describeRule({
      ...base,
      trigger: "memoryFree",
      threshold: 2,
      action: "quit",
      actionTarget: "Simulator",
      scheduleKind: undefined,
      scheduleHour: undefined,
      scheduleMinute: undefined,
    }),
  ).toBe("メモリ残量が 2 GiB 以下（60秒） → Simulator を通常終了");
  expect(
    describeRule({
      ...base,
      trigger: "memoryDelta",
      target: "Simulator",
      threshold: 2,
      windowMinutes: 15,
      action: "notify",
      actionTarget: undefined,
      scheduleKind: undefined,
      scheduleHour: undefined,
      scheduleMinute: undefined,
    }),
  ).toBe("直近15分で Simulator のメモリ使用量が 2 GiB 以上増加 → 通知して履歴に記録");
  expect(
    describeRule({
      ...base,
      trigger: "freeDelta",
      target: "",
      threshold: 5,
      windowMinutes: 60,
      action: "trash",
      actionTarget: undefined,
      scheduleKind: undefined,
      scheduleHour: undefined,
      scheduleMinute: undefined,
    }),
  ).toBe("直近60分で内蔵ディスクの空きが 5 GiB 以上減少 → 整理対象をゴミ箱へ移動");
  expect(
    describeRule({
      ...base,
      trigger: "storage",
      target: "キャッシュ",
      threshold: 12,
      storageOwner: "A",
      action: "trash",
      actionTarget: "キャッシュ",
      scheduleKind: undefined,
      scheduleHour: undefined,
      scheduleMinute: undefined,
    }),
  ).toBe("A の キャッシュ が 12 GiB 以上 → キャッシュをゴミ箱へ移動");
  expect(
    describeRule({
      ...base,
      trigger: "cpu",
      target: "Simulator",
      threshold: 80,
      action: "throttle",
      actionTarget: undefined,
      scheduleKind: undefined,
      scheduleHour: undefined,
      scheduleMinute: undefined,
    }),
  ).toBe("Simulator の CPU 使用率が 80% 以上で 60 秒続いたとき → Simulator を背面で優先度を下げる");
});

test("labels are text even when they look like markup, URLs or special object keys", () => {
  const payload = '"><img src=bad onerror="doSomething()">';
  expect(esc(payload)).not.toContain("<img");
  expect(attrs("pin", payload)).not.toContain('"><img');
  expect(ownerIcon("A", { A: "https://example.invalid" })).not.toContain("https");
  expect(badge("__proto__")).toContain("<svg");
  expect(grid([{ id: "x", value: 5, left: "constructor", right: "__proto__" }]).sum).toBe(5);
});

test("overlapping active days count once per category", () => {
  const a = { ...entry("A", "pnpm", 1024), dayMask: 0b0101, accessed: now() };
  const b = { ...entry("B", "pnpm", 2048), dayMask: 0b1100, accessed: now() };
  expect(daysAcross([a, b])).toBe(3);
  expect(daysAcross([a, { ...b, dayMask: undefined }])).toBeUndefined();
});
test("a project-specific rule uses only its own category intersection", () => {
  const rule = initialRule(
    "storage",
    "pnpm",
    [entry("A", "pnpm", 2 ** 30), entry("B", "pnpm", 12 * 2 ** 30), entry("A", "npm", 3 * 2 ** 30)],
    "A",
  );
  expect(rule.threshold).toBe(1.2);
  expect(rule.storageOwner).toBe("A");
  expect(initialRule("cpu", "A", [], "A").storageOwner).toBeUndefined();
});

test("file age bands do not double-count nested thresholds or invent dates", () => {
  const item = {
    ...entry("Project", "ログ", 1000),
    inactiveBytes: { atLeast7d: 700, atLeast30d: 500, atLeast90d: 300, atLeast180d: 100, unknown: 50 },
  };
  const bins = idleBins([item]);
  expect(bins.map((b) => b.value)).toEqual([250, 200, 200, 200, 100, 50]);
  expect(total(bins, (b) => b.value)).toBe(1000);
  expect(idleBins([item, entry("Other", "ログ", 10)])).toEqual([]);
});

const owned = (owner: string, id: string, workspace: string, bytes: number): DataItem => ({
  ...entry(owner, "pnpm", bytes),
  id,
  classification: {
    id,
    entity: "project",
    workspace,
    workspaceID: workspace + "-id",
    manager: "pnpm",
    volume: "Portable",
    purpose: "依存パッケージ",
    confidence: "高",
    evidence: ["pnpm-lock.yaml"],
    regeneration: "再インストール",
  },
});
const runtime = (item: DataItem, pid: number): ProcessRow => ({
  pid,
  parent: 1,
  start: 20,
  name: "node",
  role: "Node.js",
  owner: item.owner,
  classification: item.classification,
  memory: pid * 100,
  cpu: pid * 0.5,
  adjustable: false,
  terminable: false,
  limited: false,
});
test("all storage axis pairs preserve membership and can be drilled into in either direction", () => {
  const app = owned("Web", "1", "Team", 351);
  const api = owned("API", "2", "Team", 27);
  const other = entry("Archive", "メディア", 189);
  const inputs = [app, api, other];
  for (const left of axisOptions("storage", "left")) {
    for (const right of axisOptions("storage", "right")) {
      if (left === right) continue;
      const view = { ...base, left, right };
      const graph = grid(dataPoints(inputs, [], view));
      expect(graph.sum).toBe(567);
      for (const cell of graph.cells) {
        const lens = select({ items: inputs, processes: [], grid: graph }, view, cell.left, cell.right);
        expect(lens.part).toBe(cell.value);
        expect(filterItems(inputs, { ...view, filters: lens.filters })).toEqual(lens.rows);
      }
    }
  }
});
test("a project or workspace links to the same processes across different metrics", () => {
  const a = owned("site · Work", "aa", "Customer", 320),
    b = owned("site · Other", "bb", "Other", 19);
  const input = [runtime(a, 10), runtime(b, 12)];
  for (const metric of ["memory", "cpu"] as const) {
    for (const left of axisOptions(metric, "left")) {
      for (const right of axisOptions(metric, "right")) {
        if (left === right) continue;
        const v = { ...base, metric, left, right };
        const data = grid(dataPoints([], input, v));
        expect(data.sum).toBe(metric === "cpu" ? 11 : 2200);
        for (const cell of data.cells) {
          const lens = select({ items: [], processes: input, grid: data }, v, cell.left, cell.right);
          expect(filterProcesses(input, { ...v, filters: lens.filters })).toEqual(lens.processes);
        }
      }
    }
  }
  expect(filterProcesses(input, { ...base, filters: [{ key: "owner", value: "site", id: "aa" }] })).toEqual([
    input[0],
  ]);
  expect(
    filterItems([a, b], { ...base, filters: [{ key: "workspace", value: "Customer", id: "Customer-id" }] }),
  ).toEqual([a]);
  expect(filterProcesses(input, { ...base, search: "Customer" })).toEqual([input[0]]);
  expect(filterItems([a, b], { ...base, search: "pnpm-lock" })).toEqual([a, b]);
});
test("package manager, workspace, purpose and ambiguity are independent attributes", () => {
  const packageData = owned("Web", "p", "Team", 65);
  const store: DataItem = {
    ...entry("pnpm ストア", "pnpm", 55),
    classification: {
      id: "store",
      entity: "tool",
      purpose: "共有ストア",
      manager: "pnpm",
      confidence: "中",
      evidence: ["標準保存先"],
    },
  };
  const both = [packageData, store];
  expect(dimension(store, "workspace")).toBe("ワークスペース外");
  expect(filterItems(both, { ...base, filters: [{ key: "manager", value: "pnpm" }] })).toEqual(both);
  expect(filterItems(both, { ...base, filters: [{ key: "purpose", value: "共有ストア" }] })).toEqual([store]);
  expect(filterItems(both, { ...base, filters: [{ key: "confidence", value: "高" }] })).toEqual([packageData]);
  expect(dimension(store, "safety")).toBe("確認のみ");
});

test("automatic pins follow the actual profile until the user chooses a set", () => {
  const media = [
    entry("Painter", "メディア", 340),
    entry("Editor", "メディア", 200),
    entry("Desk", "書類", 390),
    entry("Mac", "アプリ本体", 800),
    entry("Editor", "ログ", 123),
    entry("Empty", "pnpm", 0),
  ];
  expect(defaultPins([])).toEqual([]);
  expect(defaultPins(media)).toEqual(["アプリ本体", "メディア", "書類"]);
  expect(defaultPins([...media, entry("Website", "pnpm", 32)])).toEqual(["pnpm", "アプリ本体", "メディア"]);
  expect(defaultPins(media, ["Bun", "メディア"])).toEqual(["Bun", "メディア"]);
  expect(defaultPins(media, [])).toEqual([]);
});

test("both chart modes use the same groups, order and intersections in either orientation", () => {
  const kinds = [
    "pnpm",
    "npm",
    "Yarn",
    "Bun",
    "node_modules",
    "パッケージ",
    "ビルド",
    "Git",
    "ソースコード",
    "データベース",
    "設定ファイル",
    "アプリ本体",
    "実行ファイル",
    "メディア",
    "フォント",
    "書類",
    "ファイル管理情報",
    "アプリ内リソース",
    "その他のファイル",
    "ABC 形式",
    "XYZ 形式",
    "__proto__",
  ];
  const items = Array.from({ length: 30 }, (_, i) => {
    const entity = i % 3 === 0 ? "application" : i % 3 === 1 ? "project" : "folder";
    const owner = i === 29 ? "__proto__" : i === 28 ? "アプリ" : "Label " + i;
    const rows = kinds
      .filter((_, j) => (i + j) % 3 !== 0)
      .map((kind, j): DataItem => ({
        ...entry(owner, kind, 100 - i - j),
        folder: "/Users/example/" + (i % 2 ? "Pictures" : "Code") + "/" + owner,
        classification: {
          id: "id" + i,
          entity,
          category: entity === "application" ? "開発" : entity === "project" ? "Swift" : undefined,
          purpose: kind,
          confidence: "高",
          evidence: [],
        },
      }));
    return rows;
  }).flat();
  for (const left of ["owner", "kind", "folder", "project"] as const) {
    const v: ViewState = { ...base, left, right: left === "kind" ? "owner" : "kind" };
    const points = dataPoints(items, [], v);
    const g = groupedGrid(points, items, v);
    expect(chartScope(items, [], v).grid).toEqual(g);
    expect(chartScope(items, [], { ...v, mode: "matrix" }).grid).toEqual(g);
    const full = grid(points);
    expect(chartScope(items, [], { ...v, mode: "list" }).grid).toEqual(full);
    for (const axis of ["left", "right"] as const) {
      const keys = g[axis].flatMap((s) => s.members ?? [s.key]);
      expect(keys.sort()).toEqual(full[axis].map((s) => s.key).sort());
      expect(g[axis].some((n) => n.label.startsWith("ほか"))).toBe(false);
      if (v[axis] === "kind") {
        expect(g[axis].find((n) => n.key === "その他のファイル")?.members).toBeUndefined();
        expect(g[axis].find((n) => n.key === "__proto__")).toBeDefined();
      }
      if (v[axis] === "owner") {
        expect(g[axis].some((n) => n.label === "開発" && n.family === "アプリ")).toBe(true);
        expect(g[axis].some((n) => n.label === "Swift" && n.family === "プロジェクト")).toBe(true);
      }
    }
    const picked: string[] = [];
    for (const c of g.cells) {
      const lens = select({ items, processes: [], grid: g }, v, c.left, c.right);
      expect(lens.part).toBe(c.value);
      expect(lens.rows.length).toBe(c.count);
      expect(filterItems(items, { ...v, filters: lens.filters }).map((i) => i.id)).toEqual(
        lens.rows.map((i) => i.id),
      );
      picked.push(...lens.rows.map((i) => i.id));
    }
    expect(picked.sort()).toEqual(items.map((i) => i.id).sort());
    expect(g.sum).toBe(full.sum);
  }
  const small = Array.from({ length: 12 }, (_, i) => entry("App" + i, "Type" + i, 500));
  const points = dataPoints(small, [], base);
  expect(groupedGrid(points, small, base)).toEqual(grid(points));
  expect(filterItems(items, { ...base, search: "Swift" })).toEqual(
    items.filter((i) => i.classification?.entity === "project"),
  );
});

test("process flow grouping uses real category and role evidence, never a synthetic all-other row", () => {
  const roles = [
    "Node.js",
    "Python",
    "bun",
    "deno",
    "Java",
    "Ruby",
    "Swift",
    "レンダラー",
    "GPU",
    "ブラウザ",
    "仮想端末",
    "仮想マシン",
    "メイン",
    "ヘルパー",
    "不明",
  ];
  const processes = Array.from({ length: 60 }, (_, i): ProcessRow => ({
    pid: 100 + i,
    start: i,
    parent: 1,
    owner: "Engine " + i,
    name: "Example " + i,
    role: roles[i % roles.length],
    cpu: 60 - i,
    memory: 4096 * (i + 1),
    adjustable: false,
    terminable: false,
    limited: false,
    classification: {
      id: "p" + i,
      entity: "application",
      category: i % 2 ? "開発" : "写真",
      purpose: "process",
      confidence: "高",
      evidence: [],
    },
  }));
  const withoutCategory = processes.map((p) => ({
    ...p,
    role: "アプリ本体",
    classification: { ...p.classification!, category: undefined },
  }));
  const memory: ViewState = { ...base, metric: "memory", right: "role" };
  const plain = groupedGrid(dataPoints([], withoutCategory, memory), withoutCategory, memory);
  expect(plain.left.filter((n) => n.members).map((n) => n.label)).toEqual(["アプリ"]);
  for (const metric of ["cpu", "memory"] as const) {
    const v: ViewState = { ...base, metric, right: "role" };
    const points = dataPoints([], processes, v);
    const g = groupedGrid(points, processes, v);
    expect(chartScope([], processes, { ...v, mode: "matrix" }).grid).toEqual(g);
    expect(
      g.left
        .filter((s) => s.members)
        .map((s) => s.label)
        .sort(),
    ).toEqual(["写真", "開発"].sort());
    expect(g.right.flatMap((s) => s.members ?? [s.key]).sort()).toEqual([...roles].sort());
    expect(g.sum).toBe(total(points, (p) => p.value));
    for (const cell of g.cells) {
      const view = select({ items: [], processes, grid: g }, v, cell.left, cell.right);
      expect(view.part).toBe(cell.value);
      expect(filterProcesses(processes, { ...v, filters: view.filters })).toEqual(view.processes);
    }
  }
});

test("the 150-member detail keeps both axes, original membership and scope as it drills down", () => {
  const top = Array.from({ length: 7 }, (_, i) => entry("Large " + i, "アプリ本体", 1_000_000 - i));
  const rows = Array.from({ length: 150 }, (_, i) =>
    ["Git", "書類", "ログ"].map((kind, j): DataItem => ({
      ...entry("Project " + String(i).padStart(3, "0"), kind, 300 - i - j),
      classification: {
        id: "id" + i,
        entity: "project",
        category: i < 76 ? "Python" : "Swift",
        confidence: "高",
        purpose: kind,
        evidence: [],
      },
    })),
  ).flat();
  const items = [...top, ...rows];
  const parent: ViewState = {
    ...base,
    filters: [{ key: "safety", value: "確認のみ" }],
    chartPage: { left: 5, right: 3 },
  };
  const root = chartScope(items, [], parent);
  const gi = root.grid.left.findIndex((g) => g.members?.length === 150);
  expect(gi).toBeGreaterThanOrEqual(0);
  const source = select(root, parent, gi);
  const detail = openGroup(source, parent);
  const full = groupChart(detail);
  expect(full.page).toBeUndefined();
  expect(full.data.items).toEqual(rows);
  expect(full.data.grid.sum).toBe(source.part);
  expect(
    full.data.grid.left
      .filter((n) => n.members)
      .map((n) => n.label)
      .sort(),
  ).toEqual(["Python", "Swift"]);
  expect(full.data.grid.right).toHaveLength(3);
  const pi = full.data.grid.left.findIndex((n) => n.label === "Python");
  const nested = openGroup(select(full.data, full.view, pi), full.view);
  const pages = groupChart(nested).page!;
  const seen: string[] = [];
  for (let i = 0; i < pages.range.pages; i++) {
    nested.view.chartPage = { members: i, right: 0 };
    const page = groupChart(nested);
    const table = groupChart({ ...nested, view: { ...nested.view, mode: "matrix" } });
    expect(table.data).toEqual(page.data);
    expect(table.page?.range).toEqual(page.page?.range);
    expect(page.data.grid.left.every((node) => !node.members)).toBe(true);
    expect(page.data.grid.left.length).toBeLessThanOrEqual(12);
    expect(page.page?.all.grid.sum).toBe(nested.source.part);
    expect(filterItems(items, page.view)).toEqual(page.data.items);
    seen.push(...page.data.items.map((row) => row.id));
    const right = select(page.data, page.view, undefined, 0);
    const focused = { ...page.view, filters: refineFilters(page.view.filters, right.filters) };
    expect(filterItems(items, focused)).toEqual(right.rows);
    expect(focused.filters.map((f) => f.key)).toEqual(["safety", "owner", "kind"]);
  }
  expect(seen.sort()).toEqual(nested.source.rows.map((i) => i.id).sort());
  expect(detail.view.chartPage).toBeUndefined();
  detail.view.mode = "matrix";
  const matrix = groupChart(detail);
  expect(matrix.data.grid).toEqual(full.data.grid);
  expect(matrix.canExpand).toBe(true);
  // The old individual table remains reachable, now explicitly and with the same 12 names on the flow.
  const individual = { ...detail, individual: true };
  const every = [];
  for (let i = 0; i < 13; i++) {
    const view = { ...individual.view, chartPage: { members: i, right: 1 } };
    const table = groupChart({ ...individual, view });
    const flow = groupChart({ ...individual, view: { ...view, mode: "flow" } });
    expect(table.data).toEqual(flow.data);
    expect(table.page?.all.grid.sum).toBe(source.part);
    expect(table.data.grid.left.every((n) => !n.members)).toBe(true);
    expect(table.data.grid.cells.length).toBe(table.data.grid.left.length * 3);
    every.push(...table.data.grid.left.map((n) => n.key));
    if (i === 12) {
      const last = select(table.data, table.view, 5, 2);
      expect(last.rows).toHaveLength(1);
      expect(last.rows[0].owner).toBe("Project 149");
      expect(last.rows[0].kind).toBe("ログ");
    }
  }
  expect(every).toEqual(Array.from({ length: 150 }, (_, i) => "Project " + String(i).padStart(3, "0")));
  const groupCell = select(matrix.data, matrix.view, pi, 2);
  expect(groupCell.rows.length).toBe(full.data.grid.left[pi].members!.length);
  expect(groupCell.rows.every((row) => row.kind === "ログ")).toBe(true);
  const subtable = openGroup(groupCell, matrix.view);
  expect(subtable.view.mode).toBe("matrix");
  expect(groupChart(subtable).page?.all.grid.sum).toBe(groupCell.part);
  expect(groupChart(subtable).data.grid.right).toHaveLength(1);
  detail.view.chartPage = { left: 4, right: 0 };
  changeAxis(detail.view, "right", "owner");
  expect(detail.view.left).toBe("kind");
  expect(detail.view.chartPage).toBeUndefined();
  expect(groupChart(detail).data.grid.right).toEqual(full.data.grid.left);
  const swapped = groupChart({ ...detail, individual: true });
  expect(swapped.data.grid.right.map((n) => n.key)).toEqual(every.slice(0, 12));
  expect(swapped.page?.length).toBe(150);
  expect(swapped.listSide).toBe("right");
  detail.query = "pYThOn";
  const filtered = groupChart(detail);
  expect(filtered.page?.length).toBe(76);
  expect(filtered.data.grid).toEqual(groupChart({ ...detail, view: { ...detail.view, mode: "flow" } }).data.grid);
  detail.query = " Project 120 ";
  const match = groupChart(detail);
  expect(match.data.grid.right).toHaveLength(1);
  expect(filterItems(items, match.view)).toEqual(match.data.items);
  detail.query = "none found";
  expect(groupChart(detail).data.grid.sum).toBe(0);
  detail.query = "";
  changeAxis(detail.view, "right", "age");
  detail.view.mode = "list";
  const list = groupChart(detail);
  expect(list.data.grid[list.listSide]).toHaveLength(150);
  expect(detail.view.right).toBe("age");
  expect(parent.left).toBe("owner");
  expect(parent.right).toBe("kind");
  expect(parent.filters).toHaveLength(1);
  expect(parent.chartPage).toEqual({ left: 5, right: 3 });
});

test("a group on the right or on a ribbon can only show its own rows, including when forwarded to the map", () => {
  const items = Array.from({ length: 37 }, (_, i) => entry("管理" + i, "F" + i + " 形式", 1000 - i));
  const c = chartScope(items, [], base);
  const left = c.grid.left.findIndex((g) => g.members);
  const right = c.grid.right.findIndex((g) => g.members);
  for (const i of [left, undefined]) {
    const picked = select(c, base, i, right);
    const detail = openGroup(picked, base);
    expect(detail.axis).toBe(i == null ? "kind" : "owner");
    const chart = groupChart(detail);
    expect(chart.page?.length).toBe(30);
    expect(chart.page?.all.grid.sum).toBe(picked.part);
    expect(chart.data.items).toHaveLength(12);
    expect(filterItems(items, chart.view)).toEqual(chart.data.items);
    detail.view.chartPage = { members: 1, left: 0, right: 1 };
    const second = groupChart(detail);
    detail.view.mode = "matrix";
    const matrix = groupChart(detail);
    expect(matrix.data.grid).toEqual(second.data.grid);
    expect(matrix.data.grid.right.length).toBe(12);
    expect(matrix.page?.all.grid.sum).toBe(picked.part);
    const clicked = select(matrix.data, matrix.view, 9, 9);
    expect(clicked.rows).toEqual([items[28]]);
    expect(
      filterItems(items, { ...matrix.view, filters: refineFilters(matrix.view.filters, clicked.filters) }),
    ).toEqual(clicked.rows);
  }
});

test("the hierarchical trigger builder maps categories, scopes and conditions", () => {
  expect(conditionOptions("storage", "", "").map(([key]) => key)).toEqual([
    "free",
    "freeDelta",
    "storage",
    "storageDelta",
  ]);
  expect(conditionOptions("storage", "App", "").map(([key]) => key)).toEqual([
    "storage",
    "storageDelta",
  ]);
  expect(conditionOptions("storage", "", "キャッシュ").map(([key]) => key)).toEqual([
    "storage",
    "storageDelta",
  ]);
  expect(conditionOptions("memory", "", "").map(([key]) => key)).toEqual([
    "pressure",
    "memoryFree",
    "memoryDelta",
  ]);
  expect(conditionOptions("memory", "", "Browser").map(([key]) => key)).toEqual(["memoryDelta"]);
  expect(conditionOptions("cpu").map(([key]) => key)).toEqual(["cpu"]);
  expect(conditionOptions("schedule")).toEqual([]);

  const snapshot: Snapshot = {
    home: "",
    storePath: "",
    guardAvailable: false,
    chip: "",
    computer: "Mac",
    appVersion: "",
    update: { status: "idle" },
    settings: { age: 30, ignore: [], folders: [], guardHistory: false, interval: 60, notify: true, menu: false, autoUpdate: true },
    rules: [],
    usage: { last: {}, counts: {} },
    plans: { storage: [], memory: [], cpu: [] },
    events: [],
    limits: [],
    samples: [],
    guardPoints: [],
    evidence: { normal: 0, warning: 0, critical: 0, groups: [], source: "Baleen" },
    icons: {},
  };
  const baseRule: Rule = {
    id: "rule",
    trigger: "free",
    target: "",
    threshold: 30,
    seconds: 60,
    enabled: true,
    action: "notify",
  };
  const allStorage = ruleSheet(snapshot, baseRule).body;
  expect(allStorage).toContain('id="rule-category"');
  expect(allStorage).toContain("定期実行");
  expect(allStorage).toContain("ストレージ");
  expect(allStorage).toContain("メモリ");
  expect(allStorage).toContain("CPU");
  expect(allStorage).toContain('id="rule-storage-owner"');
  expect(allStorage).not.toContain("（きっかけ）");
  expect(allStorage).not.toContain("（実行すること）");
  expect(allStorage).toContain(">残量</option>");
  expect(allStorage).toContain(">残量の変化</option>");
  expect(allStorage).toContain(">容量</option>");
  expect(allStorage).toContain(">容量の変化</option>");
  expect(allStorage).not.toContain("対応コードを見る");

  const specificStorage = ruleSheet(snapshot, { ...baseRule, trigger: "storage", target: "キャッシュ" }).body;
  expect(specificStorage).not.toContain(">残量</option>");
  expect(specificStorage).toContain(">容量</option>");
  expect(specificStorage).toContain(">変化</option>");

  const allMemory = ruleSheet(snapshot, { ...baseRule, trigger: "pressure" }).body;
  expect(allMemory).toContain('data-combo="rule-target"');
  expect(allMemory).toContain(">圧迫状態</option>");
  expect(allMemory).toContain(">残量</option>");
  expect(allMemory).toContain(">変化</option>");

  const appMemory = ruleSheet(snapshot, { ...baseRule, trigger: "memoryDelta", target: "Browser" }).body;
  expect(appMemory).not.toContain(">圧迫状態</option>");
  expect(appMemory).toContain(">変化</option>");

  const cpu = ruleSheet(snapshot, { ...baseRule, trigger: "cpu", threshold: 80 }).body;
  expect(cpu).toContain(">使用率</option>");

  const schedule = ruleSheet(snapshot, {
    ...baseRule,
    trigger: "schedule",
    scheduleKind: "daily",
  }).body;
  expect(schedule).toContain("毎日");
  expect(schedule).toContain('id="rule-schedule-hour"');
  expect(schedule).toContain('id="rule-schedule-minute"');
});

test("action scripts match the GUI actions and pre-populate code mode", () => {
  const baseRule: Rule = {
    id: "rule",
    trigger: "schedule",
    target: "",
    threshold: 1,
    seconds: 60,
    enabled: true,
    action: "notify",
    scheduleKind: "daily",
    scheduleHour: 3,
    scheduleMinute: 0,
  };
  expect(generateActionScript(baseRule)).toBe(
    '#!/bin/zsh\nosascript -e "display notification \\"$BALEEN_MESSAGE\\" with title \\"Baleen\\" subtitle \\"$BALEEN_RULE_TITLE\\""',
  );
  expect(
    generateActionScript({ ...baseRule, trigger: "cpu", target: "Worker", action: "quit" }),
  ).toBe('#!/bin/zsh\nosascript -e \'tell application "Worker" to quit\'');
  expect(
    generateActionScript({ ...baseRule, action: "throttle", actionTarget: "Worker" }),
  ).toBe('#!/bin/zsh\npids=$(pgrep -i "Worker") && [ -n "$pids" ] && renice +10 -p $pids');
  expect(
    generateActionScript({
      ...baseRule,
      action: "trash",
      actionOwner: "App",
      actionTarget: "キャッシュ",
      actionMinAgeDays: 30,
    }),
  ).toBe(
    '#!/bin/zsh\n# 対象: App の キャッシュ（30日以上未更新）\n# 例: 必要に応じて掃除コマンドやスクリプトへ書き換えてください\necho "$BALEEN_RULE_TITLE: $BALEEN_MESSAGE"',
  );
  expect(
    generateActionScript({
      ...baseRule,
      action: "delete",
      actionOwner: "App",
      actionTarget: "キャッシュ",
      actionMinAgeDays: 30,
    }),
  ).toBe(
    '#!/bin/zsh\n# 対象: App の キャッシュ（30日以上未更新・完全削除）\n# 注意: 復元できないため削除先パスを確認してから実行してください\necho "$BALEEN_RULE_TITLE: $BALEEN_MESSAGE"',
  );

  const gui: Rule = { ...baseRule, action: "throttle", actionTarget: "Worker" };
  const command = withRuleActionMode(gui, "command");
  expect(command.action).toBe("command");
  expect(command.actionCommand).toBe(generateActionScript(gui));

  const snapshot: Snapshot = {
    home: "",
    storePath: "",
    guardAvailable: false,
    chip: "",
    computer: "Mac",
    appVersion: "",
    update: { status: "idle" },
    settings: { age: 30, ignore: [], folders: [], guardHistory: false, interval: 60, notify: true, menu: false, autoUpdate: true },
    rules: [command],
    usage: { last: {}, counts: {} },
    plans: { storage: [], memory: [], cpu: [] },
    events: [],
    limits: [],
    samples: [],
    guardPoints: [],
    evidence: { normal: 0, warning: 0, critical: 0, groups: [], source: "Baleen" },
    icons: {},
  };
  const html = ruleSheet(snapshot, command).body;
  expect(html).toContain('id="rule-action-command"');
  expect(html).toContain('data-action="rule-action-mode" data-value="command"');
  expect(html).toContain(">コード</button>");
  expect(html).toContain("$BALEEN_RULE_TITLE");

  const values: Record<string, string> = {
    "rule-category": "schedule",
    "rule-schedule-kind": "daily",
    "rule-schedule-hour": "4",
    "rule-schedule-minute": "30",
    "rule-interval": "60",
    "rule-action-mode": "command",
    "rule-action-command": command.actionCommand!,
  };
  const previous = (globalThis as { document?: unknown }).document;
  const fake = globalThis as { document?: unknown };
  fake.document = {
    getElementById: (id: string) => (id in values ? { value: values[id] } : null),
  };
  try {
    const read = readRule(gui);
    expect(read).toBeDefined();
    expect(read!.action).toBe("command");
    expect(read!.actionCommand).toBe(command.actionCommand);
    expect(read!.trigger).toBe("schedule");
    expect(read!.scheduleHour).toBe(4);
    expect(read!.scheduleMinute).toBe(30);

    const switching: Record<string, string> = {
      "rule-category": "storage",
      "rule-storage-owner": "",
      "rule-target": "キャッシュ",
      "rule-condition": "free",
      "rule-threshold": "12",
      "rule-action-mode": "command",
      "rule-action": "throttle",
      "rule-action-target": "Worker",
    };
    fake.document = {
      getElementById: (id: string) => (id in switching ? { value: switching[id] } : null),
    };
    const switched = readRule({ ...baseRule, trigger: "free", action: "notify" });
    expect(switched).toBeDefined();
    expect(switched!.trigger).toBe("storage");
    expect(switched!.target).toBe("キャッシュ");
    expect(switched!.threshold).toBe(5);
    expect(switched!.action).toBe("command");
    expect(switched!.actionCommand).toContain("renice +10 -p");
    expect(switched!.actionCommand).toContain('"Worker"');
  } finally {
    if (previous === undefined) delete fake.document;
    else fake.document = previous;
  }
});

test("delete action renders its fields and warning, and reads them back", () => {
  const snapshot: Snapshot = {
    home: "",
    storePath: "",
    guardAvailable: false,
    chip: "",
    computer: "Mac",
    appVersion: "",
    update: { status: "idle" },
    settings: { age: 30, ignore: [], folders: [], guardHistory: false, interval: 60, notify: true, menu: false, autoUpdate: true },
    rules: [],
    usage: { last: {}, counts: {} },
    plans: { storage: [], memory: [], cpu: [] },
    events: [],
    limits: [],
    samples: [],
    guardPoints: [],
    evidence: { normal: 0, warning: 0, critical: 0, groups: [], source: "Baleen" },
    icons: {},
  };
  const baseRule: Rule = {
    id: "rule",
    trigger: "schedule",
    target: "",
    threshold: 1,
    seconds: 60,
    enabled: true,
    action: "delete",
    scheduleKind: "daily",
    scheduleHour: 3,
    scheduleMinute: 0,
    actionOwner: "App",
    actionTarget: "pnpm",
    actionMinAgeDays: 14,
  };
  const html = ruleSheet(snapshot, baseRule).body;
  expect(html).toContain('value="delete"');
  expect(html).toContain("整理対象を完全に削除する");
  expect(html).toContain('id="rule-action-owner"');
  expect(html).toContain('id="rule-action-target"');
  expect(html).toContain('id="rule-action-age"');
  expect(html).toContain(
    "ゴミ箱を経由せず直接削除します。実行履歴から復元できません。",
  );

  const values: Record<string, string> = {
    "rule-category": "schedule",
    "rule-schedule-kind": "daily",
    "rule-schedule-hour": "3",
    "rule-schedule-minute": "0",
    "rule-interval": "60",
    "rule-action-mode": "gui",
    "rule-action": "delete",
    "rule-action-owner": "App",
    "rule-action-target": "pnpm",
    "rule-action-age": "14",
  };
  const previous = (globalThis as { document?: unknown }).document;
  const fake = globalThis as { document?: unknown };
  fake.document = {
    getElementById: (id: string) => (id in values ? { value: values[id] } : null),
  };
  try {
    const read = readRule({ ...baseRule, action: "notify" });
    expect(read).toBeDefined();
    expect(read!.action).toBe("delete");
    expect(read!.actionOwner).toBe("App");
    expect(read!.actionTarget).toBe("pnpm");
    expect(read!.actionMinAgeDays).toBe(14);
    expect(read!.actionOwnerID).toBeUndefined();
  } finally {
    if (previous === undefined) delete fake.document;
    else fake.document = previous;
  }
});

test("detail navigation retains the selected CPU or memory measurement when the live sample changes", () => {
  for (const metric of ["cpu", "memory"] as const) {
    const processes = Array.from({ length: 40 }, (_, i): ProcessRow => ({
      pid: i + 100,
      parent: 1,
      start: 200 + i,
      owner: "Server " + i,
      role: i % 2 ? "Python" : "Node.js",
      name: "helper",
      cpu: 0.5 * (40 - i),
      memory: 1_024 * (i + 1),
      adjustable: false,
      terminable: false,
      limited: false,
    }));
    const v: ViewState = { ...base, metric, right: "role" };
    const root = chartScope([], processes, v);
    const target = select(
      root,
      v,
      root.grid.left.findIndex((n) => n.members),
    );
    const detail = openGroup(target, v);
    const before = groupChart(detail);
    root.processes = [];
    detail.view.mode = "matrix";
    const actual = groupChart(detail);
    expect(actual.data.grid).toEqual(before.data.grid);
    expect(actual.page?.all.grid.sum).toBe(target.part);
    expect(actual.page?.all.processes).toEqual(target.processes);
    expect(actual.data.processes).toEqual(before.data.processes);
    expect(actual.data.items).toHaveLength(0);
    for (const c of actual.data.grid.cells) {
      const lens = select(actual.data, actual.view, c.left, c.right);
      expect(lens.part).toBe(c.value);
      expect(
        filterProcesses(processes, { ...actual.view, filters: refineFilters(actual.view.filters, lens.filters) }),
      ).toEqual(lens.processes);
    }
  }
});
