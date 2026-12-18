import { expect, test } from "bun:test";
import {
  buildConsultPrompt,
  consultSearchUrl,
  consultSheet,
  exportSheet,
  externalStorageSheet,
  offloadSheet,
} from "./details";
import { GiB, MiB } from "./model";
import { page } from "./pages";
import {
  adviceProcessRow,
  offloadableItems,
  planMetrics,
  planPage,
  planRanking,
} from "./plan";
import type { Advice, DataItem, ProcessRow, Snapshot } from "./schema";

function action(type: Advice["type"], extra: Partial<Advice> = {}): Advice {
  return { id: type, type, title: "見直し " + type, reason: "根拠", next: "手順", itemIDs: [], ...extra };
}

function dataItem(id: string, cleanup?: DataItem["cleanup"]): DataItem {
  return {
    id,
    owner: "uv",
    name: id,
    folder: "~/Library/Caches",
    path: "/tmp/" + id,
    kind: "cache",
    device: 1,
    bytes: GiB,
    files: 1,
    shared: 0,
    logical: GiB,
    days: 30,
    recent: 0,
    cleanup,
    errors: 0,
    partial: false,
  };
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
    appVersion: "",
    update: { status: "idle" },
    settings: { age: 30, ignore: [], folders: [], guardHistory: false, interval: 0, notify: false, menu: false, autoUpdate: true },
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
    evidence: { normal: 7, warning: 2, critical: 1, groups: [], source: "Baleen" },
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
    expect(html).not.toContain('data-action="candidates-all"');
    expect(html).not.toContain('data-action="eligible-all"');
    expect(html.includes('data-setting="age"')).toBe(false);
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
test("tab readings show potential savings totals across storage, memory, and CPU", () => {
  const s = sample();
  const html = planPage(s, "storage");
  expect(html).toContain("提案 3 件");
  expect(html).toContain("−10.1<small>GiB</small>");
  expect(html).toContain("ストレージの最適化");
  expect(html).not.toContain("件をまとめて確認");
  expect(html).toContain("−1<small>GiB</small>");
  expect(html).toContain("−21<small>%</small>");
  expect(html).toContain("削減見込み");

  s.plans.storage = s.plans.storage.filter((a) => a.type !== "storage");
  const onlyChecks = planPage(s, "storage");
  expect(onlyChecks).not.toContain('data-action="candidates-all"');
  expect(onlyChecks).not.toContain('data-action="eligible-all"');
  expect(onlyChecks).toContain("−10<small>GiB</small>");
  expect(onlyChecks).toContain("削減見込み");
  expect(onlyChecks).toContain('data-advice-type="free"');

  s.plans = { storage: [], memory: [], cpu: [] };
  const emptyHtml = planPage(s, "storage");
  expect(emptyHtml).toContain("0<small>B</small>");
  expect(emptyHtml).toContain("0<small>%</small>");
  expect(emptyHtml).toContain("削減対象なし");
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
    expect(sheet.body).toContain("baleen report --plan " + metric);
    expect(sheet.body).toContain("Mac 全体");
  }
  expect(exportSheet(2, "memory", ["owner", "role"]).body).toContain("baleen live --group-by owner,role");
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
  expect(html).toContain("オートメーションを作成");
  expect(html.match(/対象を確認/g)).toHaveLength(3);
  expect(html).not.toContain("詳細を見る");
  expect(html).toContain('data-action="advice-rule" data-value="package"');
});
test("strategic advice, candidates, and checks share one ordered storage panel with its own signal label", () => {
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
  expect(html.match(/<h2>ストレージの最適化<\/h2>/g)).toHaveLength(1);
  expect(html).toContain("外付け退避");
  expect(html).not.toContain("全体の方針");
  expect(html).not.toContain("ストレージの整理候補");
  expect(html).not.toContain("容量の確認と予防");
  expect(html).toContain("提案 3 件");
  expect(html).toContain("−1<small>GiB</small>");
  expect(html).toContain("削減見込み");
  expect(html).not.toContain('data-action="candidates-all"');
  expect(html).not.toContain('data-action="eligible-all"');
  expect(html).not.toContain("1 件をまとめて確認");
  expect(html).not.toContain("整理できる項目を見る");
  expect(html).not.toContain("移動先はゴミ箱です");
  const strategicAt = html.indexOf("外付け SSD へ逃がす");
  const normalAt = html.indexOf("通常の確認項目");
  const candidateAt = html.indexOf("見直し storage");
  expect(strategicAt).toBeGreaterThan(-1);
  expect(normalAt).toBeGreaterThan(strategicAt);
  expect(candidateAt).toBeGreaterThan(normalAt);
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
  expect(html).not.toContain('class="rec-command"');
  expect(html).not.toContain('data-action="copy-command"');
  expect(html).toContain("古いランタイムは再取得が必要です。");
  expect(html).toContain('href="https://mise.jdx.dev/cli/prune.html"');
  expect(html).toContain('rel="noopener noreferrer"');
  expect(html).toContain("mise docs");
  expect(html).toContain("Local note");
  expect(html).not.toContain("javascript:");
});
test("every optimization card offers AI consult regardless of existing guidance", () => {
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
  const memory = planPage(s, "memory");
  expect(memory.match(/data-action="advice-consult"/g)).toHaveLength(s.plans.memory.length);
  for (const card of s.plans.memory) {
    expect(memory).toContain(`data-action="advice-consult" data-value="${card.id}"`);
  }
  expect(memory).toContain("AI に相談");

  s.plans.storage = [
    action("storage", { id: "cleanup", owner: "MysteryApp", itemIDs: ["one"] }),
    action("free", { id: "free-check", owner: "MysteryApp" }),
    action("inspect", { id: "inspect-check", owner: "MysteryApp" }),
  ];
  const storage = planPage(s, "storage");
  expect(storage.match(/data-action="advice-consult"/g)).toHaveLength(s.plans.storage.length);
  expect(storage).toContain('data-action="advice-consult" data-value="inspect-check"');

  const cpu = planPage(s, "cpu");
  expect(cpu.match(/data-action="advice-consult"/g)).toHaveLength(s.plans.cpu.length);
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
  expect(sheet.body).not.toContain(
    "下のプロンプトを AI に渡して詳しい対処法を相談するか、Web で検索できます。",
  );
  const expected =
    "https://www.google.com/search?q=" +
    encodeURIComponent('macOS Mystery "App" 軽量化 OR メモリ OR キャッシュ 削減');
  expect(sheet.body).toContain(`href="${expected}"`);
  expect(sheet.body).toContain('target="_blank" rel="noopener noreferrer"');
  expect(sheet.body).toContain("Web で対処法を検索");
  expect(consultSearchUrl(advice)).toBe(expected);
});
test("consult sheet falls back to kind or title when owner is missing", () => {
  const s = sample();
  const byKind = action("inspect", {
    id: "package",
    kind: "Python",
    signal: "package-store",
    title: "パッケージキャッシュ",
  });
  const byTitle = action("inspect", {
    id: "simulators",
    signal: "simulators",
    title: "シミュレータのデータ",
  });
  for (const [advice, subject] of [
    [byKind, "Python"],
    [byTitle, "シミュレータのデータ"],
  ] as const) {
    const prompt = buildConsultPrompt(advice, s);
    expect(prompt).toContain(`- アプリ: ${subject}`);
    expect(prompt).not.toContain("不明");
    const sheet = consultSheet(advice, s);
    expect(sheet.title).toContain(subject);
    expect(sheet.body).not.toContain(
      "下のプロンプトを AI に渡して詳しい対処法を相談するか、Web で検索できます。",
    );
    expect(sheet.body).toContain(encodeURIComponent(subject));
    expect(sheet.body).not.toContain("まだありません");
  }
});
test("storage and inspect cards with scan items show inspection and direct trash", () => {
  const s = sample();
  s.scan!.items = [
    dataItem("one", "cache"),
    dataItem("large", "dependencies"),
    dataItem("plain"),
    dataItem("stale"),
    dataItem("external"),
    dataItem("cloud"),
  ];
  s.plans.storage = [
    action("storage", { id: "cleanup", itemIDs: ["one"], bytes: GiB }),
    action("storage", { id: "bundle", itemIDs: ["one", "large"], bytes: GiB, kind: "pnpm" }),
    action("inspect", {
      id: "package",
      signal: "package-store",
      owner: "uv",
      itemIDs: ["large"],
      bytes: GiB,
    }),
    action("inspect", {
      id: "plain-inspect",
      signal: "orphan",
      owner: "Gone",
      itemIDs: ["plain"],
      bytes: GiB,
    }),
    action("inspect", {
      id: "stale-hoard",
      signal: "stale-hoard",
      owner: "LogApp",
      itemIDs: ["stale"],
      bytes: GiB,
    }),
    action("inspect", {
      id: "offload",
      signal: "offload",
      strategic: true,
      itemIDs: ["external"],
      bytes: GiB,
    }),
    action("inspect", {
      id: "cloud-offload",
      signal: "cloud-offload",
      strategic: true,
      itemIDs: ["cloud"],
      bytes: GiB,
    }),
    action("inspect", { id: "no-items", signal: "playbook", itemIDs: [] }),
    action("inspect", { id: "missing-item", signal: "playbook", itemIDs: ["absent"] }),
  ];
  const html = planPage(s, "storage");
  for (const id of [
    "cleanup",
    "bundle",
    "package",
    "plain-inspect",
    "stale-hoard",
    "offload",
    "cloud-offload",
  ]) {
    expect(html).toContain(`data-action="advice-trash" data-value="${id}"`);
    expect(html).toContain(`class="button soft red" data-action="advice-trash" data-value="${id}"`);
  }
  expect(html).not.toContain('data-action="advice-trash" data-value="no-items"');
  expect(html).not.toContain('data-action="advice-trash" data-value="missing-item"');
  expect(html).toContain('data-action="advice" data-value="cleanup"');
  expect(html).toContain('class="button " data-action="advice" data-value="cleanup"');
  expect(html).toContain('class="button " data-action="advice" data-value="bundle"');
  expect(html).toContain("対象を確認");
  expect(html).toContain('data-action="advice" data-value="package"');
  expect(html).not.toContain("詳細を見る");
  expect(html).toContain("ゴミ箱へ移動");
  expect(html).toContain("AI に相談");

  s.scan!.items = [dataItem("large")];
  const withoutCleanup = planPage(s, "storage");
  expect(withoutCleanup).toContain('data-action="advice-trash" data-value="package"');
  expect(withoutCleanup).toContain('data-action="advice-trash" data-value="bundle"');
  expect(withoutCleanup).not.toContain('data-action="advice-trash" data-value="cleanup"');
  expect(withoutCleanup).not.toContain('data-action="advice-trash" data-value="plain-inspect"');
  expect(withoutCleanup).toContain('data-action="advice" data-value="package"');
  expect(withoutCleanup).toContain('data-action="advice" data-value="cleanup"');
});
test("any memory card with a terminable process offers direct quit", () => {
  const s = sample();
  s.live!.rows = [{ ...processRow("Heavy", 2 * GiB, 1), terminable: true }];
  s.plans.memory = [
    action("memory", { id: "pressure", signal: "pressure", owner: "Heavy" }),
    action("memory", { id: "leak", signal: "memory-leak", owner: "Heavy" }),
    action("memory", { id: "idle", signal: "idle-memory", owner: "Heavy" }),
    action("memory", { id: "playbook", signal: "playbook", owner: "Heavy" }),
    action("memory", { id: "plain", owner: "Heavy" }),
    action("memory", { id: "other", owner: "Different" }),
  ];
  const html = planPage(s, "memory");
  for (const id of ["pressure", "leak", "idle", "playbook", "plain"]) {
    expect(html).toContain(`data-action="advice-quit" data-value="${id}"`);
  }
  expect(html).not.toContain('data-action="advice-quit" data-value="other"');
  expect(html.match(/data-action="advice-quit"/g)).toHaveLength(5);

  s.live!.rows[0].terminable = false;
  expect(planPage(s, "memory")).not.toContain('data-action="advice-quit"');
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
test("cpu cards show lower-priority and direct quit together when both are safe", () => {
  const s = sample();
  s.live!.rows = [
    { ...processRow("BusyApp", 400 * MiB, 25), adjustable: true, limited: false, terminable: true },
  ];
  s.plans.cpu = [action("cpu", { id: "bg", signal: "background-cpu", owner: "BusyApp" })];
  const html = planPage(s, "cpu");
  expect(html).toContain('class="button " data-action="advice" data-value="bg"');
  expect(html).toContain("プロセスを確認");
  expect(html).toContain('class="button soft orange" data-action="advice-lower" data-value="bg"');
  expect(html).toContain("優先度を下げる");
  expect(html).toContain('class="button soft red" data-action="advice-quit" data-value="bg"');
  expect(html).toContain("通常終了");

  s.live!.rows[0].limited = true;
  const limited = planPage(s, "cpu");
  expect(limited).not.toContain('data-action="advice-lower"');
  expect(limited).toContain('class="button soft red" data-action="advice-quit" data-value="bg"');

  s.live!.rows[0].limited = false;
  s.live!.rows[0].adjustable = false;
  const fixed = planPage(s, "cpu");
  expect(fixed).not.toContain('data-action="advice-lower"');
  expect(fixed).toContain('class="button soft red" data-action="advice-quit" data-value="bg"');
});
test("inspect cards without item ids or kind omit the inspection button", () => {
  const s = sample();
  s.plans.storage = [action("inspect", { id: "no-target", signal: "playbook" })];
  const html = planPage(s, "storage");
  expect(html).not.toContain('data-action="advice"');
  expect(html).toContain('data-action="advice-consult" data-value="no-target"');
  expect(html).toContain('data-action="advice-rule" data-value="no-target"');

  s.plans.storage = [action("inspect", { id: "by-kind", kind: "Python" })];
  expect(planPage(s, "storage")).toContain('data-action="advice" data-value="by-kind"');
});
test("adviceProcessRow selects the highest-CPU or highest-memory eligible process", () => {
  const s = sample();
  s.live!.rows = [
    processRow("App", 2 * GiB, 5),
    { ...processRow("App", GiB, 30), pid: 43 },
    { ...processRow("App", 3 * GiB, 1), pid: 44, adjustable: false },
  ];
  const cpuAdvice = action("cpu", { owner: "App" });
  const memoryAdvice = action("memory", { owner: "App" });
  s.live!.rows.forEach((row) => {
    row.terminable = true;
  });
  expect(adviceProcessRow(cpuAdvice, s, true)?.pid).toBe(43);
  expect(adviceProcessRow(memoryAdvice, s, false)?.pid).toBe(44);
  expect(adviceProcessRow(action("cpu", {}), s, true)).toBeUndefined();
  expect(adviceProcessRow(action("storage", { owner: "App" }), s, true)).toBeUndefined();
});
test("simulators advice lists devices with sizes, status chips, and erase/delete actions", () => {
  const s = sample();
  s.simulators = [
    {
      udid: "11111111-1111-4111-8111-111111111111",
      name: "iPhone 17 Pro",
      runtime: "iOS 26.2",
      state: "Shutdown",
      available: true,
      bytes: GiB,
    },
    {
      udid: "22222222-2222-4222-8222-222222222222",
      name: "Apple Watch <SE>",
      runtime: "watchOS 11.0",
      state: "Booted",
      available: false,
      bytes: 2 * GiB,
    },
  ];
  s.plans.storage = [
    action("inspect", {
      id: "simulators",
      signal: "simulators",
      itemIDs: ["sim-a"],
      title: "シミュレータ 3 GiB を整理・軽量化する",
    }),
  ];
  const html = planPage(s, "storage");
  expect(html).toContain('<div class="sim-list">');
  expect(html).toContain("Apple Watch &lt;SE&gt;");
  expect(html).not.toContain("Apple Watch <SE>");
  expect(html).toContain("watchOS 11.0");
  expect(html).toContain("iPhone 17 Pro");
  expect(html).toContain("iOS 26.2");
  expect(html).toContain("起動中");
  expect(html).toContain("利用不可");
  expect(html).toContain("2 GiB");
  expect(html).toContain("1 GiB");
  expect(html.indexOf("Apple Watch &lt;SE&gt;")).toBeLessThan(html.indexOf("iPhone 17 Pro"));
  expect(html).toContain(
    'data-action="sim-erase" data-value="11111111-1111-4111-8111-111111111111"',
  );
  expect(html).toContain(
    'data-action="sim-delete" data-value="11111111-1111-4111-8111-111111111111"',
  );
  expect(html).toContain(
    'data-action="sim-erase" data-value="22222222-2222-4222-8222-222222222222"',
  );
  expect(html).toContain(
    'data-action="sim-delete" data-value="22222222-2222-4222-8222-222222222222"',
  );
  expect(html.match(/データを削除/g)).toHaveLength(2);
  expect(html.match(/デバイスを削除/g)).toHaveLength(2);

  s.simulators = [];
  expect(planPage(s, "storage")).not.toContain('<div class="sim-list">');
});
test("recommendation prose joins reason and next without stray spaces", () => {
  const s = sample();
  s.plans.storage = [
    action("inspect", { id: "reason-only", reason: "根拠だけ", next: "" }),
    action("inspect", { id: "next-only", reason: "", next: "手順だけ" }),
  ];
  const html = planPage(s, "storage");
  expect(html).toContain("<p>根拠だけ</p>");
  expect(html).toContain("<p>手順だけ</p>");
  expect(html).not.toContain("<p>根拠だけ </p>");
  expect(html).not.toContain("<p> 手順だけ</p>");
});
test("recommendation actions use default, soft, and semantic soft button styles", () => {
  const s = sample();
  s.live!.rows = [
    { ...processRow("Browser", GiB, 2), terminable: true },
    processRow("Worker", 200 * MiB, 21),
  ];
  s.scan!.items = [dataItem("large", "dependencies")];

  const storage = planPage(s, "storage");
  expect(storage).not.toContain('data-action="advice-trash" data-value="storage"');
  expect(storage).toContain('class="button " data-action="advice" data-value="storage"');
  expect(storage).toContain('class="button " data-action="advice" data-value="inspect"');
  expect(storage).toContain('class="button " data-action="advice" data-value="free"');
  expect(storage).toContain('class="button soft" data-action="advice-consult" data-value="storage"');
  expect(storage).toContain(
    'class="button soft green" data-action="advice-rule" data-value="storage"',
  );

  s.plans.storage[1] = action("inspect", { id: "inspect", itemIDs: ["large"], bytes: 10 * GiB });
  const inspect = planPage(s, "storage");
  expect(inspect).toContain('class="button soft red" data-action="advice-trash" data-value="inspect"');
  expect(inspect).toContain('class="button " data-action="advice" data-value="inspect"');

  const memory = planPage(s, "memory");
  expect(memory).toContain('class="button soft red" data-action="advice-quit" data-value="memory"');
  expect(memory).toContain('class="button " data-action="advice" data-value="memory"');
  expect(memory).toContain('class="button soft" data-action="advice-consult" data-value="memory"');
  expect(memory).toContain(
    'class="button soft green" data-action="advice-rule" data-value="memory"',
  );

  const cpu = planPage(s, "cpu");
  expect(cpu).toContain('class="button soft orange" data-action="advice-lower" data-value="cpu"');
  expect(cpu).toContain('class="button " data-action="advice" data-value="cpu"');
  expect(cpu).toContain('class="button soft" data-action="advice-consult" data-value="cpu"');
  expect(cpu).toContain('class="button soft green" data-action="advice-rule" data-value="cpu"');

  s.plans.memory = [];
  s.plans.cpu = [];
  expect(planPage(s, "memory")).toContain(
    'class="button soft green" data-action="new-trigger" data-value="pressure"',
  );
  expect(planPage(s, "cpu")).toContain(
    'class="button soft green" data-action="new-trigger" data-value="cpu"',
  );
});
test("offloadable inspect cards offer external storage offload even before registration", () => {
  const s = sample();
  s.scan!.items = [
    dataItem("cleanup", "cache"),
    dataItem("plain"),
    dataItem("external"),
    dataItem("cloud"),
  ];
  s.plans.storage = [
    action("storage", { id: "cleanup-card", itemIDs: ["cleanup"], bytes: GiB }),
    action("inspect", { id: "offload", signal: "offload", itemIDs: ["external"], bytes: GiB }),
    action("inspect", { id: "cloud", signal: "cloud-offload", itemIDs: ["cloud"], bytes: GiB }),
    action("inspect", { id: "non-cleanup", signal: "orphan", itemIDs: ["plain"], bytes: GiB }),
    action("inspect", {
      id: "cleanup-inspect",
      signal: "package-store",
      itemIDs: ["cleanup"],
      bytes: GiB,
    }),
    action("inspect", { id: "missing", signal: "playbook", itemIDs: ["absent"] }),
  ];
  expect(s.settings.externalStorages).toBeUndefined();
  const html = planPage(s, "storage");
  for (const id of ["offload", "cloud", "non-cleanup"]) {
    expect(html).toContain(`class="button soft violet" data-action="advice-offload" data-value="${id}"`);
    expect(html).toContain("外部ストレージに退避");
  }
  expect(html).not.toContain('data-action="advice-offload" data-value="cleanup-card"');
  expect(html).not.toContain('data-action="advice-offload" data-value="cleanup-inspect"');
  expect(html).not.toContain('data-action="advice-offload" data-value="missing"');

  expect(
    offloadableItems(action("inspect", { signal: "package-store", itemIDs: ["cleanup"] }), s),
  ).toEqual([]);
  expect(
    offloadableItems(action("inspect", { signal: "offload", itemIDs: ["cleanup"] }), s).map(
      (i) => i.id,
    ),
  ).toEqual(["cleanup"]);
  expect(offloadableItems(action("storage", { itemIDs: ["plain"] }), s)).toEqual([]);
  expect(
    offloadableItems(action("inspect", { signal: "orphan", itemIDs: ["plain"] }), s).map(
      (i) => i.id,
    ),
  ).toEqual(["plain"]);
});
test("external storage sheet renders guidance, detected candidates, and registered storages", () => {
  const s = sample();
  s.home = "/Users/me";
  s.settings.externalStorages = [
    { id: "st-ssd", name: "作業用 SSD", kind: "ssd", path: "/Volumes/Work" },
  ];
  s.detectedStorages = [
    { name: "外付け SSD", kind: "ssd", path: "/Volumes/External", free: 500 * GiB, total: 1000 * GiB },
    { name: "登録済み", kind: "ssd", path: "/Volumes/Work" },
    {
      name: "iCloud Drive",
      kind: "cloud",
      path: "/Users/me/Library/Mobile Documents",
      provider: "iCloud",
      supportsEvict: true,
    },
    {
      name: "Dropbox",
      kind: "cloud",
      path: "/Users/me/Dropbox",
      provider: "Dropbox",
      supportsEvict: false,
    },
  ];

  const ssd = externalStorageSheet(s, "ssd", 3);
  expect(ssd.title).toBe("外部ストレージ設定");
  expect(ssd.body).toContain(
    "選択した 3 件を退避するには、先に外部ストレージ（SSD またはクラウド）を登録してください。",
  );
  expect(ssd.body).toContain("外付け SSD のおすすめ構成");
  expect(ssd.body).toContain("APFS フォーマット・USB4 / Thunderbolt 接続の SSD を推奨");
  expect(ssd.body).toContain("作業用 SSD");
  expect(ssd.body).toContain("/Volumes/Work");
  expect(ssd.body).toContain("外付け SSD");
  expect(ssd.body).toContain('data-action="remove-external-storage" data-value="st-ssd"');
  expect(ssd.body).toContain(
    'data-action="register-detected-storage" data-value="/Volumes/External" data-kind="ssd" data-name="外付け SSD"',
  );
  expect(ssd.body).toContain("空き 500 GiB");
  expect(ssd.body).not.toContain('data-value="/Volumes/Work" data-kind');
  expect(ssd.body).not.toContain("iCloud Drive");
  expect(ssd.body).not.toContain("クラウドストレージのおすすめ構成");
  expect(ssd.foot).toContain('data-action="close"');
  expect(ssd.foot).toContain("閉じる");
  expect(ssd.foot).toContain(
    'class="button primary" data-action="pick-external-storage" data-value="ssd"',
  );
  expect(ssd.foot).toContain("SSD のフォルダを選んで登録");

  const cloud = externalStorageSheet(s, "cloud");
  expect(cloud.body).toContain("クラウドストレージのおすすめ構成");
  expect(cloud.body).toContain(
    "写真・書類・過去アーカイブなど、複数端末から参照したいデータに最適",
  );
  expect(cloud.body).toContain(
    "iCloud Drive・Google Drive・Dropbox・OneDrive の FileProvider（ストリーミング / オンラインのみ）同期フォルダを推奨",
  );
  expect(cloud.body).toContain(
    "移動後、アップロード完了とローカル複製の解放（ダウンロードを削除）で内蔵 SSD の空きが増えます",
  );
  expect(cloud.body).toContain("iCloud Drive");
  expect(cloud.body).toContain("クラウド");
  expect(cloud.body).toContain('<span class="chip green">オンライン解放対応</span>');
  expect(cloud.body).toContain('<span class="chip ">同期フォルダ</span>');
  expect(cloud.body).toContain(
    'data-action="register-detected-storage" data-value="/Users/me/Library/Mobile Documents" data-kind="cloud" data-name="iCloud Drive"',
  );
  expect(cloud.body).toContain("登録済みの外部ストレージ");
  expect(cloud.body).not.toContain("外付け SSD のおすすめ構成");
  expect(cloud.body).not.toContain('data-value="/Volumes/External" data-kind');
  expect(cloud.body).not.toContain("選択した 3 件");
  expect(cloud.body).not.toContain("この Mac でクラウド同期フォルダが未検出です");
  expect(cloud.foot).toContain(
    'class="button primary" data-action="pick-external-storage" data-value="cloud"',
  );
  expect(cloud.foot).toContain("クラウドフォルダを選んで登録");

  s.detectedStorages = [];
  const unconfigured = externalStorageSheet(s, "cloud");
  expect(unconfigured.body).toContain("この Mac でクラウド同期フォルダが未検出です");
  expect(unconfigured.body).toContain(
    "iCloud Drive を有効にするか、Google Drive / Dropbox / OneDrive の同期フォルダを作成して下から選択してください。",
  );
  expect(unconfigured.body).not.toContain("検出されたクラウド");
});
test("offload sheet shows a single destination summary and multiple storage choices", () => {
  const s = sample();
  s.home = "/Users/me";
  const ssd = { id: "ssd-id", name: "作業用 SSD", kind: "ssd" as const, path: "/Volumes/Work" };
  const cloud = {
    id: "cloud-id",
    name: "iCloud Drive",
    kind: "cloud" as const,
    path: "/Users/me/iCloud",
  };
  const items = [dataItem("one", "cache"), dataItem("two")];
  const all = new Set(items.map((i) => i.id));

  s.settings.externalStorages = [ssd];
  const single = offloadSheet(items, s, all, ssd.id);
  expect(single.title).toBe("外部ストレージに退避");
  expect(single.style).toBe("wide");
  expect(single.body).toContain("退避先: 作業用 SSD");
  expect(single.body).toContain("外付け SSD");
  expect(single.body).toContain("/Volumes/Work");
  expect(single.body).toContain('data-action="external-storage-sheet"');
  expect(single.body).not.toContain('data-action="select-offload-storage"');
  expect(single.body).toContain('data-check="one" checked');
  expect(single.body).toContain('data-check="two" checked');
  expect(single.body).toContain("2 / 2 件");
  expect(single.body).toContain("2 GiB");
  expect(single.body).toContain("Baleen Offload");
  expect(single.body).toContain(
    "外付け SSD の「Baleen Offload」フォルダへ移動します。移動後は元の場所から削除され、すぐに内蔵 SSD の空き容量が増えます。",
  );
  expect(single.body).not.toContain("ローカル複製の解放");
  expect(single.foot).toContain('data-action="run-offload"');
  expect(single.foot).toContain("作業用 SSD に退避");

  const partial = offloadSheet(items, s, new Set(["one"]), ssd.id);
  expect(partial.body).toContain("1 / 2 件");
  expect(partial.foot).toContain('data-action="run-offload"');
  const none = offloadSheet(items, s, new Set(), ssd.id);
  expect(none.foot).not.toContain('data-action="run-offload"');

  s.settings.externalStorages = [ssd, cloud];
  const multiple = offloadSheet(items, s, all, cloud.id);
  expect(multiple.body).toContain('data-action="select-offload-storage" data-value="ssd-id"');
  expect(multiple.body).toContain('data-action="select-offload-storage" data-value="cloud-id"');
  expect(multiple.body).toContain('aria-pressed="true"');
  expect(multiple.body).toContain('aria-pressed="false"');
  expect(multiple.body).toContain("クラウド");
  expect(multiple.body).toContain("~/iCloud");
  expect(multiple.body).toContain(
    "クラウド同期フォルダの「Baleen Offload」へ移動し、対応サービスではローカル複製の解放を試みます。アップロード完了後にローカル複製が解放されると内蔵 SSD の空き容量が増えます。",
  );
  expect(multiple.body).not.toContain("すぐに内蔵 SSD の空き容量が増えます");
  expect(multiple.body).toContain('data-action="external-storage-sheet"');
  expect(multiple.body).not.toContain("退避先: 作業用 SSD");
  expect(multiple.foot).toContain("iCloud Drive に退避");
});
test("external storage symlink preference renders in the modal, settings page, and offload sheet", () => {
  const s = sample();
  s.home = "/Users/me";
  const linked = {
    id: "link-id",
    name: "リンク SSD",
    kind: "ssd" as const,
    path: "/Volumes/Link",
    symlink: true,
  };
  const plain = {
    id: "plain-id",
    name: "通常 SSD",
    kind: "ssd" as const,
    path: "/Volumes/Plain",
    symlink: false,
  };
  const cloud = {
    id: "cloud-id",
    name: "iCloud Drive",
    kind: "cloud" as const,
    path: "/Users/me/iCloud",
    symlink: true,
  };
  s.settings.externalStorages = [linked, plain];

  const modal = externalStorageSheet(s, "ssd");
  expect(modal.body).toContain(
    'data-action="toggle-external-storage-symlink" data-value="link-id" checked>元の場所にシンボリックリンクを残す',
  );
  expect(modal.body).toContain(
    'data-action="toggle-external-storage-symlink" data-value="plain-id" >元の場所にシンボリックリンクを残す',
  );

  const settings = page("settings", s);
  expect(settings).toContain(
    'data-action="toggle-external-storage-symlink" data-value="link-id" checked>元の場所にシンボリックリンクを残す',
  );
  expect(settings).toContain(
    'data-action="toggle-external-storage-symlink" data-value="plain-id" >元の場所にシンボリックリンクを残す',
  );
  expect(settings).toContain('data-action="remove-external-storage" data-value="link-id"');

  const items = [dataItem("one", "cache")];
  const all = new Set(items.map((i) => i.id));

  s.settings.externalStorages = [linked];
  const linkedSingle = offloadSheet(items, s, all, linked.id);
  expect(linkedSingle.body).toContain('<span class="chip blue">リンク維持</span>');
  expect(linkedSingle.body).toContain(
    "外付け SSD の「Baleen Offload」フォルダへ移動し、元の場所にシンボリックリンクを残します（SSD 接続中は元のパスのまま参照できます）。",
  );
  expect(linkedSingle.body).not.toContain("移動後は元の場所から削除され");

  s.settings.externalStorages = [plain];
  const plainSingle = offloadSheet(items, s, all, plain.id);
  expect(plainSingle.body).not.toContain("リンク維持");
  expect(plainSingle.body).toContain(
    "外付け SSD の「Baleen Offload」フォルダへ移動します。移動後は元の場所から削除され、すぐに内蔵 SSD の空き容量が増えます。",
  );

  s.settings.externalStorages = [plain, cloud];
  const mixed = offloadSheet(items, s, all, cloud.id);
  expect(mixed.body.match(/リンク維持/g)?.length).toBe(1);
  expect(mixed.body).toContain(
    "クラウド同期フォルダの「Baleen Offload」へ移動し、元の場所にシンボリックリンクを残します。アップロード完了後にローカル複製が解放されると内蔵 SSD の空き容量が増えます。",
  );
  expect(mixed.body).not.toContain("対応サービスではローカル複製の解放を試みます");

  const cloudChoice = mixed.body.split('data-value="cloud-id"')[1] ?? "";
  expect(cloudChoice).toContain("リンク維持");
  const ssdChoice = mixed.body.split('data-value="plain-id"')[1] ?? "";
  expect(ssdChoice.split("</button>")[0]).not.toContain("リンク維持");
});
