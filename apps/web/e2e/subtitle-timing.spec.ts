/** Automatic subtitle timing (plans/2026-12-08-subtitle-auto-timing.md), on a core of its own: a 30-minute film whose
 * own WebVTT track the core reads from the file's index alone, and an addon's English file whose lines all come
 * 1.95 s late. Once the film plays, the core times the file against the film's track; the picker's Timing row then
 * starts at -1.95 s (drawn that much earlier) with its quiet line, Reset returns there and Use original timing goes back to the file's own. The
 * film (e2e/fixtures/subtitled-30min.webm, 73 KB) is generated:
 *
 *   ffmpeg -f lavfi -i color=c=black:s=16x16:r=1:d=1800 -i ref30.srt -c:v libvpx-vp9 -deadline realtime -cpu-used 8 \
 *     -g 10 -b:v 10k -c:s webvtt subtitled-30min.webm
 *
 * where ref30.srt has a line at each of `lines()` (crates/mq-runtime/tests/playback.rs `fixture_lines`). */

import { expect, test } from "./fixture";
import type { ChildProcess } from "node:child_process";
import { createReadStream, statSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import { Client, cleanup, openSubtitlePicker, startBridge, startIfPaused, TIMING_PORT } from "./core";
import { type Json, patchedContext } from "./patch";
import { BBB_ID } from "./source";

const FILM = fileURLToPath(new URL("./fixtures/subtitled-30min.webm", import.meta.url));
const LATE_MS = 1950;

/** The film's line starts, as the fixture's own generator makes them. */
function lines(): number[] {
  const out: number[] = [];
  let t = 2000;
  let x = 7;
  while (t < 1_790_000) {
    out.push(t);
    x = (Math.imul(x, 1_103_515_245) + 12_345) >>> 0;
    t += 2000 + ((x >>> 8) % 4000);
  }
  return out;
}

const clock = (ms: number) => {
  const p = (n: number, w = 2) => String(n).padStart(w, "0");
  return `${p(Math.floor(ms / 3_600_000))}:${p(Math.floor(ms / 60_000) % 60)}:${p(Math.floor(ms / 1000) % 60)},${p(ms % 1000, 3)}`;
};
const srt = (starts: number[]) =>
  starts.map((t, i) => `${i + 1}\n${clock(t + LATE_MS)} --> ${clock(t + LATE_MS + 1200)}\nEnglish ${i + 1}\n`).join("\n");
// Every third line of the film's own, shifted: stretches without dialogue, as real files have. The timing found once the
// film plays (10 s in, after two progress reports) goes out in the first gap: no cue from a second before the playhead
// to three after, under the old and the new timing (plans/2026-12-11-subtitle-timing-v2.md decision 5).
const SPARSE_SRT = srt(lines().filter((_, i) => i % 3 === 0));
// Every line of the film's own, shifted: the 1.95 s shift leaves at most 2.85 s between cues under both timings, so the
// 4 s gap never opens. After 30 s of play the timing goes out at the first moment no cue is drawn.
const DENSE_SRT = srt(lines());
/** The file the addon offers the film's stream: each scenario picks its own before it loads the page. */
let offered: "sparse" | "dense" = "sparse";

let core: { proc: ChildProcess; data: string } | null = null;
let addon: Server | null = null;

function timingAddon(): Promise<Server> {
  const server = createServer((req, res) => {
    const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const url = req.url ?? "";
    const json = (body: unknown) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(body));
    };
    if (url === "/manifest.json") {
      return json({ id: "dev.marquee.timing", version: "1.0.0", name: "Timing", resources: ["stream"], types: ["movie"], idPrefixes: ["tt"], catalogs: [] });
    }
    if (url === `/stream/movie/${BBB_ID}.json`) {
      return json({
        streams: [
          {
            name: "Timing\n240p",
            url: `${base}/film.webm`,
            behaviorHints: { filename: "Big.Buck.Bunny.2008.240p.WEB.VP9.webm", videoSize: statSync(FILM).size },
            subtitles: [{ id: `late-${offered}`, lang: "eng", url: `${base}/${offered}.srt` }],
          },
        ],
      });
    }
    if (url === "/sparse.srt" || url === "/dense.srt") {
      res.writeHead(200, { "content-type": "application/x-subrip" });
      return res.end(url === "/dense.srt" ? DENSE_SRT : SPARSE_SRT);
    }
    if (url === "/film.webm") {
      const size = statSync(FILM).size;
      const m = /bytes=(\d*)-(\d*)/.exec(req.headers.range ?? "");
      const start = m?.[1] ? Number(m[1]) : 0;
      const end = m?.[2] ? Math.min(Number(m[2]), size - 1) : size - 1;
      const head = { "content-type": "video/webm", "accept-ranges": "bytes", "content-length": String(end - start + 1) };
      res.writeHead(m ? 206 : 200, m ? { ...head, "content-range": `bytes ${start}-${end}/${size}` } : head);
      if (req.method === "HEAD") return res.end();
      createReadStream(FILM, { start, end }).pipe(res);
      return;
    }
    res.writeHead(404);
    res.end();
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve(server)));
}

