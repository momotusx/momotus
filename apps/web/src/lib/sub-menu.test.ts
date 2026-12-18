import { expect, test } from "bun:test";
import type { SubtitleTrack } from "../core/generated/SubtitleTrack";
import { fileBadges, menuLanguages, menuState, searchHint, searchLanguages, spokenFile, trackBadges } from "./sub-menu";
import { pickerLanguages } from "./subtitles";

const track = (language: string, languageName: string, name: string, more: Partial<SubtitleTrack> = {}): SubtitleTrack => ({
  url: `http://127.0.0.1/sub/${language}/${name}`,
  lang: language,
  language,
  languageName,
  nativeName: languageName,
  name,
  label: null,
  source: "OpenSubtitles v3",
  forced: false,
  hearingImpaired: false,
  fits: false,
  hashMatch: false,
  sameSource: null,
  madeForFps: null,
  delayMs: 0,
  ratio: 1,
  timing: null,
  release: null,
  ...more,
});

test("2.2.2: every language, the one on first, then the profile's, then the core's, no cap", () => {
  const langs = ["en", "tr", "de", "es", "fr", "it", "pt"].map((language) => ({ language }));
  const order = (on: string | null, profile: string[]) => menuLanguages(langs, on, profile).map((l) => l.language);
  expect(order(null, [])).toEqual(["en", "tr", "de", "es", "fr", "it", "pt"]);
  expect(order(null, ["ger", "ja", "por"])).toEqual(["de", "pt", "en", "tr", "es", "fr", "it"]);
  expect(order("it", ["ger", "ita"])).toEqual(["it", "de", "en", "tr", "es", "fr", "pt"]);
});

test("2.2.1: the search finds English and own names and codes; a placeholder counts the languages", () => {
  const langs = pickerLanguages(
    [track("tr", "Turkish", "A", { lang: "tur", nativeName: "Türkçe" }), track("de", "German", "B", { lang: "ger", nativeName: "Deutsch" }), track("en", "English", "C")],
    [],
    (l) => l,
  );
  expect(searchLanguages(langs, "ger").map((l) => l.language)).toEqual(["de"]);
  expect(searchLanguages(langs, "turk").map((l) => l.language)).toEqual(["tr"]);
  expect(searchLanguages(langs, "deu").map((l) => l.language)).toEqual(["de"]);
  expect(searchLanguages(langs, "xx")).toEqual([]);
  expect(searchLanguages(langs, "")).toHaveLength(3);
  expect(searchHint(5)).toBe("Search 5 languages");
  expect(searchHint(1)).toBe("Search 1 language");
});

test("2.2.3: badges in order; Same source never beside Matches this file", () => {
  const all = trackBadges(track("en", "English", "X", { hashMatch: true, fits: true, sameSource: "web", hearingImpaired: true, forced: true }));
  expect(all.map((b) => b.text)).toEqual(["Matches this file", "Same release group", "Hard of hearing", "Forced"]);
  expect(trackBadges(track("en", "English", "X", { sameSource: "disc", fits: true })).map((b) => b.text)).toEqual(["Same release group", "Same source, BluRay"]);
  expect(trackBadges(track("en", "English", "X"))).toEqual([]);
});

test("2.2.3: the timing badge only while the automatic timing is drawn", () => {
  const adjusted = { timing: { offsetMs: 1200, ratio: 1 }, delayMs: 1200, ratio: 1 };
  expect(trackBadges(track("en", "English", "X", adjusted)).map((b) => b.text)).toEqual(["Timing adjusted"]);
  const converted = { timing: { offsetMs: 0, ratio: 25 / (24000 / 1001) }, delayMs: 0, ratio: 25 / (24000 / 1001) };
  expect(trackBadges(track("en", "English", "X", converted)).map((b) => b.text)).toEqual(["Converted from 25 fps"]);
  // The viewer kept their own pair: no badge.
  expect(trackBadges(track("en", "English", "X", { ...adjusted, delayMs: 500 }))).toEqual([]);
});

test("2.2.3: a file's spoken label carries every badge; a file's own track fits", () => {
  const b = trackBadges(track("en", "English", "X", { hashMatch: true, forced: true }));
  expect(spokenFile("CAKES, WEB 1080p", b)).toBe("CAKES, WEB 1080p, Matches this file, Forced");
  expect(fileBadges({ forced: true }).map((x) => x.text)).toEqual(["In the file", "Forced"]);
});

test("2.2.5: still looking, then none, else the list", () => {
  expect(menuState(0, true)).toBe("looking");
  expect(menuState(0, false)).toBe("none");
  expect(menuState(3, true)).toBe("list");
});
