/** Links a bare `<video>` plays, which the page must play too: a playlist its host lets no page read, where the
 * browser has HLS of its own, and a link whose addon names only headers every browser sends by itself. */
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, type Offered, serveNetwork } from "./fixture";

const file = (name: string) => readFileSync(join(import.meta.dirname, name));
// Not one CORS header.
const FILES: Record<string, [string, Buffer]> = {
  "/film.webm": ["video/webm", file("film.webm")],
  "/native.m3u8": ["application/vnd.apple.mpegurl", file("native.m3u8")],
  "/native-init.mp4": ["video/mp4", file("native-init.mp4")],
  "/native.m4s": ["video/mp4", file("native.m4s")],
};
let server: Server;
let host = "";

test.beforeAll(async () => {
  server = createServer((req, res) => {
    const found = FILES[req.url ?? ""];
    if (!found) return void res.writeHead(404).end();
    const [type, body] = found;
    const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
    const from = Number(range?.[1] ?? 0);
    const to = range?.[2] ? Math.min(Number(range[2]), body.length - 1) : body.length - 1;
    res.writeHead(range ? 206 : 200, {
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

async function watch(page: Page, streams: Offered[]) {
  await serveNetwork(page.context(), streams);
  await firstRun(page);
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

const played = (page: Page) => expect.poll(() => page.evaluate(() => (window as { played?: string }).played), { timeout: 40_000 });

test("a playlist no page may read plays where the browser has HLS of its own", async ({ page, browserName }) => {
  test.skip(browserName === "firefox", "Firefox has no HLS of its own");
  await watch(page, [`${host}/native.m3u8`]);
  await played(page).toBe(`${host}/native.m3u8`);
});

test("headers every browser sends by itself do not hide a link", async ({ page }) => {
  const row = { url: `${host}/film.webm`, title: "1080p", behaviorHints: { notWebReady: true, proxyHeaders: { request: { "User-Agent": "Mozilla/5.0", Accept: "*/*" } } } };
  await watch(page, [row]);
  await played(page).toBe(`${host}/film.webm`);
});
