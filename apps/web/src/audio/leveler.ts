/**
 * Sound leveling: the reference kernel (plans/audio-leveling.md 3 to 5). Pure functions and one stateful class, no DOM,
 * so the Web Audio worklet, the Kotlin processor and the Swift tap all port the same arithmetic and are held to the
 * same vectors (apps/shared/audio-leveling-vectors.json).
 *
 * Channel order is SMPTE for 5.1 (L R C LFE Ls Rs), which Android's channel masks, Web Audio and CoreAudio's
 * MPEG_5_1_A share. Seven and eight channels are read as 5.1 plus a second surround pair: indexes 4 and 6 are the left
 * pair, 5 and 7 the right pair, in either order the platforms name them.
 */

export type Leveling = "off" | "balanced" | "night";
export type Speakers = "auto" | "stereo" | "mono" | "surround";

/** How the channels of one mode combine into a stereo pair, and how its compressor bends the level. */
interface Mode {
  /** Matrix gains: front L/R, centre, surround. LFE is dropped (ITU-R BS.775, A/52). */
  front: number;
  centre: number;
  surround: number;
  /** Compressor: null when the mode does not compress. */
  curve: null | { threshold: number; ratio: number; knee: number; makeup: number; attack: number; release: number };
}

const SQRT_HALF = Math.SQRT1_2;

// ponytail: constants are the plan's section 3 and 4 tables; the measurement script tunes them, nothing else does.
const MODES: Record<Leveling, Mode> = {
  off: { front: 1, centre: SQRT_HALF, surround: SQRT_HALF, curve: null },
  balanced: {
    front: 1,
    centre: 1,
    surround: 0.5,
    curve: { threshold: -28, ratio: 2.5, knee: 8, makeup: 5, attack: 0.01, release: 1.2 },
  },
  night: {
    front: 0.85,
    centre: 2 * SQRT_HALF,
    surround: 0.5,
    curve: { threshold: -34, ratio: 4, knee: 10, makeup: 10, attack: 0.01, release: 1.2 },
  },
};

/** Look-ahead limiter: seconds of delay, ceiling in dBFS, release in seconds. */
const LIMITER = { lookahead: 0.005, ceiling: -3, release: 0.15 };
/** Detector: high-pass corner (Hz) and power-average time constant (s). */
const DETECTOR = { highpass: 120, average: 0.02 };
/** Release after a deep cut is quick down to this many dB of cut, then slow (no swell after an explosion). */
const QUICK_RELEASE = { depth: -3, seconds: 0.15 };
/** Detector levels (dBFS) between which makeup fades in: below the lower one nothing is lifted (room tone, codec noise). */
const MAKEUP_FADE = { from: -60, to: -50 };

const KNOWN_LAYOUTS = new Set([1, 2, 3, 4, 5, 6, 8]);

/** How many channels leave the processor, from what arrives and what the viewer and the output ask for. */
export function outputChannels(source: number, speakers: Speakers, outputMax: number): number {
  if (!KNOWN_LAYOUTS.has(source)) return source;
  if (speakers === "surround") return source;
  if (speakers === "mono") return 1;
  if (speakers === "stereo") return Math.min(source, 2);
  // auto: what the output can play; an unknown output (0) leaves the channels to the platform.
  return outputMax >= 1 ? Math.min(source, outputMax) : source;
}

/** Row per output channel, column per input channel. Null when this source and target need no mixing. */
export function mixMatrix(inChannels: number, outChannels: number, leveling: Leveling): number[][] | null {
  if (inChannels === outChannels || !KNOWN_LAYOUTS.has(inChannels)) return null;
  const { front, centre, surround } = MODES[leveling];
  const left = new Array<number>(inChannels).fill(0);
  const right = new Array<number>(inChannels).fill(0);
  const set = (row: number[], index: number, gain: number) => {
    if (index < inChannels) row[index] = gain;
  };
  switch (inChannels) {
    case 1:
      return outChannels === 1 ? null : [[1], [1]];
    case 2:
      return outChannels === 1 ? [[0.5, 0.5]] : null;
    case 3:
      set(left, 0, front), set(left, 2, centre), set(right, 1, front), set(right, 2, centre);
      break;
    case 4:
      set(left, 0, front), set(left, 2, surround), set(right, 1, front), set(right, 3, surround);
      break;
    case 5:
      set(left, 0, front), set(left, 2, centre), set(left, 3, surround);
      set(right, 1, front), set(right, 2, centre), set(right, 4, surround);
      break;
    case 6:
      set(left, 0, front), set(left, 2, centre), set(left, 4, surround);
      set(right, 1, front), set(right, 2, centre), set(right, 5, surround);
      break;
    case 8:
      set(left, 0, front), set(left, 2, centre), set(left, 4, surround), set(left, 6, surround * SQRT_HALF);
      set(right, 1, front), set(right, 2, centre), set(right, 5, surround), set(right, 7, surround * SQRT_HALF);
      break;
  }
  if (outChannels === 1) return [left.map((g, i) => 0.5 * (g + (right[i] ?? 0)))];
  return [left, right];
}

