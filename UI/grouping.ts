import { dimension, entityNames, grid, group, total, type Datum, type Segment, type Side } from "./model";
import type { DataItem, FilterKey, ProcessRow, ViewState } from "./schema";
import { labelCategory, t } from "./i18n";

type Entry = DataItem | ProcessRow;
type Profile = { family: string; category?: string };
const families = new Map<string, string>();
for (const [parent, children] of Object.entries({
  パッケージ管理: ["pnpm", "npm", "Yarn", "Bun", "node_modules", "パッケージ", "依存パッケージ", "共有ストア"],
  開発環境: [
    "プロジェクト",
    "ソース・設定",
    "ソースコード",
    "ビルド",
    "ビルド成果物",
    "Git",
    "Python",
    "開発ツール",
    "仮想環境",
  ],
  アプリと実行環境: ["アプリ本体", "アプリ内リソース", "実行ファイル", "ライブラリ", "仮想マシン", "シミュレータ"],
  "データ・設定": [
    "アプリデータ",
    "設定ファイル",
    "構造化データ",
    "データベース",
    "バイナリデータ",
    "ファイル管理情報",
    "AIモデル",
  ],
  "書類・素材": ["書類", "メディア", "フォント"],
  "アーカイブ・保管": ["アーカイブ", "バックアップ"],
  "キャッシュ・ログ": ["キャッシュ", "ログ"],
}))
  for (const key of children) families.set(key, parent);

export function familyOf(axis: FilterKey, key: string) {
  if (axis === "kind" || axis === "purpose") return key.endsWith(" 形式") ? "拡張子別" : families.get(key);
  if (axis === "manager") {
    if (["pnpm", "npm", "Yarn", "Bun"].includes(key)) return "JavaScript 系";
    if (["pip", "uv", "Poetry", "Pipenv"].includes(key)) return "Python 系";
    if (["SwiftPM", "CocoaPods", "Carthage"].includes(key)) return "Apple 開発";
    if (["Maven", "Gradle"].includes(key)) return "JVM 系";
  }
  if (axis === "role") {
    if (["Node.js", "Python", "bun", "deno", "Java", "Ruby", "Swift"].includes(key)) return "言語処理系";
    if (["レンダラー", "GPU", "ブラウザ"].includes(key)) return "描画・ブラウザ";
    if (["仮想端末", "仮想マシン"].includes(key)) return "仮想環境";
  }
  return undefined;
}

export function memberLabels(entries: Entry[], axis: FilterKey) {
  const labels = new Map<string, string>();
  for (const row of entries) {
    const key = dimension(row, axis);
    if (labels.has(key)) continue;
    const c = row.classification;
    const label =
      c && (axis === "owner" || (axis === "project" && c.entity === "project"))
        ? [labelCategory(entityNames[c.entity]), c.category ? labelCategory(c.category) : ""]
            .filter(Boolean)
            .join("・")
        : familyOf(axis, key);
    if (label) labels.set(key, axis === "owner" || axis === "project" ? label : labelCategory(label));
  }
  return labels;
}

function profile(row: Entry, axis: FilterKey): Profile {
  const c = row.classification;
  if (axis === "workspace") return { family: "ワークスペース", category: c?.category };
  if (axis === "folder") {
    const dir = "folder" in row ? row.folder : "";
    const parent = dir.slice(0, dir.lastIndexOf("/"));
    return { family: "フォルダ", category: parent || undefined };
  }
  const family = c ? entityNames[c.entity] : "role" in row ? "プロセス" : "フォルダ";
  // Group only by facts common to the entire owner. One project can use several package managers.
  let category = c?.category;
  if (!category && "role" in row && (!c || c.entity === "process" || c.entity === "tool")) category = row.role;
  if (!category && "kind" in row && (c?.entity === "tool" || c?.entity === "folder"))
    category = families.get(row.kind);
  return { family, category };
}

function profiles(entries: Entry[], axis: FilterKey) {
  const map = new Map<string, Profile>();
  for (const row of entries) {
    const key = dimension(row, axis),
      next = profile(row, axis);
    const existing = map.get(key);
    if (!existing) map.set(key, next);
    else if (existing.family !== next.family) {
      existing.family = "複数の所属";
      existing.category = undefined;
    } else if (existing.category !== next.category) existing.category = undefined;
  }
  return map;
}

function composite(members: Segment[], label: string, family = label): Segment {
  if (members.length === 1) return members[0];
  return {
    key: "\0" + family + ":" + members[0].key,
    label,
    family,
    members: members.map((m) => m.key),
    value: total(members, (m) => m.value),
    count: total(members, (m) => m.count),
  };
}

function pushGroup<K, T>(map: Map<K, T[]>, key: K, item: T) {
  const group = map.get(key);
  if (group) group.push(item);
  else map.set(key, [item]);
}

const sorted = (a: Segment, b: Segment) => b.value - a.value || a.label.localeCompare(b.label);

function ownerGroups(leaves: Segment[], entries: Entry[], axis: FilterKey, sum: number, focus: boolean) {
  const source = profiles(entries, axis);
  const parents = new Map<string, Segment[]>();
  const out: Segment[] = [];
  for (const leaf of leaves) {
    const meta = source.get(leaf.key);
    if (!meta || leaf.key === "プロジェクト外" || leaf.key === "ワークスペース外") out.push(leaf);
    else pushGroup(parents, meta.family, leaf);
  }
  for (const [family, children] of parents) {
    const categories = new Map<string, Segment[]>(),
      ungrouped: Segment[] = [];
    for (const child of children) {
      const category = source.get(child.key)?.category;
      if (category) pushGroup(categories, category, child);
      else ungrouped.push(child);
    }
    for (const [category, subset] of categories) {
      // Keep the overview readable. Focusing a family exposes smaller subcategories too.
      if (subset.length < 2 || (!focus && total(subset, (g) => g.value) < sum * 0.025)) {
        ungrouped.push(...subset);
        continue;
      }
      const label =
        axis === "folder"
          ? t("group.inside", { name: category.split("/").pop() || "/" })
          : labelCategory(category);
      out.push(composite(subset, label, family));
    }
    if (ungrouped.length) out.push(composite(ungrouped.sort(sorted), labelCategory(family), family));
  }
  return out;
}

function groupedAxis(points: Datum[], entries: Entry[], v: ViewState, side: Side): Segment[] {
  const leaves = group(points, side),
    axis = v[side];
  const byOwner = ["owner", "project", "folder", "workspace"].includes(axis);
  if (leaves.length <= 12 || (!byOwner && !["kind", "purpose", "manager", "role"].includes(axis))) return leaves;
  const focus = v.filters.some((f) => f.key === axis && f.members);
  // An isolated family can be shown without folding the very same siblings again.
  if (focus && leaves.length <= 32) return leaves;
  const head = leaves.slice(0, 7),
    tail = leaves.slice(head.length);
  const groups: Segment[] = [];
  if (byOwner) {
    groups.push(
      ...ownerGroups(
        tail,
        entries,
        axis,
        total(leaves, (g) => g.value),
        focus,
      ),
    );
  } else {
    const related = new Map<string, Segment[]>();
    for (const leaf of tail) {
      const family = familyOf(axis, leaf.key);
      if (family) pushGroup(related, family, leaf);
      else groups.push(leaf);
    }
    for (const [family, nodes] of related) groups.push(composite(nodes, labelCategory(family), family));
  }
  return [...head, ...groups.sort(sorted)];
}

export function groupedGrid(points: Datum[], entries: Entry[], v: ViewState) {
  return grid(points, groupedAxis(points, entries, v, "left"), groupedAxis(points, entries, v, "right"));
}
