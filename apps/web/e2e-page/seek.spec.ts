/** Seek, resume and progress in the page: a three minute film on a host that gives no CORS permission. */
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, serveNetwork } from "./fixture";

const SECONDS = 180;
/** The film host stops serving ranges: the same link, a poorer host. */
let rangeless = false;
let broken = false;
let dropped = false;
let film: Buffer;
let server: Server;
let host = "";
/** Responses of the film host still being sent, each by what asked for it. */
const open = new Set<string>();

// A three minute film, and a few reloads of the core.
test.describe.configure({ timeout: 240_000 });
test.afterEach(() => void (rangeless = broken = dropped = false));

test.beforeAll(async () => {
  const dir = mkdtempSync(join(tmpdir(), "page-seek-"));
  const file = join(dir, "long.webm");
  execFileSync("ffmpeg", [
    ...["-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=10", "-f", "lavfi", "-i", "sine", "-t", String(SECONDS)],
    ...["-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8", "-b:v", "300k", "-g", "20", "-c:a", "libopus", "-b:a", "32k", file],
  ]);
  film = readFileSync(file);
  rmSync(dir, { recursive: true });
  // `/slow.webm` trickles the film (about 100 s for all of it).
  server = createServer((req, res) => {
    // Once `broken`, `/breaks.webm` gives the film's start without ranges, then nothing: a link that drops for good.
    const breaks = broken && req.url?.startsWith("/breaks.webm");
    if (breaks && dropped) return void res.destroy();
    const ranges = !rangeless && !breaks;
    const slow = req.url === "/slow.webm";
    const range = ranges ? /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "") : null;
    const from = Number(range?.[1] ?? 0);
    const to = range?.[2] ? Math.min(Number(range[2]), film.length - 1) : film.length - 1;
    res.writeHead(range ? 206 : 200, {
      "content-type": "video/webm",
      "content-length": to - from + 1,
      ...(ranges && { "accept-ranges": "bytes" }),
      ...(range && { "content-range": `bytes ${from}-${to}/${film.length}` }),
    });
    const asked = `${Date.now()} origin=${req.headers.origin} ${req.headers.range}`;
    open.add(asked);
    let at = from;
    const timer = setInterval(
      () => {
        if (breaks && at >= 256 * 1024) return void ((dropped = true), res.destroy());
        if (at > to) return void res.end();
        const end = Math.min(at + (slow ? 8 * 1024 : 256 * 1024), to + 1);
        res.write(film.subarray(at, end));
        at = end;
      },
      slow ? 100 : 5,
    );
    res.on("close", () => {
      clearInterval(timer);
      open.delete(asked);
    });
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  host = `http://${FILM_HOST}:${(server.address() as { port: number }).port}`;
});
test.afterAll(() => {
  server.closeAllConnections();
  server.close();
});

const video = (page: Page) =>
  page.evaluate(() => {
    const v = document.querySelector<HTMLVideoElement>("video.video");
    return { at: v?.currentTime ?? -1, paused: v?.paused ?? true, error: v?.error?.code ?? null };
  });
const at = async (page: Page) => (await video(page)).at;
const playing = (page: Page, from: number) => expect.poll(() => at(page), { timeout: 30_000 }).toBeGreaterThan(from);

const playButton = (page: Page) => page.getByRole("link", { name: /^(Play|Watch|Resume)/ }).or(page.getByRole("button", { name: /^(Play|Watch|Resume)/ })).first();

/** From Home to the film playing. */
async function watch(page: Page) {
  await page.getByRole("link", { name: FILM.name }).first().click();
  await playButton(page).click();
  await playing(page, 0.5);
}

/** A click on the bar, as far along as `second` is. */
async function seekTo(page: Page, second: number) {
  await page.mouse.move(200, 200);
  await page.mouse.move(220, 220);
  const bar = page.getByRole("slider", { name: "Position" });
  const box = (await bar.boundingBox()) as { width: number; height: number };
  await bar.click({ position: { x: (box.width * second) / SECONDS, y: box.height / 2 } });
  await expect.poll(() => at(page)).toBeGreaterThan(second - 5);
}

/** The page loaded anew: Continue Watching's card on Home goes straight on into the film. */
async function reopen(page: Page, name = FILM.name) {
  await page.goto("/");
  await expect(page.getByText("Continue Watching").first()).toBeVisible({ timeout: 30_000 });
  await page.getByRole("link", { name }).first().click();
  await playing(page, 0.5);
}

/** Reloaded, the film goes on from `second`. */
async function resumesAt(page: Page, second: number) {
  await reopen(page);
  await playing(page, second - 10);
  expect(await at(page)).toBeLessThan(second + 30);
}

test("the bar and the keys seek, also where nothing is loaded yet; pause holds; a reload resumes there", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/slow.webm`]);
  await firstRun(page);
  await watch(page);
  await seekTo(page, 100);
  await playing(page, 101);
  await page.keyboard.press("k");
  await expect.poll(async () => (await video(page)).paused).toBe(true);
  const held = await at(page);
  await page.waitForTimeout(1000);
  expect(await at(page)).toBe(held);
  await page.keyboard.press("k");
  await playing(page, held + 0.5);
  await expect.poll(async () => (await video(page)).paused).toBe(false);
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => at(page)).toBeGreaterThan(held + 8);
  await page.waitForTimeout(6000);
  await resumesAt(page, held + 15);
});

test("a tab reloaded just after a seek keeps the new place", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/film.webm`]);
  await firstRun(page);
  await watch(page);
  // The first report is saved at once; the next one would wait five seconds.
  await page.waitForTimeout(6000);
  await seekTo(page, 120);
  await page.waitForTimeout(300);
  await resumesAt(page, 120);
});

