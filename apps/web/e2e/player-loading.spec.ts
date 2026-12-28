/** The player's loading layer (plans/player-polish.md 1.2), on a core of its
 * own: a local addon names three films, "Loading Logo" with a logo that has
 * transparent margins (so the trim shows) and "Loading Name" with none (its
 * name fills), each with one link that holds its first byte until the test
 * lets it go (under the core's 8 s probe limit), and "Loading Stall", whose
 * link sends its first bytes and then holds the rest: the core is ready, the
 * player has the URL, and no frame comes. While it holds, the core's
 * own `start` is what the page shows; the proxy only watches it
 * (e2e/patch.ts). The proxy writes `start` only for what this bridge cannot
 * reach: a torrent's stages and their words (the e2e bridge has no torrent
 * engine, and a link's start says no words: its one `opening` sample comes
 * before 3 s) and a fill that would go back (the core never sends one). A
 * stall is the element's own `waiting` event. Muted, headless. */

import { type Browser, expect, type Page, test } from "./fixture";
import type { ChildProcess } from "node:child_process";
import { createServer, get, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { Client, cleanup, LOADING_PORT, SHOTS, startBridge, startIfPaused } from "./core";
import { drawnContrast, WHITE_PNG } from "./contrast";
import { CREW, EPISODE, RECEPTION, view, WHERE } from "./deck-samples";
import { patchedContext } from "./patch";
import { NAME, startSource } from "./source";
import type { DeckView } from "../src/core/generated/DeckView";

// 800x310 with its drawn box at (196, 9), 417x292, as the frames' title logo (design/exploration/v3/src/data.ts).
const LOGO =
  '<svg xmlns="http://www.w3.org/2000/svg" width="800" height="310"><rect x="196" y="9" width="417" height="292" rx="36" fill="#3ddc5a"/><text x="404.5" y="186" font-family="sans-serif" font-size="92" font-weight="700" text-anchor="middle" fill="#0d3b18">LOGO</text></svg>';
const BACKDROP =
  '<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#3b5b7a"/><stop offset="1" stop-color="#7a5b3b"/></linearGradient></defs><rect width="1280" height="720" fill="url(#g)"/><circle cx="900" cy="300" r="180" fill="#d8c7a0"/></svg>';
const TITLES = { mqlo: "Loading Logo", mqln: "Loading Name", mqls: "Loading Stall" } as const;
// What "Loading Stall" sends before it holds: the file's first bytes, too few for a frame.
const FIRST_BYTES = 3000;

let core: { proc: ChildProcess; data: string } | null = null;
let addon: Server | null = null;
let media: Server | null = null;
// The links wait on this until the test lets them go.
let release = () => {};
let held = Promise.resolve();
const hold = () => {
  held = new Promise((go) => {
    release = go;
  });
};

function loadingAddon(film: string): Promise<Server> {
  const server = createServer((req, res) => {
    const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const url = req.url ?? "";
    const json = (body: unknown) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(body));
    };
    const svg = (body: string) => {
      res.writeHead(200, { "content-type": "image/svg+xml", "access-control-allow-origin": "*" });
      res.end(body);
    };
    if (url === "/manifest.json") {
      return json({ id: "dev.marquee.loading", version: "1.0.0", name: "Loading Fixture", resources: ["meta", "stream"], types: ["movie"], idPrefixes: ["mql"], catalogs: [] });
    }
    const meta = /^\/meta\/movie\/(mql[ons])\.json$/.exec(url);
    if (meta) {
      const id = meta[1] as keyof typeof TITLES;
      return json({ meta: { id, type: "movie", name: TITLES[id], releaseInfo: "2008", background: `${base}/backdrop.svg`, ...(id === "mqlo" ? { logo: `${base}/logo.svg` } : {}) } });
    }
    const stream = /^\/stream\/movie\/(mql[ons])\.json$/.exec(url);
    if (stream) {
      const file = `${TITLES[stream[1] as keyof typeof TITLES].replace(/ /g, ".")}.2008.240p.WEB.VP9.webm`;
      const path = stream[1] === "mqls" ? "stall" : "held";
      return json({ streams: [{ name: "Loading Fixture\n240p", url: `${base}/${path}/${file}`, behaviorHints: { filename: file } }] });
    }
    if (url.startsWith("/stall/")) {
      // The film, its first bytes at once and the rest once the test lets it go.
      get(film, { headers: req.headers.range ? { range: req.headers.range } : {} }, (up) => {
        const parts: Buffer[] = [];
        up.on("data", (c: Buffer) => parts.push(c));
        up.on("end", () => {
          const body = Buffer.concat(parts);
          res.writeHead(up.statusCode ?? 200, up.headers);
          res.write(body.subarray(0, FIRST_BYTES));
          void held.then(() => res.end(body.subarray(FIRST_BYTES)));
        });
      });
      return;
    }
    if (url.startsWith("/held/")) {
      void held.then(() => {
        res.writeHead(302, { location: film });
        res.end();
      });
      return;
    }
    if (url === "/logo.svg") return svg(LOGO);
    if (url === "/backdrop.svg") return svg(BACKDROP);
    res.writeHead(404);
    res.end();
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve(server)));
}

