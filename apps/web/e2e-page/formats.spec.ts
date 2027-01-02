/** What the page plays and where it goes when it cannot: HLS by the core's word for the format, MKV where the
 * browser opens it, sound the browser cannot decode, no referrer, and the next version after a link that never
 * played. */
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, type Offered, serveNetwork } from "./fixture";

const file = (name: string) => readFileSync(join(import.meta.dirname, name));
// `/cors/...` gives every origin permission, every other path none. A playlist has no extension in its address.
const FILES: Record<string, [string, Buffer]> = {
  "/film.webm": ["video/webm", file("film.webm")],
  "/film.mkv": ["video/x-matroska", file("film.mkv")],
  "/mute.mp4": ["video/mp4", file("mute.mp4")],
  "/ac3.mp4": ["video/mp4", file("ac3.mp4")],
  "/hevc.mp4": ["video/mp4", file("hevc.mp4")],
  "/playlist": ["application/vnd.apple.mpegurl", file("hls.m3u8")],
  "/blocked.m3u8": ["application/vnd.apple.mpegurl", file("hls.m3u8")],
  "/hls.m4s": ["video/mp4", file("hls.m4s")],
};
let server: Server;
let host = "";
const asked: { path: string; referer?: string }[] = [];

test.beforeAll(async () => {
  server = createServer((req, res) => {
    const path = req.url ?? "";
    asked.push({ path, referer: req.headers.referer });
    const cors = path.startsWith("/cors/");
    const found = FILES[cors ? path.slice(5) : path];
    const head: Record<string, string | number> = cors ? { "access-control-allow-origin": "*", "access-control-allow-headers": "*", "access-control-expose-headers": "*" } : {};
    if (req.method === "OPTIONS") return void res.writeHead(204, head).end();
    if (!found) return void res.writeHead(404, head).end();
    const [type, body] = found;
    const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
    const from = Number(range?.[1] ?? 0);
    const to = range?.[2] ? Math.min(Number(range[2]), body.length - 1) : body.length - 1;
    res.writeHead(range ? 206 : 200, {
      ...head,
      "content-type": type,
      "accept-ranges": "bytes",
      "content-length": to - from + 1,
      ...(range && { "content-range": `bytes ${from}-${to}/${body.length}` }),
    });
    res.end(body.subarray(from, to + 1));
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  host = `http://${FILM_HOST}:${(server.address() as { port: number }).port}`;
});
test.afterAll(() => {
  server.closeAllConnections();
  server.close();
});
test.beforeEach(() => void (asked.length = 0));

const release = (path: string, name: string): Offered => ({ url: host + path, title: `Night of the Living Dead 1968 ${name}` });
const FIRST = "720p WEB-DL x264-AAA";
const SECOND = "480p WEBRip x264-BBB";

async function pressPlay(page: Page) {
  await page.getByRole("link", { name: FILM.name }).first().click();
  await page.evaluate(() => {
    document.addEventListener(
      "timeupdate",
      (e) => {
        const v = e.target as HTMLVideoElement;
        if (v.currentTime > 2) (window as { played?: string }).played ??= v.currentSrc;
      },
      true,
    );
  });
  await page.getByRole("link", { name: /^(Play|Watch)/ }).or(page.getByRole("button", { name: /^(Play|Watch)/ })).first().click();
}

/** The link that ran past 2 s: the file's own address, or a `blob:` one where hls.js feeds the element. */
const played = (page: Page) => expect.poll(() => page.evaluate(() => (window as { played?: string }).played), { timeout: 40_000 });

async function watch(page: Page, streams: Offered[]) {
  await serveNetwork(page.context(), streams);
  await firstRun(page);
  await pressPlay(page);
}

test("a dead link moves on to the title's next version", async ({ page }) => {
  await watch(page, [release("/gone.webm", FIRST), release("/film.webm", SECOND)]);
  await played(page).toBe(`${host}/film.webm`);
  expect(asked.map((a) => a.path)).toContain("/gone.webm");
});

test("after the last version the card says it, and nothing is tried again", async ({ page }) => {
  await watch(page, [release("/gone.webm", FIRST), release("/gone-too.webm", SECOND)]);
  await expect(page.getByText("The source could not be reached").first()).toBeVisible({ timeout: 40_000 });
  const count = asked.length;
  await page.waitForTimeout(3000);
  expect(asked.length).toBe(count);
  expect(asked.map((a) => a.path)).toEqual(expect.arrayContaining(["/gone.webm", "/gone-too.webm"]));
});

test("a playlist is known by what it holds, not by its address", async ({ page }) => {
  await watch(page, [release("/cors/playlist", FIRST)]);
  await played(page).toMatch(/^blob:/);
});

// hls.js needs permission to read a playlist, and Chromium's own HLS does not play this one without it.
test("a playlist nobody here may read moves on to the next version", async ({ page }) => {
  await watch(page, [release("/blocked.m3u8", FIRST), release("/film.webm", SECOND)]);
  await played(page).toBe(`${host}/film.webm`);
  expect(asked.map((a) => a.path)).toContain("/blocked.m3u8");
});

test("sound the browser cannot decode is not played silent", async ({ page }) => {
  await watch(page, [release("/ac3.mp4", "720p WEB-DL AAC x264-AAA"), release("/film.webm", SECOND)]);
  await played(page).toBe(`${host}/film.webm`);
  expect(asked.map((a) => a.path)).toContain("/ac3.mp4");
});

test("a picture the browser cannot decode is not played as sound alone", async ({ page, browserName }) => {
  test.skip(browserName === "firefox", "Firefox decodes HEVC where the system has a decoder");
  await watch(page, [release("/hevc.mp4", FIRST), release("/film.webm", SECOND)]);
  await played(page).toBe(`${host}/film.webm`);
  expect(asked.map((a) => a.path)).toContain("/hevc.mp4");
});

test("a film with no sound plays, and its host is told no referrer", async ({ page }) => {
  await watch(page, [release("/mute.mp4", FIRST), release("/film.webm", SECOND)]);
  await played(page).toBe(`${host}/mute.mp4`);
  expect(asked.filter((a) => a.referer)).toEqual([]);
});

test("an MKV is offered where the browser opens one", async ({ page }) => {
  await watch(page, [release("/film.mkv", `${FIRST}.mkv`)]);
  await played(page).toBe(`${host}/film.mkv`);
});
