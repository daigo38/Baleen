import en, { type MessageKey } from "./locales/en";
import zh from "./locales/zh";
import ja from "./locales/ja";

export type Locale = "en" | "zh" | "ja";
export type LanguageSetting = "auto" | Locale;
export type { MessageKey };

const dictionaries: Record<Locale, Record<MessageKey, string>> = { en, zh, ja };

let current: Locale = "ja";

export function getLocale(): Locale {
  return current;
}

export function setLocale(locale: Locale): void {
  current = locale;
  if (typeof document !== "undefined") {
    document.documentElement.lang = locale === "zh" ? "zh-CN" : locale;
  }
}

export function intlLocale(): string {
  return current === "en" ? "en-US" : current === "zh" ? "zh-CN" : "ja-JP";
}

export function resolveLanguage(setting: LanguageSetting | undefined): Locale {
  if (setting === "en" || setting === "zh" || setting === "ja") return setting;
  if (typeof navigator !== "undefined" && navigator.language) {
    const lang = navigator.language.toLowerCase();
    if (lang.startsWith("zh")) return "zh";
    if (lang.startsWith("ja")) return "ja";
    return "en";
  }
  return "ja";
}

export function t(key: MessageKey, params?: Record<string, string | number>): string {
  let value: string = dictionaries[current][key] ?? en[key] ?? key;
  if (params) {
    value = value.replace(/\{(\w+)\}/g, (match, name: string) =>
      Object.hasOwn(params, name) ? String(params[name]) : match,
    );
  }
  return value;
}

const kindKeys: Record<string, MessageKey> = {
  アプリ本体: "kind.application",
  アプリデータ: "kind.appData",
  キャッシュ: "kind.cache",
  ビルド: "kind.build",
  パッケージ: "kind.packages",
  開発ツール: "kind.devTools",
  シミュレータ: "kind.simulators",
  仮想マシン: "kind.virtualMachine",
  ログ: "kind.logs",
  プロジェクト: "kind.projects",
  メディア: "kind.media",
  アーカイブ: "kind.archives",
  書類: "kind.documents",
  AIモデル: "kind.aiModels",
  ソースコード: "kind.sourceCode",
  設定ファイル: "kind.config",
  構造化データ: "kind.structuredData",
  データベース: "kind.database",
  実行ファイル: "kind.executables",
  ライブラリ: "kind.libraries",
  バイナリデータ: "kind.binaryData",
  フォント: "kind.fonts",
  バックアップ: "kind.backups",
  ファイル管理情報: "kind.fileMetadata",
  アプリ内リソース: "kind.appResources",
  その他のファイル: "kind.other",
};

const categoryKeys: Record<string, MessageKey> = {
  パッケージ管理: "cat.packageManagers",
  開発環境: "cat.development",
  開発: "cat.development",
  アプリと実行環境: "cat.appsRuntime",
  "データ・設定": "cat.dataSettings",
  "書類・素材": "cat.documentsMedia",
  "アーカイブ・保管": "cat.archivesBackups",
  "キャッシュ・ログ": "cat.cacheLogs",
  拡張子別: "cat.byExtension",
  "JavaScript 系": "cat.javascript",
  "Python 系": "cat.python",
  "Apple 開発": "cat.appleDev",
  "JVM 系": "cat.jvm",
  言語処理系: "cat.languageRuntimes",
  "描画・ブラウザ": "cat.renderingBrowser",
  複数の所属: "cat.multipleEntities",
  ワークスペース: "cat.workspace",
  フォルダ: "cat.folder",
  ツール: "cat.tool",
  プロセス: "cat.process",
  システム: "cat.system",
  アプリ: "cat.app",
  レンダラー: "cat.renderer",
  ヘルパー: "cat.helper",
  仮想端末: "cat.virtualTerminal",
  バックグラウンド: "cat.background",
  ブラウザ: "cat.browser",
  仮想環境: "cat.virtualEnvironment",
  "ソース・設定": "cat.sourceConfig",
  ビルド成果物: "cat.buildArtifacts",
  依存パッケージ: "cat.dependencies",
  共有ストア: "cat.sharedStore",
  用途未判定: "cat.unknownPurpose",
  "対象外・不明": "value.notApplicable",
  仕事効率化: "cat.productivity",
  ユーティリティ: "cat.utilities",
  ビジネス: "cat.business",
  教育: "cat.education",
  エンタメ: "cat.entertainment",
  デザイン: "cat.design",
  音楽: "cat.music",
  映像: "cat.video",
  写真: "cat.photography",
  SNS: "cat.social",
  ゲーム: "cat.games",
  ファイナンス: "cat.finance",
  "辞書・資料": "cat.reference",
  健康: "cat.health",
  ライフスタイル: "cat.lifestyle",
  ブック: "cat.books",
  旅行: "cat.travel",
  メディカル: "cat.medical",
  ニュース: "cat.news",
  スポーツ: "cat.sports",
  天気: "cat.weather",
  高: "confidence.high",
  中: "confidence.medium",
  低: "confidence.low",
  整理可能: "value.cleanable",
  確認のみ: "value.reviewOnly",
  ワークスペース外: "value.outsideWorkspace",
  プロジェクト外: "value.outsideProject",
};