test.beforeAll(async () => {
  media = await startSource(0);
  addon = await loadingAddon(`http://127.0.0.1:${(media.address() as AddressInfo).port}/media/${NAME}`);
  core = await startBridge(LOADING_PORT);
  const c = new Client(`ws://127.0.0.1:${LOADING_PORT}/ws`);
  try {
    await c.req("installAddon", { url: `http://127.0.0.1:${(addon.address() as AddressInfo).port}/manifest.json` });
    await c.req("setPrefs", { patch: { defaultsSeen: 1 } });
  } finally {
    c.close();
  }
});

test.afterEach(() => release());
test.afterAll(() => {
  release();
  if (core) cleanup(core.proc, core.data);
  addon?.close();
  media?.close();
});

type Start = { stage: string; progress: number; caption: string | null };
type Form = "tv" | "desktop" | "phone";
const VIEWPORTS = { tv: { width: 1920, height: 1080 }, desktop: { width: 1440, height: 900 }, phone: { width: 844, height: 390 } };

/** A player page for `id` while its link holds; `starts` is every `start` the core sent, as sent. */
async function open(
  browser: Browser,
  id: keyof typeof TITLES,
  form: Form,
  more: { reducedMotion?: "reduce"; patch?: (view: string, s: Record<string, unknown>) => unknown; white?: boolean; query?: string } = {},
) {
  const starts: Start[] = [];
  const { context, repush, opened } = await patchedContext(browser, LOADING_PORT, { viewport: VIEWPORTS[form], reducedMotion: more.reducedMotion ?? "no-preference" }, (view, s) => {
    if (view === "playback" && s?.start) starts.push(s.start as Start);
    return more.patch ? more.patch(view, s) : s;
  });
  // The brightest still there is behind the loading layer (contrast).
  if (more.white) await context.route("**/backdrop.svg", (r) => r.fulfill({ status: 200, contentType: "image/png", body: WHITE_PNG }));
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(`/play/movie/${id}/${id}?form=${form}${more.query ?? ""}`);
  await mute(page);
  await expect(page.locator(".ld.on")).toBeVisible({ timeout: 30_000 });
  return { context, page, repush, errors, starts, opened };
}

const mute = (page: Page) =>
  page.evaluate(() => {
    const v = document.querySelector("video");
    if (v) v.muted = true;
  });
const fillOf = (page: Page) => page.locator(".ld.on .ld-mark").evaluate((el) => (el as HTMLElement).style.getPropertyValue("--p"));
/** Waits for the fill to ease to where it was asked to (1 s), then shoots. */
const shoot = async (page: Page, name: string) => {
  await page.waitForTimeout(1300);
  await page.screenshot({ path: `${SHOTS}/${name}.png` });
};

test("desktop: the core's start fills the logo under the pick's words; the picture takes over; a stall brings it back", async ({ browser }) => {
  hold();
  const { context, page, errors, starts } = await open(browser, "mqlo", "desktop");
  const layer = page.locator(".ld.on");
  // The logo trimmed to its drawn box, about 40 percent of the width, its faint copy whole under it.
  const solid = layer.locator("img.ld-logo.ld-solid");
  await expect(solid).toBeVisible();
  expect(await solid.getAttribute("src")).toMatch(/^data:image\/png/);
  expect(await solid.evaluate((img: HTMLImageElement) => img.naturalWidth / img.naturalHeight)).toBeCloseTo(417 / 292, 1);
  expect(((await solid.boundingBox())?.width ?? 0) / 1440).toBeCloseTo(0.4, 1);
  await expect(layer.locator("img.ld-logo.ld-faint")).toHaveCSS("opacity", "0.2");
  await expect(layer.locator(".ld-bd")).toHaveCSS("opacity", "0.3");
  // Back and nothing else.
  await expect(page.locator('[data-f="player:leave"]')).toBeVisible();
  await expect(page.locator('[data-f="player:toggle"]')).toHaveCount(0);
  await expect(page.locator(".ptitle h1")).toBeHidden();

  // The core's own start while the link holds (`opening`: the source is open, its first byte on
  // its way): its progress is the fill, its words (none yet) under the pick's line.
  await expect.poll(() => starts.length, { timeout: 5_000 }).toBeGreaterThan(0);
  const last = starts.at(-1) as Start;
  expect(last.stage).toBe("opening");
  // A link counts no bytes, so the core adds no head start of its own: the fill is true to what arrived.
  expect(last.progress).toBeGreaterThanOrEqual(0);
  await expect.poll(() => fillOf(page)).toBe(String(last.progress));
  // The pick's line names no addon (plans/versions-web-spec.md 2).
  await expect(layer.locator(".ld-cap span")).toHaveText([/^Starting [^,]+(, [\d.]+ [KMG]B)?$/, ...(last.caption ? [last.caption] : [])]);
  await expect(layer.locator(".ld-cap")).not.toContainText("Loading Fixture");
  // The words carry a halo over a bright backdrop, and a live region that is always there reads them.
  await expect(layer.locator(".ld-cap")).not.toHaveCSS("text-shadow", "none");
  const status = page.locator('.player-scr > p.sr[role="status"]');
  await expect(status).toHaveText(/^Starting /);
  await expect(status).not.toContainText("Loading Fixture");
  await expect(page.locator('.ld [role="status"]')).toHaveCount(0);
  await shoot(page, "player-loading-desktop");

  // The link answers: the first frame takes over.
  release();
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await mute(page);
  await startIfPaused(page);
  await expect(page.locator(".ld.on")).toHaveCount(0);
  await expect(page.locator(".ptitle h1")).toBeVisible();
  await expect(status).toHaveText("");

  // A stall after the first frame: the layer over the paused frame, no backdrop, no words, the controls usable.
  await page.evaluate(() => document.querySelector("video")?.dispatchEvent(new Event("waiting")));
  await expect(page.locator(".ld.on.stall")).toBeVisible({ timeout: 5_000 });
  await expect(page.locator(".ld.on .ld-bd")).toBeHidden();
  await expect(page.locator(".ld.on .ld-cap span")).toHaveCount(0);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible();
  await page.evaluate(() => document.querySelector("video")?.dispatchEvent(new Event("playing")));
  await expect(page.locator(".ld.on")).toHaveCount(0);
  expect(errors).toEqual([]);
  await context.close();
});

