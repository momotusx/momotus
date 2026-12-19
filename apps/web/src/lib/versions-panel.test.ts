import { expect, test } from "bun:test";
import type { LargerHidden } from "../core/generated/LargerHidden";
import type { VersionRow } from "../core/generated/VersionRow";
import { emptiedLine, filterRows, footLine, holdOrder, openFilter, panelFilters, panelRows, sharedBy, showingLine } from "./versions-panel";

const row = (key: string, more: Partial<VersionRow> = {}): VersionRow =>
  ({ key, quality: "1080p", features: [], sizeBytes: 2 * 1024 ** 3, status: { kind: "torrent", seeds: 40 }, kind: "torrent", pick: false, ...more }) as VersionRow;
const GB = 1024 ** 3;
const hidden = (more: Partial<LargerHidden> = {}): LargerHidden => ({ count: 3, overBytes: 10 * GB, byQuality: { uhd: 3, fhd: 0, hd: 0, other: 0 }, direct: 0, ...more });
const snap = (more: Record<string, unknown> = {}) => ({
  recommended: row("b", { pick: true }),
  rows: [row("a", { quality: "4K" }), row("b", { pick: true }), row("c"), row("d", { quality: "720p", kind: "direct", status: { kind: "direct" } })],
  sections: [
    { quality: "uhd" as const, keys: ["a"] },
    { quality: "fhd" as const, keys: ["b", "c"] },
    { quality: "hd" as const, keys: ["d"] },
  ],
  plugins: { rows: [row("p")], pending: false },
  archive: { rows: [], pending: false },
  largerHidden: null as LargerHidden | null,
  ...more,
});

test("2.3: every row once, in the core's order, plugins after", () => {
  expect(panelRows(snap()).map((r) => r.key)).toEqual(["a", "b", "c", "d", "p"]);
  // A pick no row holds leads.
  expect(panelRows(snap({ recommended: row("z") })).map((r) => r.key)).toEqual(["z", "a", "b", "c", "d", "p"]);
});

test("2.3.3: All and the four qualities always, Direct links only when there are any; an empty quality dimmed", () => {
  const f = panelFilters(snap());
  expect(f.map((x) => [x.label, x.count, x.dim])).toEqual([
    ["All", 5, false],
    ["4K", 1, false],
    ["1080p", 3, false],
    ["720p and below", 1, false],
    ["Other", 0, true],
    ["Direct links", 1, false],
  ]);
  expect(f[2]?.a11y).toBe("1080p, 3 versions");
  const noDirect = snap({ rows: [row("a", { quality: "4K" }), row("b")], plugins: { rows: [], pending: false } });
  expect(panelFilters(noDirect).map((x) => x.id)).not.toContain("direct");
  // A quality the size filter emptied is not dimmed: it opens on its emptied line.
  expect(panelFilters(snap({ largerHidden: hidden({ byQuality: { uhd: 0, fhd: 0, hd: 0, other: 2 } }) })).find((x) => x.id === "other")?.dim).toBe(false);
});

test("2.3.3: opens on the playing quality, else All", () => {
  expect(openFilter(snap(), "c")).toBe("fhd");
  expect(openFilter(snap(), "a")).toBe("uhd");
  expect(openFilter(snap(), "p")).toBe("fhd");
  expect(openFilter(snap(), "nowhere")).toBe("all");
  expect(openFilter(snap(), null)).toBe("all");
  // A section that names the playing version but lists no row of it: All.
  expect(openFilter(snap({ sections: [{ quality: "uhd", keys: ["gone"] }] }), "gone")).toBe("all");
  expect(filterRows(snap(), "fhd").map((r) => r.key)).toEqual(["b", "c", "p"]);
  expect(filterRows(snap(), "direct").map((r) => r.key)).toEqual(["d"]);
});

