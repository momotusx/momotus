/** The B11 versions panel's rules and the size filter's foot (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3,
 * 2.4): its filters and their counts, the filter it opens on, each filter's rows, the line of a filter the size filter
 * emptied, and the foot every versions list shows. player/versions-panel.tsx and screens/versions.tsx draw them. */

import type { LargerHidden } from "../core/generated/LargerHidden";
import type { SectionQuality } from "../core/generated/SectionQuality";
import type { VersionRow } from "../core/generated/VersionRow";
import type { VersionsSnapshot } from "../core/generated/VersionsSnapshot";
import { bytes } from "./format";
import { choiceWords, counted } from "./words";

export type Filter = "all" | SectionQuality | "direct";
const QUALITIES: SectionQuality[] = ["uhd", "fhd", "hd", "other"];
const page = choiceWords.page;

type Snap = Pick<VersionsSnapshot, "recommended" | "rows" | "sections" | "plugins" | "archive" | "largerHidden">;

/** Every row the panel lists, once each: the addons' (the pick among them), then the plugins' and the Archive's. */
export function panelRows(s: Snap): VersionRow[] {
  const out = new Map<string, VersionRow>();
  if (s.recommended) out.set(s.recommended.key, s.recommended);
  for (const r of [...s.rows, ...s.plugins.rows, ...s.archive.rows]) if (!out.has(r.key)) out.set(r.key, r);
  // The pick sits where the core ranks it among the rows; first only when no row holds it.
  const ranked = [...s.rows, ...s.plugins.rows, ...s.archive.rows].map((r) => r.key);
  return [...out.values()].sort((a, b) => rank(ranked, a.key) - rank(ranked, b.key));
}
const rank = (keys: string[], key: string) => {
  const i = keys.indexOf(key);
  return i < 0 ? -1 : i;
};

/** Over the player the list keeps the order it showed, so a row never moves under the focus: rows seen before keep
 * their place, newcomers go after them in the core's order. `seen` is the panel's own and grows. */
export function holdOrder(rows: VersionRow[], seen: string[]): VersionRow[] {
  for (const r of rows) if (!seen.includes(r.key)) seen.push(r.key);
  return [...rows].sort((a, b) => seen.indexOf(a.key) - seen.indexOf(b.key));
}

/** How many versions over the cap a filter would show (`largerHidden`). */
const hiddenIn = (h: LargerHidden | null, f: Filter) => (!h ? 0 : f === "all" ? h.count : f === "direct" ? h.direct : h.byQuality[f]);

/** A row's quality section: the core's on the row, else its place in the core's `sections`, else read from its
 * headline as the core's `section()` splits heights (4K; 1440p and 1080p; 720p and SD; anything else Other). Every
 * source counts, plugins and the Archive too, as the size filter's `byQuality` does. */
export function rowSection(r: VersionRow & { section?: SectionQuality }, sections: VersionsSnapshot["sections"] = []): SectionQuality {
  if (r.section) return r.section;
  const listed = sections.find((x) => x.keys.includes(r.key))?.quality;
  if (listed) return listed;
  return r.quality === "4K" ? "uhd" : /^(1440|1080)p$/.test(r.quality) ? "fhd" : r.quality === "720p" || r.quality === "SD" ? "hd" : "other";
}

/** A filter's rows: All every one, a quality its section's, Direct links each row a direct link plays. */
export function filterRows(s: Snap, f: Filter): VersionRow[] {
  const all = panelRows(s);
  if (f === "all") return all;
  if (f === "direct") return all.filter((r) => r.kind === "direct");
  return all.filter((r) => rowSection(r, s.sections) === f);
}

/** `dim`: a quality with no version here and none the size filter left out: drawn dimmed, never focused. */
export type FilterChip = { id: Filter; label: string; count: number; a11y: string; dim: boolean };

/** 2.3.3: All, the four qualities always, then Direct links while it lists a row or the size filter left one out. A
 * quality with neither is dimmed; one the size filter emptied opens on its emptied line. */
export function panelFilters(s: Snap): FilterChip[] {
  const label = (f: Filter) => (f === "all" ? choiceWords.kind.all : f === "direct" ? choiceWords.kind.direct : page.sections[f]);
  return (["all", ...QUALITIES, "direct"] as Filter[])
    .map((id) => ({ id, count: filterRows(s, id).length, empty: id !== "all" && !filterRows(s, id).length && !hiddenIn(s.largerHidden, id) }))
    .filter(({ id, empty }) => id !== "direct" || !empty)
    .map(({ id, count, empty }) => ({
      id,
      count,
      dim: empty,
      label: label(id),
      a11y: choiceWords.kind.a11y.replace("{kind}", label(id)).replace("{versions}", counted("versions", count)),
    }));
}

/** 2.3.3: the playing version's quality section, else All (a version the panel does not list). */
export function openFilter(s: Snap, playing: string | null): Filter {
  const row = panelRows(s).find((r) => r.key === playing);
  return row ? rowSection(row, s.sections) : "all";
}

const pair = (p: string[], n: number) => (p[n === 1 ? 0 : 1] ?? "").replaceAll("{n}", n.toLocaleString("en-US"));

/** 2.3.6: a filter the size filter emptied: "All 3 4K versions are over 10 GB", Show them beside it; null otherwise. */
export function emptiedLine(s: Snap, f: Filter): string | null {
  const n = hiddenIn(s.largerHidden, f);
  if (!s.largerHidden || filterRows(s, f).length || !n) return null;
  // Mid-sentence: "direct link", "other", "720p and below"; 4K keeps its capital.
  const name = f === "all" ? "" : f === "direct" ? page.source.direct : page.sections[f];
  const quality = name.charAt(0).toLowerCase() + name.slice(1);
  return pair(page.larger.emptied, n).replace("{quality}", quality).replace("  ", " ").replace("{size}", bytes(s.largerHidden.overBytes));
}

/** The foot while Show them lists them (`showingLarger`): "Versions over 10 GB are listed", the profile's cap; null
 * otherwise, or with no cap to name. */
export function showingLine(showing: boolean | undefined, cap: number | null | undefined): string | null {
  return showing && cap != null ? page.larger.showing.replace("{size}", bytes(cap)) : null;
}

/** 2.4.6: the foot under every versions list, "11 versions over 10 GB are not listed", while the filter left any out. */
export function footLine(h: LargerHidden | null | undefined): string | null {
  return h && h.count > 0 ? pair(page.larger.foot, h.count).replace("{size}", bytes(h.overBytes)) : null;
}

/** 2.3.4: the Shared by cell, its people count, else what kind of source it is. */
export function sharedBy(r: VersionRow): { text: string; spoken: string } {
  const seeds = r.status.kind === "torrent" ? r.status.seeds : null;
  if (seeds !== null) return { text: seeds.toLocaleString("en-US"), spoken: page.source.shared.replace("{people}", counted("people", seeds)) };
  const word = page.by[r.kind];
  return { text: word, spoken: word };
}
