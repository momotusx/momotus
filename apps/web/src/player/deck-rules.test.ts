import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { CREW, EPISODE, RECEPTION, view, WHERE } from "../../e2e/deck-samples";
import { barShown, cardKey, deckFor, labelLeft, leadLines, mapSizes, ringPath, routePath, sections } from "./deck-rules";

test("the deck shows over a start only: never over a stall mid-play, never with no wait", () => {
  const v = view(CREW, 0);
  expect(deckFor("start", v)).toBe(v);
  expect(deckFor("stall", v)).toBeNull();
  expect(deckFor(null, v)).toBeNull();
  expect(deckFor("start", null)).toBeNull();
  expect(deckFor("start", undefined)).toBeNull();
});

test("each card draws the sections it has, in the mock's order, split into text and the right column", () => {
  // Crew: the name large, the role, the award pill; the other works in the right column.
  expect(sections(CREW)).toEqual({ main: ["eyebrow", "title", "body", "chips"], side: ["list"] });
  // Reception: the scores above the lines that name the awards; one column.
  expect(sections(RECEPTION)).toEqual({ main: ["eyebrow", "scores", "lines"], side: [] });
  // Where: the release order on the left, the map on the right.
  expect(sections(WHERE)).toEqual({ main: ["eyebrow", "facts"], side: ["map"] });
  // Episode: the strip under the episode's name, then its facts.
  expect(sections(EPISODE)).toEqual({ main: ["eyebrow", "title", "strip", "facts"], side: [] });
  // A book: the cover box on the right.
  const page = { ...CREW, kind: "page", layout: "cover" as const, big: false, chips: [], list: null, cover: { title: "Do Androids Dream of Electric Sheep?", author: "Philip K. Dick" } };
  expect(sections(page)).toEqual({ main: ["eyebrow", "title", "body"], side: ["cover"] });
  // Empty parts draw nothing: no episode count means no strip, an empty list no column.
  expect(sections({ ...EPISODE, strip: { index: 0, count: 0 } }).main).not.toContain("strip");
  expect(sections({ ...CREW, list: { heading: "Also directed", rows: [] } })).toEqual({ main: ["eyebrow", "title", "body", "chips"], side: [] });
});

test("lines that are a card's whole message read at title size", () => {
  const career = { ...RECEPTION, kind: "career", eyebrow: "Where they were", scores: [], lines: [[{ text: "Ridley Scott made it after The Duellists (1977) and Alien (1979).", strong: false }]] };
  expect(leadLines(career)).toBe(true);
  expect(leadLines(RECEPTION)).toBe(false);
});

test("the bar runs while cards rotate, hides on hold and for a deck of one", () => {
  expect(barShown(view(CREW, 0))).toBe(true);
  expect(barShown(view(CREW, 3, 4, true))).toBe(false);
  // The next episode auto-played: its card alone.
  expect(barShown(view(EPISODE, 0, 1))).toBe(false);
});

test("a card is new when its place or its content changes, not on every push", () => {
  expect(cardKey(view(CREW, 0))).toBe(cardKey({ ...view(CREW, 0), hold: true }));
  expect(cardKey(view(CREW, 0))).not.toBe(cardKey(view(CREW, 1)));
  expect(cardKey(view(CREW, 0))).not.toBe(cardKey(view(RECEPTION, 0)));
});

test("the map's land rings, the dashed route through the releases, and sizes that keep their screen size", () => {
  expect(ringPath([1, 2, 3, 4, 5, 6])).toBe("M1 2L3 4L5 6Z");
  expect(ringPath([])).toBe("");
  const map = WHERE.map!;
  // The filming place is not on the route; the four releases are, in order.
  const releases = map.points.filter((p) => !p.main);
  expect(routePath(map)).toBe(releases.map((p, i) => `${i ? "L" : "M"}${p.x} ${p.y}`).join(""));
  expect(routePath({ ...map, route: false })).toBe("");
  expect(routePath({ ...map, points: map.points.slice(0, 2) })).toBe("");
  // A view box twice as wide doubles the sizes in its units.
  expect(mapSizes({ ...map, w: map.w * 2 }, false).main).toBeCloseTo(mapSizes(map, false).main * 2);
  // Labels drawn at the form's caption size: 25 canvas pixels on an 800 wide TV map, 13 on a 340 wide phone one.
  expect(mapSizes(map, false).font).toBeCloseTo((25 * map.w) / 800);
  expect(mapSizes(map, true).font).toBeCloseTo((13 * map.w) / 340);
  // Within the card's 4 KB.
  expect(JSON.stringify(map).length).toBeLessThan(4096);
});

test("reduced motion: the head's move and the crossfade run on --motion-panel (0 under reduce); the bar keeps its time", () => {
  const css = readFileSync(new URL("../screens/player.css", import.meta.url), "utf8");
  const tokens = readFileSync(new URL("../theme/tokens.css", import.meta.url), "utf8");
  expect(tokens).toMatch(/prefers-reduced-motion: reduce\) \{\s*:root \{[^}]*--motion-panel: 0ms;/);
  const rule = (sel: string) => css.match(new RegExp(`(^|\\n)${sel.replace(/[.()]/g, "\\$&")} \\{([^}]*)\\}`))?.[2] ?? "";
  expect(rule(".ld-body")).toMatch(/transition: left var\(--motion-panel\) var\(--ease\), top var\(--motion-panel\) var\(--ease\), transform var\(--motion-panel\)/);
  expect(rule(".dk-card")).toContain("animation: dk-in var(--motion-panel)");
  expect(rule(".dk-card.out")).toContain("animation: dk-out var(--motion-panel)");
  // The bar's length is the card's own dwell (set inline), never the motion token.
  expect(rule(".dk-bar i")).toContain("animation: dk-time linear both");
  expect(rule(".dk-bar i")).not.toContain("motion-panel");
});

test("a label that would run past the map's right edge goes left of its dot", () => {
  const box = { x: 0, y: 0, w: 400, h: 200, land: [], points: [], route: false };
  const size = { font: 20, dx: 10 };
  expect(labelLeft(box, 100, "Filmed in Los Angeles", size)).toBe(false);
  expect(labelLeft(box, 300, "Filmed in Los Angeles", size)).toBe(true);
});
