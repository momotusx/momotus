/** Why no version plays here, said in the app's own line, and a sound track only the file names. */
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, type Offered, serveNetwork } from "./fixture";

const BROWSER = "These versions can't play in a browser. The app can.";
const FORMAT = "Your browser can't play this version. It may play in the app.";
const NOT_FREE = "This film isn't free to watch here. In the app you can add your own sources.";
const WINDOWS = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36";
const ANDROID = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/140.0 Mobile Safari/537.36";

const TORRENT = { infoHash: "0123456789abcdef0123456789abcdef01234567", title: "1080p" } as unknown as Offered;
const HEADERS = { url: "https://unused.invalid/x.mp4", title: "1080p", behaviorHints: { notWebReady: true, proxyHeaders: { request: { Referer: "https://unused.invalid/" } } } } as unknown as Offered;
const DTS: Offered = { url: "https://unused.invalid/x.mp4", title: "Night of the Living Dead 1968 1080p BluRay x264 DTS-HD MA" };

const status = (page: Page, text: string) => page.getByRole("status").filter({ hasText: text });
const play = `/play/movie/${FILM.id}/${FILM.id}`;

async function start(page: Page, streams: Offered[]) {
  await serveNetwork(page.context(), streams);
  await firstRun(page);
  await page.getByRole("link", { name: FILM.name }).first().click();
}

for (const [name, stream, line, dimmed] of [
  ["a torrent", TORRENT, BROWSER, 1],
  ["a link that needs headers", HEADERS, BROWSER, 0],
  ["sound the browser cannot play", DTS, FORMAT, 1],
] as const) {
  test.describe(name, () => {
    test.use({ userAgent: ANDROID });
    test("says why on the title page, above the versions and in a player opened by its address", async ({ page }) => {
      await start(page, [stream]);
      await expect(status(page, line)).toBeVisible();
      await expect(page.getByRole("link", { name: "Get the app" })).toBeVisible();
      await page.getByRole("link", { name: /^Versions/ }).click();
      await expect(page.locator(".vstatus").filter({ hasText: line })).toBeVisible();
      await expect(page.locator(".vrow.dim")).toHaveCount(dimmed);
      await page.goto(play);
      await expect(page.getByText(line).filter({ visible: true }).first()).toBeVisible();
      await expect(page.getByRole("link", { name: "Get the app" })).toBeVisible();
      await expect(page.getByText("Add a source")).toHaveCount(0);
      await page.screenshot({ path: test.info().outputPath("player.png") });
    });
  });
}

test.describe("on Windows", () => {
  test.use({ userAgent: WINDOWS });
  test("a format has no app to offer: the same engine", async ({ page }) => {
    await start(page, [DTS]);
    await expect(status(page, "Your browser can't play this version.")).toBeVisible();
    await expect(page.getByText("It may play in the app.")).toHaveCount(0);
    await expect(page.locator('a[href="/apps"]')).toHaveCount(0);
    await expect(page.locator('[data-f="title:versions"]')).toHaveAttribute("data-autofocus", "");
    await page.goto(play);
    await expect(page.getByText("Your browser can't play this version.").filter({ visible: true }).first()).toBeVisible();
    await expect(page.locator('a[href="/apps"]')).toHaveCount(0);
    await expect(page.locator('[data-f="player:versions"]')).toHaveAttribute("data-autofocus", "");
  });
});

test.describe("a player opened by its address with no source for the film", () => {
  test.use({ userAgent: ANDROID });
  test("offers the app, never Settings", async ({ page }) => {
    await serveNetwork(page.context());
    await firstRun(page);
    await expect(page.getByRole("link", { name: FILM.name }).first()).toBeVisible();
    await page.goto(play);
    await expect(page.getByText(NOT_FREE).filter({ visible: true }).first()).toBeVisible();
    await expect(page.getByRole("link", { name: "Get the app" })).toBeVisible();
    await expect(page.getByText("Add a source")).toHaveCount(0);
      await page.screenshot({ path: test.info().outputPath("player.png") });
  });
});

test.describe("sound only the file names", () => {
  const FILES: Record<string, [string, Buffer]> = {};
  for (const [name, type] of [["ac3.mp4", "video/mp4"], ["mute.mp4", "video/mp4"], ["film.webm", "video/webm"]] as const) FILES[`/${name}`] = [type, readFileSync(join(import.meta.dirname, name))];
  let server: Server;
  let host = "";
  // Every origin may read this host, so the core can look inside the file.
  test.beforeAll(async () => {
    server = createServer((req, res) => {
      const head: Record<string, string | number> = { "access-control-allow-origin": "*", "access-control-allow-headers": "*", "access-control-expose-headers": "*" };
      const found = FILES[req.url ?? ""];
      if (req.method === "OPTIONS") return void res.writeHead(204, head).end();
      if (!found) return void res.writeHead(404, head).end();
      const [type, body] = found;
      const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
      const from = Number(range?.[1] ?? 0);
      const to = range?.[2] ? Math.min(Number(range[2]), body.length - 1) : body.length - 1;
      res.writeHead(range ? 206 : 200, { ...head, "content-type": type, "accept-ranges": "bytes", "content-length": to - from + 1, ...(range && { "content-range": `bytes ${from}-${to}/${body.length}` }) });
      res.end(body.subarray(from, to + 1));
    });
    await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
    host = `http://${FILM_HOST}:${(server.address() as { port: number }).port}`;
  });
  test.afterAll(() => {
    server.closeAllConnections();
    server.close();
  });

  const release = (file: string, name: string): Offered => ({ url: `${host}/${file}`, title: `Night of the Living Dead 1968 ${name}` });
  const played = (page: Page) => expect.poll(() => page.evaluate(() => (window as { played?: string }).played), { timeout: 40_000 });
  async function watch(page: Page, first: string) {
    await start(page, [release(first, "720p WEB-DL x264-AAA"), release("film.webm", "480p WEBRip x264-BBB")]);
    await page.evaluate(() => {
      document.addEventListener("timeupdate", (e) => {
        const v = e.target as HTMLVideoElement;
        if (v.currentTime > 2) (window as { played?: string }).played ??= v.currentSrc;
      }, true);
    });
    await page.getByRole("link", { name: /^(Play|Watch)/ }).or(page.getByRole("button", { name: /^(Play|Watch)/ })).first().click();
  }

  test("is not played silent", async ({ page }) => {
    await watch(page, "ac3.mp4");
    await played(page).toBe(`${host}/film.webm`);
  });

  test("and a film with no sound track plays", async ({ page }) => {
    await watch(page, "mute.mp4");
    await played(page).toBe(`${host}/mute.mp4`);
  });
});