test("desktop: with the URL in and no frame yet, Back stays visible and works past the controls' hide time", async ({ browser }) => {
  hold();
  const { context, page, errors } = await open(browser, "mqls", "desktop");
  // The core is ready and the player has the URL; the frame waits for bytes that do not come.
  await expect.poll(() => page.evaluate(() => !!document.querySelector("video")?.currentSrc), { timeout: 30_000 }).toBe(true);
  await page.waitForTimeout(5_000);
  await expect(page.locator(".ld.on")).toBeVisible();
  expect(await page.evaluate(() => document.querySelector("video")?.readyState)).toBeLessThan(2);
  await expect(page.locator(".player-scr")).not.toHaveClass(/\bidle\b/);
  await expect(page.locator(".ptitle")).toHaveCSS("opacity", "1");
  await expect(page.locator(".ptitle")).toHaveCSS("pointer-events", "auto");
  const back = page.locator('[data-f="player:leave"]');
  await expect(back).toBeVisible();
  await back.click();
  await expect(page).not.toHaveURL(/\/play\//);
  expect(errors).toEqual([]);
  await context.close();
});

test("TV: nothing is focused while it loads, and a title with no logo fills its name", async ({ browser }) => {
  hold();
  const { context, page, errors, starts } = await open(browser, "mqln", "tv");
  const layer = page.locator(".ld.on");
  await expect(layer.locator(".ld-name.ld-solid")).toHaveText("Loading Name");
  await expect(layer.locator(".ld-name.ld-faint")).toHaveCSS("opacity", "0.2");
  await expect(layer.locator("img.ld-logo")).toHaveCount(0);
  await expect.poll(() => starts.length, { timeout: 15_000 }).toBeGreaterThan(0);
  await expect.poll(() => fillOf(page)).toBe(String(starts.at(-1)?.progress));
  // No Back to focus: the remote's Back cancels.
  await expect(page.locator('[data-f="player:leave"]')).toHaveCount(0);
  expect(await page.evaluate(() => document.activeElement?.getAttribute("data-f") ?? null)).toBeNull();
  await shoot(page, "player-loading-name-tv");
  await page.keyboard.press("Escape");
  await expect(page).not.toHaveURL(/\/play\//);
  expect(errors).toEqual([]);
  await context.close();
});

test("TV and phone: the logo at the form's size, Back on the phone", async ({ browser }) => {
  for (const form of ["tv", "phone"] as const) {
    hold();
    const { context, page, errors } = await open(browser, "mqlo", form);
    const solid = page.locator(".ld.on img.ld-logo.ld-solid");
    await expect(solid).toBeVisible();
    const width = (await solid.boundingBox())?.width ?? 0;
    // 40 percent of the width on TV; on the landscape phone the height binds (60 percent of it).
    if (form === "tv") expect(width / 1920).toBeCloseTo(0.4, 1);
    else expect(width).toBeCloseTo(390 * 0.6 * (417 / 292), -1);
    await expect(page.locator('[data-f="player:leave"]')).toHaveCount(form === "phone" ? 1 : 0);
    await shoot(page, `player-loading-${form}`);
    expect(errors).toEqual([]);
    await context.close();
    release();
  }
});

test("reduced motion: no pulse, the fill stays", async ({ browser }) => {
  hold();
  const still = await open(browser, "mqlo", "desktop", { reducedMotion: "reduce" });
  await expect(still.page.locator(".ld.on .ld-mark")).toHaveCSS("animation-name", "none");
  await still.context.close();
  const moving = await open(browser, "mqlo", "desktop");
  await expect(moving.page.locator(".ld.on .ld-mark")).toHaveCSS("animation-name", "ld-pulse");
  await moving.context.close();
});

// What this bridge cannot send: a torrent's start (no torrent engine in the e2e bridge), and a
// progress lower than the last (the core never goes back). The proxy writes `start` for these.
test("a torrent's start: the fill steps with it, its words come under the pick's, and it never goes back", async ({ browser }) => {
  // The link answers at once; the page is told the playback still resolves, with these numbers.
  let start: Start & Record<string, unknown> = { stage: "buffering", peers: 3, haveBytes: 1_700_000, needBytes: 8_400_000, bytesPerS: 900_000, source: 1, sources: 1, progress: 0.2, caption: null };
  const { context, page, repush, errors } = await open(browser, "mqlo", "desktop", { patch: (view, s) => (view === "playback" ? { ...s, phase: "resolving", url: null, start } : s) });
  const layer = page.locator(".ld.on");
  await expect.poll(() => fillOf(page)).toBe("0.2");
  start = { ...start, progress: 0.4 };
  repush("playback");
  await expect.poll(() => fillOf(page)).toBe("0.4");
  await shoot(page, "player-loading-torrent-desktop");
  start = { ...start, progress: 0.6, caption: "Finding peers, 3 so far" };
  repush("playback");
  await expect.poll(() => fillOf(page)).toBe("0.6");
  await expect(layer.locator(".ld-cap span")).toHaveText([/^Starting [^,]+(, [\d.]+ [KMG]B)?$/, "Finding peers, 3 so far"]);
  await shoot(page, "player-loading-wait-desktop");
  start = { ...start, progress: 0.45, caption: "Buffering, 3.8 of 8.4 MB" };
  repush("playback");
  await expect(layer.locator(".ld-cap span").last()).toHaveText("Buffering, 3.8 of 8.4 MB");
  expect(await fillOf(page)).toBe("0.6");
  expect(errors).toEqual([]);
  await context.close();
});

test("the loading screen offers Choose another version when the core does: laid out from the start, inert until then, said once, never focused by itself; Versions opens over the paused attempt", async ({ browser }) => {
  for (const form of ["tv", "desktop"] as const) {
    hold();
    // The core's offer (its 20 s), as it sends it: off until the test turns it on.
    let offer = false;
    const { context, commands, repush } = await patchedContext(browser, LOADING_PORT, { viewport: VIEWPORTS[form] }, (view, s) => (view === "playback" && s ? { ...s, chooseAnother: offer } : s));
    const page = await context.newPage();
    await page.goto(`/play/movie/mqlo/mqlo?form=${form}`);
    await mute(page);
    await expect(page.locator(".ld.on")).toBeVisible({ timeout: 30_000 });
    const button = page.locator('[data-f="player:another"]');
    // The loading line's own region; the bar's quick shift says its line in `p.sr.said`.
    const said = page.locator('p.sr:not(.said)[aria-live="polite"]');
    // The button's box and the stage line's top (the logo pulses gently and the stage words change, so only these).
    const rects = () => page.evaluate(() => [JSON.stringify(document.querySelector("[data-f=\"player:another\"]")?.getBoundingClientRect()), document.querySelector(".ld-cap")?.getBoundingClientRect().top]);
    const active = () => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? null);
    // The logo in (it sizes the layer), then before the offer: its box is there before it shows,
    // and what sits around it does not move when it appears.
    await expect.poll(() => page.locator(".ld-logo.ld-solid").evaluate((i: HTMLImageElement) => i.complete && i.naturalWidth > 0)).toBe(true);
    const at = await rects();
    await expect(button).toBeHidden();
    expect(await button.evaluate((b) => (b as HTMLElement).inert)).toBe(true);
    await expect(said).toHaveText("");
    if (form === "tv") {
      await page.keyboard.press("ArrowDown");
      expect(await active()).not.toBe("player:another");
    }
    offer = true;
    repush("playback");
    await expect(button).toBeVisible();
    expect(await button.evaluate((b) => (b as HTMLElement).inert)).toBe(false);
    await expect(said).toHaveText("Still loading. Choose another version is available");
    // Under the stage line on TV; beside Back on a desktop, the next Tab stop after it.
    if (form === "tv") expect(await button.evaluate((b) => !!b.closest(".ld"))).toBe(true);
    else expect(await button.evaluate((b) => b.previousElementSibling?.getAttribute("data-f"))).toBe("player:leave");
    // Nothing moved, and it did not take the focus.
    expect(await rects()).toEqual(at);
    expect(await active()).not.toBe("player:another");
    // Versions opens over the player, which waits paused under it: the attempt keeps running.
    const closed = (from: number) => commands.slice(from).some((c) => c.view === "playback" && c.command === null);
    const depth = () => page.evaluate(() => (history.state as { _depth?: number } | null)?._depth ?? 0);
    const paused = () => page.evaluate(() => document.querySelector("video")?.paused ?? null);
    const start = await depth();
    const layer = page.locator(".vpanel");
    const openLayer = async () => {
      // A new play shows it once the core offers it (here at once); an arrow before that moves nothing.
      await expect(button).toBeVisible();
      if (form === "tv") {
        await page.keyboard.press("ArrowDown");
        await expect.poll(active).toBe("player:another");
        await page.keyboard.press("Enter");
      } else await button.click();
      await expect(layer).toBeVisible();
      await expect(page).toHaveURL(/\/play\/movie\/mqlo\/mqlo\?.*versions/);
      // An entry of its own above the play's, so Back closes it.
      expect(await depth()).toBe(start + 1);
      expect(await page.locator(".player-scr").evaluate((p) => (p as HTMLElement).inert)).toBe(true);
      // The panel opens on the playing row (else the first).
      if (form === "tv") await expect.poll(active).toMatch(/^v:/);
    };
    // Back on the remote, or the browser's own Back.
    const back = async () => {
      if (form === "tv") await page.keyboard.press("Escape");
      else await page.goBack();
      await expect(layer).toHaveCount(0);
      await expect(page).not.toHaveURL(/versions/);
    };
    let from = commands.length;
    // Back returns to the player as it was: still loading, the same attempt, the button focused.
    await openLayer();
    await back();
    await expect(page.locator(".ld.on")).toBeVisible();
    expect(closed(from)).toBe(false);
    expect(await depth()).toBe(start);
    if (form === "tv") await expect.poll(active).toBe("player:another");
    // A choice on Versions replaces the player: the old attempt ends and leaves no entry behind.
    await openLayer();
    from = commands.length;
    await page.locator(".vprow").first().click();
    await expect(layer).toHaveCount(0);
    await expect(page).not.toHaveURL(/versions/);
    await expect(page.locator(".ld.on")).toBeVisible();
    await expect.poll(() => closed(from)).toBe(true);
    expect(await depth()).toBe(start);
    expect(await page.evaluate(() => typeof (history.state as { key?: unknown } | null)?.key)).toBe("string");
    // Ready while Versions is open: the video stays paused, and Back shows it ready.
    await openLayer();
    release();
    await expect.poll(() => page.evaluate(() => !!document.querySelector("video")?.currentSrc), { timeout: 30_000 }).toBe(true);
    await expect.poll(() => page.evaluate(() => (document.querySelector("video")?.readyState ?? 0) >= 2), { timeout: 30_000 }).toBe(true);
    await page.waitForTimeout(1_000);
    // Nothing played or sounded under the layer: not one frame of media time went by.
    const played = () => page.evaluate(() => document.querySelector("video")?.played.length ?? -1);
    expect(await paused()).toBe(true);
    expect(await played()).toBe(0);
    await back();
    await expect(page.locator(".ld.on")).toHaveCount(0);
    expect(await paused()).toBe(true);
    expect(await played()).toBe(0);
    await expect(page.locator('[data-f="player:toggle"]')).toBeVisible();
    if (form === "tv") await expect.poll(active).toBe("player:toggle");
    await context.close();
  }
});

test("Versions over a binge play: it shares the play's versions view, its order holds, and a reload on it closes in place", async ({ browser }) => {
  hold();
  let flip = false;
  const { context, commands, repush } = await patchedContext(browser, LOADING_PORT, { viewport: VIEWPORTS.desktop }, (view, s) => {
    if (view === "playback" && s) return { ...s, chooseAnother: true };
    const first = s?.rows?.[0] ?? s?.recommended;
    if (view !== "versions" || !first) return s;
    // Three versions; later the core ranks them the other way round and finds a fourth.
    const rows = [0, 1, 2].map((i) => ({ ...first, key: `${first.key}#${i}`, group: "best" }));
    // Later the old pick is listed too, under the core's new one.
    const listed = flip ? [{ ...first, key: `${first.key}#new`, group: "best" }, ...rows.reverse(), { ...first, group: "best" }] : rows;
    // The core picks another version meanwhile: the card holds the one it showed.
    const recommended = flip ? { ...first, key: `${first.key}#pick2`, quality: "1080p" } : s.recommended;
    return { ...s, recommended, rows: listed, sections: [{ quality: "fhd", keys: listed.map((r: { key: string }) => r.key) }] };
  });
  const page = await context.newPage();
  await page.goto("/play/movie/mqlo/mqlo?form=desktop&binge=grp");
  await mute(page);
  const button = page.locator('[data-f="player:another"]');
  // The core's offer (its 20 s).
  await expect(button).toBeVisible({ timeout: 40_000 });
  const from = commands.length;
  const depth = () => page.evaluate(() => (history.state as { _depth?: number } | null)?._depth ?? 0);
  const playDepth = await depth();
  await button.click();
  const layer = page.locator(".vpanel");
  await expect(layer).toBeVisible();
  await expect(page).toHaveURL(/binge=grp.*versions|versions.*binge=grp/);
  // The same view as the play's: opening the layer closes no versions view.
  await page.locator(".vprow").first().waitFor();
  expect(commands.slice(from).filter((c) => c.view === "versions" && c.command === null)).toEqual([]);
  // The order holds while the panel is open (the core's pick first, as it listed it); newcomers go after the rows shown.
  const order = () => page.locator(".vprow").evaluateAll((rs) => rs.map((r) => (r as HTMLElement).dataset.f?.split("#")[1] ?? "pick"));
  expect(await order()).toEqual(["pick", "0", "1", "2"]);
  flip = true;
  repush("versions");
  await expect.poll(order).toEqual(["pick", "0", "1", "2", "pick2", "new"]);
  // A reload on the layer: no entry of ours under it, so Back closes it in place and stays on the play,
  // and the browser's own Back after that leaves the play as usual.
  await page.reload();
  await mute(page);
  await expect(layer).toBeVisible({ timeout: 30_000 });
  await page.keyboard.press("Escape");
  await expect(layer).toHaveCount(0);
  await expect(page).toHaveURL(/\/play\/movie\/mqlo\/mqlo\?form=desktop&binge=grp$/);
  // Back to the play's own entry: no second copy of it in history.
  expect(await depth()).toBe(playDepth);
  // A link straight to the layer in a new tab (no entry before it): Back closes it in place, and a
  // choice replaces the play in place too.
  const deep = await context.newPage();
  await deep.goto("/play/movie/mqlo/mqlo?form=desktop&binge=grp&versions=");
  await mute(deep);
  const deepLayer = deep.locator(".vpanel");
  await expect(deepLayer).toBeVisible({ timeout: 30_000 });
  await deep.keyboard.press("Escape");
  await expect(deepLayer).toHaveCount(0);
  await expect(deep).toHaveURL(/\/play\/movie\/mqlo\/mqlo\?form=desktop&binge=grp$/);
  await deep.goto("/play/movie/mqlo/mqlo?form=desktop&binge=grp&versions=");
  const chosen = (await deep.locator(".vprow").first().getAttribute("data-f", { timeout: 30_000 }))?.slice(2);
  await deep.locator(".vprow").first().click();
  await expect(deepLayer).toHaveCount(0);
  await expect(deep).toHaveURL(/\/play\/movie\/mqlo\/mqlo\?(form=desktop&)?binge=grp$/);
  expect(await deep.evaluate(() => (history.state as { key?: string } | null)?.key)).toBe(chosen);
  release();
  await context.close();
});

test("a stall mid-play is told to the core; over a stalled frame the core's offer is one arrow away on TV, and Versions opens over the paused play", async ({ browser }) => {
  hold();
  let offer = false;
  // A card in every snapshot (the core sends none over a stall; the page must not draw one either way).
  const { context, commands, repush } = await patchedContext(browser, LOADING_PORT, { viewport: VIEWPORTS.tv }, (v, s) => (v === "playback" && s ? { ...s, chooseAnother: offer, deck: view(CREW, 0) } : s));
  const page = await context.newPage();
  await page.goto("/play/movie/mqlo/mqlo?form=tv");
  await mute(page);
  release();
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await mute(page);
  await startIfPaused(page);
  await expect(page.locator(".ld.on")).toHaveCount(0);
  const stalls = () => commands.filter((c) => (c.command as { type?: string } | null)?.type === "stalled").map((c) => c.command as { stalled: boolean; positionMs: number });
  const active = () => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? null);
  const paused = () => page.evaluate(() => document.querySelector("video")?.paused ?? null);
  // A wait for data mid-play: the core hears it start, with the position, and the stalled frame shows.
  await page.evaluate(() => document.querySelector("video")?.dispatchEvent(new Event("waiting")));
  await expect.poll(() => stalls().at(-1)?.stalled).toBe(true);
  expect(stalls().at(-1)?.positionMs).toBeGreaterThanOrEqual(0);
  await expect(page.locator(".ld.on.stall")).toBeVisible({ timeout: 5_000 });
  await expect(page.locator(".dk-card, .ld.deck, .ld-keys")).toHaveCount(0);
  const button = page.locator('[data-f="player:another"]');
  await expect(button).toBeHidden();
  // The core offers Choose another version over it: the first arrow shows the controls with it focused.
  offer = true;
  repush("playback");
  await expect(button).toBeVisible();
  // With the controls hidden (they hide on their own over a stalled frame too).
  await expect(page.locator(".player-scr.idle")).toHaveCount(1, { timeout: 15_000 });
  await page.keyboard.press("ArrowRight");
  await expect.poll(active).toBe("player:another");
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible();
  // It opens Versions over the play, paused; Back plays on.
  await page.keyboard.press("Enter");
  await expect(page.locator(".vpanel")).toBeVisible();
  expect(await paused()).toBe(true);
  await page.keyboard.press("Escape");
  await expect(page.locator(".vpanel")).toHaveCount(0);
  await expect.poll(paused).toBe(false);
  // The wait ends: the core hears that too.
  await page.evaluate(() => document.querySelector("video")?.dispatchEvent(new Event("playing")));
  await expect.poll(() => stalls().at(-1)?.stalled).toBe(false);
  await context.close();
});

