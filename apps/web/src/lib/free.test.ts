import { afterAll, expect, test } from "bun:test";
import type { DefaultAddonInfo } from "../core/generated/DefaultAddonInfo";
import { addFreeFilms, offHere } from "./free";

const mode = process.env.MODE;
afterAll(() => void (process.env.MODE = mode));

const addons = [
  { key: "cinemeta", group: "catalogs" },
  { key: "torrentio", group: "streams" },
  { key: "turkcealtyazi", group: "subtitles" },
] as DefaultAddonInfo[];

test("only the page build starts with what it cannot use off and adds the free films at the top", async () => {
  const sent: unknown[] = [];
  const op = async (name: string, fields: unknown) => void sent.push([name, fields]);

  process.env.MODE = "production";
  expect([...offHere(addons)]).toEqual([]);
  await addFreeFilms(op, "https://site.example");
  expect(sent).toEqual([]);

  process.env.MODE = "page";
  expect([...offHere(addons)]).toEqual(["torrentio", "turkcealtyazi"]);
  await addFreeFilms(op, "https://site.example");
  const url = "https://site.example/free/manifest.json";
  expect(sent).toEqual([
    ["installAddon", { url }],
    ["moveAddon", { url, to: 0 }],
  ]);
});

test("first run ends without the site's own files", async () => {
  process.env.MODE = "page";
  await addFreeFilms(() => Promise.reject(new Error("404")), "https://site.example");
});
