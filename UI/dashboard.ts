import type { DataItem, Live, Metric, Page, Point, Progress, Snapshot, ViewState } from "./schema";
import type { Icon } from "./visual";
import {
  esc,
  icon,
  logo,
  metricIcon,
  metricLabel,
  pressureLabel,
  attrs,
  button,
  glyphButton,
  badge,
  chip,
} from "./visual";
import {
  GiB,
  count,
  defaultPins,
  filterProcesses,
  fixed,
  fmtTime,
  format,
  now,
  percent,
  size,
  total,
} from "./model";

const pages: Record<Page, [string, Icon]> = {
  map: ["リソースマップ", "LayoutGrid"],
  plan: ["最適化プラン", "Sparkles"],
  rules: ["オートメーション", "ShieldCheck"],
  history: ["実行履歴", "History"],
  settings: ["設定", "Settings"],
};
export function sidebar(s: Snapshot, v: ViewState) {
  const adviceCount = total(Object.values(s.plans), (items) => items.length);
  const enabledRules = s.rules.filter((rule) => rule.enabled).length;
  const link = (p: Page) => {
    const [title, glyph] = pages[p];
    const active = p === v.page;
    const n = p === "plan" ? adviceCount : p === "rules" ? enabledRules : 0;
    const label = n ? title + (p === "rules" ? " 有効 " : " 提案 ") + n + " 件" : title;
    return `<button class="nav-link ${active ? "on" : ""}" aria-current="${active ? "page" : "false"}" aria-label="${label}" ${attrs("page", p)}>${icon(glyph, 18, active ? 2.1 : 1.8)}<span>${title}</span>${n ? `<span class="counter" data-tip="${label}">${n}</span>` : ""}</button>`;
  };
  const pins = defaultPins(s.scan?.items || [], s.settings.pins)
    .map((name) => {
      const bytes = total(
        (s.scan?.items || []).filter((i) => i.kind === name),
        (i) => i.bytes,
      );
      const on =
        v.page === "map" && v.metric === "storage" && v.filters.some((f) => f.key === "kind" && f.value === name);
      return `<button class="pin ${on ? "selected" : ""}" ${attrs("pin", name)} data-tip="${esc(name)}を全体から表示" aria-label="${esc(name)}">${badge(name, 0, 16)}<span class="truncate">${esc(name)}</span><small>${bytes ? size(bytes) : "—"}</small></button>`;
    })
    .join("");
  return `<button class="brand" ${attrs("page", "map")} aria-label="Strata">${logo}<span>Strata</span></button>
    <nav>${link("map")}${link("plan")}${link("rules")}${link("history")}</nav>
    <div class="favorites"><div class="rail-head"><span>ピン留め</span>${glyphButton("pins", "種類をピン留め", "Plus", undefined, "", 15)}</div><div class="pin-items">${pins}</div></div>
    <div class="rail-bottom">${link("settings")}
      <div class="machine" data-tip="${esc(s.computer + " · " + s.chip)}">${s.computerIcon?.startsWith("data:image/png;base64,") ? `<img width="36" height="36" alt="" src="${esc(s.computerIcon)}">` : icon("Monitor", 32)}<div class="truncate"><b class="truncate">${esc(s.computer)}</b><small class="truncate">${esc(s.chip)}</small></div></div>
    </div>`;
}
export function heading(s: Snapshot, v: ViewState, progress?: Progress) {
  const title = pages[v.page][0];
  const scan = s.scan;
  let subtitle = "";
  if (v.page === "map" && v.metric === "storage") {
    subtitle = progress
      ? "スキャン中"
      : scan
        ? now() - scan.at < 86400
          ? fmtTime(scan.at) + " にスキャン"
          : "前回のスキャンから1日以上"
        : "初回スキャン";
  } else if (v.page === "map") subtitle = v.frozen ? "表示を一時停止中" : "計測中";
  return `<div class="heading">${glyphButton("collapse", "サイドバーを切り替える", "PanelLeft", undefined, "collapse", 18)}<h1>${title}</h1>
    ${subtitle ? `<button class="status" ${attrs(v.metric === "storage" ? "scope" : "freeze")}><i class="dot ${v.frozen && v.metric !== "storage" ? "off" : progress ? "busy" : ""}"></i>${esc(subtitle)}</button>` : ""}</div>
    <div class="actions">${button("export", "AI に渡す", "Braces", undefined, "", 16)}
    ${
      v.page === "plan" && v.planMetric !== "storage" && !progress
        ? button("page", "オートメーション", "ShieldCheck", "rules")
        : v.page === "rules"
          ? button("new-rule", "オートメーションを追加", "Plus", "", "primary")
          : v.page === "map" && v.metric !== "storage"
            ? button(
                "freeze",
                v.frozen ? "計測に戻る" : "表示を一時停止",
                v.frozen ? "Play" : "Pause",
                undefined,
                "primary",
              )
            : progress
              ? button("cancel-scan", "中止", "X")
              : button("scan", scan ? "再スキャン" : "スキャン", "RefreshCw", undefined, "primary")
    }</div>`;
}
export function progressBar(p?: Progress) {
  if (!p) return "";
  const pct = Math.round((100 * p.completed) / Math.max(1, p.total));
  return `<div class="scan-progress">${icon("RefreshCw", 14)}<span class="truncate">${esc(p.location || "スキャン対象を確認中")}</span><span class="progress-track"><i style="width:${pct}%"></i></span><span>${count(p.files)} ファイル</span><strong>${pct}%</strong></div>`;
}
function ring(ratio: number) {
  const ticks = 46;
  const marks = Array.from({ length: ticks }, (_, i) => {
    const lit = i < Math.round(ratio * ticks);
    return `<path d="M37 3.8 V12.3" stroke="${lit ? "currentColor" : "var(--track)"}" stroke-width="2.55" stroke-linecap="round" transform="rotate(${(i * 360) / ticks} 37 37)"/>`;
  }).join("");
  return `<svg class="ring" width="72" height="72" viewBox="0 0 74 74"><g>${marks}</g><text text-anchor="middle" x="37" y="42" fill="currentColor" font-weight="650" font-size="14">${Math.round(ratio * 100)}%</text></svg>`;
}
function cpuBars(cores: number[]) {
  if (!cores.length) return '<div class="loading-bar"></div>';
  const gap = 3,
    w = Math.max(2, (104 - (cores.length - 1) * gap) / cores.length);
  return `<svg class="cores" viewBox="0 0 104 60" width="104" height="60" preserveAspectRatio="none">${cores
    .map((n, i) => {
      const x = i * (w + gap),
        h = Math.max(3, n * 0.59);
      return `<rect x="${x}" y="0" width="${w}" height="59" rx="${w / 2}" fill="currentColor" opacity=".105"/><rect x="${x}" y="${59 - h}" width="${w}" height="${h}" rx="${w / 2}" fill="currentColor" opacity=".86"/>`;
    })
    .join("")}</svg>`;
}
export function metrics(s: Snapshot, v: ViewState) {
  const live = s.live;
  const disk = s.scan?.volumes.find((d) => d.root === "/");
  const capacity = live?.total || disk?.total || 0,
    free = live?.free ?? disk?.free ?? 0;
  const used = Math.max(0, capacity - free);
  const chipStatus = live?.pressure || "unknown";
  function card(id: Metric, main: string, unit: string, sub: string, visual: string) {
    const on = v.metric === id;
    return `<button class="metric ${id} ${on ? "active" : ""}" ${attrs("metric", id)} aria-pressed="${on}">
      <span class="metric-copy"><span class="metric-name">${icon(metricIcon[id], 17, 1.9)}${metricLabel[id]}</span>
        <span class="metric-value">${main}<small>${unit}</small></span>
        <span class="metric-sub">${sub}</span>
      </span>${visual}
    </button>`;
  }
  const gib = (n?: number) => (n == null ? "—" : (n / GiB).toFixed(1));
  return (
    card(
      "storage",
      capacity ? gib(used) : "—",
      "GiB",
      capacity ? `全 ${size(capacity)} <i>·</i> 空き ${size(free)}` : "内蔵ディスク",
      capacity ? ring(used / capacity) : "",
    ) +
    card(
      "memory",
      gib(live?.used),
      "GiB",
      `全 ${live ? size(live.physical) : "—"} <i>·</i> <span class="pressure ${chipStatus}">${pressureLabel[chipStatus]}</span>`,
      live ? ring(live.used / live.physical) : "",
    ) +
    card(
      "cpu",
      live?.cpu == null ? "—" : live.cpu.toFixed(1),
      "%",
      live?.cores.length
        ? `${live.cores.length} コア <i>·</i> ${v.frozen ? "一時停止" : "リアルタイム"}`
        : "計測中",
      cpuBars(live?.cores || []),
    )
  );
}
export function suggestion(s: Snapshot, visible: DataItem[], v: ViewState) {
  const ids = new Set(s.plans.storage.filter((a) => a.type === "storage").flatMap((a) => a.itemIDs));
  const matches = visible.filter((i) => ids.has(i.id));
  const amount = total(matches, (i) => i.bytes);
  if (v.metric !== "storage") {
    const a = s.plans[v.metric][0];
    if (!a) return "";
    return `<button class="suggestion" ${attrs("page", "plan")}><span class="suggest-icon">${icon("Sparkles", 18)}</span><span><b>${esc(a.title)}</b><p>${esc(a.reason)}</p></span><span class="link">プランを見る ${icon("ArrowRight", 15)}</span></button>`;
  }
  const kind = v.filters.find((f) => !f.members && f.key === "kind")?.value;
  const owner = v.filters.find((f) => !f.members && f.key === "owner")?.value;
  const label = [owner, kind].filter(Boolean).join(" の ");
  if (!amount && label && !v.filters.some((f) => f.members))
    return `<button class="suggestion" ${attrs("monitor-selection", kind || "")}><span class="suggest-icon">${icon("ShieldCheck", 19)}</span><span><b>${esc(label)} の容量を監視</b><p>設定した容量を超えたときにお知らせします。</p></span><span class="link">オートメーションを作成 ${icon("ArrowRight", 15)}</span></button>`;
  if (!amount) return "";
  return `<button class="suggestion" ${attrs("candidates")}><span class="suggest-icon">${icon("Sparkles", 19)}</span><span><b>${s.settings.age}日以上参照・更新がない整理候補</b>
    <p>${matches.length} 件の再生成できるデータ <i>·</i> ${size(amount)}</p></span><span class="link">候補を確認 ${icon("ArrowRight", 15)}</span></button>`;
}
export function trend(s: Snapshot, v: ViewState, recent: Live[]) {
  const live = s.live;
  if (!live || v.metric === "storage") return "";
  const memory = v.metric === "memory";
  const single = v.filters.length === 1 ? v.filters[0] : undefined;
  const isOwner = single?.key === "owner" || (single?.key === "project" && single.value !== "プロジェクト外");
  const isSpace = single?.key === "workspace" && single.value !== "ワークスペース外";
  const filtered = !!(v.filters.length || v.search.trim());
  const liveOnly = filtered && ((!isOwner && !isSpace) || !!v.search.trim());
  const secs = liveOnly ? 60 : v.trend;
  const end = live.at,
    start = end - secs;
  const focus = filtered ? (liveOnly ? "絞り込み後" : single!.value) : undefined;
  const swap = memory && !filtered && v.swapCurve;
  const filterID =
    single?.id ??
    (isSpace
      ? s.scan?.items.find((i) => i.classification?.workspace === single?.value)?.classification?.workspaceID
      : isOwner
        ? s.scan?.items.find((i) => i.owner === single?.value)?.classification?.id
        : undefined);
  type Value = { t: number; y?: number; warn?: boolean };
  const history: Value[] = [];
  if (!liveOnly)
    for (const sample of s.samples) {
      let y: number | undefined;
      if (isSpace) {
        const group = filterID ? sample.workspaces?.[filterID] : undefined;
        y = memory ? group?.memory : group?.cpu;
      } else if (focus) {
        const name =
          filterID && sample.identities
            ? Object.keys(sample.identities).find((k) => sample.identities![k] === filterID)
            : focus;
        const values = memory ? sample.memoryTop : sample.cpuTop;
        if (name && Object.hasOwn(values, name)) y = values[name];
      } else y = swap ? sample.swap : memory ? sample.memory : sample.cpu;
      history.push({ t: sample.at, y, warn: isWarn(sample) });
    }
  if (memory && !liveOnly && ((isOwner && focus) || swap) && s.guardPoints.length) {
    for (const p of s.guardPoints)
      history.push({
        t: p.at,
        y: focus ? (Object.hasOwn(p.memoryTop, focus) ? p.memoryTop[focus] : undefined) : p.swap,
        warn: isWarn(p),
      });
  }
  for (const item of recent) {
    const rows = filtered ? filterProcesses(item.rows, v).filter((p) => memory || p.cpu != null) : [];
    const y = filtered
      ? rows.length
        ? total(rows, (p) => (memory ? p.memory : p.cpu || 0))
        : undefined
      : swap
        ? item.swap
        : memory
          ? item.used
          : item.cpu;
    history.push({ t: item.at, y, warn: isWarn(item) });
  }
  const points = history
    .filter((p) => p.t >= start && p.t <= end && typeof p.y === "number")
    .sort((a, b) => a.t - b.t);
  const color = swap ? "#536ef4" : memory ? "#1ea98c" : "#8960ed";
  const ceiling = Math.max(
    focus || swap ? (memory ? GiB : 5) : memory ? live.physical : 100,
    ...points.map((p) => p.y!),
  );
  const x = (t: number) => Math.round(((t - start) / secs) * 1000);
  const y = (val: number) => 96 - Math.min(1, val / ceiling) * 91;
  const chunks: Value[][] = [];
  for (const p of points) {
    const last = chunks.at(-1);
    if (
      !last ||
      p.t - last.at(-1)!.t > (secs === 60 ? 12 : memory && (focus || swap) && s.guardPoints.length ? 420 : 100)
    )
      chunks.push([p]);
    else last.push(p);
  }
  const chart = chunks
    .map((chunk) => {
      const path = chunk.map((p, i) => (i ? "L" : "M") + x(p.t) + " " + y(p.y!)).join(" ");
      const a = x(chunk[0].t),
        b = x(chunk.at(-1)!.t);
      return `<path d="${path} L${b} 100 L${a} 100 Z" fill="url(#plot)"/><path d="${path}" stroke="${color}" fill="none" vector-effect="non-scaling-stroke" stroke-linejoin="round" stroke-width="2"/>
      <circle cx="${b}" cy="${y(chunk.at(-1)!.y!)}" r="2.5" fill="${color}"/>`;
    })
    .join("");
  const flags = memory
    ? [...s.guardPoints, ...s.samples]
        .filter((p) => p.at >= start && p.at <= end && isWarn(p))
        .map(
          (p) =>
            `<rect x="${x(p.at)}" y="0" width="3" height="100" fill="${p.pressure === "critical" ? "#ec5751" : "#ed9639"}" opacity=".23"/>`,
        )
        .join("")
    : "";
  const max = points.length ? Math.max(...points.map((p) => p.y!)) : 0;
  const caption = focus ? focus + " の推移" : memory ? (swap ? "スワップの推移" : "メモリ使用量") : "CPU 使用率";
  const curve =
    memory && !focus
      ? `<div class="segment curves">
   <button ${attrs("curve", "memory")} class="${!swap ? "on" : ""}">使用量</button><button ${attrs("curve", "swap")} class="${swap ? "on" : ""}">スワップ</button></div>`
      : "";
  const hits = points
    .map((p, i) => {
      const pos = x(p.t),
        pad = secs === 60 ? 31 : secs === 900 ? 35 : 3;
      const a = Math.max(0, pos - pad, i ? (pos + x(points[i - 1].t)) / 2 : 0);
      const b = Math.min(1000, pos + pad, i + 1 < points.length ? (pos + x(points[i + 1].t)) / 2 : 1000);
      const time = secs === 60 ? new Date(1000 * p.t).toLocaleTimeString("ja-JP") : fmtTime(p.t);
      return `<rect x="${a}" y="0" width="${Math.max(0.4, b - a)}" height="100" data-tip="${time}　${esc(format(p.y!, v.metric))}${p.warn ? "　警告・危険" : ""}" fill="transparent"/>`;
    })
    .join("");
  const nav = (liveOnly ? [60] : [60, 900, 86400])
    .map(
      (t) =>
        `<button ${attrs("period", t)} class="${t === secs ? "on" : ""}">${t === 60 ? "1分" : t === 900 ? "15分" : "24時間"}</button>`,
    )
    .join("");
  const bottom = memory
    ? `圧縮 ${size(live.compressed)} <i>·</i> 固定 ${size(live.wired)} <i>·</i> スワップ ${size(live.swap)}`
    : `全体の使用率 ${esc(percent(live.cpu))} <i>·</i> 1 コア分は ${esc(percent(100 / Math.max(1, live.cores.length)))}`;
  const evidence = s.evidence;
  const high = evidence.warning + evidence.critical,
    n = evidence.normal + high;
  return `<section class="panel trend"><div class="panel-title"><h2 class="truncate">${esc(caption)}</h2>
    ${points.length ? chip("最大 " + format(max, v.metric)) : ""}${curve}<div class="segment">${nav}</div></div>
    <div class="plot-wrap"><div class="plot-scale"><span>${memory ? size(ceiling) : fixed(ceiling) + "%"}</span><span>0</span></div>
    <div class="plot"><svg viewBox="0 0 1000 100" preserveAspectRatio="none" width="100%" height="100%">
      <defs><linearGradient id="plot" x2="0" y2="1"><stop stop-color="${color}" stop-opacity=".25"/><stop offset="1" stop-color="${color}" stop-opacity=".015"/></linearGradient></defs>
      ${flags}${chart}${hits}</svg>
      ${points.length < 2 ? '<div class="plot-wait">計測した時点から表示します</div>' : ""}
      <div class="ticks"><span>${secs === 60 ? "60秒前" : fmtTime(start)}</span><span>${secs === 60 ? "30秒前" : fmtTime(start + secs / 2)}</span><span>${fmtTime(end)}</span></div>
    </div></div>
    <div class="plot-footer"><span>${bottom}</span>${!memory ? `<button class="link" ${attrs("scope")}>個別に計測できた合計 ${esc(percent(total(live.rows, (p) => p.cpu || 0)))} ${icon("Info", 13)}</button>` : n ? `<button class="link" ${attrs("evidence")}><i class="warning-tick"></i>24時間の警告・危険 ${high} / ${n} 回 ${icon("ChevronRight", 14)}</button>` : ""}</div>
  </section>`;
}
function isWarn(p: Pick<Point, "pressure">) {
  return p.pressure === "critical" || p.pressure === "warning";
}