test("a play that failed says why in the shared words, with that state's actions", async ({ browser }) => {
  hold();
  // The core's reasons for a failed play (plans/play-every-version.md 2e), and the card's actions for each.
  const CASES = [
    ["notStarted", "This didn't start", ["Try again", "Choose another version", "Back"]],
    ["unreachable", "Can't reach any source", ["Try again", "Back"]],
    ["nothingPlaysHere", "None of these plays on this device", ["Choose another version", "Back"]],
  ] as const;
  let kind: string = CASES[0][0];
  const { context, repush } = await patchedContext(browser, LOADING_PORT, { viewport: VIEWPORTS.tv }, (view, s) =>
    view === "playback" && s ? { ...s, phase: "failed", empty: kind, offer: null } : s,
  );
  const page = await context.newPage();
  await page.goto("/play/movie/mqlo/mqlo?form=tv");
  const card = page.locator(".endcard");
  for (const [k, text, acts] of CASES) {
    kind = k;
    repush("playback");
    await expect(card.locator(".st")).toHaveText(text, { timeout: 30_000 });
    await expect(card.locator(".acts .btn")).toHaveText([...acts]);
  }
  release();
  await context.close();
});

test("desktop and phone: over a stalled frame the core's offer stays in sight beside Back, with the controls hidden", async ({ browser }) => {
  for (const form of ["desktop", "phone"] as const) {
    hold();
    let offer = false;
    const { context, repush } = await patchedContext(browser, LOADING_PORT, { viewport: VIEWPORTS[form] }, (v, s) => (v === "playback" && s ? { ...s, chooseAnother: offer, deck: view(CREW, 0) } : s));
    const page = await context.newPage();
    await page.goto(`/play/movie/mqlo/mqlo?form=${form}`);
    await mute(page);
    release();
    await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
    await mute(page);
    await startIfPaused(page);
    await page.evaluate(() => document.querySelector("video")?.dispatchEvent(new Event("waiting")));
    await expect(page.locator(".ld.on.stall")).toBeVisible({ timeout: 5_000 });
    offer = true;
    repush("playback");
    const button = page.locator('[data-f="player:another"]');
    await expect(button).toBeVisible();
    await expect(page.locator(".dk-card, .ld.deck")).toHaveCount(0);
    // The controls hide on their own; the offer and Back do not.
    await expect(page.locator(".player-scr.idle")).toHaveCount(1, { timeout: 15_000 });
    const seen = () =>
      button.evaluate((b) => {
        const r = b.getBoundingClientRect();
        return getComputedStyle(b.closest(".ptitle") as Element).opacity === "1" && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)?.closest("[data-f]") === b;
      });
    expect(await seen()).toBe(true);
    await button.click();
    // The panel, or the Versions page's own empty state when nothing can play.
    await expect(page.locator(":is(.vpanel, .vlayer)")).toBeVisible();
    release();
    await context.close();
  }
});

