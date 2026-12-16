/** The subtitle timing's audio tap keeps the sound (plans/2026-12-11-subtitle-timing-v2.md 16), on a core of its own.
 * The tap rides only on a graph the viewer's Sound choices made (here Balanced leveling, set before the page loads),
 * and taking the element into it cannot be undone, so the sound must survive what a play goes through: the core
 * listens (its playback snapshots say `listen`, written at the socket while the core ships it off), then the best
 * version fails part way and the next one plays in the same element, then the viewer picks the other audio track. After each step the element still reaches the speakers with the track's own
 * tone, and the tap's chunks keep coming for the source and track being played.
 *
 * The browser plays to a fake audio output (`--disable-audio-output`), so nothing makes a sound, and lists a file's
 * audio tracks (`AudioVideoTracks`). The film (e2e/fixtures/two-tones.webm, 238 KB) is generated: a 300 Hz tone in
 * its English track and a 1200 Hz tone in its German one,
 *
 *   ffmpeg -f lavfi -i "smptebars=size=160x90:rate=4,format=yuv420p" -f lavfi -i "sine=frequency=300:sample_rate=48000" \
 *     -f lavfi -i "sine=frequency=1200:sample_rate=48000" -t 60 -map 0:v -map 1:a -map 2:a -c:v libvpx-vp9 -b:v 0 \
 *     -crf 60 -g 8 -deadline realtime -cpu-used 8 -c:a libopus -b:a 12k -ac 1 -metadata:s:a:0 language=eng \
 *     -metadata:s:a:0 title=English -metadata:s:a:1 language=deu -metadata:s:a:1 title=Deutsch two-tones.webm */

import { expect, test } from "./fixture";
import type { ChildProcess } from "node:child_process";
import { createReadStream, statSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import type { Page } from "@playwright/test";
import { BROWSER_ARGS, Client, cleanup, SPEECH_PORT, startBridge, startIfPaused } from "./core";
import { type Json, patchedContext } from "./patch";
import { BBB_ID } from "./source";
import { undecodable } from "./webm";

test.use({
  launchOptions: {
    args: [...BROWSER_ARGS, "--disable-audio-output", "--mute-audio", "--autoplay-policy=no-user-gesture-required", "--enable-blink-features=AudioVideoTracks"],
  },
});

const FILM = fileURLToPath(new URL("./fixtures/two-tones.webm", import.meta.url));
// The best named fails to decode 10 s in; the next one plays.
const LATE = "Big.Buck.Bunny.2008.1080p.WEB.VP9.webm";
const GOOD = "Big.Buck.Bunny.2008.720p.WEB.VP9.webm";
let LATE_BODY: Buffer | undefined;

let core: { proc: ChildProcess; data: string } | null = null;
let addon: Server | null = null;

function toneAddon(): Promise<Server> {
  const server = createServer((req, res) => {
    const base = `http://127.0.0.1:${(server.address() as AddressInfo).port}`;
    const url = req.url ?? "";
    const json = (body: unknown) => {
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify(body));
    };
    if (url === "/manifest.json") {
      return json({ id: "dev.marquee.speech", version: "1.0.0", name: "Tones", resources: ["stream"], types: ["movie"], idPrefixes: ["tt"], catalogs: [] });
    }
    if (url === `/stream/movie/${BBB_ID}.json`) {
      return json({ streams: [LATE, GOOD].map((file) => ({ name: "Tones", title: file, url: `${base}/media/${file}`, behaviorHints: { filename: file } })) });
    }
    if (url === `/media/${LATE}`) {
      const body = (LATE_BODY ??= undecodable(10_000, statSync(FILM).size, FILM));
      res.writeHead(200, { "content-type": "video/webm", "content-length": String(body.length) });
      return res.end(body);
    }
    if (url === `/media/${GOOD}`) {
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
  addon = await toneAddon();
  core = await startBridge(SPEECH_PORT);
  const c = new Client(`ws://127.0.0.1:${SPEECH_PORT}/ws`);
  try {
    await c.req("installAddon", { url: "https://v3-cinemeta.strem.io/manifest.json" });
    await c.req("installAddon", { url: `http://127.0.0.1:${(addon.address() as AddressInfo).port}/manifest.json` });
    await c.req("setPrefs", { patch: { defaultsSeen: 1 } });
  } finally {
    c.close();
  }
});

test.afterAll(() => {
  if (core) cleanup(core.proc, core.data);
  addon?.close();
});

/** Before the page's own code: every connection between nodes is recorded, and every node that connects to a context's
 * destination also feeds an analyser, which is dropped when that node lets go of the destination. What the speakers get
 * is then read from the live analysers, and the element's source is on their path when live connections lead from it to
 * the destination (through the leveler, which sits between them). */
const watchDestination = () => {
  const connect = AudioNode.prototype.connect as (this: AudioNode, ...a: unknown[]) => unknown;
  const disconnect = AudioNode.prototype.disconnect as (this: AudioNode, ...a: unknown[]) => unknown;
  const taps: { node: AudioNode; analyser: AnalyserNode; live: boolean }[] = [];
  const edges: { from: AudioNode; to: AudioNode; live: boolean }[] = [];
  (window as unknown as { __taps: typeof taps; __edges: typeof edges }).__taps = taps;
  (window as unknown as { __taps: typeof taps; __edges: typeof edges }).__edges = edges;
  AudioNode.prototype.connect = function (this: AudioNode, ...a: unknown[]) {
    const out = connect.apply(this, a);
    if (a[0] instanceof AudioNode) edges.push({ from: this, to: a[0], live: true });
    if (a[0] === this.context.destination) {
      const analyser = this.context.createAnalyser();
      analyser.fftSize = 2048;
      connect.call(this, analyser);
      taps.push({ node: this, analyser, live: true });
    }
    return out;
  } as typeof AudioNode.prototype.connect;
  AudioNode.prototype.disconnect = function (this: AudioNode, ...a: unknown[]) {
    if (a.length === 0 || a[0] === this.context.destination) for (const t of taps) if (t.node === this) t.live = false;
    for (const e of edges) if (e.from === this && (a.length === 0 || e.to === a[0])) e.live = false;
    return disconnect.apply(this, a);
  } as typeof AudioNode.prototype.disconnect;
};

/** The element's source on the speakers' path, and the loudest tone they get now (Hz, dB). */
const heard = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as {
      __taps?: { node: AudioNode; analyser: AnalyserNode; live: boolean }[];
      __edges?: { from: AudioNode; to: AudioNode; live: boolean }[];
    };
    const live = (w.__taps ?? []).filter((t) => t.live);
    let best = { hz: 0, db: -Infinity };
    for (const { analyser } of live) {
      const bins = new Float32Array(analyser.frequencyBinCount);
      analyser.getFloatFrequencyData(bins);
      for (let i = 1; i < bins.length; i++) if (bins[i]! > best.db) best = { hz: Math.round((i * analyser.context.sampleRate) / analyser.fftSize), db: bins[i]! };
    }
    // Walk the live connections back from the nodes on the destination to the element's source.
    const seen = new Set<AudioNode>();
    const back = (node: AudioNode): boolean => {
      if (node instanceof MediaElementAudioSourceNode) return true;
      if (seen.has(node)) return false;
      seen.add(node);
      return (w.__edges ?? []).some((e) => e.live && e.to === node && back(e.from));
    };
    return { sourceOnPath: live.some((t) => back(t.node)), hz: best.hz, db: Math.round(best.db) };
  });

