/**
 * The page's side of the subtitle timing's audio (./speech.ts, plans/2026-12-11-subtitle-timing-v2.md 11 and 16):
 * follows the element's events and the core's `listen`, numbers the epochs, anchors the worklet on each one, and sends
 * its chunks. Web and Windows (the same page in WebView2) share it. It listens only on the graph a Sound choice made
 * (./web-audio.ts); with no choice on, and on webOS and Safari, it says `no tap`.
 */
import { type Chunk, drifted, type SpeechCommand, SpeechEpochs, type SpeechState, sends } from "./speech";
import { speechNode } from "./web-audio";

/** Each one starts a new `gen` (decision 11); `emptied` is a reload. */
const EVENTS = ["seeking", "seeked", "play", "pause", "waiting", "playing", "stalled", "ratechange", "emptied"] as const;

/** A chunk carries the context frame its block ended at, so a page that reads it late still checks it in time. */
type FromWorklet = ({ type: "chunk"; frame: number } & Chunk) | { type: "full"; gen: number };

export function createSpeechTap(video: HTMLVideoElement, send: (command: SpeechCommand) => void) {
  const epochs = new SpeechEpochs();
  let listen = false;
  let track: string | null = null;
  let waiting = false;
  let node: AudioWorkletNode | undefined;
  let tapped: boolean | undefined;
  let stopped = false;
  const out = (commands: SpeechCommand[]) => commands.forEach(send);
  // A seeking element still hands the graph its old buffer or silence until `seeked`: no chunk goes out meanwhile.
  const state = (): SpeechState => ({ track, listening: listen, playing: !video.paused && !video.seeking, waiting, rate: video.playbackRate });
  /**
   * The element's media time for the sound the worklet takes in now. The element's clock is what it hands the graph,
   * not what the speakers play: adding `outputLatency` stamped every onset that much late (72 ms in Chrome).
   */
  const mediaMs = () => video.currentTime * 1000;

  const anchor = () => {
    if (!node) return;
    const ctx = node.context as AudioContext;
    node.port.postMessage({ type: "epoch", on: sends(epochs.state), gen: epochs.gen, mediaMs: mediaMs(), frame: Math.round(ctx.currentTime * ctx.sampleRate) });
  };
  const update = (force = false) => {
    const gen = epochs.gen;
    out(epochs.update(state(), force));
    if (epochs.gen !== gen) anchor();
  };

  const onEvent = (e: Event) => {
    if (e.type === "waiting") waiting = true;
    else if (e.type === "playing" || e.type === "emptied") waiting = false;
    update(true);
  };
  for (const type of EVENTS) video.addEventListener(type, onEvent);

  const onMessage = (e: MessageEvent<FromWorklet>) => {
    const m = e.data;
    if (m.type === "full") {
      if (m.gen === epochs.gen) update(true);
      return;
    }
    // The sample count left the element's clock: start over from the clock. The clock is read now, so the time the
    // context has played since the chunk's block is taken off first: a busy page is not drift.
    const ctx = node?.context;
    const lateMs = ctx ? ((ctx.currentTime * ctx.sampleRate - m.frame) * 1000) / ctx.sampleRate : 0;
    if (m.gen === epochs.gen && sends(epochs.state) && drifted(m, mediaMs() - lateMs)) update(true);
    else {
      const command = epochs.chunk(m);
      if (command) send(command);
    }
    node?.port.postMessage({ type: "give", pcm: m.pcm }, [m.pcm.buffer as ArrayBuffer]);
  };

  return {
    /** The core's `listen` and the audio being played. */
    set(next: { listen: boolean; track: string | null }) {
      listen = next.listen;
      track = next.track;
      update();
      if (!listen) return;
      if (tapped === false) out(epochs.unavailable("no tap"));
      if (tapped !== undefined) return;
      tapped = true;
      void speechNode(video).then((made) => {
        if (stopped) return;
        node = made;
        tapped = !!made;
        if (!made) return out(epochs.unavailable("no tap"));
        made.port.onmessage = onMessage;
        anchor();
      });
    },
    stop() {
      stopped = true;
      for (const type of EVENTS) video.removeEventListener(type, onEvent);
      if (!node) return;
      node.port.onmessage = null;
      node.port.postMessage({ type: "epoch", on: false, gen: epochs.gen, mediaMs: 0, frame: 0 });
    },
  };
}
