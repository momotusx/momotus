import { expect, test } from "bun:test";
import type { HomeRow } from "../core/generated/HomeRow";
import type { Tile } from "../core/generated/Tile";
import { continueFirst, firstAsk, prepareKey, resumeOf } from "./prepare";

const tile = (id: string, videoId: string | null) => ({ id, kind: "series", videoId }) as Tile;
const row = (rowId: string, ...tiles: Tile[]) => ({ rowId, tiles }) as HomeRow;

test("Home asks for Continue Watching's first item only", () => {
  const rows = [row("continue-watching", tile("tt1", "tt1:1:2"), tile("tt2", "tt2:1:1")), row("a:movie:top", tile("tt3", null))];
  expect(continueFirst(rows)).toEqual({ kind: "series", itemId: "tt1", videoId: "tt1:1:2" });
  expect(continueFirst(rows.slice(1))).toBeNull();
  expect(continueFirst([row("continue-watching", tile("tt1", null))])).toBeNull();
  expect(continueFirst([])).toBeNull();
});

test("a title page asks for its resume only", () => {
  const resume = { videoId: "tt1", label: "Resume", resumeMs: 60_000, leftMs: null };
  expect(resumeOf("movie", "tt1", resume)).toEqual({ kind: "movie", itemId: "tt1", videoId: "tt1" });
  expect(resumeOf("movie", "tt1", { ...resume, resumeMs: null })).toBeNull();
  expect(resumeOf("movie", "tt1", null)).toBeNull();
});

test("one key per target, none for nothing", () => {
  const a = { kind: "movie", itemId: "tt1", videoId: "tt1" };
  expect(prepareKey(a)).toBe(prepareKey({ ...a }));
  expect(prepareKey(a)).not.toBe(prepareKey({ ...a, videoId: "tt2" }));
  expect(prepareKey(null)).toBe("");
});

test("each target is asked once, and never on the wasm core", () => {
  const a = { kind: "movie", itemId: "tt-once", videoId: "tt-once" };
  expect(firstAsk(a, true)).toBe(false);
  expect(firstAsk(a, false)).toBe(true);
  expect(firstAsk({ ...a }, false)).toBe(false);
  expect(firstAsk({ ...a, videoId: "tt-other" }, false)).toBe(true);
  expect(firstAsk(null, false)).toBe(false);
});
