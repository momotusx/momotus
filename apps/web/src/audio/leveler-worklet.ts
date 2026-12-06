/**
 * The leveler inside an AudioWorklet (plans/audio-leveling.md 3 to 5). Loaded as a worker-style module by `./web-audio`;
 * everything the kernel does is in `./leveler`. Options: `{ leveling, outChannels }`. The input channel count is whatever
 * the media element gives, read from the first block.
 */
import { Leveler, type Leveling, outputChannels } from "./leveler";

declare const sampleRate: number;
declare class AudioWorkletProcessor {
  readonly port: MessagePort;
  constructor(options?: unknown);
}
declare function registerProcessor(name: string, ctor: new (options: { processorOptions: Options }) => AudioWorkletProcessor): void;

interface Options {
  leveling: Leveling;
  speakers: "auto" | "stereo" | "mono" | "surround";
  /** Channels the destination takes; the node's output has this many, extra ones silent. */
  outputMax: number;
}

class LevelerProcessor extends AudioWorkletProcessor {
  private leveler: Leveler | null = null;
  private heard = 0;
  private sent = 0;
  private inPeak = 0;
  private outPeak = 0;

  constructor(private readonly options: { processorOptions: Options }) {
    super(options);
  }

  process(inputs: Float32Array[][], outputs: Float32Array[][]): boolean {
    const input = inputs[0] ?? [];
    const output = outputs[0] ?? [];
    if (input.length === 0) return true;
    const { leveling, speakers, outputMax } = this.options.processorOptions;
    if (!this.leveler || this.leveler.inChannels !== input.length) {
      this.leveler = new Leveler(sampleRate, input.length, outputChannels(input.length, speakers === "surround" ? "auto" : speakers, outputMax), leveling);
    }
    const made = this.leveler;
    const block = output.slice(0, made.outChannels);
    made.process(input, block);
    for (const channel of input) for (const v of channel) this.inPeak = Math.max(this.inPeak, Math.abs(v));
    for (const channel of block) for (const v of channel) this.outPeak = Math.max(this.outPeak, Math.abs(v));
    // About once a second, tell the page whether sound goes in and comes out: it bypasses the graph if it does not.
    this.heard += input[0]?.length ?? 0;
    if (this.heard - this.sent >= sampleRate) {
      this.sent = this.heard;
      this.port.postMessage({ inPeak: this.inPeak, outPeak: this.outPeak, inChannels: input.length, outChannels: made.outChannels });
      this.inPeak = 0;
      this.outPeak = 0;
    }
    return true;
  }
}

registerProcessor("mq-leveler", LevelerProcessor);
