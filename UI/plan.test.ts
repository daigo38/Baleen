import { expect, test } from "bun:test";
import { exportSheet } from "./details";
import { GiB, MiB } from "./model";
import { planMetrics, planPage, planRanking } from "./plan";
import type { Advice, ProcessRow, Snapshot } from "./schema";

function action(type: Advice["type"], extra: Partial<Advice> = {}): Advice {
  return { id: type, type, title: "見直し " + type, reason: "根拠", next: "手順", itemIDs: [], ...extra };
}

function processRow(owner: string, memory: number, cpu?: number, id?: string): ProcessRow {
  return {
    name: owner,
    owner,
    role: "renderer",
    pid: 42,
    parent: 1,
    start: 1,
    memory,
    cpu,
    limited: false,
    adjustable: true,
    terminable: false,
    classification: id ? { id, entity: "project", purpose: "開発", confidence: "高", evidence: [] } : undefined,
  };
}

function sample(): Snapshot {
  return {
    home: "",
    storePath: "",
    guardAvailable: false,
    chip: "",
    computer: "Mac",
    settings: { age: 30, ignore: [], folders: [], guardHistory: false, interval: 0, notify: false, menu: false },
    usage: { last: {}, counts: {} },
    icons: {},
    samples: [],
    guardPoints: [],
    rules: [],
    events: [],
    limits: [],
    scan: {
      at: 1,
      elapsed: 1,
      items: [],
      volumes: [],
      files: 1,
      skipped: 0,
      links: 0,
      roots: [],
      unavailable: [],
    },
    plans: {
      storage: [
        action("storage", { itemIDs: ["one", "two"], bytes: 140 * MiB, kind: "pnpm" }),
        action("inspect", { itemIDs: ["large"], bytes: 10 * GiB }),
        action("free"),
      ],
      memory: [action("memory", { owner: "Browser" })],
      cpu: [action("cpu", { owner: "Worker" })],
    },
    live: {
      at: 1,
      pressure: "warning",
      physical: 16 * GiB,
      used: 12 * GiB,
      wired: GiB,
      compressed: GiB,
      swap: 0,
      swapOut: 0,
      free: 10 * GiB,
      total: 500 * GiB,
      cpu: 23,
      cores: [3, 43],
      rows: [processRow("Browser", GiB, 2), processRow("Worker", 200 * MiB, 21)],
      skipped: 0,
    },
    evidence: { normal: 7, warning: 2, critical: 1, groups: [], source: "Strata" },
  };
}