/** Second-order high-pass (RBJ cookbook, Butterworth Q), direct form one. */
function highpass(sampleRate: number, hz: number) {
  const w = (2 * Math.PI * hz) / sampleRate;
  const alpha = Math.sin(w) / (2 * SQRT_HALF);
  const cos = Math.cos(w);
  const a0 = 1 + alpha;
  return {
    b0: (1 + cos) / 2 / a0,
    b1: -(1 + cos) / a0,
    b2: (1 + cos) / 2 / a0,
    a1: (-2 * cos) / a0,
    a2: (1 - alpha) / a0,
  };
}

const dbToGain = (db: number) => 10 ** (db / 20);
const timeToCoef = (seconds: number, sampleRate: number) => Math.exp(-1 / (seconds * sampleRate));

/** Gain change in dB (zero or below) the soft-knee curve applies at a detector level, makeup not included. */
export function curveReduction(level: number, c: { threshold: number; ratio: number; knee: number }): number {
  const over = level - c.threshold;
  if (2 * over < -c.knee) return 0;
  if (2 * Math.abs(over) <= c.knee) {
    const x = over + c.knee / 2;
    return ((1 / c.ratio - 1) * x * x) / (2 * c.knee);
  }
  return over / c.ratio - over;
}

/**
 * One stream's processor: channel mix, then (when the mode compresses) a linked compressor, then the limiter. Input
 * and output are one Float32Array per channel; blocks may be any length. `reset()` on a seek or a new item.
 */
export class Leveler {
  readonly outChannels: number;
  /** Frames the output lags the input by (the limiter's look-ahead), for a host that must compensate or drain. */
  readonly latency: number;
  private readonly matrix: number[][] | null;
  private readonly curve: Mode["curve"];
  private readonly hp: ReturnType<typeof highpass>;
  private readonly hpState: Float64Array; // x1 x2 y1 y2 per channel
  private readonly avgCoef: number;
  private readonly attackCoef: number;
  private readonly releaseCoef: number;
  private readonly quickCoef: number;
  private power = 0;
  private reduction = 0; // smoothed gain reduction in dB, zero or below
  private readonly ceiling: number;
  private readonly look: number;
  private readonly limitRelease: number;
  private readonly delay: Float64Array[]; // per output channel ring
  private readonly need: Float64Array; // required limiter gain per frame, ring of `look + 1`
  private readonly floor: Float64Array; // window minimum after release, ring of `look`
  private pos = 0;
  private held = 1; // released window minimum
  private readonly bypass: boolean;

  constructor(
    readonly sampleRate: number,
    readonly inChannels: number,
    outChannels: number,
    readonly leveling: Leveling,
  ) {
    this.matrix = mixMatrix(inChannels, outChannels, leveling);
    this.outChannels = this.matrix ? this.matrix.length : inChannels;
    this.curve = MODES[leveling].curve;
    this.bypass = !this.matrix && !this.curve;
    this.hp = highpass(sampleRate, DETECTOR.highpass);
    this.hpState = new Float64Array(this.outChannels * 4);
    this.avgCoef = timeToCoef(DETECTOR.average, sampleRate);
    this.attackCoef = this.curve ? timeToCoef(this.curve.attack, sampleRate) : 0;
    this.releaseCoef = this.curve ? timeToCoef(this.curve.release, sampleRate) : 0;
    this.quickCoef = timeToCoef(QUICK_RELEASE.seconds, sampleRate);
    this.ceiling = dbToGain(LIMITER.ceiling);
    this.look = Math.max(1, Math.round(LIMITER.lookahead * sampleRate));
    this.limitRelease = timeToCoef(LIMITER.release, sampleRate);
    this.latency = this.bypass ? 0 : this.look;
    this.delay = Array.from({ length: this.outChannels }, () => new Float64Array(this.look));
    this.need = new Float64Array(this.look + 1).fill(1);
    this.floor = new Float64Array(this.look).fill(1);
    this.reset();
  }

