/**
 * Subtitle timing from the audio already decoded for playback (plans/2026-12-11-subtitle-timing-v2.md decisions 11 and
 * 16): the media element's sound goes to the core as `speech` ops, 1 s of 16 kHz mono s16le each, while the playback
 * snapshot says `listen`. Nothing is decoded or fetched on the side.
 *
 * `Resampler` and `Chunker` run inside the timing worklet (./speech-worklet.ts), on the render thread, and allocate
 * nothing per block once made (a chunk's message is one small object a second);
 * `SpeechEpochs` runs on the page and holds the protocol's `gen`, `reset` and `unavailable` rules.
 */

/** The rate the core's detector runs at; one chunk is one second of it. */
export const RATE = 16_000;
/** How far a chunk's sample-count stamp may sit from the element's clock before the page re-anchors. */
export const DRIFT_MS = 100;

const gcd = (a: number, b: number): number => (b === 0 ? a : gcd(b, a % b));

/** The modified Bessel function of order 0, by its series. */
function bessel0(x: number): number {
  let sum = 1;
  let term = 1;
  for (let k = 1; term > 1e-12 * sum; k++) {
    term *= (x / (2 * k)) ** 2;
    sum += term;
  }
  return sum;
}

const kaiser = (x: number, beta = 9): number => (Math.abs(x) > 1 ? 0 : bessel0(beta * Math.sqrt(1 - x * x)) / bessel0(beta));

/**
 * Any rate to 16 kHz, the one resampler definition of the plan (17): ffmpeg's swresample defaults, a Kaiser windowed
 * sinc (beta 9, cutoff 0.97 of the new Nyquist, filter size 32), with no delay: output `k` is the media
 * time `k / 16000` after the first input sample. Inputs before the first count as zero. Checked against
 * `apps/shared/fixtures/speech-resample.json`, made with ffmpeg; Apple's SpeechResampler is the same definition.
 */
export class Resampler {
  private readonly up: number;
  private readonly down: number;
  private readonly half: number;
  private readonly width: number;
  private readonly taps: Float32Array;
  /** Input not yet used up; `hist[0]` is absolute input index `base`. */
  private readonly hist: Float32Array;
  private readonly block: number;
  private len = 0;
  private base = 0;
  private next = 0;

  constructor(
    readonly inRate: number,
    block = 4096,
  ) {
    const g = gcd(inRate, RATE);
    this.up = RATE / g;
    this.down = inRate / g;
    // As libswresample's build_filter: the cutoff as a share of the input's Nyquist, 32 filter sizes of taps (even),
    // a Kaiser window over all of them, and each phase summing to 1.
    const factor = Math.min(1, (0.97 * RATE) / inRate);
    const size = Math.ceil(32 / factor);
    this.width = size + (size % 2);
    this.half = this.width / 2 - 1;
    this.taps = new Float32Array(this.up * this.width);
    const row = new Float64Array(this.width);
    for (let p = 0; p < this.up; p++) {
      let norm = 0;
      for (let i = 0; i < this.width; i++) {
        const d = this.half - i + p / this.up;
        const x = factor * d;
        const sinc = x === 0 ? 1 : Math.sin(Math.PI * x) / (Math.PI * x);
        row[i] = sinc * kaiser((2 * d) / this.width);
        norm += row[i]!;
      }
      for (let i = 0; i < this.width; i++) this.taps[p * this.width + i] = row[i]! / norm;
    }
    this.block = block;
    this.hist = new Float32Array(this.width + block);
  }

  /** Starts over: the next input is the first. */
  reset() {
    this.len = 0;
    this.base = 0;
    this.next = 0;
  }

  /** Feeds the first `n` samples of `input`; `emit` gets each output sample now known, as s16. */
  push(input: Float32Array, n: number, emit: (sample: number) => void) {
    for (let at = 0; at < n; at += this.block) {
      const count = Math.min(this.block, n - at);
      for (let i = 0; i < count; i++) this.hist[this.len + i] = input[at + i]!;
      this.len += count;
      this.run(emit);
    }
  }

  private run(emit: (sample: number) => void) {
    const { up, down, half, width, taps, hist } = this;
    const end = this.base + this.len;
    for (;;) {
      const position = this.next * down;
      const centre = Math.floor(position / up);
      if (centre + half + 1 >= end) break;
      const row = (position % up) * width;
      const first = centre - half - this.base;
      let sum = 0;
      for (let i = 0; i < width; i++) {
        const j = first + i;
        if (j >= 0) sum += hist[j]! * taps[row + i]!;
      }
      emit(Math.max(-32768, Math.min(32767, Math.round(sum * 32768))));
      this.next++;
    }
    // Keep only what the next output still reads (fewer than `width` samples).
    const used = Math.min(Math.floor((this.next * down) / up) - half - this.base, this.len);
    if (used > 0) {
      hist.copyWithin(0, used, this.len);
      this.len -= used;
      this.base += used;
    }
  }
}

export interface Chunk {
  gen: number;
  atMs: number;
  pcm: Int16Array;
}