test("a film paused and left long after keeps its place", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/film.webm`]);
  await firstRun(page);
  await watch(page);
  // The first seek is saved at once, the second only later.
  await seekTo(page, 60);
  await seekTo(page, 130);
  await page.keyboard.press("k");
  await expect.poll(async () => (await video(page)).paused).toBe(true);
  await page.waitForTimeout(7000);
  // A tab that dies says nothing: only what is saved by now counts.
  await page.evaluate(() => window.addEventListener("beforeunload", (e) => e.stopImmediatePropagation(), true));
  await resumesAt(page, 130);
});

test("a host without ranges does not lose the place it cannot reach", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/film.webm`]);
  await firstRun(page);
  await watch(page);
  await seekTo(page, 90);
  await playing(page, 91);
  rangeless = true;
  await reopen(page);
  // Long enough for a report to be saved.
  await page.waitForTimeout(7000);
  rangeless = false;
  await resumesAt(page, 90);
});

test("the next source starts from the place the one before could not reach", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/breaks.webm?1`, `${host}/film.webm`]);
  await firstRun(page);
  await watch(page);
  await seekTo(page, 90);
  await playing(page, 91);
  await page.waitForTimeout(6000);
  broken = true;
  // A new address of the same file, as links get: Firefox would play the old one from its cache.
  await serveNetwork(context, [`${host}/breaks.webm?2`, `${host}/film.webm`]);
  await reopen(page);
  await expect.poll(() => page.evaluate(() => document.querySelector<HTMLVideoElement>("video.video")?.currentSrc), { timeout: 90_000 }).toContain("/film.webm");
  expect(dropped).toBe(true);
  await playing(page, 80);
});

test("two films in a row leave no video and no request behind", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/slow.webm`]);
  await firstRun(page);
  // A request of an earlier test's closed page is not this test's.
  open.clear();
  for (let i = 0; i < 2; i++) {
    await watch(page);
    // Back to Home inside the page: a reload would clean up by itself.
    await page.goBack();
    await page.goBack();
    await expect(page.locator("video.video")).toHaveCount(0);
    await expect.poll(() => [...open], { timeout: 10_000 }).toEqual([]);
  }
});

const SHOW = { id: "tt0000001", type: "series", name: "The Show" };

test("a finished episode counts as watched and the next one is offered", async ({ context, page }) => {
  await serveNetwork(context);
  const videos = [1, 2].map((episode) => ({ id: `${SHOW.id}:1:${episode}`, title: `Part ${episode}`, season: 1, episode, released: "2001-01-01T00:00:00.000Z" }));
  await context.route(
    (u) => u.hostname === "v3-cinemeta.strem.io",
    (route) => {
      const path = new URL(route.request().url()).pathname;
      const body = path.endsWith("/manifest.json")
        ? { id: "fixture.show", version: "1.0.0", name: "Cinemeta", description: "fixture", types: ["series"], idPrefixes: ["tt"], resources: ["catalog", "meta", "stream"], catalogs: [{ type: "series", id: "top", name: "Popular" }] }
        : path.startsWith("/catalog/series/top")
          ? { metas: path.includes("skip=") ? [] : [SHOW] }
          : path.startsWith("/meta/series/")
            ? { meta: { ...SHOW, videos } }
            : path.startsWith("/stream/series/")
              ? { streams: [{ url: `${host}/film.webm`, name: "Fixture", title: "1080p" }] }
              : {};
      return route.fulfill({ headers: { "access-control-allow-origin": "*" }, contentType: "application/json", body: JSON.stringify(body) });
    },
  );
  await firstRun(page);
  await page.getByRole("link", { name: SHOW.name }).first().click();
  await playButton(page).click();
  await playing(page, 0.5);
  await seekTo(page, SECONDS - 4);
  // The episode ends and the next one starts by itself.
  await expect(page).toHaveURL(/1(:|%3A)2/, { timeout: 40_000 });
  await playing(page, 0.5);
  await reopen(page, SHOW.name);
  await expect(page).toHaveURL(/1(:|%3A)2/);
});
