/**
 * Measures the leveler on real 5.1 audio (plans/audio-leveling.md 6).
 *
 *   bun scripts/measure-leveling.ts <5.1 audio file> <subtitle .srt for the same programme> <work dir> [bench jsonl]
 *
 * Streams the file through ffmpeg (decode to float PCM), the leveler, and ffmpeg again (FLAC in the work dir), then
 * reads EBU R128 short-term loudness from ffmpeg's ebur128 filter. The subtitle cues mark where people speak:
 * dialogue is the median short-term loudness inside the cues, effects are the 95th percentile outside them.
 * One JSON row per mode goes to stdout and, when given, is appended to the bench file.
 */

import { appendFileSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { Leveler, type Leveling, outputChannels } from "../src/audio/leveler";

const [sourceArg, subtitlesArg, workArg, bench] = process.argv.slice(2);
if (!sourceArg || !subtitlesArg || !workArg) {
  console.error("usage: bun scripts/measure-leveling.ts <audio> <srt> <work dir> [bench jsonl]");
  process.exit(2);
}
const [source, subtitles, work] = [sourceArg, subtitlesArg, workArg];
mkdirSync(work, { recursive: true });

const RATE = 48000;
const IN = 6;

function cues(srt: string): [number, number][] {
  const at = (t: string) => {
    const [h, m, rest] = t.split(":");
    return Number(h) * 3600 + Number(m) * 60 + Number((rest ?? "0").replace(",", "."));
  };
  return [...srt.matchAll(/(\d+:\d+:\d+[,.]\d+)\s*-->\s*(\d+:\d+:\d+[,.]\d+)/g)].map((m) => [at(m[1] as string), at(m[2] as string)]);
}

async function run(args: string[]): Promise<string> {
  const p = Bun.spawn(["ffmpeg", "-hide_banner", "-nostats", ...args], { stdout: "pipe", stderr: "pipe" });
  const [out, err] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text()]);
  await p.exited;
  return out + err;
}

/** The programme through one mode into `<work>/<name>.flac`. `ffmpeg` is the reference: ffmpeg's own stereo downmix. */
async function render(name: string, mode: Leveling | "ffmpeg"): Promise<string> {
  const target = join(work, `${name}.flac`);
  if (mode === "ffmpeg") {
    await run(["-y", "-i", source, "-ac", "2", "-c:a", "flac", target]);
    return target;
  }
  const dec = Bun.spawn(["ffmpeg", "-v", "error", "-i", source, "-f", "f32le", "-ar", String(RATE), "-ac", String(IN), "-"], {
    stdout: "pipe",
  });
  const out = outputChannels(IN, "stereo", 2);
  const enc = Bun.spawn(
    ["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", String(RATE), "-ac", String(out), "-i", "-", "-c:a", "flac", target],
    { stdin: "pipe" },
  );
  const leveler = new Leveler(RATE, IN, out, mode);
  const frameBytes = IN * 4;
  let carry = new Uint8Array(0);
  for await (const chunk of dec.stdout as unknown as AsyncIterable<Uint8Array>) {
    const bytes = new Uint8Array(carry.length + chunk.length);
    bytes.set(carry);
    bytes.set(chunk, carry.length);
    const frames = Math.floor(bytes.length / frameBytes);
    carry = bytes.slice(frames * frameBytes);
    const view = new Float32Array(bytes.buffer, bytes.byteOffset, frames * IN);
    const input = Array.from({ length: IN }, (_, c) => Float32Array.from({ length: frames }, (_, n) => view[n * IN + c] as number));
    const output = Array.from({ length: out }, () => new Float32Array(frames));
    leveler.process(input, output);
    const inter = new Float32Array(frames * out);
    for (let c = 0; c < out; c++) for (let n = 0; n < frames; n++) inter[n * out + c] = (output[c] as Float32Array)[n] as number;
    enc.stdin.write(new Uint8Array(inter.buffer));
  }
  await enc.stdin.end();
  await enc.exited;
  return target;
}

interface Stats {
  integrated: number;
  lra: number;
  lraLow: number;
  lraHigh: number;
  truePeak: number;
  dialogue: number;
  effects: number;
  fullScaleSamples: number;
}

const percentile = (sorted: number[], p: number) => sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))] as number;

async function measure(file: string, ranges: [number, number][]): Promise<Stats> {
  const log = await run(["-i", file, "-af", "ebur128=peak=true:metadata=1,ametadata=print:key=lavfi.r128.S:file=-", "-f", "null", "-"]);
  const summary = log.slice(log.lastIndexOf("Summary:"));
  const num = (re: RegExp) => Number(re.exec(summary)?.[1] ?? Number.NaN);
  const short: { t: number; s: number }[] = [];
  let t = 0;
  for (const line of log.split("\n")) {
    const time = /pts_time:([\d.]+)/.exec(line);
    if (time) t = Number(time[1]);
    const s = /lavfi\.r128\.S=(-?[\d.]+)/.exec(line);
    if (s && Number(s[1]) > -70) short.push({ t, s: Number(s[1]) });
  }
  const inCue = (x: number) => ranges.some(([a, b]) => x >= a && x <= b);
  const dialogue = short.filter((x) => inCue(x.t)).map((x) => x.s).sort((a, b) => a - b);
  const rest = short.filter((x) => !inCue(x.t)).map((x) => x.s).sort((a, b) => a - b);
  const clip = await run(["-i", file, "-af", "astats=metadata=0:reset=0", "-f", "null", "-"]);
  const flat = [...clip.matchAll(/Number of samples at full scale[^:]*:\s*(\d+)/gi)].map((m) => Number(m[1]));
  return {
    integrated: num(/I:\s+(-?[\d.]+) LUFS/),
    lra: num(/LRA:\s+(-?[\d.]+) LU/),
    lraLow: num(/LRA low:\s+(-?[\d.]+) LUFS/),
    lraHigh: num(/LRA high:\s+(-?[\d.]+) LUFS/),
    truePeak: num(/Peak:\s+(-?[\d.]+) dBFS/),
    dialogue: percentile(dialogue, 0.5),
    effects: percentile(rest, 0.95),
    fullScaleSamples: flat.length ? Math.max(...flat) : 0,
  };
}

const ranges = cues(await Bun.file(subtitles).text());
const date = new Date().toISOString().slice(0, 10);
for (const [name, mode] of [["ffmpeg", "ffmpeg"], ["off", "off"], ["balanced", "balanced"], ["night", "night"]] as const) {
  const started = performance.now();
  const file = await render(name, mode);
  const stats = await measure(file, ranges);
  rmSync(file); // the disk is tight: the numbers are the output
  const row = {
    date,
    mode: name,
    source: source.split("/").pop(),
    cues: ranges.length,
    ...stats,
    effectsOverDialogue: stats.effects - stats.dialogue,
    seconds: Math.round((performance.now() - started) / 100) / 10,
  };
  console.log(JSON.stringify(row));
  if (bench) appendFileSync(bench, `${JSON.stringify(row)}\n`);
}
