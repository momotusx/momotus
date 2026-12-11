/**
 * Puts the leveler between a `<video>` and the speakers (plans/audio-leveling.md 7, phase 1). `createMediaElementSource`
 * cannot be undone for an element, so the worklet is loaded first (a failure changes nothing), and from then on any
 * trouble reconnects the source straight to the destination: the sound plays untouched, never silent.
 *
 * The same one graph per element carries the subtitle timing's branch (`speechNode`, plans/2026-12-11-subtitle-timing-v2.md
 * 16): a second output of the source into a node with no output, so source to destination is never broken by it.
 */
import { levelingChoice, soundSupported, speakersChoice } from "../lib/sound";
import workletUrl from "./leveler-worklet.ts?worker&url";
import speechUrl from "./speech-worklet.ts?worker&url";

/** Whether the choices ask for a graph: browsers already mix 5.1 down to stereo on a stereo output. */
export function soundNeeded(maxChannels: number): boolean {
  const speakers = speakersChoice();
  return levelingChoice() !== "off" || speakers === "mono" || (speakers === "stereo" && maxChannels > 2);
}

interface Graph {
  ctx: AudioContext;
  source: MediaElementAudioSourceNode;
  /** Nodes fed from the source besides its way to the speakers. */
  branches: AudioNode[];
  speech?: Promise<AudioWorkletNode | undefined>;
}

const graphs = new WeakMap<HTMLMediaElement, Promise<Graph | undefined>>();

/** The element's graph: made once, when the Sound choices ask for one or the subtitle timing (`speech`) does. */
export function attachSound(video: HTMLVideoElement, speech = false): Promise<Graph | undefined> {
  const made = graphs.get(video);
  if (made || !soundSupported()) return made ?? Promise.resolve(undefined);
  const Context = window.AudioContext ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
  if (!Context) return Promise.resolve(undefined);
  const ctx = new Context({ latencyHint: "playback" });
  const level = soundNeeded(ctx.destination.maxChannelCount);
  if (!level && !speech) {
    void ctx.close();
    return Promise.resolve(undefined);
  }
  const graph = build(video, ctx, level);
  graphs.set(video, graph);
  return graph;
}

async function build(video: HTMLVideoElement, ctx: AudioContext, level: boolean): Promise<Graph | undefined> {
  const maxChannels = ctx.destination.maxChannelCount;
  let graph: Graph | undefined;
  try {
    if (level) await ctx.audioWorklet.addModule(workletUrl);
    if (ctx.state === "suspended") await ctx.resume();
    if (ctx.state !== "running") throw new Error("audio context is not running");
    const outputMax = Math.min(8, Math.max(2, maxChannels));
    if (level && outputMax > 2) ctx.destination.channelCount = outputMax;
    const node = level
      ? new AudioWorkletNode(ctx, "mq-leveler", {
          numberOfInputs: 1,
          numberOfOutputs: 1,
          channelCount: outputMax,
          channelCountMode: "max",
          channelInterpretation: "discrete",
          outputChannelCount: [outputMax],
          processorOptions: { leveling: levelingChoice(), speakers: speakersChoice(), outputMax },
        })
      : null;
    const tap = ctx.createMediaElementSource(video);
    const made: Graph = { ctx, source: tap, branches: [] };
    graph = made;
    video.addEventListener("play", () => void ctx.resume(), { once: false });
    if (!node) {
      tap.connect(ctx.destination);
      return made;
    }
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
      for (const branch of made.branches) tap.connect(branch);
    };
    return made;
  } catch {
    // Before the element was taken over nothing changed; after, it goes straight to the speakers: plain playback.
    if (graph) {
      graph.source.disconnect();
      graph.source.connect(ctx.destination);
      return graph;
    }
    void ctx.close();
    return undefined;
  }
}

/** The subtitle timing's worklet on the element's graph, or nothing where this browser or element cannot have one. */
export function speechNode(video: HTMLVideoElement): Promise<AudioWorkletNode | undefined> {
  return attachSound(video, true).then((graph) => {
    if (!graph) return undefined;
    graph.speech ??= (async () => {
      try {
        await graph.ctx.audioWorklet.addModule(speechUrl);
        const node = new AudioWorkletNode(graph.ctx, "mq-speech", { numberOfInputs: 1, numberOfOutputs: 0 });
        graph.source.connect(node);
        graph.branches.push(node);
        return node;
      } catch {
        return undefined;
      }
    })();
    return graph.speech;
  });
}