const speech = (commands: { command: Json }[]) => commands.map((c) => c.command).filter((c) => c?.type === "speech");
const chunks = (commands: { command: Json }[], track: (t: string) => boolean) => speech(commands).filter((c) => c.pcm && track(c.track));

/** The sound reaches the speakers with `hz` (within two bins), and the tap sends chunks for the track `track` names. */
async function keepsSound(page: Page, commands: { command: Json }[], hz: number, track: (t: string) => boolean) {
  await expect.poll(() => heard(page), { timeout: 20_000 }).toMatchObject({ sourceOnPath: true });
  await expect.poll(async () => Math.abs((await heard(page)).hz - hz), { timeout: 20_000 }).toBeLessThan(50);
  expect((await heard(page)).db).toBeGreaterThan(-60);
  const before = chunks(commands, track).length;
  await expect.poll(() => chunks(commands, track).length, { timeout: 20_000 }).toBeGreaterThan(before + 1);
}

test("the tap on the Sound choice's graph keeps the sound across a source change and an audio track change", async ({ browser }) => {
  const { context, commands } = await patchedContext(browser, SPEECH_PORT, { viewport: { width: 1440, height: 900 } }, (view, snapshot) =>
    view === "playback" && snapshot ? { ...snapshot, listen: true } : snapshot,
  );
  await context.addInitScript(watchDestination);
  await context.addInitScript(() => localStorage.setItem("mq.soundLeveling", "balanced"));
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const src = () => page.evaluate(() => document.querySelector("video")?.getAttribute("src") ?? "");
  await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=desktop`);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await startIfPaused(page);

  // The core listens on the leveler's graph: the English tone on the speakers, the first version's chunks.
  const first = await src();
  expect(first).not.toBe("");
  await keepsSound(page, commands, 300, (t) => t.startsWith(`${first}#`));

  // The first version fails to decode 10 s in: the next one plays in the same element, still heard.
  await expect.poll(src, { timeout: 60_000 }).not.toBe(first);
  const second = await src();
  expect(commands.some((c) => c.command?.type === "failOver")).toBe(true);
  await keepsSound(page, commands, 300, (t) => t.startsWith(`${second}#`));

  // The viewer picks the German track: its tone on the speakers, chunks under its own track.
  const englishTrack = chunks(commands, (t) => t.startsWith(`${second}#`)).at(-1)?.track as string;
  await page.locator('[data-f="player:audio"]').click();
  await page.locator('.bstrip.aud [role="radio"][aria-checked="false"]').first().click();
  await keepsSound(page, commands, 1200, (t) => t.startsWith(`${second}#`) && t !== englishTrack);

  // Every chunk came after its own gen's reset, and the tap never said it could not hear.
  const sent = speech(commands);
  expect(sent.filter((c) => c.unavailable)).toEqual([]);
  const reset = new Set<number>();
  const early = sent.filter((c) => (c.reset ? (reset.add(c.gen), false) : c.pcm && !reset.has(c.gen)));
  expect(early).toEqual([]);
  expect(errors).toEqual([]);
  await context.close();
});
