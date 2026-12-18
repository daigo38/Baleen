import { afterAll, afterEach, expect, test } from "bun:test";
import en from "./locales/en";
import zh from "./locales/zh";
import ja from "./locales/ja";
import {
  getLocale,
  labelCategory,
  labelConfidence,
  labelDimensionValue,
  labelKind,
  labelOwner,
  labelPressure,
  setLocale,
  t,
} from "./i18n";
import { count, fmtDate, now, relative } from "./model";
import { describeRule, page } from "./pages";
import { planPage } from "./plan";
import { buildConsultPrompt, consultSearchUrl } from "./details";
import type { Rule, Snapshot } from "./schema";

afterEach(() => setLocale("ja"));
afterAll(() => setLocale("ja"));

function snapshot(): Snapshot {
  return {
    home: "/Users/me",
    storePath: "/Users/me/Library/Application Support/Strata",
    guardAvailable: false,
    chip: "Apple M3",
    computer: "Mac",
    appVersion: "1.0.0",
    update: { status: "idle" },
    settings: {
      age: 30,
      ignore: [],
      folders: [],
      guardHistory: false,
      interval: 60,
      notify: true,
      menu: false,
      autoUpdate: true,
      language: "auto",
    },
    usage: { last: {}, counts: {} },
    icons: {},
    samples: [],
    guardPoints: [],
    rules: [],
    events: [],
    limits: [],
    scan: {
      at: 100,
      elapsed: 1000,
      items: [],
      volumes: [],
      files: 0,
      skipped: 0,
      links: 0,
      roots: [],
      unavailable: [],
    },
    plans: { storage: [], memory: [], cpu: [] },
    live: {
      at: 100,
      pressure: "normal",
      physical: 16 * 2 ** 30,
      used: 8 * 2 ** 30,
      wired: 2 ** 30,
      compressed: 2 ** 30,
      swap: 0,
      swapOut: 0,
      free: 100 * 2 ** 30,
      total: 500 * 2 ** 30,
      cpu: 12,
      cores: [10, 14],
      rows: [],
      skipped: 0,
    },
    evidence: { normal: 3, warning: 0, critical: 0, groups: [], source: "Memory Guard" },
  };
}

