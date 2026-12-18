import {
  Activity,
  AppWindow,
  ArrowDown,
  ArrowDownUp,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ArrowUpRight,
  BadgeCheck,
  Bell,
  BellRing,
  BookOpen,
  Box,
  Boxes,
  ChartSpline,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  CircleHelp,
  CirclePause,
  CirclePlus,
  CircleX,
  Clipboard,
  Clock,
  Clock3,
  Cloud,
  CodeXml,
  Command,
  Copy,
  Cpu,
  Database,
  Download,
  ExternalLink,
  File,
  Files,
  FileText,
  FileVideo,
  Filter,
  Folder,
  FolderClosed,
  FolderGit2,
  FolderOpen,
  FolderOutput,
  FolderPlus,
  Gauge,
  GitBranch,
  Grid2x2,
  HardDrive,
  History,
  Image,
  Inbox,
  Info,
  Laptop,
  Layers,
  LayoutGrid,
  List,
  ListFilter,
  LoaderCircle,
  LockKeyhole,
  MemoryStick,
  Menu,
  Minus,
  Monitor,
  MousePointer2,
  Network,
  Package,
  PanelLeft,
  Pause,
  Pin,
  PinOff,
  Play,
  Plus,
  Power,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Settings,
  Settings2,
  Shield,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Sparkles,
  SquareTerminal,
  Trash2,
  TriangleAlert,
  Undo2,
  WandSparkles,
  X,
  Zap,
  Hammer,
  Braces,
  Archive,
  ReceiptText,
  Timer,
  Eye,
  Hourglass,
  ChartColumn,
  Server,
  Apple,
  FileArchive,
  Clapperboard,
} from "lucide";
import type { Metric, Pressure } from "./schema";
import { t } from "./i18n";

