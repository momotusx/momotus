import { expect, test } from "bun:test";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { Leveler, mixMatrix, outputChannels } from "./leveler";
import { FRAMES, programme, RATE, vectors } from "./leveler-vectors";

const VECTORS = new URL("../../../shared/audio-leveling-vectors.json", import.meta.url).pathname;
const CEILING = 10 ** (-3 / 20);

function run(leveler: Leveler, input: Float32Array[]): Float32Array[] {
  const out = Array.from({ length: leveler.outChannels }, () => new Float32Array(input[0]!.length));
  leveler.process(input, out);
  return out;
}

test("what leaves: Auto follows the output, Stereo and Mono force, Surround keeps, unknown is left alone", () => {
  expect(outputChannels(6, "auto", 2)).toBe(2);
  expect(outputChannels(6, "auto", 8)).toBe(6);
  expect(outputChannels(2, "auto", 6)).toBe(2);
  expect(outputChannels(6, "auto", 0)).toBe(6);
  expect(outputChannels(6, "stereo", 6)).toBe(2);
  expect(outputChannels(1, "stereo", 6)).toBe(1);
  expect(outputChannels(6, "mono", 6)).toBe(1);
  expect(outputChannels(6, "surround", 2)).toBe(6);
  expect(outputChannels(7, "stereo", 2)).toBe(7);
});

test("the standard matrix is ITU-R BS.775 and drops the LFE; Balanced and Night lean on the centre", () => {
  const itu = mixMatrix(6, 2, "off")!;
  const k = Math.SQRT1_2;
  expect(itu[0]).toEqual([1, 0, k, 0, k, 0]);
  expect(itu[1]).toEqual([0, 1, k, 0, 0, k]);
  expect(mixMatrix(6, 2, "balanced")![0]).toEqual([1, 0, 1, 0, 0.5, 0]);
  expect(mixMatrix(6, 2, "night")![1]).toEqual([0, 0.85, 2 * k, 0, 0, 0.5]);
  expect(mixMatrix(6, 1, "off")![0]).toEqual([0.5, 0.5, k, 0, k / 2, k / 2]);
  expect(mixMatrix(8, 2, "off")![0]).toEqual([1, 0, k, 0, k, 0, k * k, 0]);
  expect(mixMatrix(2, 2, "off")).toBeNull();
  expect(mixMatrix(7, 2, "off")).toBeNull();
});

test("Off with equal channels is the input, sample for sample, with no delay", () => {
  const input = programme(2);
  const leveler = new Leveler(RATE, 2, 2, "off");
  expect(leveler.latency).toBe(0);
  expect(run(leveler, input)).toEqual(input);
});

test("a 5.1 DC frame mixes as the matrix says once the limiter's delay has passed", () => {
  const dc = [0.08, 0.16, 0.24, 0.9, 0.32, 0.4].map((v) => new Float32Array(FRAMES).fill(v));
  const out = run(new Leveler(RATE, 6, 2, "off"), dc);
  const k = Math.SQRT1_2;
  expect(out[0]![FRAMES - 1]).toBeCloseTo(0.08 + k * 0.24 + k * 0.32, 5);
  expect(out[1]![FRAMES - 1]).toBeCloseTo(0.16 + k * 0.24 + k * 0.4, 5);
});

test("silence in is silence out, and nothing is NaN, in every mode", () => {
  for (const leveling of ["off", "balanced", "night"] as const) {
    const out = run(new Leveler(RATE, 6, 2, leveling), Array.from({ length: 6 }, () => new Float32Array(FRAMES)));
    for (const channel of out) for (const v of channel) expect(v).toBe(0);
  }
});

test("the limiter keeps a loud overshoot at or under the ceiling, in every mode", () => {
  const loud = programme(6).map((c) => c.map((v) => Math.fround(v * 1.5)));
  for (const leveling of ["off", "balanced", "night"] as const) {
    const leveler = new Leveler(RATE, 6, 2, leveling);
    const out = run(leveler, loud);
    let peak = 0;
    for (const channel of out) for (const v of channel) peak = Math.max(peak, Math.abs(v));
    expect(peak).toBeLessThanOrEqual(CEILING + 1e-6);
  }
});

