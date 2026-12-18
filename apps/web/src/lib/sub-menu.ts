/** The C3 subtitle menu's rules (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2): its languages and their order,
 * the search, each file's badges and spoken label, and which state it shows. player/sub-menu.tsx draws it. */

import type { SubtitleTrack } from "../core/generated/SubtitleTrack";
import { atRest, fpsOf } from "./delay";
import { matchesLanguage, type PickerLanguage, sameLanguage } from "./subtitles";
import { choiceWords, counted } from "./words";

export const menuWords = choiceWords.player.menu;

/** 2.2.2: Off aside, every language with subtitles: the one on, the profile's subtitle languages in their order (as
 * addons name them, "ger"), then the core's order. */
export function menuLanguages<L extends Pick<PickerLanguage, "language">>(languages: L[], on: string | null, profile: string[]): L[] {
  const out: L[] = [];
  const add = (l: L | undefined) => l && !out.includes(l) && out.push(l);
  add(languages.find((l) => l.language === on));
  for (const p of profile) add(languages.find((l) => sameLanguage(l.language, p)));
  for (const l of languages) add(l);
  return out;
}

/** 2.2.1: the languages a search leaves, by English or own name or a code (the picker's own matcher). */
export const searchLanguages = <L extends Pick<PickerLanguage, "name" | "own" | "codes">>(languages: L[], typed: string): L[] =>
  languages.filter((l) => matchesLanguage(l, typed));

/** The search field's placeholder: "Search 12 languages". */
export const searchHint = (n: number) => menuWords.search.replace("{languages}", counted("languages", n));

/** A file's badge: `match` is drawn solid (Matches this file), `fit` and `time` filled, `tag` as quiet text. */
export type Badge = { text: string; kind: "match" | "fit" | "source" | "time" | "tag" };

/** Whether a core track is drawn at its automatic timing (its own pair is the automatic one). */
const autoTimed = (t: SubtitleTrack) => !!t.timing && atRest(t, t.delayMs / 1000, t.ratio);

/** 2.2.3: a core track's badges, in this order: Matches this file, Same release group, Same source (never beside a hash
 * match), Timing adjusted or Converted from {fps} fps while its automatic timing is drawn, Hard of hearing, Forced. */
export function trackBadges(t: SubtitleTrack): Badge[] {
  const b = menuWords.badges;
  const out: Badge[] = [];
  if (t.hashMatch) out.push({ text: b.matchesFile, kind: "match" });
  if (t.fits) out.push({ text: b.sameGroup, kind: "fit" });
  if (t.sameSource && !t.hashMatch) out.push({ text: b.sameSource.replace("{family}", menuWords.families[t.sameSource]), kind: "source" });
  if (autoTimed(t)) {
    const fps = fpsOf(t.timing?.ratio ?? 1);
    out.push({ text: fps ? b.convertedFrom.replace("{fps}", fps) : b.timingAdjusted, kind: "time" });
  }
  if (t.hearingImpaired) out.push({ text: b.hearingImpaired, kind: "tag" });
  if (t.forced) out.push({ text: b.forced, kind: "tag" });
  return out;
}

/** A track inside the file: In the file (it always fits), and Forced. */
export const fileBadges = (f: { forced?: boolean }): Badge[] => [
  { text: choiceWords.player.bar.inTheFile, kind: "match" },
  ...(f.forced ? [{ text: menuWords.badges.forced, kind: "tag" as const }] : []),
];

/** 2.2.3: a file's spoken label: its name, then every badge. */
export const spokenFile = (name: string, badges: Badge[]) => [name, ...badges.map((x) => x.text)].join(", ");

/** 2.2.5: the list, or while the core still looks "Still looking for subtitles" beside Off, or once done with none
 * "No subtitles for this title" (no search then). */
export const menuState = (languages: number, pending: boolean): "list" | "looking" | "none" => (languages ? "list" : pending ? "looking" : "none");