test("each tab renders only its group, with the rest accessible through the tab list", () => {
  const s = sample();
  for (const metric of planMetrics) {
    const html = planPage(s, metric);
    expect(html.match(/role="tab"/g)).toHaveLength(3);
    expect(html.match(/aria-selected="true"/g)).toHaveLength(1);
    expect(html).toContain(`aria-labelledby="plan-tab-${metric}"`);
    expect([...html.matchAll(/data-advice-type="(\w+)"/g)].map((match) => match[1])).toEqual(
      s.plans[metric].map((a) => a.type),
    );
    expect(html.includes('data-action="candidates-all"')).toBe(metric === "storage");
    expect(html.includes('data-setting="age"')).toBe(metric === "storage");
    expect(html.includes('data-action="evidence"')).toBe(metric === "memory");
    expect(html.includes('data-action="metric" data-value="cpu"')).toBe(metric === "cpu");
  }
});
test("detection signals show their own label without changing advice type", () => {
  const s = sample();
  s.plans.storage = [action("inspect", { signal: "orphan", owner: "Gone", title: "Gone のデータが残っています" })];
  const html = planPage(s, "storage");
  expect(html).toContain("孤立データ");
  expect(html).toContain('data-advice-type="inspect"');
  expect(html).toContain("Gone のデータが残っています");
});
test("inspections and free space checks do not inflate the storage cleanup total", () => {
  const s = sample();
  const html = planPage(s, "storage");
  expect(html).toContain("提案 3 件");
  expect(html).toContain("140<small>MiB</small>");
  expect(html).toContain("2 件をまとめて確認");
  expect(html).toContain("10 GiB");
  s.plans.storage = s.plans.storage.filter((a) => a.type !== "storage");
  const onlyChecks = planPage(s, "storage");
  expect(onlyChecks).not.toContain('data-action="candidates-all"');
  expect(onlyChecks).toContain("整理候補 0 件");
  expect(onlyChecks).toContain('data-advice-type="free"');
});
test("a plan with no recommendation still shows its own measurements and prevention action", () => {
  const s = sample();
  s.plans = { storage: [], cpu: [], memory: [] };
  const memory = planPage(s, "memory"),
    cpu = planPage(s, "cpu");
  expect(memory).toContain("3 / 10 回（30%）");
  expect(memory).toContain('data-action="new-trigger" data-value="pressure"');
  expect(cpu).toContain('data-action="new-trigger" data-value="cpu"');
  expect(memory.indexOf('data-value="Browser"')).toBeLessThan(memory.indexOf('data-value="Worker"'));
  expect(cpu.indexOf('data-value="Worker"')).toBeLessThan(cpu.indexOf('data-value="Browser"'));
  delete s.live;
  delete s.scan;
  for (const metric of planMetrics) {
    const initial = planPage(s, metric);
    expect(initial).toContain("未スキャン");
    expect(initial).toContain("計測中");
    expect(initial).not.toContain("NaN");
    expect(initial).not.toContain('data-action="plan-owner"');
  }
});
test("rankings group by identity, keep same-named projects separate, and omit missing CPU samples", () => {
  const rows = [
    processRow("Web", 250, 1, "first"),
    processRow("Web", 150, 2, "first"),
    processRow("Web", 360, 15, "second"),
    processRow("Background", 500),
    processRow("Idle", 40, 0),
    processRow("Worker", 12, 0.02),
  ];
  expect(planRanking(rows, "cpu").map((r) => [r.id, r.value, r.processes])).toEqual([
    ["second", 15, 1],
    ["first", 3, 2],
    [undefined, 0.02, 1],
  ]);
  expect(planRanking(rows, "memory").map((r) => r.value)).toEqual([500, 400, 360, 40, 12]);
  expect(planRanking([...rows, processRow("Extra", 300)], "memory").map((r) => r.value)).toEqual([
    500, 400, 360, 300, 40,
  ]);
});
test("ranking buttons preserve the identity filter and escape process names and small percentages", () => {
  const s = sample();
  s.live!.rows = [processRow('A"<demo>', 1, 0.04, "abc")];
  const html = planPage(s, "cpu");
  expect(html).toContain('data-origin="abc"');
  expect(html).toContain("&lt;demo&gt;");
  expect(html).not.toContain("<demo>");
  expect(html).toContain("&lt;0.1%");
});
test("the AI sheet explains the selected plan and keeps existing resource-map commands", () => {
  for (const metric of planMetrics) {
    const sheet = exportSheet(1, "storage", undefined, metric);
    expect(sheet.body).toContain("strata report --plan " + metric);
    expect(sheet.body).toContain("Mac 全体");
  }
  expect(exportSheet(2, "memory", ["owner", "role"]).body).toContain("strata live --group-by owner,role");
  expect(exportSheet(4, "storage").body).not.toContain("--plan");
});
test("detected waste and anomaly signals replace the generic plan label", () => {
  const s = sample();
  s.plans.storage = [action("inspect", { signal: "growth", owner: "Slow", bytes: 2 * GiB })];
  s.plans.memory = [action("memory", { signal: "idle-memory", owner: "Idle", bytes: GiB })];
  s.plans.cpu = [action("cpu", { signal: "background-cpu", owner: "Busy" })];
  expect(planPage(s, "storage")).toContain("増加を検知");
  expect(planPage(s, "memory")).toContain("メモリ保持");
  expect(planPage(s, "cpu")).toContain("背景のCPU使用");
});
test("surge, stale-hoard, memory-leak and pressure-spike show their own labels", () => {
  const s = sample();
  s.plans.storage = [
    action("inspect", { signal: "surge", owner: "Active", bytes: 2 * GiB }),
    action("inspect", { signal: "stale-hoard", owner: "LogApp", bytes: 4 * GiB }),
  ];
  s.plans.memory = [
    action("memory", { signal: "memory-leak", owner: "Leaky", bytes: GiB }),
    action("memory", { signal: "pressure-spike", owner: "Spiky", bytes: GiB }),
  ];
  const storage = planPage(s, "storage");
  expect(storage).toContain("急増を検知");
  expect(storage).toContain("古いデータの蓄積");
  const memory = planPage(s, "memory");
  expect(memory).toContain("メモリの増加傾向");
  expect(memory).toContain("圧迫直前の急増");
});
