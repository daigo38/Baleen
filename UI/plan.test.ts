import { expect, test } from "bun:test";
import {
  buildConsultPrompt,
  consultSearchUrl,
  consultSheet,
  exportSheet,
} from "./details";
import { GiB, MiB } from "./model";
import { needsConsult, planMetrics, planPage, planRanking } from "./plan";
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
test("package-store and simulators signals, bundled inspect buttons, and suggested rule labels render", () => {
  const s = sample();
  s.plans.storage = [
    action("inspect", {
      id: "package",
      signal: "package-store",
      owner: "uv",
      itemIDs: ["a", "b"],
      suggestedRule: {
        trigger: "storageDelta",
        target: "Python",
        action: "notify",
        label: "キャッシュ増加を監視",
        threshold: 2,
        windowMinutes: 1440,
      },
    }),
    action("inspect", {
      id: "single",
      signal: "stale-hoard",
      owner: "LogApp",
      itemIDs: ["one"],
    }),
    action("inspect", {
      id: "simulators",
      signal: "simulators",
      owner: "Simulator",
      itemIDs: ["s1", "s2"],
    }),
  ];
  const html = planPage(s, "storage");
  expect(html).toContain("パッケージキャッシュ");
  expect(html).toContain("シミュレータ");
  expect(html).toContain("キャッシュ増加を監視");
  expect(html).toContain("予防ルールを作成");
  expect(html.match(/対象を確認/g)).toHaveLength(2);
  expect(html.match(/詳細を見る/g)).toHaveLength(1);
  expect(html).toContain('data-action="advice-rule" data-value="package"');
});
test("strategic advice renders in its own top panel with its own signal label", () => {
  const s = sample();
  s.plans.storage = [
    action("inspect", {
      id: "strategy-offload",
      signal: "offload",
      strategic: true,
      title: "外付け SSD へ逃がす",
    }),
    action("inspect", { id: "normal-check", title: "通常の確認項目" }),
    action("storage", { itemIDs: ["one"], bytes: GiB }),
  ];
  const html = planPage(s, "storage");
  expect(html).toContain("<h2>全体の方針</h2>");
  expect(html).toContain("外付け退避");
  expect(html.indexOf("全体の方針")).toBeLessThan(html.indexOf("ストレージの整理候補"));
  const strategicAt = html.indexOf("外付け SSD へ逃がす");
  const normalAt = html.indexOf("通常の確認項目");
  const checksAt = html.indexOf("容量の確認と予防");
  expect(strategicAt).toBeGreaterThan(-1);
  expect(normalAt).toBeGreaterThan(checksAt);
  expect(html.match(/外付け SSD へ逃がす/g)).toHaveLength(1);

  s.plans.storage = [
    action("inspect", { id: "cloud", signal: "cloud-offload", strategic: true }),
    action("inspect", { id: "shared", signal: "shared-store", strategic: true }),
    action("inspect", { id: "tip", signal: "playbook" }),
  ];
  const signals = planPage(s, "storage");
  expect(signals).toContain("クラウド化");
  expect(signals).toContain("共有ストア化");
  expect(signals).toContain("軽量化レシピ");
});
test("commands, tradeoffs, and sources render with copy buttons and safe links", () => {
  const s = sample();
  s.plans.storage = [
    action("inspect", {
      id: "mise",
      command: "mise prune",
      tradeoff: "古いランタイムは再取得が必要です。",
      sourceUrl: "https://mise.jdx.dev/cli/prune.html",
      sourceLabel: "mise docs",
    }),
    action("inspect", {
      id: "unsafe",
      sourceUrl: "javascript:alert(1)",
      sourceLabel: "Local note",
    }),
  ];
  const html = planPage(s, "storage");
  expect(html).toContain('<div class="rec-command"><code>mise prune</code>');
  expect(html).toContain('data-action="copy-command" data-value="mise"');
  expect(html).toContain("コピー");
  expect(html).toContain("古いランタイムは再取得が必要です。");
  expect(html).toContain('href="https://mise.jdx.dev/cli/prune.html"');
  expect(html).toContain('rel="noopener noreferrer"');
  expect(html).toContain("mise docs");
  expect(html).toContain("Local note");
  expect(html).not.toContain("javascript:");
});
test("consult button renders only for uncovered app advice", () => {
  const s = sample();
  s.plans.memory = [
    action("memory", { id: "unknown", owner: "MysteryApp", bytes: 2 * GiB }),
    action("memory", { id: "commanded", owner: "KnownCmd", command: "foo prune" }),
    action("memory", { id: "sourced", owner: "KnownDoc", sourceUrl: "https://example.com/doc" }),
    action("memory", {
      id: "recipe",
      owner: "RecipeApp",
      signal: "playbook",
      sourceUrl: "https://example.com/recipe",
    }),
    action("memory", { id: "strategy", owner: "BigPlan", strategic: true }),
    action("memory", { id: "no-owner" }),
  ];
  const html = planPage(s, "memory");
  expect(html.match(/data-action="advice-consult"/g)).toHaveLength(1);
  expect(html).toContain('data-action="advice-consult" data-value="unknown"');
  expect(html).toContain("対処法を調べる / AI に相談");
  expect(needsConsult(s.plans.memory[0])).toBe(true);
  for (const covered of s.plans.memory.slice(1)) expect(needsConsult(covered)).toBe(false);

  s.plans.storage = [
    action("storage", { id: "cleanup", owner: "MysteryApp", itemIDs: ["one"] }),
    action("free", { id: "free-check", owner: "MysteryApp" }),
    action("inspect", { id: "uncovered-inspect", owner: "MysteryApp" }),
  ];
  const storage = planPage(s, "storage");
  expect(storage.match(/data-action="advice-consult"/g)).toHaveLength(1);
  expect(storage).toContain('data-action="advice-consult" data-value="uncovered-inspect"');
});
test("consult sheet builds a Japanese prompt and a safe web search link", () => {
  const s = sample();
  s.chip = "MacBook Pro (M3 Max)";
  const advice = action("memory", {
    id: "unknown",
    owner: 'Mystery "App"',
    title: "Mystery のメモリ使用量を確認",
    reason: "現在 2 GiB を使用しています。",
    bytes: 2 * GiB,
  });
  const prompt = buildConsultPrompt(advice, s);
  expect(prompt).toContain('Mystery "App"');
  expect(prompt).toContain("MacBook Pro (M3 Max)");
  expect(prompt).toContain("メモリ");
  expect(prompt).toContain(advice.title);
  expect(prompt).toContain(advice.reason);
  expect(prompt).toContain("CLI コマンド");
  expect(prompt).toContain("トレードオフ");
  expect(prompt).toContain("2 GiB");

  const sheet = consultSheet(advice, s);
  expect(sheet.body).toContain('<pre class="consult-prompt selectable">');
  expect(sheet.body).toContain("&quot;App&quot;");
  expect(sheet.body).toContain('data-action="copy-consult" data-value="unknown"');
  expect(sheet.body).toContain("プロンプトをコピー");
  const expected =
    "https://www.google.com/search?q=" +
    encodeURIComponent('macOS Mystery "App" 軽量化 OR メモリ OR キャッシュ 削減');
  expect(sheet.body).toContain(`href="${expected}"`);
  expect(sheet.body).toContain('target="_blank" rel="noopener noreferrer"');
  expect(sheet.body).toContain("Web で対処法を検索");
  expect(consultSearchUrl(advice)).toBe(expected);
});
test("live advice cards offer direct quit and lower-priority actions when safe", () => {
  const s = sample();
  s.live!.rows = [
    { ...processRow("IdleApp", 2 * GiB, 0.2), terminable: true },
    { ...processRow("BusyApp", 400 * MiB, 25), adjustable: true, limited: false },
  ];
  s.plans.memory = [
    action("memory", { id: "idle", signal: "idle-memory", owner: "IdleApp" }),
  ];
  s.plans.cpu = [
    action("cpu", { id: "bg", signal: "background-cpu", owner: "BusyApp" }),
    action("cpu", { id: "load", owner: "BusyApp" }),
  ];
  const memory = planPage(s, "memory");
  expect(memory).toContain('data-action="advice-quit" data-value="idle"');
  expect(memory).toContain("通常終了");
  expect(memory).not.toContain('data-action="advice-lower"');

  const cpu = planPage(s, "cpu");
  expect(cpu).toContain('data-action="advice-lower" data-value="bg"');
  expect(cpu).toContain('data-action="advice-lower" data-value="load"');
  expect(cpu).toContain("優先度を下げる");

  s.live!.rows[1].limited = true;
  expect(planPage(s, "cpu")).not.toContain('data-action="advice-lower"');
  s.live!.rows[1].adjustable = false;
  s.plans.cpu = [action("cpu", { id: "bg", signal: "background-cpu", owner: "BusyApp" })];
  expect(planPage(s, "cpu")).not.toContain('data-action="advice-lower"');
});