// The loading deck (plans/loading-deck-build.md): the core sends `deck` 8 s into a start and rotates it; the proxy
// writes it here (the e2e core has no relay), as it writes `chooseAnother`.

/** A held start whose core sends the card the test shows, and Choose another version when it says. */
async function withDeck(browser: Browser, form: Form, more: { reducedMotion?: "reduce"; white?: boolean; query?: string } = {}) {
  hold();
  const core = { deck: null as DeckView | null, offer: false };
  const opened = await open(browser, "mqlo", form, { ...more, patch: (v, s) => (v === "playback" && s ? { ...s, deck: core.deck, chooseAnother: core.offer } : s) });
  const show = (deck: DeckView | null) => {
    core.deck = deck;
    opened.repush("playback");
  };
  const offer = () => {
    core.offer = true;
    opened.repush("playback");
  };
  return { ...opened, show, offer };
}
const boxOf = (page: Page, sel: string) =>
  page.locator(sel).first().evaluate((el) => {
    const r = el.getBoundingClientRect();
    return { left: Math.round(r.left), top: Math.round(r.top), right: Math.round(r.right), bottom: Math.round(r.bottom) };
  });
const focusedF = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? null);
/** The deck is a picture with words: nothing in it takes the focus, and no live region reads it. */
const quiet = (page: Page) =>
  page.evaluate(() => ({
    focusable: document.querySelectorAll(".dk a, .dk button, .dk input, .dk [tabindex]").length,
    live: !!document.querySelector(".dk")?.closest("[aria-live], [role=status], [role=alert]"),
  }));

