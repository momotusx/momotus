import { expect, mock, test } from "bun:test";
import type { SpeechCommand } from "./speech";

// The page's tap (./speech-tap.ts) over a fake element and worklet node: what goes to the core after a stop, while
// seeking, and when the page reads a chunk late.

type Post = { type: string; gen?: number; on?: boolean };

class FakeNode {
  readonly posts: Post[] = [];
  readonly context = { currentTime: 0, sampleRate: 48_000 };
  readonly port = {
    onmessage: null as ((e: MessageEvent) => void) | null,
    postMessage: (m: Post) => this.posts.push(m),
  };
  /** The worklet posts a chunk. */
  chunk(m: { gen: number; atMs: number; frame: number }) {
    this.port.onmessage?.({ data: { type: "chunk", pcm: new Int16Array(16_000), ...m } } as MessageEvent);
  }
}

let made: (node: FakeNode | undefined) => void = () => {};
mock.module("./web-audio", () => ({
  speechNode: () => new Promise<FakeNode | undefined>((resolve) => (made = resolve)),
}));
const { createSpeechTap } = await import("./speech-tap");

class FakeVideo extends EventTarget {
  paused = false;
  seeking = false;
  playbackRate = 1;
  currentTime = 0;
}

async function tapped() {
  const video = new FakeVideo();
  const sent: SpeechCommand[] = [];
  const tap = createSpeechTap(video as unknown as HTMLVideoElement, (c) => sent.push(c));
  tap.set({ listen: true, track: "k#0" });
  const node = new FakeNode();
  return { video, sent, tap, node, attach: async () => (made(node), await Promise.resolve()) };
}

const chunks = (sent: SpeechCommand[]) => sent.filter((c) => "pcm" in c);

test("with no graph from a Sound choice, the core hears no tap once for the track", async () => {
  const { sent, tap } = await tapped();
  made(undefined);
  await Promise.resolve();
  tap.set({ listen: true, track: "k#0" });
  expect(sent.filter((c) => "unavailable" in c)).toEqual([{ type: "speech", gen: 2, track: "k#0", unavailable: "no tap" }]);
});

test("a tap stopped before its worklet is ready never takes the worklet's chunks", async () => {
  const { sent, tap, node, attach } = await tapped();
  tap.stop();
  await attach();
  expect(node.port.onmessage).toBeNull();
  expect(node.posts.filter((p) => p.type === "epoch" && p.on)).toEqual([]);
});

test("nothing goes out while the element seeks", async () => {
  const { video, sent, node, attach } = await tapped();
  await attach();
  video.seeking = true;
  video.dispatchEvent(new Event("seeking"));
  const gen = node.posts.at(-1)?.gen ?? 0;
  // On time by the clock, so only the seek holds it back.
  node.context.currentTime = 1;
  video.currentTime = 1;
  node.chunk({ gen, atMs: 0, frame: 48_000 });
  expect(chunks(sent)).toEqual([]);
});

test("a chunk the page reads late is checked against the clock when it was made", async () => {
  const { video, sent, node, attach } = await tapped();
  await attach();
  const gen = node.posts.at(-1)?.gen ?? 0;
  // Made at frame 48 000 (1 s), read 250 ms later by a busy page: the element has played on, the stamp is right.
  node.context.currentTime = 1.25;
  video.currentTime = 1.25;
  node.chunk({ gen, atMs: 0, frame: 48_000 });
  expect(chunks(sent)).toHaveLength(1);
  // A stamp 250 ms off the clock is drift: a new gen, and the chunk is dropped.
  node.chunk({ gen, atMs: 250, frame: 48_000 });
  expect(chunks(sent)).toHaveLength(1);
  expect(sent.at(-1)).toMatchObject({ reset: true });
});