test.beforeAll(async () => {
  addon = await timingAddon();
  core = await startBridge(TIMING_PORT);
  const c = new Client(`ws://127.0.0.1:${TIMING_PORT}/ws`);
  try {
    await c.req("installAddon", { url: "https://v3-cinemeta.strem.io/manifest.json" });
    await c.req("installAddon", { url: `http://127.0.0.1:${(addon.address() as AddressInfo).port}/manifest.json` });
    await c.req("setPrefs", { patch: { defaultsSeen: 1, subtitleLanguages: ["eng"] } });
  } finally {
    c.close();
  }
});

test.afterAll(() => {
  if (core) cleanup(core.proc, core.data);
  addon?.close();
});

const delaysSent = (commands: { command: Json }[]) => commands.filter((c) => c.command?.type === "subtitleDelay").map((c) => c.command);

test("a late addon file is timed to the film's own track; Reset returns there and Use original timing leaves it", async ({ browser }) => {
  let addonTrack: Json = null;
  const { context, commands } = await patchedContext(browser, TIMING_PORT, { viewport: { width: 1440, height: 900 } }, (view, snapshot) => {
    // The addon's one file: the film's own track is no core track.
    if (view === "playback") addonTrack = snapshot?.subtitles?.find((t: Json) => t.lang === "eng") ?? addonTrack;
    return snapshot;
  });
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=desktop`);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => {
    const v = document.querySelector("video");
    if (v) v.muted = true;
  });
  await startIfPaused(page);

  // The core's verdict: the file's lines all 1.95 s late, so drawn 1.95 s earlier, at ratio 1.
  await expect.poll(() => addonTrack?.timing, { timeout: 60_000 }).toEqual({ ratio: 1, offsetMs: -LATE_MS });
  expect(addonTrack.delayMs).toBe(-LATE_MS);

  const panel = page.locator('aside[aria-label="Subtitles"]');
  await openSubtitlePicker(page);
  await panel.locator('[data-f="subopen:en"]').dispatchEvent("click");
  const opts = panel.locator(".subp-opts");
  const value = opts.locator(".sub-val");
  const note = opts.locator(".sub-auto");
  const reset = opts.locator('[data-f="sub:reset"]');
  await expect(value).toHaveText("−1.95 s");
  await expect(note).toContainText("Timing adjusted to this video");
  // At the automatic timing there is nothing to reset.
  await expect(reset).toHaveCount(0);
  await expect(value).toHaveAttribute("aria-label", "Minus 1.95 seconds");
  await page.screenshot({ path: "test-results/subtitle-timing-automatic.png" });

  // A press moves away from it: Reset shows with its hint, the quiet line goes.
  await opts.locator('[data-f="sub:later"]').dispatchEvent("click");
  await expect(value).toHaveText("−1.85 s");
  await expect(note).toHaveCount(0);
  await expect(reset).toHaveAttribute("aria-description", "Resets to the automatic timing");
  await expect.poll(() => delaysSent(commands).at(-1)).toMatchObject({ ms: -1850, ratio: 1 });

  // Reset sends the automatic pair at once, which the core forgets.
  await reset.dispatchEvent("click");
  await expect(value).toHaveText("−1.95 s");
  await expect(note).toBeVisible();
  await expect.poll(() => delaysSent(commands).at(-1)).toMatchObject({ ms: -LATE_MS, ratio: 1 });

  // Use original timing: the file's own times, kept; Reset brings the automatic timing back.
  // From the keyboard: the button leaves under the focus, which lands on the value.
  await opts.locator('[data-f="sub:original"]').focus();
  await page.keyboard.press("Enter");
  await expect(value).toHaveText("0.0 s");
  await expect(value).toBeFocused();
  await expect(note).toHaveCount(0);
  await expect.poll(() => delaysSent(commands).at(-1)).toMatchObject({ ms: 0, ratio: 1 });
  await expect.poll(() => addonTrack?.delayMs).toBe(0);
  await page.screenshot({ path: "test-results/subtitle-timing-original.png" });
  await reset.dispatchEvent("click");
  await expect(value).toHaveText("−1.95 s");
  await expect.poll(() => addonTrack?.delayMs).toBe(-LATE_MS);

  expect(errors).toEqual([]);
  await context.close();
});

test("a Reset before the timing comes leaves the track to the core, so the timing that comes later is drawn", async ({ browser }) => {
  // The page sees the track before its timing (as the core sends it until the film has played), then, once released,
  // with the timing and the core's delay at it: the snapshots alone drive the page here.
  let release = false;
  const { context, commands } = await patchedContext(browser, TIMING_PORT, { viewport: { width: 1440, height: 900 } }, (view, snapshot) => {
    if (view !== "playback" || !snapshot) return snapshot;
    const timing = release ? { ratio: 1, offsetMs: -LATE_MS } : null;
    const subtitles = snapshot.subtitles.map((t: Json) => (t.lang === "eng" ? { ...t, timing, ratio: 1, delayMs: release ? -LATE_MS : 0 } : t));
    return { ...snapshot, subtitles };
  });
  const page = await context.newPage();
  await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=desktop`);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => {
    const v = document.querySelector("video");
    if (v) v.muted = true;
  });
  await startIfPaused(page);
  const panel = page.locator('aside[aria-label="Subtitles"]');
  await openSubtitlePicker(page);
  await panel.locator('[data-f="subopen:en"]').dispatchEvent("click");
  const opts = panel.locator(".subp-opts");
  const value = opts.locator(".sub-val");
  const reset = opts.locator('[data-f="sub:reset"]');
  await expect(value).toHaveText("0.0 s");
  await opts.locator('[data-f="sub:later"]').dispatchEvent("click");
  await expect(value).toHaveText("+0.1 s");
  await expect(reset).toHaveAttribute("aria-description", "Resets to 0.0 seconds");
  await reset.dispatchEvent("click");
  await expect(value).toHaveText("0.0 s");
  await expect.poll(() => delaysSent(commands).at(-1)).toMatchObject({ ms: 0, ratio: 1 });

  release = true;
  // Any next snapshot carries the timing (the page reports progress as it plays).
  await expect(value).toHaveText("−1.95 s", { timeout: 30_000 });
  await expect(opts.locator(".sub-auto")).toContainText("Timing adjusted to this video");
  await expect(reset).toHaveCount(0);
  await context.close();
});

