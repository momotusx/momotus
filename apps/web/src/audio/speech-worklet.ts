/**
 * The subtitle timing's branch of the element's graph (./web-audio.ts, plans/2026-12-11-subtitle-timing-v2.md 16): the
 * mean of every input channel, resampled to 16 kHz, posted to the page as 1 s chunks (./speech.ts). It has no output
 * and changes nothing the viewer hears.
 *
 * The page starts each epoch with `{ type: "epoch", on, gen, mediaMs, frame }`: the element's media time `mediaMs` at
 * the context's frame `frame`. The first block at or after that frame starts the epoch, stamped from there by sample
 * count. Chunk buffers go to the page and come back with `{ type: "give", pcm }`.
 */
import { type Chunk, Chunker } from "./speech";

declare const sampleRate: number;
declare const currentFrame: number;
declare class AudioWorkletProcessor {
  readonly port: MessagePort;
}
declare function registerProcessor(name: string, ctor: new () => AudioWorkletProcessor): void;

type Message = { type: "epoch"; on: boolean; gen: number; mediaMs: number; frame: number } | { type: "give"; pcm: Int16Array };

class SpeechProcessor extends AudioWorkletProcessor {
  private readonly chunker = new Chunker(sampleRate);
  private mono = new Float32Array(128);
  private pending: { gen: number; mediaMs: number; frame: number } | null = null;
  /** The context frame the current block ends at: a chunk completes inside it. */
  private end = 0;
  private readonly post = (chunk: Chunk) =>
    this.port.postMessage({ type: "chunk", ...chunk, frame: this.end }, [chunk.pcm.buffer as ArrayBuffer]);
  private readonly full = (gen: number) => this.port.postMessage({ type: "full", gen });

  constructor() {
    super();
    this.port.onmessage = (e: MessageEvent<Message>) => {
      const m = e.data;
      if (m.type === "give") this.chunker.give(m.pcm);
      else {
        this.chunker.stop();
        this.pending = m.on ? m : null;
      }
    };
  }

  process(inputs: Float32Array[][]): boolean {
    const input = inputs[0] ?? [];
    const n = input[0]?.length ?? 0;
    if (n === 0) return true;
    const pending = this.pending;
    if (pending && currentFrame >= pending.frame) {
      this.pending = null;
      this.chunker.start(pending.gen, Math.round(pending.mediaMs + ((currentFrame - pending.frame) * 1000) / sampleRate));
    }
    if (!this.chunker.on) return true;
    this.end = currentFrame + n;
    if (this.mono.length < n) this.mono = new Float32Array(n);
    const mono = this.mono;
    mono.fill(0, 0, n);
    for (let c = 0; c < input.length; c++) {
      const channel = input[c]!;
      for (let i = 0; i < n; i++) mono[i] = mono[i]! + channel[i]!;
    }
    const scale = 1 / input.length;
    for (let i = 0; i < n; i++) mono[i] = mono[i]! * scale;
    this.chunker.push(mono, n, this.post, this.full);
    return true;
  }
}

registerProcessor("mq-speech", SpeechProcessor);