const collection = {
  Activity,
  AppWindow,
  ArrowDown,
  ArrowDownUp,
  ArrowLeft,
  ArrowRight,
  ArrowUp,
  ArrowUpRight,
  BadgeCheck,
  Bell,
  BellRing,
  BookOpen,
  Box,
  Boxes,
  ChartSpline,
  Check,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  CircleCheck,
  CircleHelp,
  CirclePause,
  CirclePlus,
  CircleX,
  Clipboard,
  Clock,
  Clock3,
  Cloud,
  CodeXml,
  Command,
  Copy,
  Cpu,
  Database,
  Download,
  ExternalLink,
  File,
  Files,
  FileText,
  FileVideo,
  Filter,
  Folder,
  FolderClosed,
  FolderGit2,
  FolderOpen,
  FolderOutput,
  FolderPlus,
  Gauge,
  GitBranch,
  Grid2x2,
  HardDrive,
  History,
  Image,
  Inbox,
  Info,
  Laptop,
  Layers,
  LayoutGrid,
  List,
  ListFilter,
  LoaderCircle,
  LockKeyhole,
  MemoryStick,
  Menu,
  Minus,
  Monitor,
  MousePointer2,
  Network,
  Package,
  PanelLeft,
  Pause,
  Pin,
  PinOff,
  Play,
  Plus,
  Power,
  RefreshCw,
  RotateCcw,
  Save,
  Search,
  Settings,
  Settings2,
  Shield,
  ShieldCheck,
  SlidersHorizontal,
  Smartphone,
  Sparkles,
  SquareTerminal,
  Trash2,
  TriangleAlert,
  Undo2,
  WandSparkles,
  X,
  Zap,
  Hammer,
  Braces,
  Archive,
  ReceiptText,
  Timer,
  Eye,
  Hourglass,
  ChartColumn,
  Server,
  Apple,
  FileArchive,
  Clapperboard,
};
export type Icon = keyof typeof collection | "Flow";
export const metricLabel: Record<Metric, string> = {
  get storage() {
    return t("metric.storage");
  },
  get memory() {
    return t("metric.memory");
  },
  get cpu() {
    return t("metric.cpu");
  },
};
export const metricIcon: Record<Metric, Icon> = { storage: "HardDrive", memory: "MemoryStick", cpu: "Cpu" };
export const pressureLabel: Record<Pressure, string> = {
  get normal() {
    return t("pressure.normal");
  },
  get warning() {
    return t("pressure.warning");
  },
  get critical() {
    return t("pressure.critical");
  },
  get unknown() {
    return t("pressure.unknown");
  },
};
const cache = new Map<string, string>();
export function icon(name: Icon, size = 16, weight = 1.75) {
  const key = name + size + "-" + weight;
  if (cache.has(key)) return cache.get(key)!;
  const paths =
    name === "Flow"
      ? '<path d="M3 4h4c6 0 4 14 10 14h4M3 18h3c6 0 6-12 11-12h4M3 11h2m14 1h2" stroke-width="2.2"/>'
      : collection[name]
          .map(
            ([tag, attrs]) =>
              `<${tag} ${Object.entries(attrs)
                .map(([k, v]) => `${k}="${v}"`)
                .join(" ")}/>`,
          )
          .join("");
  const value = `<svg aria-hidden="true" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${weight}" stroke-linecap="round" stroke-linejoin="round">${paths}</svg>`;
  cache.set(key, value);
  return value;
}
export const esc = (v: unknown) =>
  String(v ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");
export const attrs = (key: string, value?: string | number) =>
  `data-action="${key}"${value == null ? "" : ` data-value="${esc(value)}"`}`;
export const button = (key: string, title: string, glyph?: Icon, value?: string | number, style = "", sz = 15) =>
  `<button class="button ${style}" ${attrs(key, value)}>${glyph ? icon(glyph, sz) : ""}${esc(title)}</button>`;
export const glyphButton = (
  key: string,
  title: string,
  glyph: Icon,
  value?: string | number,
  style = "",
  sz = 17,
) =>
  `<button class="glyph ${style}" aria-label="${esc(title)}" data-tip="${esc(title)}" ${attrs(key, value)}>${icon(glyph, sz)}</button>`;
export const chip = (value: string, tone = "") => `<span class="chip ${tone}">${esc(value)}</span>`;
export const empty = (symbol: Icon, title: string, detail = "", action = "") =>
  `<div class="empty"><span>${icon(symbol, 27)}</span><b>${esc(title)}</b>${detail ? `<p>${esc(detail)}</p>` : ""}${action}</div>`;
export const logo = `<svg class="logo" viewBox="0 0 40 40" width="36" height="36" aria-hidden="true"><defs>
  <linearGradient id="brand" x1=".2" y1="0" x2=".9" y2="1"><stop stop-color="#7799ff"/><stop offset=".49" stop-color="#546bfa"/><stop offset="1" stop-color="#3936d6"/></linearGradient>
  <linearGradient id="brand2" x2="1" y2="1"><stop stop-color="#9ae8ff"/><stop offset=".7" stop-color="#4288ff"/><stop offset="1" stop-color="#3751e7"/></linearGradient></defs>
  <path d="M18 19 3 27Q1 28.2 3 30L18 38Q20 39 22 38L37 30Q39 28.2 37 27L22 19Q20 18 18 19" fill="#3339b8"/>
  <path d="M18 10.5 3 18.5Q1 20 3 21.5L18 29.5Q20 30.7 22 29.5L37 21.5Q39 20 37 18.5L22 10.5Q20 9.5 18 10.5" fill="url(#brand)" stroke="var(--rail)" stroke-width="1.6"/>
  <path d="M18 2 3 10Q1 11.5 3 13L18 21Q20 22.2 22 21L37 13Q39 11.5 37 10L22 2Q20 .8 18 2" fill="url(#brand2)" stroke="var(--rail)" stroke-width="1.6"/></svg>`;
export const pnpm = `<svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path fill="#eea221" d="M1 1h6.6v6.6H1zm7.7 0h6.6v6.6H8.7zm7.7 0H23v6.6h-6.6zM16.4 8.7H23v6.6h-6.6z"/><path fill="#505466" d="M8.7 8.7h6.6v6.6H8.7zM1 16.4h6.6V23H1zm7.7 0h6.6V23H8.7zm7.7 0H23V23h-6.6z"/></svg>`;

const category: Record<string, [string, Icon]> = {
  ソースコード: ["#2aa4af", "CodeXml"],
  設定ファイル: ["#6682c8", "Settings2"],
  データベース: ["#7768d3", "Database"],
  構造化データ: ["#3a9cad", "Braces"],
  バイナリデータ: ["#697dc2", "File"],
  実行ファイル: ["#6498de", "SquareTerminal"],
  ライブラリ: ["#a273cc", "Layers"],
  バックアップ: ["#825fcf", "History"],
  フォント: ["#c0739a", "FileText"],
  フォルダ: ["#469cd8", "Folder"],
  ワークスペース: ["#4293bc", "FolderOpen"],
  プロセス: ["#6195d1", "Activity"],
  ツール: ["#9171d8", "SquareTerminal"],
  パッケージ管理: ["#dd9740", "Boxes"],
  開発環境: ["#6190d2", "CodeXml"],
  アプリと実行環境: ["#5585e7", "AppWindow"],
  "データ・設定": ["#a578cc", "Database"],
  "書類・素材": ["#cc6592", "Files"],
  "アーカイブ・保管": ["#9784d8", "Archive"],
  "キャッシュ・ログ": ["#41a58f", "Layers"],
  拡張子別: ["#637cc1", "Files"],
  その他のファイル: ["#8794af", "CircleHelp"],
  用途未判定: ["#8794af", "CircleHelp"],
  ファイル管理情報: ["#7491be", "Files"],
  アプリ内リソース: ["#637de0", "AppWindow"],
  アプリ本体: ["#536efa", "AppWindow"],
  ビルド: ["#9565ea", "Hammer"],
  プロジェクト: ["#2db9c3", "CodeXml"],
  アプリデータ: ["#f39f41", "Database"],
  シミュレータ: ["#ec749f", "Smartphone"],
  ログ: ["#53ad88", "FileText"],
  キャッシュ: ["#4b98ed", "Layers"],
  開発ツール: ["#6576d5", "SquareTerminal"],
  パッケージ: ["#cf8638", "Package"],
  依存パッケージ: ["#ea9f3e", "Boxes"],
  共有ストア: ["#8673e3", "Database"],
  ビルド成果物: ["#9565ea", "Hammer"],
  "ソース・設定": ["#269eb2", "CodeXml"],
  "対象外・不明": ["#97a3b6", "Box"],
  高: ["#209877", "CircleCheck"],
  中: ["#ed9b3a", "Layers"],
  低: ["#939daf", "Search"],
  アプリ: ["#526ff9", "AppWindow"],
  ワークスペース外: ["#a2afc7", "Box"],
  プロジェクト外: ["#a2afc7", "Box"],
  Git: ["#e66b47", "GitBranch"],
  アーカイブ: ["#a36cce", "Archive"],
  メディア: ["#e95d8b", "Clapperboard"],
  Python: ["#4192c1", "CodeXml"],
  Bun: ["#91775d", "Box"],
  pnpm: ["#e9a12c", "Boxes"],
  npm: ["#db6464", "Package"],
  書類: ["#21afb9", "Files"],
  仮想マシン: ["#7372d8", "Monitor"],
  AIモデル: ["#b083bd", "Boxes"],
  レンダラー: ["#2db9c3", "Layers"],
  ヘルパー: ["#9565ea", "Boxes"],
  システム: ["#778698", "Apple"],
  GPU: ["#f39f41", "Gauge"],
  仮想端末: ["#ef80a3", "Smartphone"],
  バックグラウンド: ["#53ad88", "Activity"],
  整理可能: ["#269f82", "CircleCheck"],
  確認のみ: ["#9ea9be", "ShieldCheck"],
};
const palette = ["#6178f6", "#a278dc", "#25b8bc", "#f4a147", "#de76a1", "#48ab82", "#5795e7", "#8794af"];
export function shade(key: string, i = 0) {
  return Object.hasOwn(category, key) ? category[key][0] : palette[i % palette.length];
}
export function badge(key: string, i = 0, sz = 16) {
  const glyph: Icon = Object.hasOwn(category, key)
    ? category[key][1]
    : key.endsWith(" 形式")
      ? "File"
      : key.endsWith("日") || key.includes("日前")
        ? "Clock"
        : "Box";
  return `<span class="kind-icon" style="--ink:${shade(key, i)}">${key === "pnpm" ? pnpm : icon(glyph, sz, 1.85)}</span>`;
}
export function ownerIcon(name: string, assets: Record<string, string>, folder = false, sz = 28) {
  const src = Object.hasOwn(assets, name) ? assets[name] : undefined;
  if (!folder && src?.startsWith("data:image/png;base64,"))
    return `<img class="app-icon" width="${sz}" height="${sz}" alt="" src="${esc(src)}">`;
  if (name === "pnpm ストア") return `<span class="owner-symbol">${pnpm}</span>`;
  if (name === "macOS") return `<span class="owner-symbol">${icon("Apple", 20)}</span>`;
  return `<span class="mac-folder" style="width:${sz - 2}px;height:${Math.round(sz * 0.7)}px"></span>`;
}