test("TV: from 8 s the core's card under the head at the top left; nothing takes the focus, the first arrow still reaches Choose another version, Back cancels", async ({ browser }) => {
  const { context, page, errors, opened, show, offer } = await withDeck(browser, "tv");
  // The page tells the core its form; a start by hand is no autoplay of the next episode.
  await expect.poll(() => opened.find((o) => o.view === "playback")?.params).toMatchObject({ form: "tv", autoNext: false });
  await expect(page.locator(".ld.on .ld-logo.ld-solid")).toBeVisible();
  await expect(page.locator(".dk-card, .ld.deck, .ld-keys")).toHaveCount(0);
  const centered = await boxOf(page, ".ld-body");
  expect(centered.left).toBeGreaterThan(400);

  // The core's card (its 8 s are the core's tests'): the head moves to the safe area's corner, the shade comes, the card shows under the head.
  show(view(CREW, 0));
  const card = page.locator(".ld.on.deck .dk-card");
  await expect(card).toHaveCount(1);
  await expect(card.locator(".dk-eyebrow").first()).toHaveText("Director");
  await expect(card.locator(".dk-big")).toHaveText("Ridley Scott");
  await expect(card.locator(".dk-chip")).toHaveText(["Nominated for the Saturn Award for Best Director, 1983"]);
  await expect(card.locator(".dk-side .dk-list > div")).toHaveText([/Gladiator\s*2000/, /Alien\s*1979/, /The Martian\s*2015/]);
  await expect.poll(async () => { const b = await boxOf(page, ".ld-body"); return [b.left, b.top]; }).toEqual([80, 60]);
  expect((await boxOf(page, ".dk-card")).top).toBeGreaterThan((await boxOf(page, ".ld-body")).bottom);
  await expect(page.locator(".ld-shade")).toHaveCSS("opacity", "1");
  await expect(page.locator(".ld-keys")).toHaveText(/^Back\s*Cancel$/);
  await expect(page.locator(".dk-bar i")).toHaveCSS("animation-duration", "8.1s");
  expect(await quiet(page)).toEqual({ focusable: 0, live: false });
  await expect(page.locator('.player-scr > p.sr[role="status"]')).not.toContainText("Ridley");
  expect(await focusedF(page)).toBeNull();
  await shoot(page, "player-deck-tv");

  // The next card crossfades in, the bar starts over with its time; once all were shown the bar goes.
  show(view(RECEPTION, 1));
  await expect(page.locator(".dk-card:not(.out) .dk-score")).toHaveCount(5);
  await expect(page.locator(".dk-card")).toHaveCount(1);
  await expect(page.locator(".dk-bar i")).toHaveCSS("animation-duration", "10s");
  show(view(RECEPTION, 1, 4, true));
  await expect(page.locator(".dk-bar")).toHaveCount(0);
  await expect(page.locator(".dk-card")).toHaveCount(1);

  // Choose another version keeps its rule: never focused by itself, the first arrow reaches it.
  offer();
  await expect(page.locator('[data-f="player:another"]')).toBeVisible();
  expect(await focusedF(page)).toBeNull();
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => focusedF(page)).toBe("player:another");
  await page.keyboard.press("Escape");
  await expect(page).not.toHaveURL(/\/play\//);
  expect(errors).toEqual([]);
  await context.close();
});

