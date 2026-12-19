import { expect, test } from "bun:test";
import vectors from "../../../shared/cue-wrap-vectors.json";
import type { SubtitleLook } from "../core/generated/SubtitleLook";
import { breaksIn, cueSize, firstPicture, LOOK_ORDER, LOOKS, lookPosition, lookVars, lookWords, wrapMarkup } from "./looks";

test("2.1.4: every shared wrap vector draws as the vectors say", () => {
  for (const c of vectors.cases as { rule: string; look: SubtitleLook; in: string; out: string; positioned?: boolean }[]) {
    // A positioned cue is never wrapped: the player wraps only the foot block's lines.
    const limit = c.positioned ? null : LOOKS[c.look].limit;
    expect({ rule: c.rule, out: wrapMarkup(c.in, limit) }).toEqual({ rule: c.rule, out: c.out });
  }
});

test("2.1.4: each look's limit is the vectors' limit", () => {
  for (const look of LOOK_ORDER) expect(LOOKS[look].limit).toBe((vectors.limits as Record<string, number | null>)[look] ?? null);
});

test("2.1.4: breaks fall on spaces, never inside a word, and an entity counts once", () => {
  expect(breaksIn("aaaa bbbb cccc", 9)).toEqual([9]);
  expect(breaksIn("aaaa bbbb", 9)).toEqual([]);
  expect(wrapMarkup("Tom &amp; Jerry ran", 11)).toBe("Tom &amp; Jerry\nran");
});

test("2.1.1: the default look is the Netflix-like one, Classic is the old box", () => {
  const std = lookVars("standard");
  expect(std["--cue-weight"]).toBe("700");
  expect(std["--cue-color"]).toBe("#fff");
  expect(std["--cue-shadow"]).toBe("0 0 .14em #000, 0 0 .06em rgba(0,0,0,.8)");
  expect(std["--cue-bg"]).toBe("transparent");
  const classic = lookVars("classic");
  expect(classic["--cue-bg"]).toBe("rgba(0,0,0,.6)");
  expect(classic["--cue-weight"]).toBe("500");
});

test("2.1.1: each look maps to its own box, shadow and font", () => {
  expect(lookVars("softBox")["--blk-bg"]).toBe("rgba(0,0,0,.72)");
  expect(lookVars("softBox")["--cue-bg"]).toBe("transparent");
  expect(lookVars("bars")["--cue-bg"]).toBe("#000");
  expect(lookVars("glass")["--cue-blur"]).toContain("blur(30px)");
  expect(lookVars("glass")["--cue-radius"]).toBe("999px");
  expect(lookVars("yellow")["--cue-color"]).toBe("#FFE46B");
  expect(lookVars("serif")["--cue-font"]).toContain("serif");
  expect(lookVars("mono")["--cue-font"]).toBe("var(--font-mono)");
  expect(lookVars("mono")["--blk-text"]).toBe("left");
  expect((lookVars("cleanEdge")["--cue-shadow"] ?? "").split("em 0 #000").length).toBe(17);
  // Every look differs from every other.
  const seen = new Set(LOOK_ORDER.map((l) => JSON.stringify(lookVars(l))));
  expect(seen.size).toBe(LOOK_ORDER.length);
});

test("2.1.3: size is the look's share of the picture's height times the Size step", () => {
  expect(cueSize("standard", "tv", 1080, "medium")).toBeCloseTo(60.48);
  expect(cueSize("standard", "phone", 390, "medium")).toBeCloseTo(23.4);
  expect(cueSize("standard", "tv", 1000, "large")).toBeCloseTo(70);
  expect(cueSize("classic", "tv", 1080, "medium")).toBeCloseTo(43.96);
  expect(cueSize("large", "desktop", 1000, "small")).toBeCloseTo(51.2);
});

test("2.1.1: System font sits lower at Position Default; a set Position wins", () => {
  expect(lookPosition("system", 8)).toBe(4);
  expect(lookPosition("system", 12)).toBe(12);
  expect(lookPosition("standard", 8)).toBe(8);
});

test("S1: every look has its words, Default and Classic named as the plan says", () => {
  expect(LOOK_ORDER[0]).toBe("standard");
  expect(lookWords("standard").name).toBe("Default");
  expect(lookWords("classic").name).toBe("Classic");
  for (const l of LOOK_ORDER) expect(lookWords(l).text.length).toBeGreaterThan(0);
});

test("2.1.3: before the first measure, the picture is a 16:9 one in the window, in the canvas's px", () => {
  // A 4K TV window on the 1920 x 1080 canvas: 1080, not the window's 2160.
  expect(firstPicture(3840, 2160, 2)).toBe(1080);
  expect(firstPicture(1440, 900, 0.75)).toBe(1080);
  expect(firstPicture(390, 844, 1)).toBeCloseTo(219.375);
});