test("dense dialogue never has the 4 s gap: the timing still goes out after 30 s of play, between two cues", async ({ browser }) => {
  // Found about 10 s in, then 30 s of play: a slow machine takes longer than the usual 45 s.
  test.setTimeout(180_000);
  offered = "dense";
  let addonTrack: Json = null;
  const { context } = await patchedContext(browser, TIMING_PORT, { viewport: { width: 1440, height: 900 } }, (view, snapshot) => {
    if (view === "playback") addonTrack = snapshot?.subtitles?.find((t: Json) => t.lang === "eng") ?? addonTrack;
    return snapshot;
  });
  try {
    const page = await context.newPage();
    await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=desktop`);
    await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
    await page.evaluate(() => {
      const v = document.querySelector("video");
      if (v) v.muted = true;
    });
    await startIfPaused(page);

    // Found at about 10 s, shown once the 30 s of play are over: not before, and within the next gap between cues.
    await expect.poll(() => addonTrack?.timing, { timeout: 120_000 }).toEqual({ ratio: 1, offsetMs: -LATE_MS });
    expect(addonTrack.delayMs).toBe(-LATE_MS);
    // Well past where it was found (the sparse file's timing shows at about 10 s).
    const at = await page.evaluate(() => document.querySelector("video")?.currentTime ?? 0);
    expect(at).toBeGreaterThan(25);
  } finally {
    offered = "sparse";
    await context.close();
  }
});