test("2.3.3: plugin and Archive rows sit under their quality, as the size filter counts them, so Show them fills the filter", () => {
  // The core's section on the row first; else the headline, split as the core splits heights.
  const s = snap({
    plugins: { rows: [row("p4", { quality: "4K" }), row("ps", { quality: "WEB-DL", section: "uhd" } as Partial<VersionRow>)], pending: false },
    archive: { rows: [row("x4", { quality: "4K" }), row("x1", { quality: "1440p" }), row("x7", { quality: "SD" }), row("xo", { quality: "Blu-ray" })], pending: false },
  });
  expect(filterRows(s, "uhd").map((r) => r.key)).toEqual(["a", "p4", "ps", "x4"]);
  expect(filterRows(s, "fhd").map((r) => r.key)).toEqual(["b", "c", "x1"]);
  expect(filterRows(s, "hd").map((r) => r.key)).toEqual(["d", "x7"]);
  expect(filterRows(s, "other").map((r) => r.key)).toEqual(["xo"]);
  expect(openFilter(s, "x4")).toBe("uhd");
  expect(panelFilters(s).find((x) => x.id === "uhd")?.count).toBe(4);
});

test("2.3.6: a quality the size filter emptied keeps its filter and says why", () => {
  const s = snap({ rows: [row("b"), row("c")], sections: [{ quality: "fhd", keys: ["b", "c"] }], recommended: null, plugins: { rows: [], pending: false }, largerHidden: hidden() });
  expect(panelFilters(s).map((x) => [x.id, x.dim])).toEqual([["all", false], ["uhd", false], ["fhd", false], ["hd", true], ["other", true]]);
  expect(emptiedLine(s, "uhd")).toBe("All 3 4K versions are over 10 GB");
  // Mid-sentence words: lower case, and one direct link per version.
  expect(emptiedLine(snap({ ...s, largerHidden: hidden({ count: 2, byQuality: { uhd: 0, fhd: 0, hd: 0, other: 2 } }) }), "other")).toBe("All 2 other versions are over 10 GB");
  expect(emptiedLine(snap({ ...s, largerHidden: hidden({ direct: 3 }) }), "direct")).toBe("All 3 direct link versions are over 10 GB");
  expect(emptiedLine(snap({ largerHidden: hidden({ count: 1, byQuality: { uhd: 1, fhd: 0, hd: 0, other: 0 } }), rows: [row("c")], sections: [] }), "uhd")).toBe("The 4K version is over 10 GB");
  expect(emptiedLine(s, "fhd")).toBeNull();
  expect(emptiedLine(snap(), "uhd")).toBeNull();
  // A filter that still lists versions says nothing, however many of its others are over the cap (the foot does).
  expect(emptiedLine(snap({ largerHidden: hidden({ byQuality: { uhd: 0, fhd: 2, hd: 0, other: 0 } }) }), "fhd")).toBeNull();
});

test("2.4.6: the foot names the count and the cap, only while something is left out", () => {
  expect(footLine(hidden({ count: 11 }))).toBe("11 versions over 10 GB are not listed");
  expect(footLine(hidden({ count: 1, overBytes: 2 * GB }))).toBe("1 version over 2 GB is not listed");
  expect(footLine(null)).toBeNull();
  expect(footLine(hidden({ count: 0 }))).toBeNull();
});

test("2.3.4: Shared by is the people count, else the kind", () => {
  expect(sharedBy(row("a", { status: { kind: "torrent", seeds: 1204 } }))).toEqual({ text: "1,204", spoken: "shared by 1,204 people" });
  expect(sharedBy(row("a", { kind: "direct", status: { kind: "direct" } })).text).toBe("Direct link");
  expect(sharedBy(row("a", { kind: "debrid", status: { kind: "ready", service: null } })).text).toBe("Debrid");
});

test("the order a panel showed holds; newcomers go after it in the core's order", () => {
  const seen: string[] = [];
  const keys = (rs: VersionRow[]) => rs.map((r) => r.key);
  expect(keys(holdOrder([row("a"), row("b"), row("c")], seen))).toEqual(["a", "b", "c"]);
  // The core reranks and finds two more.
  expect(keys(holdOrder([row("n1"), row("c"), row("b"), row("n2"), row("a")], seen))).toEqual(["a", "b", "c", "n1", "n2"]);
  // A row gone stays gone; the rest keep their places.
  expect(keys(holdOrder([row("n2"), row("a"), row("c")], seen))).toEqual(["a", "c", "n2"]);
});

test("2.4.5: while Show them lists them, the foot names the cap; nothing otherwise or with no cap", () => {
  expect(showingLine(true, 10 * GB)).toBe("Versions over 10 GB are listed");
  expect(showingLine(false, 10 * GB)).toBeNull();
  expect(showingLine(true, null)).toBeNull();
});
