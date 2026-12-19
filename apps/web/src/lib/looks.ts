/** The subtitle looks (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1), as the design page draws them
 * (design/exploration/subtitle-look-and-sources, `LOOKS` and `NETFLIX`): each look's type, colour, edge or shadow,
 * box, its size as a share of the picture's own height, and its line limit. The player and Settings' previews both
 * draw a look through `lookVars`, so a preview is what plays. */

import type { SubtitleLook } from "../core/generated/SubtitleLook";
import type { SubtitleSize } from "../core/generated/SubtitleSize";
import type { Form } from "../form";
import { choiceWords } from "./words";

/** A dark edge drawn as 16 shadows around the letters (the design page's `edge`). */
const edge = (w: number, c = "#000") =>
  Array.from({ length: 16 }, (_, i) => {
    const t = (i / 16) * 2 * Math.PI;
    return `${(Math.cos(t) * w).toFixed(3)}em ${(Math.sin(t) * w).toFixed(3)}em 0 ${c}`;
  }).join(",");

const INTER = "var(--font-text)";

/** A box behind each line (`line`) or one around the whole subtitle (`one`). */
type Box = { kind: "line" | "one"; bg: string; pad: string; radius: string; blur?: boolean; gap?: string };

export type LookSpec = {
  font: string;
  weight: number;
  color: string;
  shadow?: string;
  lineHeight: number;
  /** The text's size: percent of the picture's own height on TV and desktop, and on a phone. */
  tv: number;
  phone: number;
  /** At most this many characters a line (2.1.4); null never wraps. */
  limit: number | null;
  box?: Box;
  /** A soft dark floor over the picture's foot while a line shows (Large). */
  floor?: boolean;
  /** Into the lower black band when it holds the lines (Black band). */
  band?: boolean;
  /** Its foot over the picture's foot at Position Default, percent of the picture (System font sits lower). */
  foot?: number;
  /** Lines set flush left inside the block (Mono). */
  left?: boolean;
};

export const LOOKS: Record<SubtitleLook, LookSpec> = {
  standard: { font: INTER, weight: 700, color: "#fff", shadow: "0 0 .14em #000, 0 0 .06em rgba(0,0,0,.8)", lineHeight: 1.25, tv: 5.6, phone: 6, limit: 42 },
  classic: {
    font: INTER,
    weight: 500,
    color: "rgba(255,255,255,.92)",
    lineHeight: 1.3,
    tv: 4.07,
    phone: 4.1,
    limit: null,
    box: { kind: "line", bg: "rgba(0,0,0,.6)", pad: "0 .14em", radius: "0" },
  },
  cleanEdge: { font: INTER, weight: 600, color: "#fff", shadow: `${edge(0.045)},0 .05em .25em rgba(0,0,0,.65)`, lineHeight: 1.22, tv: 5.8, phone: 6.2, limit: 42 },
  softBox: {
    font: INTER,
    weight: 500,
    color: "#fff",
    lineHeight: 1.3,
    tv: 5.6,
    phone: 5.9,
    limit: 42,
    box: { kind: "one", bg: "rgba(0,0,0,.72)", pad: ".3em .75em .36em", radius: ".2em" },
  },
  bars: { font: INTER, weight: 500, color: "#fff", lineHeight: 1.18, tv: 5.9, phone: 6.2, limit: 42, box: { kind: "line", bg: "#000", pad: ".06em .45em .1em", radius: "0" } },
  yellow: { font: INTER, weight: 600, color: "#FFE46B", shadow: `${edge(0.065)},0 .06em .22em rgba(0,0,0,.7)`, lineHeight: 1.22, tv: 5.8, phone: 6.2, limit: 42 },
  system: {
    font: "system-ui, -apple-system, Roboto, sans-serif",
    weight: 500,
    color: "#fff",
    shadow: "0 .04em .08em rgba(0,0,0,.9), 0 0 .45em rgba(0,0,0,.75), 0 0 .9em rgba(0,0,0,.45)",
    lineHeight: 1.25,
    tv: 5.6,
    phone: 6,
    limit: 42,
    foot: 4,
  },
  large: { font: INTER, weight: 700, color: "#fff", shadow: "0 .03em .12em rgba(0,0,0,.6)", lineHeight: 1.2, tv: 6.4, phone: 7, limit: 37, floor: true },
  serif: { font: "Georgia, 'Times New Roman', serif", weight: 400, color: "#F6EFDF", shadow: `${edge(0.035)},0 .05em .22em rgba(0,0,0,.7)`, lineHeight: 1.24, tv: 5.9, phone: 6.5, limit: 42 },
  glass: {
    font: INTER,
    weight: 500,
    color: "#fff",
    lineHeight: 1.3,
    tv: 5.6,
    phone: 5.9,
    limit: 42,
    box: { kind: "line", bg: "rgba(38,38,40,.72)", pad: ".08em .6em .12em", radius: "999px", blur: true, gap: ".18em" },
  },
  band: { font: INTER, weight: 500, color: "#fff", shadow: `${edge(0.035)},0 .04em .14em rgba(0,0,0,.8)`, lineHeight: 1.15, tv: 4.8, phone: 5.6, limit: 42, band: true },
  mono: {
    font: "var(--font-mono)",
    weight: 500,
    color: "#fff",
    lineHeight: 1.32,
    tv: 5.2,
    phone: 5.4,
    limit: 38,
    box: { kind: "one", bg: "rgba(0,0,0,.82)", pad: ".35em .7em .4em", radius: ".18em" },
    left: true,
  },
};

