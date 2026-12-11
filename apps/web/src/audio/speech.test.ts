import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { base64, type Chunk, Chunker, drifted, RATE, Resampler, SpeechEpochs, type SpeechState } from "./speech";

const VECTOR = new URL("../../../shared/fixtures/speech-resample.json", import.meta.url).pathname;
const vectors = JSON.parse(readFileSync(VECTOR, "utf8")) as Record<string, { input: number[]; output: number[] }>;

test("the resampler matches ffmpeg's vector within a few LSB, fed in uneven pieces, with no delay", () => {
  for (const rate of ["48000", "44100"]) {
    const { input, output } = vectors[rate]!;
    const resampler = new Resampler(Number(rate), 1024);
    const out: number[] = [];
    const all = Float32Array.from(input);
    const sizes = [1000, 333, 4096, 7, 128];
    for (let at = 0, k = 0; at < all.length; k++) {
      const piece = all.subarray(at, Math.min(all.length, at + sizes[k % sizes.length]!));
      resampler.push(piece, piece.length, (v) => out.push(v));
      at += piece.length;
    }
    // The last outputs wait for input past the end; everything before them is out.
    expect(out.length).toBeLessThanOrEqual(output.length);
    expect(out.length).toBeGreaterThanOrEqual(output.length - 20);
    let worst = 0;
    for (let i = 32; i < out.length - 32; i++) worst = Math.max(worst, Math.abs(out[i]! - output[i]!));
    expect(worst).toBeLessThanOrEqual(8);
  }
});

/** `seconds` of a 300 Hz tone at 48 kHz. */
const tone = (seconds: number) => Float32Array.from({ length: Math.round(seconds * 48_000) }, (_, i) => 0.3 * Math.sin((2 * Math.PI * 300 * i) / 48_000));

test("chunks are 1 s, stamped by sample count from the epoch's start, and a full pool ends the epoch once", () => {
  const chunker = new Chunker(48_000, 3);
  const chunks: Chunk[] = [];
  const full: number[] = [];
  const feed = (seconds: number) => {
    const block = tone(seconds);
    for (let at = 0; at < block.length; at += 128) chunker.push(block.subarray(at, at + 128), Math.min(128, block.length - at), (c) => chunks.push(c), (g) => full.push(g));
  };
  feed(3);
  expect(chunks).toHaveLength(0);
  chunker.start(5, 61_000);
  feed(2.5);
  expect(chunks.map((c) => [c.gen, c.atMs, c.pcm.length])).toEqual([
    [5, 61_000, RATE],
    [5, 62_000, RATE],
  ]);
  expect(full).toEqual([]);
  // Nothing came back from the page: the fourth chunk has no buffer, and the epoch stops rather than leave a gap.
  feed(1);
  expect(chunks.map((c) => c.atMs)).toEqual([61_000, 62_000, 63_000]);
  expect(full).toEqual([5]);
  expect(chunker.on).toBe(false);
  feed(2);
  expect(chunks).toHaveLength(3);
  expect(full).toEqual([5]);
  // Buffers back and a new epoch: it starts its own count.
  for (const c of chunks) chunker.give(c.pcm);
  chunker.start(6, 120_000);
  feed(1.2);
  expect(chunks.slice(3).map((c) => [c.gen, c.atMs])).toEqual([[6, 120_000]]);
});

const playing = (track = "u#a", rate = 1, listening = true): SpeechState => ({ track, listening, playing: true, waiting: false, rate });
const chunk = (gen: number, atMs = 0): Chunk => ({ gen, atMs, pcm: new Int16Array(RATE) });

test("every event starts a gen with its reset first, and chunks go out only under the current gen", () => {
  const e = new SpeechEpochs();
  expect(e.update(playing("u#a", 1, false))).toEqual([]);
  expect(e.gen).toBe(2);
  expect(e.update(playing())).toEqual([{ type: "speech", gen: 3, track: "u#a", reset: true }]);
  expect(e.update(playing())).toEqual([]);
  expect(e.chunk(chunk(3, 10_000))).toMatchObject({ gen: 3, track: "u#a", atMs: 10_000, channel: "downmix" });
  // A seek (an event with nothing else changed): a new gen, and the old one's chunks are dropped.
  expect(e.update(playing(), true)).toEqual([{ type: "speech", gen: 4, track: "u#a", reset: true }]);
  expect(e.chunk(chunk(3))).toBeNull();
  expect(e.chunk(chunk(4))).not.toBeNull();
  // Waiting, then a new audio track.
  expect(e.update({ ...playing(), waiting: true })).toHaveLength(1);
  expect(e.chunk(chunk(5))).toBeNull();
  expect(e.update(playing("u#b"))).toEqual([{ type: "speech", gen: 6, track: "u#b", reset: true }]);
});

test("at any rate but 1, paused, or not listening, nothing goes out", () => {
  const e = new SpeechEpochs();
  e.update(playing("u#a", 2));
  expect(e.chunk(chunk(e.gen))).toBeNull();
  e.update(playing("u#a", 0.5));
  expect(e.chunk(chunk(e.gen))).toBeNull();
  e.update({ ...playing(), playing: false });
  expect(e.chunk(chunk(e.gen))).toBeNull();
  e.update(playing("u#a", 1, false));
  expect(e.chunk(chunk(e.gen))).toBeNull();
  e.update(playing());
  expect(e.chunk(chunk(e.gen))).not.toBeNull();
});

test("unavailable is said once per track, only while the core listens", () => {
  const e = new SpeechEpochs();
  e.update(playing("u#a", 1, false));
  expect(e.unavailable("no tap")).toEqual([]);
  e.update(playing());
  expect(e.unavailable("no tap")).toEqual([{ type: "speech", gen: 3, track: "u#a", unavailable: "no tap" }]);
  expect(e.unavailable("no tap")).toEqual([]);
  e.update(playing("u#b"));
  expect(e.unavailable("no tap")).toHaveLength(1);
});

test("pcm goes as s16le base64, and the clock check allows 100 ms", () => {
  expect(base64(Int16Array.from([1, -1]))).toBe("AQD//w==");
  expect(base64(new Int16Array(RATE))).toHaveLength(Math.ceil((RATE * 2) / 3) * 4);
  expect(drifted(chunk(1, 10_000), 11_100)).toBe(false);
  expect(drifted(chunk(1, 10_000), 11_101)).toBe(true);
  expect(drifted(chunk(1, 10_000), 10_899)).toBe(true);
});
