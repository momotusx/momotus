/**
 * Puts the leveler between a `<video>` and the speakers (plans/audio-leveling.md 7, phase 1). `createMediaElementSource`
 * cannot be undone for an element, so the worklet is loaded first (a failure changes nothing), and from then on any
 * trouble reconnects the source straight to the destination: the sound plays untouched, never silent.
 */
import { levelingChoice, soundSupported, speakersChoice } from "../lib/sound";
import workletUrl from "./leveler-worklet.ts?worker&url";

/** Whether the choices ask for a graph: browsers already mix 5.1 down to stereo on a stereo output. */
export function soundNeeded(maxChannels: number): boolean {
  const speakers = speakersChoice();
  return levelingChoice() !== "off" || speakers === "mono" || (speakers === "stereo" && maxChannels > 2);
}

const attached = new WeakSet<HTMLMediaElement>();

export async function attachSound(video: HTMLVideoElement): Promise<void> {
  if (!soundSupported() || attached.has(video)) return;
  const Context = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Context) return;
  const ctx = new Context({ latencyHint: "playback" });
  const maxChannels = ctx.destination.maxChannelCount;
  if (!soundNeeded(maxChannels)) {
    void ctx.close();
    return;
  }
  attached.add(video);
  let source: MediaElementAudioSourceNode | undefined;
  try {
    await ctx.audioWorklet.addModule(workletUrl);
    if (ctx.state === "suspended") await ctx.resume();
    if (ctx.state !== "running") throw new Error("audio context is not running");
    const outputMax = Math.min(8, Math.max(2, maxChannels));
    if (outputMax > 2) ctx.destination.channelCount = outputMax;
    const node = new AudioWorkletNode(ctx, "mq-leveler", {
      numberOfInputs: 1,
      numberOfOutputs: 1,
      channelCount: outputMax,
      channelCountMode: "max",
      channelInterpretation: "discrete",
      outputChannelCount: [outputMax],
      processorOptions: { leveling: levelingChoice(), speakers: speakersChoice(), outputMax },
    });
    const tap = ctx.createMediaElementSource(video);
    source = tap;
    tap.connect(node).connect(ctx.destination);
    // Sound goes in but none comes out for two reports in a row: give the element its own path back.
    let silent = 0;
    node.port.onmessage = (e: MessageEvent<{ inPeak: number; outPeak: number }>) => {
      silent = e.data.inPeak > 0.001 && e.data.outPeak === 0 ? silent + 1 : 0;
      if (silent < 2) return;
      node.port.onmessage = null;
      tap.disconnect();
      node.disconnect();
      tap.connect(ctx.destination);
    };
    video.addEventListener("play", () => void ctx.resume(), { once: false });
  } catch {
    // Before the element was taken over nothing changed; after, it goes straight to the speakers: plain playback.
    if (source) {
      source.disconnect();
      source.connect(ctx.destination);
    } else void ctx.close();
  }
}