test("desktop and phone: the head starts right of the whole Back row; the card under it, at contrast over the brightest backdrop", async ({ browser }) => {
  for (const [form, deck, shot] of [
    ["desktop", view(WHERE, 2), "player-deck-desktop"],
    ["phone", view(EPISODE, 0), "player-deck-phone"],
  ] as const) {
    const { context, page, errors, opened, show } = await withDeck(browser, form, { white: true });
    await expect.poll(() => opened.find((o) => o.view === "playback")?.params).toMatchObject({ form, autoNext: false });
    await expect(page.locator(".ld-bd.in")).toHaveCount(1);
    show(deck);
    await expect(page.locator(".ld.on.deck .dk-card")).toHaveCount(1);
    if (form === "desktop") {
      // The release order beside the map; the map's filming place and its dashed route.
      await expect(page.locator(".dk-two[data-side='map'] .dk-facts dt")).toHaveText(["1. United States", "2. Sweden", "3. Denmark", "4. Germany"]);
      await expect(page.locator(".dk-map svg circle.dk-pin")).toHaveCount(5);
      await expect(page.locator(".dk-map svg .dk-route")).toHaveCount(1);
      await expect(page.locator(".dk-map svg text")).toHaveText(["Filmed in Los Angeles", "1", "2", "3", "4"]);
    } else {
      await expect(page.locator(".dk-strip i")).toHaveCount(7);
      await expect(page.locator(".dk-strip i.on")).toHaveCount(1);
      await expect(page.locator(".dk-facts dt")).toHaveText(["First aired", "Written and directed by", "Cinematography"]);
    }
    // Right of Back and its Choose another version (laid out, hidden, through the wait), at the row's height.
    const row = await boxOf(page, ".pback-row");
    await expect.poll(async () => (await boxOf(page, ".ld-body")).left).toBeGreaterThan(row.right);
    // The head moves there (--motion-panel): its top once it stands.
    await expect.poll(async () => (await boxOf(page, ".ld-body")).top).toBeLessThan(row.bottom);
    await expect(page.locator(".ld-keys")).toHaveCount(0);
    expect(await quiet(page)).toEqual({ focusable: 0, live: false });
    await shoot(page, shot);
    const measures = [
      ...(await drawnContrast(page, ".dk", [".dk-eyebrow", ".dk-title", ".dk-facts dt", ".dk-facts dd"], [])),
      ...(await drawnContrast(page, ".ld-body", [".ld-cap span"], [])),
    ];
    expect(measures.length).toBeGreaterThan(4);
    for (const m of measures) expect(m.ratio, `${form} ${m.what}`).toBeGreaterThanOrEqual(m.floor);
    // Back cancels.
    await page.locator('[data-f="player:leave"]').click();
    await expect(page).not.toHaveURL(/\/play\//);
    expect(errors).toEqual([]);
    await context.close();
    release();
  }
});

test("TV: the deck's words at contrast over the brightest backdrop", async ({ browser }) => {
  const { context, page, show } = await withDeck(browser, "tv", { white: true });
  await expect(page.locator(".ld-bd.in")).toHaveCount(1);
  for (const deck of [view(CREW, 0), view(RECEPTION, 1)]) {
    show(deck);
    await expect(page.locator(".dk-card")).toHaveCount(1);
    // Measured once the head stands in its corner: the words' places are read before the shot, which ends every move.
    await expect.poll(async () => { const b = await boxOf(page, ".ld-body"); return [b.left, b.top]; }).toEqual([80, 60]);
    const measures = [
      ...(await drawnContrast(page, ".dk", [".dk-eyebrow", ".dk-big", ".dk-body", ".dk-chip", ".dk-list span", ".dk-score b", ".dk-score span", ".dk-score small", ".dk-lines p"], [])),
      ...(await drawnContrast(page, ".ld-body", [".ld-cap span"], [])),
    ];
    for (const m of measures) expect(m.ratio, `tv ${deck.card.kind} ${m.what}`).toBeGreaterThanOrEqual(m.floor);
  }
  await context.close();
});

test("reduced motion: the head moves and the cards change at once; the bar keeps the card's time", async ({ browser }) => {
  for (const motion of ["reduce", "no-preference"] as const) {
    const { context, page, show } = await withDeck(browser, "tv", motion === "reduce" ? { reducedMotion: "reduce" } : {});
    show(view(CREW, 0));
    await expect(page.locator(".dk-card")).toHaveCount(1);
    const still = motion === "reduce";
    await expect(page.locator(".ld-body")).toHaveCSS("transition-duration", still ? "0s, 0s, 0s" : "0.26s, 0.26s, 0.26s");
    await expect(page.locator(".dk-card")).toHaveCSS("animation-duration", still ? "0s" : "0.26s");
    await expect(page.locator(".dk-bar i")).toHaveCSS("animation-duration", "8.1s");
    if (still) {
      // A cut: the card before is gone at the next frame, the head already in its corner.
      show(view(RECEPTION, 1));
      await expect(page.locator(".dk-card:not(.out) .dk-score")).toHaveCount(5);
      expect(await page.locator(".dk-card.out").evaluateAll((cs) => cs.every((c) => getComputedStyle(c).opacity === "0"))).toBe(true);
      expect(await boxOf(page, ".ld-body")).toMatchObject({ left: 80, top: 60 });
    }
    await context.close();
    release();
  }
});

test("no deck in a zap: the title stays hidden, and so do its facts", async ({ browser }) => {
  const { context, page, show } = await withDeck(browser, "tv", { query: "&zap=60000" });
  show(view(CREW, 0));
  await page.waitForTimeout(1_500);
  await expect(page.locator(".ld.on")).toBeVisible();
  await expect(page.locator(".dk-card, .ld.deck, .ld-keys")).toHaveCount(0);
  await context.close();
  release();
});
