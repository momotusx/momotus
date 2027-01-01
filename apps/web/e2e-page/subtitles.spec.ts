/** Subtitles in the page: the core reads an addon's file in its Worker and the page asks for it by message, so the
 * `<track>` gets a `blob:` address. Core logos come the same way. */
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { type BrowserContext, expect, type Page, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, serveNetwork } from "./fixture";

const film = readFileSync(join(import.meta.dirname, "film.webm"));
const srt = (text: string) => `1\n00:00:00,000 --> 00:10:00,000\n${text}\n`;
let server: Server;
let host = "";

test.beforeAll(async () => {
  // The film gives no CORS permission; the subtitle files do, but for `/closed/`.
  server = createServer((req, res) => {
    const url = req.url ?? "";
    if (url === "/film.webm") {
      res.writeHead(200, { "content-type": "video/webm", "content-length": film.length });
      return void res.end(film);
    }
    res.writeHead(200, { "content-type": "application/x-subrip", ...(!url.startsWith("/closed/") && { "access-control-allow-origin": "*" }) });
    res.end(srt(url.includes("spa") ? "Spanish line" : "English line"));
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  host = `http://${FILM_HOST}:${(server.address() as { port: number }).port}`;
});
test.afterAll(() => {
  server.closeAllConnections();
  server.close();
});

/** The fixture's Cinemeta also answers subtitles: `files` are `[lang, path]` on the film host. */
async function serve(context: BrowserContext, files: [string, string][]) {
  await serveNetwork(context, [`${host}/film.webm`]);
  const json = (body: unknown) => ({ contentType: "application/json", headers: { "access-control-allow-origin": "*" }, body: JSON.stringify(body) });
  // The core's own subtitle source: out of reach, as a host without CORS is.
  await context.route(/turkcealtyazi/, (route) => route.abort());
  await context.route("https://v3-cinemeta.strem.io/manifest.json", (route) =>
    route.fulfill(json({ id: "fixture.subs", version: "1.0.0", name: "Cinemeta", description: "fixture", types: ["movie"], idPrefixes: ["tt"], resources: ["catalog", "meta", "stream", "subtitles"], catalogs: [{ type: "movie", id: "top", name: "Popular" }] })),
  );
  await context.route("https://v3-cinemeta.strem.io/subtitles/**", (route) => route.fulfill(json({ subtitles: files.map(([lang, path], i) => ({ id: String(i), lang, url: `${host}${path}` })) })));
}

/** From Home to the film playing, looped: it is 6 s long. */
async function watch(page: Page) {
  await page.getByRole("link", { name: FILM.name }).first().click();
  await page.getByRole("link", { name: /^(Play|Watch)/ }).or(page.getByRole("button", { name: /^(Play|Watch)/ })).first().click();
  await expect.poll(() => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0), { timeout: 30_000 }).toBeGreaterThan(0);
  await page.evaluate(() => {
    const v = document.querySelector("video") as HTMLVideoElement;
    v.loop = true;
  });
}

const lines = (page: Page) => page.evaluate(() => Array.from(document.querySelectorAll(".cues .cue"), (el) => el.textContent));
const sources = (page: Page) => page.evaluate(() => Array.from(document.querySelectorAll("video track"), (t) => (t.getAttribute("src") ?? "").split(":")[0]));

async function openPicker(page: Page) {
  await page.mouse.move(200, 200);
  const subs = page.locator('[data-f="player:subs"]');
  if (!(await page.locator(".smenu").count())) await subs.dispatchEvent("click");
  await page.locator('[data-f="menu:second"]').dispatchEvent("click");
}

test("an addon's subtitles show, switch, shift, take a second line and turn off", async ({ context, page }) => {
  await serve(context, [
    ["eng", "/eng.srt"],
    ["spa", "/spa.srt"],
  ]);
  await firstRun(page);
  await watch(page);
  await expect.poll(() => lines(page), { timeout: 30_000 }).toEqual(["English line"]);
  expect(await sources(page)).toEqual(["blob"]);

  // The first line switches, and back.
  await openPicker(page);
  await page.locator('[data-f="sub:line1"]').click();
  await page.locator('[data-f="sublang:es"]').click();
  await expect.poll(() => lines(page)).toEqual(["Spanish line"]);
  await openPicker(page);
  await page.locator('[data-f="sub:line1"]').click();
  await page.locator('[data-f="sublang:en"]').click();
  await expect.poll(() => lines(page)).toEqual(["English line"]);

  // The second line, then its timing.
  await openPicker(page);
  await page.locator('[data-f="sub:line2"]').click();
  await page.locator('[data-f="sublang:es"]').click();
  await expect.poll(() => lines(page)).toEqual(["Spanish line", "English line"]);
  expect(await sources(page)).toEqual(["blob", "blob"]);
  const starts = () => page.evaluate(() => [1, 2].map((n) => document.querySelector<HTMLTrackElement>(`video track[data-line="${n}"]`)?.track.cues?.[0]?.startTime ?? -1));
  await openPicker(page);
  await page.locator('[data-f="sub:line2"]').click();
  await page.locator('[data-f="subopen:es"]').click();
  await page.locator('[data-f="sub:later"]').click();
  await expect.poll(starts).toEqual([0, expect.closeTo(0.1, 3)]);

  // Off: both lines and their files leave.
  await page.keyboard.press("Escape");
  await page.locator('[data-f="sub:line1"]').click();
  await page.locator('[data-f="sub:off"]').click();
  await expect.poll(() => lines(page)).toEqual([]);
  await expect(page.locator('video track[data-line="1"]')).toHaveCount(0);
});

test("a subtitle host without CORS fails quietly with the usual words", async ({ context, page }) => {
  await serve(context, [["eng", "/closed/eng.srt"]]);
  await firstRun(page);
  await watch(page);
  await expect(page.locator(".toast.quiet")).toHaveText("Subtitles could not be loaded", { timeout: 30_000 });
  await expect(page.locator(".toast.bad")).toHaveCount(0);
  await expect.poll(() => lines(page)).toEqual([]);
});

test("the core's logos load from the page", async ({ context, page }) => {
  await serveNetwork(context);
  await firstRun(page);
  await page.goto("/recommended-addons");
  const logos = () => page.evaluate(() => Array.from(document.images, (i) => [i.src.split(":")[0], i.naturalWidth > 0] as const).filter(([scheme]) => scheme === "blob"));
  await expect.poll(async () => (await logos()).length, { timeout: 30_000 }).toBeGreaterThan(0);
  expect((await logos()).every(([, loaded]) => loaded)).toBe(true);
  expect(await page.locator('img[src^="http://127.0.0.1:1/"]').count()).toBe(0);
});
