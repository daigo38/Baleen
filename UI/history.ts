import type { Change, Snapshot, Point } from "./schema";
import type { Sheet } from "./details";
import { note } from "./details";
import { attrs, badge, chip, empty, esc, icon, ownerIcon } from "./visual";
import { fmtDate, fmtTime, size, GiB, now } from "./model";
import { labelDimensionValue, labelOwner, t } from "./i18n";

export type Grouping = "owner" | "kind";
type RecordPoint = Pick<Point, "at" | "free" | "swap">;
export const signed = (n: number) => (n > 0 ? "+" : "") + size(n);
export function diskPoints(s: Pick<Snapshot, "guardPoints" | "samples" | "live">, end: number) {
  const result = new Map<number, RecordPoint>();
  for (const p of [...s.guardPoints, ...s.samples, ...(s.live ? [s.live] : [])]) {
    if (p.at <= end && p.at >= end - 86400) result.set(p.at, p);
  }
  return [...result.values()].sort((a, b) => a.at - b.at);
}

function series(pts: RecordPoint[], end: number, key: "free" | "swap") {
  const entries = pts.filter((p) => p[key] != null);
  const values = entries.map((p) => p[key]!);
  const label = key === "free" ? t("history.free") : t("history.swap");
  const paint = key === "free" ? "#506cf2" : "#9364dc";
  if (!values.length) return "";
  const low = Math.min(...values),
    high = Math.max(...values);
  const margin = Math.max((high - low) * 0.12, GiB / 10);
  const floor = Math.max(0, low - margin),
    ceiling = high + margin;
  const x = (t: number) => +((500 * (t - end + 86400)) / 86400).toFixed(2);
  const y = (v: number) => +(85 - (80 * (v - floor)) / (ceiling - floor)).toFixed(2);
  const chunks: RecordPoint[][] = [];
  for (const p of entries) {
    const last = chunks.at(-1);
    if (!last || p.at - last.at(-1)!.at > 420) chunks.push([p]);
    else last.push(p);
  }
  const draw = chunks
    .map((rows) => {
      const d = rows.map((r, i) => (i ? "L" : "M") + x(r.at) + " " + y(r[key]!)).join(" ");
      const start = x(rows[0].at),
        stop = x(rows.at(-1)!.at);
      return `<path fill="url(#shade-${key})" d="${d} L${stop} 88 L${start} 88Z"/>
      <path fill="none" stroke="${paint}" stroke-width="1.65" stroke-linejoin="round" stroke-linecap="round" vector-effect="non-scaling-stroke" d="${d}"/>
      <circle cx="${stop}" cy="${y(rows.at(-1)![key]!)}" r="3" fill="${paint}"/>`;
    })
    .join("");
  const hint = t("history.hint", { label, min: size(low), max: size(high) });
  const times = entries
    .map((r, i) => {
      const left = Math.max(0, x(r.at) - Math.min(2, i ? (x(r.at) - x(entries[i - 1].at)) / 2 : 2));
      const right = Math.min(
        500,
        x(r.at) + Math.min(2, i + 1 < entries.length ? (x(entries[i + 1].at) - x(r.at)) / 2 : 2),
      );
      return `<rect x="${left}" y="0" width="${Math.max(0.25, right - left)}" height="88" fill="transparent" data-reading="${fmtTime(r.at)}　${size(r[key]!, true)}"/>`;
    })
    .join("");
  const range = t("history.readoutDefault", { low: size(low), high: size(high) });
  return `<section class="history-series"><div><b><i style="background:${paint}"></i>${esc(label)}</b>
    <strong>${size(values.at(-1)!)}</strong><span class="readout" data-default="${esc(range)}">${esc(range)}</span></div>
    <svg role="img" aria-label="${esc(hint)}" viewBox="0 0 500 88" width="100%" height="77" preserveAspectRatio="none">
      <defs><linearGradient id="shade-${key}" x2="0" y2="1"><stop stop-color="${paint}" stop-opacity=".23"/><stop offset="1" stop-color="${paint}" stop-opacity=".02"/></linearGradient></defs>
      ${draw}${times}
    </svg><div class="history-ticks"><span>${esc(t("history.24hAgo"))}</span><span>${fmtTime(end - 43200)}</span><span>${fmtTime(end)}</span></div>
  </section>`;
}

function changeRow(row: Change, by: Grouping, peak: number, s: Snapshot, index: number) {
  const color = row.delta > 0 ? "var(--orange)" : "var(--green)";
  const graphic = by === "owner" ? ownerIcon(row.label, s.icons, false, 23) : badge(row.label, index, 15);
  const display = by === "owner" ? labelOwner(row.label) : labelDimensionValue(row.label);
  const width = Math.max(0.75, (Math.abs(row.delta) / peak) * 49.9);
  return `<button class="change-entry" ${row.after ? attrs("view-change", row.label) : "disabled"} title="${esc(display)}">
    ${graphic}<span class="truncate">${esc(display)}</span>
    <span class="delta-track"><i style="${row.delta > 0 ? "left" : "right"}:50%;width:${width}%;background:${color}"></i></span>
    <strong style="color:${color}">${signed(row.delta)}</strong>
    <small>${size(row.before)} → ${size(row.after)}</small>${row.after ? icon("ChevronRight", 14) : ""}</button>`;
}
export function changesSheet(s: Snapshot, by: Grouping, limit: number): Sheet {
  const end = s.live?.at || now(),
    points = diskPoints(s, end);
  const c = s.scan?.comparison;
  const changes = c ? (by === "owner" ? c.owners : c.kinds) : [];
  const peak = Math.max(1, ...changes.map((r) => Math.abs(r.delta)));
  const time = (t: number) => fmtDate(t).replace(new Date(end * 1000).getFullYear() + "/", "");
  const comparison =
    c && s.scan?.previous
      ? `<section class="history-changes"><div class="panel-title">
    <h3>${esc(t("history.scopeChanges"))}</h3>${chip(signed(c.after - c.before))}
    <div class="segment"><button class="${by === "owner" ? "on" : ""}" ${attrs("group-change", "owner")}>${esc(t("history.groupOwner"))}</button><button class="${by === "kind" ? "on" : ""}" ${attrs("group-change", "kind")}>${esc(t("history.groupKind"))}</button></div></div>
    <p>${esc(t("history.range", { from: time(s.scan.previous), to: time(s.scan.at), before: size(c.before, true), after: size(c.after, true) }))}</p>
    ${c.partial || c.differentScope ? note(t("history.partialNote"), true) : ""}
    ${
      changes.length
        ? changes
            .slice(0, limit)
            .map((row, i) => changeRow(row, by, peak, s, i))
            .join("")
        : empty("Check", t("history.noChange"))
    }
    ${changes.length > limit ? `<div class="more"><button class="link" ${attrs("more-changes")}>${esc(t("history.more", { n: changes.length - limit }))} ${icon("ChevronDown", 14)}</button></div>` : ""}</section>`
      : note(t("history.rescanNote"));
  const timeline =
    points.length > 1
      ? `<div class="disk-history">${series(points, end, "free")}${series(points, end, "swap")}</div>`
      : note(t("history.waiting"));
  return {
    title: t("history.title"),
    style: "wide change-sheet",
    body: `<div class="history-lead"><h3>${esc(t("history.internalDisk"))}</h3></div>${timeline}
   ${comparison}`,
  };
}