/** Settings' order (S1): Default first, then Classic, then the design page's A1 to A10. */
export const LOOK_ORDER = Object.keys(LOOKS) as SubtitleLook[];

export const lookOf = (look: SubtitleLook | null | undefined): LookSpec => LOOKS[look ?? "standard"] ?? LOOKS.standard;

/** A look's name and line in Settings. */
export const lookWords = (look: SubtitleLook) => choiceWords.looks[look];

/** The Size step's factor (the Style row and Settings' Subtitle size). */
export const SIZE_STEPS: Record<SubtitleSize, number> = { small: 0.8, medium: 1, large: 1.25, extraLarge: 1.5 };

/** The text's size in px: the look's share of the picture's own height (2.1.3), times the Size step. */
export function cueSize(look: SubtitleLook, form: Form, picture: number, size: SubtitleSize = "medium"): number {
  const l = lookOf(look);
  return (picture * (form === "phone" ? l.phone : l.tv) * (SIZE_STEPS[size] ?? 1)) / 100;
}

/** The position the lines' foot takes: the profile's, and at Default (8) the look's own. */
export const lookPosition = (look: SubtitleLook, position: number) => (position === 8 ? (lookOf(look).foot ?? 8) : position);

/** The CSS variables `.cue` and `.cue-blk` draw a look with (player.css). Glass blurs on the web (2.1.6). */
export function lookVars(look: SubtitleLook): Record<string, string> {
  const l = lookOf(look);
  const line = l.box?.kind === "line" ? l.box : null;
  const one = l.box?.kind === "one" ? l.box : null;
  return {
    "--cue-font": l.font,
    "--cue-weight": String(l.weight),
    "--cue-color": l.color,
    "--cue-shadow": l.shadow ?? "none",
    "--cue-lh": String(l.lineHeight),
    "--cue-bg": line?.bg ?? "transparent",
    "--cue-pad": line?.pad ?? "0",
    "--cue-radius": line?.radius ?? "0",
    "--cue-blur": line?.blur ? "blur(30px) saturate(1.8)" : "none",
    "--cue-gap": line?.gap ?? "0",
    "--blk-bg": one?.bg ?? "transparent",
    "--blk-pad": one?.pad ?? "0",
    "--blk-radius": one?.radius ?? "0",
    "--blk-align": l.left ? "flex-start" : "center",
    "--blk-text": l.left ? "left" : "center",
  };
}

/** Where a line over `limit` characters breaks (2.1.4): the indexes of the spaces that become line ends, greedily,
 * each line holding as many words as fit. The file's own breaks stay; a word longer than the limit stands alone and
 * is never cut; a line with no space (CJK) stays whole. UTF-16 units, as Android counts. */
export function breaksIn(text: string, limit: number): number[] {
  const out: number[] = [];
  let start = 0;
  for (const line of text.split("\n")) {
    if (line.length > limit && line.includes(" ")) {
      let from = 0;
      let last = -1;
      for (let i = 0; i <= line.length; i++) {
        if (i < line.length && line[i] !== " ") continue;
        if (i - from > limit && last > from) {
          out.push(start + last);
          from = last + 1;
        }
        // A word over the limit alone: it ends its line at the space after it.
        if (i - from > limit && i < line.length) {
          out.push(start + i);
          from = i + 1;
          last = -1;
          continue;
        }
        last = i;
      }
    }
    start += line.length + 1;
  }
  return out;
}

/** A cue's markup with its long lines wrapped (2.1.4): tags (<i>, <c.yellow>) do not count and stay with their words,
 * an entity (&amp;) counts as one character. `limit` null (Classic) leaves it as it is. */
export function wrapMarkup(markup: string, limit: number | null): string {
  if (limit === null) return markup;
  // The visible text, and where each of its characters sits in the markup.
  let text = "";
  const at: number[] = [];
  for (let i = 0; i < markup.length; ) {
    const c = markup[i];
    const end = c === "<" ? markup.indexOf(">", i) : c === "&" ? markup.indexOf(";", i) : -1;
    if (c === "<" && end > i) {
      i = end + 1;
      continue;
    }
    at.push(i);
    text += c === "&" && end > i ? "x" : c;
    i = c === "&" && end > i ? end + 1 : i + 1;
  }
  const out = markup.split("");
  for (const b of breaksIn(text, limit)) out[at[b] as number] = "\n";
  return out.join("");
}

/** The picture's height in the page's px before the player first measures it: a 16:9 picture contained in the window
 * (`w` by `h` CSS px), on a canvas scaled by `k` (TV and desktop), so the first frame's lines are sized as the rest. */
export const firstPicture = (w: number, h: number, k: number) => Math.min(h, (w * 9) / 16) / (k || 1);