  reset(): void {
    this.hpState.fill(0);
    // Not silence: silence would lift the first frame after a seek by the full makeup.
    this.power = this.curve ? dbToGain(this.curve.threshold) ** 2 : 0;
    this.reduction = 0;
    this.pos = 0;
    this.held = 1;
    for (const ring of this.delay) ring.fill(0);
    this.need.fill(1);
    this.floor.fill(1);
  }

  process(input: Float32Array[], output: Float32Array[]): void {
    const frames = input[0]?.length ?? 0;
    if (this.bypass) {
      for (let c = 0; c < this.outChannels; c++) output[c]?.set(input[c] ?? new Float32Array(frames));
      return;
    }
    const mixed = new Float64Array(this.outChannels);
    for (let n = 0; n < frames; n++) {
      this.mix(input, n, mixed);
      const gain = this.curve ? this.compress(mixed) : 1;
      this.limit(mixed, gain, output, n);
    }
  }

  private mix(input: Float32Array[], n: number, out: Float64Array): void {
    const m = this.matrix;
    for (let o = 0; o < this.outChannels; o++) {
      if (!m) {
        out[o] = input[o]?.[n] ?? 0;
        continue;
      }
      const row = m[o] as number[];
      let sum = 0;
      for (let i = 0; i < this.inChannels; i++) sum += (row[i] as number) * (input[i]?.[n] ?? 0);
      out[o] = sum;
    }
  }

  /** The linear gain this frame gets from the compressor: detector, curve, smoothing, makeup. */
  private compress(frame: Float64Array): number {
    const c = this.curve as NonNullable<Mode["curve"]>;
    const { b0, b1, b2, a1, a2 } = this.hp;
    let sum = 0;
    for (let ch = 0; ch < this.outChannels; ch++) {
      const s = ch * 4;
      const x = frame[ch] as number;
      const y = b0 * x + b1 * this.hpState[s]! + b2 * this.hpState[s + 1]! - a1 * this.hpState[s + 2]! - a2 * this.hpState[s + 3]!;
      this.hpState[s + 1] = this.hpState[s]!;
      this.hpState[s] = x;
      this.hpState[s + 3] = this.hpState[s + 2]!;
      this.hpState[s + 2] = y;
      sum += y * y;
    }
    this.power = this.avgCoef * this.power + (1 - this.avgCoef) * (sum / this.outChannels);
    if (this.power < 1e-18) this.power = 0; // no denormals in long silence
    const level = 10 * Math.log10(this.power + 1e-12);
    const target = curveReduction(level, c);
    const coef =
      target < this.reduction ? this.attackCoef : this.reduction < QUICK_RELEASE.depth ? this.quickCoef : this.releaseCoef;
    this.reduction = coef * this.reduction + (1 - coef) * target;
    const fade = Math.min(1, Math.max(0, (level - MAKEUP_FADE.from) / (MAKEUP_FADE.to - MAKEUP_FADE.from)));
    return dbToGain(this.reduction + c.makeup * fade);
  }

  /** Apply `gain`, then the look-ahead limiter: delay the signal, lower it ahead of any frame over the ceiling. */
  private limit(frame: Float64Array, gain: number, output: Float32Array[], n: number): void {
    const look = this.look;
    let peak = 0;
    for (let ch = 0; ch < this.outChannels; ch++) {
      const v = (frame[ch] as number) * gain;
      frame[ch] = v;
      peak = Math.max(peak, Math.abs(v));
    }
    const slot = this.pos % (look + 1);
    this.need[slot] = peak > this.ceiling ? this.ceiling / peak : 1;
    // Minimum of the required gain over the look-ahead window, released slowly, then smoothed over the window: every
    // frame is at or under its own required gain when it leaves the delay line.
    let low = 1;
    for (let k = 0; k <= look; k++) low = Math.min(low, this.need[k] as number);
    this.held = low < this.held ? low : low + (this.held - low) * this.limitRelease;
    this.floor[this.pos % look] = this.held;
    let smooth = 0;
    for (let k = 0; k < look; k++) smooth += this.floor[k] as number;
    smooth /= look;
    const at = this.pos % look;
    for (let ch = 0; ch < this.outChannels; ch++) {
      const ring = this.delay[ch] as Float64Array;
      const out = output[ch];
      if (out) out[n] = ring[at]! * smooth;
      ring[at] = frame[ch] as number;
    }
    this.pos++;
  }
}