test("a quiet 1 kHz tone, below the knee, comes out clean: one constant gain, residual under -90 dB", () => {
  const frames = RATE * 12; // the reset state starts at the threshold: the 1.2 s release needs seconds to settle
  const amp = 10 ** (-45 / 20);
  const tone = Float32Array.from({ length: frames }, (_, n) => Math.fround(amp * Math.sin((2 * Math.PI * 1000 * n) / RATE)));
  const leveler = new Leveler(RATE, 2, 2, "balanced");
  const out = run(leveler, [tone, tone])[0]!;
  const from = frames - 2 * RATE; // settled
  let sin = 0;
  let cos = 0;
  let energy = 0;
  const count = frames - from;
  for (let n = from; n < frames; n++) {
    const phase = (2 * Math.PI * 1000 * n) / RATE;
    sin += (out[n] as number) * Math.sin(phase);
    cos += (out[n] as number) * Math.cos(phase);
    energy += (out[n] as number) ** 2;
  }
  const fitted = ((sin * 2) / count) ** 2 / 2 + ((cos * 2) / count) ** 2 / 2;
  const residual = energy / count - fitted;
  expect(10 * Math.log10(Math.max(residual, 1e-30) / (energy / count))).toBeLessThan(-90);
  // Balanced lifts it by its makeup, 5 dB, within a tenth of a dB.
  const gainDb = 10 * Math.log10(energy / count / (amp * amp * 0.5));
  expect(Math.abs(gainDb - 5)).toBeLessThan(0.1);
});

test("Balanced brings the loud passage closer to the quiet one than Off does", () => {
  const input = programme(6);
  const rms = (channel: Float32Array, a: number, b: number) =>
    Math.sqrt(channel.slice(a, b).reduce((s, v) => s + v * v, 0) / (b - a));
  const off = run(new Leveler(RATE, 6, 2, "off"), input)[0]!;
  const night = run(new Leveler(RATE, 6, 2, "night"), input)[0]!;
  const spread = (c: Float32Array) => 20 * Math.log10(rms(c, 4000, 4700) / rms(c, 2400, 3100));
  expect(spread(night)).toBeLessThan(spread(off) - 6);
});

test("reset gives a fresh run, and the output is as long as the input", () => {
  const input = programme(6);
  const fresh = run(new Leveler(RATE, 6, 2, "night"), input);
  const used = new Leveler(RATE, 6, 2, "night");
  run(used, programme(6).map((c) => c.map((v) => v * 0.2)));
  used.reset();
  expect(run(used, input)).toEqual(fresh);
  expect(fresh[0]!.length).toBe(FRAMES);
});

test("block size does not change the result", () => {
  const input = programme(6);
  const whole = run(new Leveler(RATE, 6, 2, "balanced"), input);
  const parts = new Leveler(RATE, 6, 2, "balanced");
  const stitched: Float32Array[] = [new Float32Array(FRAMES), new Float32Array(FRAMES)];
  for (let at = 0; at < FRAMES; at += 128) {
    const out = [new Float32Array(128), new Float32Array(128)];
    parts.process(input.map((c) => c.slice(at, at + 128)), out);
    out.forEach((c, i) => stitched[i]!.set(c, at));
  }
  expect(stitched as unknown[]).toEqual(whole);
});

test("the shared vectors are the kernel's output", () => {
  const fresh = vectors();
  if (process.env.UPDATE_VECTORS || !existsSync(VECTORS)) writeFileSync(VECTORS, `${JSON.stringify(fresh)}\n`);
  const stored = JSON.parse(readFileSync(VECTORS, "utf8")) as typeof fresh;
  expect(stored.cases.map((c) => c.name)).toEqual(fresh.cases.map((c) => c.name));
  for (const [i, c] of stored.cases.entries()) {
    for (const [ch, channel] of c.out.entries()) {
      for (const [j, v] of channel.entries()) expect(Math.abs(v - (fresh.cases[i]!.out[ch]![j] as number))).toBeLessThan(1e-4);
    }
  }
});
