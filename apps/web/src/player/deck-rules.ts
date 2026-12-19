/** The loading deck's render rules (plans/loading-deck-build.md 1, 2, 6), kept
 * apart from the drawing so they can be tested: which card shows and when,
 * which of its sections draw and where, the time bar, and the map's paths. */

import type { DeckCard } from "../core/generated/DeckCard";
import type { DeckMap } from "../core/generated/DeckMap";
import type { DeckView } from "../core/generated/DeckView";
import type { Wait } from "./loading";

/** The deck only over a start: never over a stall mid-play, never once the layer is gone. */
export function deckFor(wait: Wait | null, deck: DeckView | null | undefined): DeckView | null {
  return wait === "start" && deck ? deck : null;
}

export type Section = "eyebrow" | "title" | "strip" | "body" | "scores" | "lines" | "chips" | "list" | "facts" | "cover" | "map";

/** The order every card draws in, as the approved mock draws each kind: the season strip under the episode's
 * name, the scores above the lines that name the awards. */
export const ORDER: readonly Section[] = ["eyebrow", "title", "strip", "body", "scores", "lines", "chips", "list", "facts", "cover", "map"];

function present(card: DeckCard, s: Section): boolean {
  switch (s) {
    case "eyebrow":
      return !!card.eyebrow;
    case "title":
      return !!card.title;
    case "body":
      return !!card.body;
    case "strip":
      return !!card.strip && card.strip.count > 0;
    case "lines":
      return card.lines.length > 0;
    case "chips":
      return card.chips.length > 0;
    case "list":
      return !!card.list && card.list.rows.length > 0;
    case "scores":
      return card.scores.length > 0;
    case "facts":
      return card.facts.length > 0;
    case "cover":
      return !!card.cover;
    case "map":
      return !!card.map;
  }
}

/** The sections a card has, in the drawing order, split into the text column and the right one: `split` puts its
 * map there (or, with no map, its list and facts), `cover` its book cover; `stack` has one column. */
export function sections(card: DeckCard): { main: Section[]; side: Section[] } {
  const all = ORDER.filter((s) => present(card, s));
  const right: Section[] =
    card.layout === "cover" ? ["cover"] : card.layout === "split" ? (all.includes("map") ? ["map"] : ["list", "facts"]) : [];
  return { main: all.filter((s) => !right.includes(s)), side: all.filter((s) => right.includes(s)) };
}

/** Lines that are the card's whole message (a career moment: no name, no scores, no picture) read at title size. */
export function leadLines(card: DeckCard): boolean {
  return card.layout === "stack" && !card.title && !card.body && card.scores.length === 0;
}

/** A new card on screen: what restarts the bar and crossfades. A push of the same card (every second) is not. */
export function cardKey(view: DeckView): string {
  return `${view.index}:${view.card.kind}:${view.card.eyebrow}:${view.card.title ?? ""}`;
}

/** The thin time bar: hidden once every card has been shown (the last stays) and for a deck of one card. */
export function barShown(view: DeckView): boolean {
  return !view.hold && view.count > 1;
}

/** One land ring (`x, y, x, y, ...`) as a closed path. */
export function ringPath(ring: readonly number[]): string {
  let d = "";
  for (let i = 0; i + 1 < ring.length; i += 2) d += `${i ? "L" : "M"}${ring[i]} ${ring[i + 1]}`;
  return d ? `${d}Z` : "";
}

/** The dashed route through the points that are not the filming place, in their order; none for fewer than two. */
export function routePath(map: DeckMap): string {
  const trail = map.points.filter((p) => !p.main);
  if (!map.route || trail.length < 2) return "";
  return trail.map((p, i) => `${i ? "L" : "M"}${p.x} ${p.y}`).join("");
}

/** Sizes on the map in its own units, so a dot or a label keeps its screen size whatever the view box: the map is
 * drawn about 800 px wide on TV and desktop (canvas pixels) and 340 on a phone. */
export function mapSizes(map: DeckMap, phone: boolean) {
  const k = map.w / (phone ? 340 : 800);
  const px = (tv: number, ph: number) => (phone ? ph : tv) * k;
  return { main: px(7, 4), halo: px(14, 8), dot: px(5, 3), font: px(25, 13), dx: px(14, 8), dy: px(12, 7) };
}

/** Whether a label goes left of its dot: when it would run past the map's right edge (its width guessed from its
 * length, about 0.6 of the font size a letter). */
export function labelLeft(map: DeckMap, x: number, label: string, size: { font: number; dx: number }): boolean {
  return x + size.dx + label.length * size.font * 0.6 > map.x + map.w;
}