/**
 * One epoch's audio into 1 s chunks, stamped by sample count from the epoch's first sample. The chunks come from a
 * fixed pool the page hands back after sending: when the page falls behind and the pool is empty, the epoch ends and
 * `full` says so once (the page starts a new `gen`), so a chunk never follows a gap under the same `gen`.
 */
export class Chunker {
  private readonly resampler: Resampler;
  private readonly free: Int16Array[];
  private current: Int16Array | null = null;
  private fill = 0;
  private gen = 0;
  private startMs = 0;
  private sent = 0;
  private post: (chunk: Chunk) => void = () => {};
  private full: (gen: number) => void = () => {};
  on = false;
  private readonly emit = (sample: number) => {
    if (!this.on) return;
    if (!this.current) {
      this.current = this.free.pop() ?? null;
      this.fill = 0;
      if (!this.current) {
        this.on = false;
        this.full(this.gen);
        return;
      }
    }
    this.current[this.fill++] = sample;
    if (this.fill < RATE) return;
    const pcm = this.current;
    this.current = null;
    this.post({ gen: this.gen, atMs: this.startMs + (this.sent * 1000) / RATE, pcm });
    this.sent += RATE;
  };

  constructor(inRate: number, buffers = 4) {
    this.resampler = new Resampler(inRate, 1024);
    this.free = Array.from({ length: buffers }, () => new Int16Array(RATE));
  }

  /**
   * A new epoch whose first sample sits at `startMs` of media time. The last one's part chunk is dropped: it carries an
   * older `gen`, which the core drops anyway.
   */
  start(gen: number, startMs: number) {
    this.resampler.reset();
    this.gen = gen;
    this.startMs = startMs;
    this.sent = 0;
    this.fill = 0;
    this.on = true;
  }

  stop() {
    this.on = false;
  }

  /** A chunk's buffer back from the page. */
  give(pcm: Int16Array) {
    if (pcm.length === RATE) this.free.push(pcm);
  }

  push(mono: Float32Array, n: number, post: (chunk: Chunk) => void, full: (gen: number) => void) {
    if (!this.on) return;
    this.post = post;
    this.full = full;
    this.resampler.push(mono, n, this.emit);
  }
}

export interface SpeechState {
  /** The audio being played: the source and its audio track, so another one starts the core's timeline over. */
  track: string | null;
  /** The core asks for audio (the playback snapshot's `listen`). */
  listening: boolean;
  playing: boolean;
  waiting: boolean;
  rate: number;
}

export type SpeechCommand =
  | { type: "speech"; gen: number; track: string; reset: true }
  | { type: "speech"; gen: number; track: string; atMs: number; channel: "downmix"; pcm: string }
  | { type: "speech"; gen: number; track: string; unavailable: "no tap" | "passthrough" };

/** The web taps after the rate change: chunks go out only while playing at rate 1. */
export const sends = (s: SpeechState): boolean => s.track !== null && s.listening && s.playing && !s.waiting && s.rate === 1;

const same = (a: SpeechState, b: SpeechState) =>
  a.track === b.track && a.listening === b.listening && a.playing === b.playing && a.waiting === b.waiting && a.rate === b.rate;

/** s16le in base64. */
export function base64(pcm: Int16Array): string {
  const bytes = new Uint8Array(pcm.length * 2);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < pcm.length; i++) view.setInt16(i * 2, pcm[i]!, true);
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(text);
}

/**
 * The protocol's `gen`, `reset` and `unavailable` rules (decision 11), with no audio in it: a new `gen` on every event
 * (seek, pause, play, waiting, playing, stalled, rate, track, reload, re-anchor) and on any change of state, its `reset`
 * at once while the core listens, and chunks only under the current `gen` while `sends` holds.
 */
export class SpeechEpochs {
  gen = 1;
  state: SpeechState = { track: null, listening: false, playing: false, waiting: false, rate: 1 };
  private readonly said = new Set<string>();

  /** An event (`force`) or a new state: a new `gen` when either happened. */
  update(next: SpeechState, force = false): SpeechCommand[] {
    if (!force && same(next, this.state)) return [];
    this.state = { ...next };
    this.gen += 1;
    const { track, listening } = this.state;
    return track !== null && listening ? [{ type: "speech", gen: this.gen, track, reset: true }] : [];
  }

  /** A chunk from the worklet, or nothing when it is from an older `gen` or chunks do not go out now. */
  chunk({ gen, atMs, pcm }: Chunk): SpeechCommand | null {
    const { track } = this.state;
    if (gen !== this.gen || track === null || !sends(this.state)) return null;
    return { type: "speech", gen, track, atMs, channel: "downmix", pcm: base64(pcm) };
  }

  /** The page cannot tap: said once per track while the core listens. */
  unavailable(why: "no tap" | "passthrough"): SpeechCommand[] {
    const { track, listening } = this.state;
    if (track === null || !listening || this.said.has(track)) return [];
    this.said.add(track);
    return [{ type: "speech", gen: this.gen, track, unavailable: why }];
  }
}

/** A chunk's end against the element's clock now (both in media ms): past `DRIFT_MS` the page re-anchors. */
export const drifted = (chunk: Chunk, nowMs: number): boolean => Math.abs(chunk.atMs + 1000 - nowMs) > DRIFT_MS;
