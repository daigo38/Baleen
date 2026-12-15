import { attrs, button, chip, esc, icon, badge } from "./visual";
import { axisOptions, defaultPins, dimensionNames, GiB, size, total } from "./model";
import { optionList, settingLine, toggle } from "./pages";
import type { DataItem, Rule, Snapshot, Trigger, ViewState } from "./schema";
import type { Sheet } from "./details";
import { note } from "./details";

export function categories(s: Snapshot) {
  const grouped = new Map<string, number>();
  for (const item of s.scan?.items || []) grouped.set(item.kind, (grouped.get(item.kind) || 0) + item.bytes);
  for (const key of s.settings.pins || []) if (!grouped.has(key)) grouped.set(key, 0);
  return [...grouped].sort((a, b) => b[1] - a[1]);
}
export function pinsSheet(s: Snapshot): Sheet {
  const options = categories(s);
  const pins = defaultPins(s.scan?.items || [], s.settings.pins);
  return {
    title: "よく見る種類をピン留め",
    body: !options.length
      ? "スキャンが終わると、ここから種類を選べます。"
      : `<div class="pins-edit">${options
          .map(
            ([k, n]) =>
              `<button ${attrs("pin-toggle", k)}>${badge(k)}<span>${esc(k)}</span><small>${size(n)}</small>${icon(pins.includes(k) ? "Check" : "Plus", 16)}</button>`,
          )
          .join("")}</div>`,
    foot:
      (s.settings.pins ? button("auto-pins", "自動選択に戻す", "RotateCcw") : "") +
      button("close", "完了", undefined, undefined, "primary"),
  };
}
export function ignoredSheet(s: Snapshot): Sheet {
  const items = new Map((s.scan?.items || []).map((i) => [i.id, i]));
  return {
    title: "提案から除外した項目",
    body:
      s.settings.ignore
        .map((id) => {
          const item = items.get(id);
          return settingLine(
            item ? item.owner + " · " + item.name : "以前の項目",
            item ? size(item.bytes) : "現在のスキャン範囲にはありません。",
            button("ignore", "提案に戻す", "RotateCcw", id, "quiet"),
          );
        })
        .join("") || note("除外した項目はありません。"),
  };
}
export function menuEntry(action: string, name: string, value: string | number, on: boolean) {
  return `<button ${attrs(action, value)} class="menu-option ${on ? "on" : ""}"><span>${esc(name)}</span>${on ? icon("Check", 15) : ""}</button>`;
}
export function axesMenu(side: string, v: ViewState) {
  const position = side === "left" ? "left" : "right";
  const other = position === "left" ? v.right : v.left;
  return axisOptions(v.metric, position)
    .map(
      (key) =>
        `<button ${attrs("axis-set", key)} data-axis="${position}" class="menu-option ${key === v[position] ? "on" : ""}"><span>${dimensionNames[key]}</span>${key === v[position] ? icon("Check", 15) : key === other ? "入れ替え" : ""}</button>`,
    )
    .join("");
}
export function filterMenu(v: ViewState, s: Snapshot) {
  const volume = s.scan?.volumes || [];
  return `${
    volume.length > 1
      ? `<div class="menu-title">ディスク</div>${menuEntry("device", "すべて", 0, !v.device)}
   ${volume.map((d) => menuEntry("device", d.name, d.device, v.device === d.device)).join("")}<hr>`
      : ""
  }
   <div class="menu-title">最後の参照と更新</div>
   ${[0, 7, 14, 30, 60, 90, 180].map((n) => menuEntry("age", n ? n + " 日以上前" : "すべて", n, n === v.age)).join("")}
   <hr>${menuEntry("eligible", "整理できる項目だけ", "", v.cleanupOnly)}`;
}
export function storageSize(items: DataItem[], target: string, owner?: string) {
  return total(
    items.filter((i) => (!target || i.kind === target) && (!owner || i.owner === owner)),
    (i) => i.bytes,
  );
}
export function initialRule(t: Trigger, target: string, items: DataItem[], owner?: string): Rule {
  const bytes = storageSize(items, target, owner);
  const threshold =
    t === "storage"
      ? Math.max(0.1, Math.ceil((bytes / GiB) * 12) / 10)
      : t === "cpu"
        ? target
          ? 5
          : 80
        : t === "free"
          ? 30
          : 1;
  return {
    id: crypto.randomUUID(),
    trigger: t,
    target,
    storageOwner: t === "storage" && owner ? owner : undefined,
    threshold,
    seconds: 60,
    enabled: true,
    throttle: false,
  };
}
export function ruleSheet(s: Snapshot, r: Rule): Sheet {
  const t = r.trigger;
  const exists = s.rules.some((existing) => existing.id === r.id);
  const headers: [Trigger, string][] = [
    ["storage", "アプリ・種類別の容量"],
    ["free", "内蔵ディスクの空き"],
    ["cpu", "CPU 使用率"],
    ["pressure", "メモリプレッシャー"],
  ];
  const storage = t === "storage",
    cpu = t === "cpu",
    timed = cpu || t === "pressure";
  const candidates = new Set(
    (s.live?.rows || [])
      .filter((row) => row.adjustable || row.terminable || row.memory > 100 * 2 ** 20)
      .map((p) => p.owner),
  );
  if (r.target && cpu) candidates.add(r.target);
  const choices = storage
    ? [...new Set([...categories(s).map(([k]) => k), ...(r.target ? [r.target] : [])])]
    : [...candidates].sort((a, b) => a.localeCompare(b));
  const owners = storage
    ? [
        ...new Set([...(s.scan?.items || []).map((i) => i.owner), ...(r.storageOwner ? [r.storageOwner] : [])]),
      ].sort((a, b) => a.localeCompare(b))
    : [];
  const selectedOwner = storage
    ? settingLine(
        "アプリ・プロジェクト",
        "",
        `<select id="rule-storage-owner" aria-label="アプリ・プロジェクト">${optionList(["", ...owners], r.storageOwner || "", (n) => String(n) || "すべて")}</select>`,
      )
    : "";
  const target =
    storage || cpu
      ? settingLine(
          storage ? "データの種類" : "アプリ・プロジェクト",
          "",
          `<select id="rule-target" aria-label="対象">${optionList(["", ...choices], r.target, (n) => String(n) || (storage ? "すべての種類" : "Mac 全体"))}</select>`,
        )
      : "";
  const trigger = settingLine(
    "監視するもの",
    "",
    `<select id="rule-trigger" aria-label="条件">${headers.map(([k, label]) => `<option value="${k}" ${k === t ? "selected" : ""}>${label}</option>`).join("")}</select>`,
  );
  const threshold =
    t !== "pressure"
      ? settingLine(
          t === "free" ? "この容量以下" : cpu ? "この使用率以上" : "この容量以上",
          cpu ? "Mac 全体を 100% とします。" : "",
          `<div class="number"><input type="number" id="rule-threshold" min="0.1" max="${cpu ? 100 : 1000000}" step="0.1" required aria-label="しきい値" value="${r.threshold}"><span>${cpu ? "%" : "GiB"}</span></div>`,
        )
      : "";
  const duration = timed
    ? settingLine(
        "継続時間",
        cpu ? "" : "macOS が警告・危険と判定した時間です。",
        `<select id="rule-seconds" aria-label="継続時間">${optionList([30, 60, 120, 300, 600, 1800], r.seconds, (n) => (Number(n) >= 60 ? Number(n) / 60 + "分" : n + "秒"))}</select>`,
      )
    : "";
  const actual = r.ownerID
    ? storageSize(s.scan?.items.filter((i) => i.classification?.id === r.ownerID) || [], r.target)
    : storageSize(s.scan?.items || [], r.target, r.storageOwner);
  const current = storage
    ? "対象の合計は " + size(actual) + " です。"
    : t === "free"
      ? "現在の空きは " + size(s.live?.free || 0) + " です。"
      : "";
  const adjustable = s.live?.rows.some(
    (row) => (r.ownerID ? row.classification?.id === r.ownerID : row.owner === r.target) && row.adjustable,
  );
  const auto =
    cpu && r.target && (adjustable || r.throttle)
      ? settingLine(
          "背面での優先度を自動で下げる",
          "最も負荷の高い対象プロセスを最大10分間調整します。アプリが前面に戻ると解除します。",
          toggle("throttle-toggle", r.throttle, "自動調整"),
        )
      : "";
  const policy = r.throttle
    ? "ディスクやネットワークの処理も遅くなる場合があります。優先度は実行履歴からすぐに戻せます。"
    : "条件を満たすと実行履歴に記録" +
      (s.settings.notify ? "し、macOS に通知します。" : "します。システム通知は設定から有効にできます。");
  const footer =
    (exists ? button("delete-rule", "削除", "Trash2", r.id, "quiet") : "") +
    button("close", "キャンセル") +
    button("save-rule", exists ? "保存" : "ルールを追加", "Check", undefined, "primary");
  return {
    title: exists ? "予防ルールを編集" : "予防ルールを作成",
    body: `<div id="rule-form">${trigger}${selectedOwner}${target}${threshold}${duration}
   ${current ? `<div class="form-stat">${chip(current, "blue")}</div>` : ""}
   ${auto}${note(policy, r.throttle)}
   <p class="footnote">Strata の起動中に監視します。${storage ? "容量の再計測は " + s.settings.interval + " 分ごとです。" : ""}</p></div>`,
    foot: footer,
  };
}
export function readRule(r: Rule) {
  const threshold = document.getElementById("rule-threshold") as HTMLInputElement | null;
  const seconds = document.getElementById("rule-seconds") as HTMLSelectElement | null;
  if (threshold && !threshold.reportValidity()) return undefined;
  return {
    ...r,
    threshold: threshold?.valueAsNumber ?? r.threshold,
    seconds: seconds ? Number(seconds.value) : r.seconds,
  };
}