const valueKeys: Record<string, MessageKey> = {
  プロジェクト外: "value.outsideProject",
  ワークスペース外: "value.outsideWorkspace",
  "対象外・不明": "value.notApplicable",
  未判定: "value.unclassified",
  未確認: "value.unverified",
  不明: "value.unknown",
  確認のみ: "value.reviewOnly",
  整理可能: "value.cleanable",
  共有ストア: "value.sharedStore",
  記録なし: "value.noRecord",
  再ビルド: "value.rebuild",
  再インストール: "value.reinstall",
  "再取得・再作成": "value.refetch",
  "0日": "value.days0",
  "1日": "value.days1",
  "15日以上": "value.days15plus",
  "2〜3日": "value.days2to3",
  "4〜7日": "value.days4to7",
  "8〜14日": "value.days8to14",
  "24時間以内": "value.within24h",
  "1〜6日前": "value.daysAgo1to6",
  "7〜29日前": "value.daysAgo7to29",
  "30〜89日前": "value.daysAgo30to89",
  "90〜179日前": "value.daysAgo90to179",
  "180日以上前": "value.daysAgo180plus",
};

const ownerKeys: Record<string, MessageKey> = {
  "pnpm ストア": "owner.pnpmStore",
  "npm ストア": "owner.npmStore",
  ターミナル: "owner.terminal",
};

const confidenceKeys: Record<string, MessageKey> = {
  高: "confidence.high",
  中: "confidence.medium",
  低: "confidence.low",
};

export function labelKind(raw: string): string {
  const key = kindKeys[raw];
  if (key) return t(key);
  if (raw.endsWith(" 形式")) return t("kind.format", { ext: raw.slice(0, -3) });
  return raw;
}

export function labelConfidence(raw: string): string {
  const key = confidenceKeys[raw];
  return key ? t(key) : raw;
}

export function labelCategory(raw: string): string {
  const key = categoryKeys[raw];
  if (key) return t(key);
  if (Object.hasOwn(kindKeys, raw)) return labelKind(raw);
  return raw;
}

export function labelOwner(raw: string): string {
  const key = ownerKeys[raw];
  return key ? t(key) : raw;
}

export function labelPressure(raw: string): string {
  switch (raw) {
    case "normal":
    case "正常":
      return t("pressure.normal");
    case "warning":
    case "警告":
      return t("pressure.warning");
    case "critical":
    case "危険":
      return t("pressure.critical");
    default:
      return t("pressure.unknown");
  }
}

const daysPattern = /^(\d+)日$/;
const daysAgoPattern = /^(\d+)日前$/;

export function labelDimensionValue(raw: string): string {
  const key = valueKeys[raw];
  if (key) return t(key);
  if (Object.hasOwn(kindKeys, raw)) return labelKind(raw);
  if (raw.endsWith(" 形式")) return labelKind(raw);
  if (Object.hasOwn(confidenceKeys, raw)) return labelConfidence(raw);
  if (Object.hasOwn(ownerKeys, raw)) return labelOwner(raw);
  if (Object.hasOwn(categoryKeys, raw)) return labelCategory(raw);
  const days = daysPattern.exec(raw);
  if (days) return t("value.daysN", { n: days[1] });
  const ago = daysAgoPattern.exec(raw);
  if (ago) return t("value.daysAgoN", { n: ago[1] });
  return raw;
}