const baseRule: Rule = {
  id: "rule-1",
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

test("all locales have identical keys and no empty strings", () => {
  const enKeys = Object.keys(en).sort();
  const zhKeys = Object.keys(zh).sort();
  const jaKeys = Object.keys(ja).sort();
  expect(zhKeys).toEqual(enKeys);
  expect(jaKeys).toEqual(enKeys);
  for (const [locale, dictionary] of [
    ["en", en],
    ["zh", zh],
    ["ja", ja],
  ] as const) {
    for (const [key, value] of Object.entries(dictionary)) {
      expect(typeof value, `${locale}.${key}`).toBe("string");
      expect(value.trim().length, `${locale}.${key}`).toBeGreaterThan(0);
    }
  }
});

test("interpolation and locale state switch the active language", () => {
  expect(getLocale()).toBe("ja");
  expect(t("plan.suggestionsCount", { n: 3 })).toBe("提案 3 件");
  setLocale("en");
  expect(getLocale()).toBe("en");
  expect(t("plan.suggestionsCount", { n: 3 })).toBe("3 suggestions");
  setLocale("zh");
  expect(t("plan.suggestionsCount", { n: 3 })).toBe("提案 3 个");
});

test("canonical labels map to localized display labels without losing raw keys", () => {
  const cases: [string, string, string, string][] = [
    ["アプリ本体", "Application", "应用本体", "アプリ本体"],
    ["PNG 形式", "PNG format", "PNG 格式", "PNG 形式"],
  ];
  for (const [raw, english, chinese, japanese] of cases) {
    setLocale("en");
    expect(labelKind(raw)).toBe(english);
    setLocale("zh");
    expect(labelKind(raw)).toBe(chinese);
    setLocale("ja");
    expect(labelKind(raw)).toBe(japanese);
  }

  setLocale("en");
  expect(labelConfidence("高")).toBe("High");
  expect(labelCategory("開発")).toBe("Development");
  expect(labelDimensionValue("プロジェクト外")).toBe("Outside Projects");
  expect(labelDimensionValue("記録なし")).toBe("No Record");
  expect(labelDimensionValue("15日以上")).toBe("15+ days");
  expect(labelDimensionValue("12日")).toBe("12 days");
  expect(labelOwner("pnpm ストア")).toBe("pnpm Store");
  expect(labelPressure("warning")).toBe("Warning");

  setLocale("zh");
  expect(labelConfidence("中")).toBe("中");
  expect(labelCategory("開発")).toBe("开发");
  expect(labelDimensionValue("ワークスペース外")).toBe("工作区外");
  expect(labelDimensionValue("記録なし")).toBe("无记录");
  expect(labelOwner("pnpm ストア")).toBe("pnpm 存储");
  expect(labelPressure("critical")).toBe("危险");

  setLocale("ja");
  expect(labelDimensionValue("プロジェクト外")).toBe("プロジェクト外");
  expect(labelOwner("ターミナル")).toBe("ターミナル");
});

test("rules, settings, and plans render in English and Chinese", () => {
  setLocale("en");
  expect(describeRule(baseRule)).toBe("Daily at 03:00 → Move Cache to Trash");
  const settingsEn = page("settings", snapshot());
  expect(settingsEn).toContain("Language");
  expect(settingsEn).toContain("System default");
  expect(settingsEn).toContain('data-language');
  expect(settingsEn).toContain("Scan Scope");
  const plansEn = planPage(snapshot(), "storage");
  expect(plansEn).toContain("Storage Optimization");
  expect(plansEn).toContain("No cleanup targets");

  setLocale("zh");
  expect(describeRule(baseRule)).toBe("每天 03:00 → 将 缓存 移到废纸篓");
  const settingsZh = page("settings", snapshot());
  expect(settingsZh).toContain("语言");
  expect(settingsZh).toContain("跟随系统");
  expect(settingsZh).toContain("扫描范围");
  const plansZh = planPage(snapshot(), "storage");
  expect(plansZh).toContain("存储优化");
  expect(plansZh).toContain("无可削减对象");
});

test("consult prompt and web search query follow the active language", () => {
  const s = snapshot();
  const advice = {
    id: "a",
    type: "memory" as const,
    title: "Memory check",
    reason: "Reason",
    next: "Next",
    owner: "Mystery App",
    itemIDs: [],
  };

  setLocale("en");
  const promptEn = buildConsultPrompt(advice, s);
  expect(promptEn).toContain("Research how to reduce app load and storage use");
  expect(promptEn).toContain("- App: Mystery App");
  expect(promptEn).toContain("- Category: Memory");
  expect(promptEn).toContain("CLI commands");
  expect(consultSearchUrl(advice)).toContain("reduce%20usage");

  setLocale("zh");
  const promptZh = buildConsultPrompt(advice, s);
  expect(promptZh).toContain("请研究如何在这台 Mac 上减少应用负载和存储占用");
  expect(promptZh).toContain("- 应用：Mystery App");
  expect(promptZh).toContain("- 分类：内存");
  expect(promptZh).toContain("CLI 命令");
  expect(consultSearchUrl(advice)).toContain("%E8%BD%BB%E9%87%8F%E5%8C%96");
});

test("date, relative time, and number formatting use the active locale", () => {
  const at = now() - 120;
  setLocale("en");
  expect(fmtDate(undefined)).toBe("No Record");
  expect(relative(at)).toBe("2 min ago");
  expect(count(1234567)).toBe("1,234,567");

  setLocale("zh");
  expect(fmtDate(undefined)).toBe("无记录");
  expect(relative(at)).toBe("2 分钟前");
  expect(count(1234567)).toBe("1,234,567");

  setLocale("ja");
  expect(fmtDate(undefined)).toBe("記録なし");
  expect(relative(at)).toBe("2分前");
  expect(count(1234567)).toBe("1,234,567");
});
