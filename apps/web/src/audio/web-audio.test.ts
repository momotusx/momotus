import { expect, mock, test } from "bun:test";

// The element's graph (./web-audio.ts) over a fake AudioContext: the subtitle timing never makes one of its own
// (plans/2026-12-11-subtitle-timing-v2.md 16), so with no Sound choice on the element is never taken over.

let leveling = "off";
mock.module("../lib/sound", () => ({ levelingChoice: () => leveling, speakersChoice: () => "auto", soundSupported: () => true }));
mock.module("./leveler-worklet.ts?worker&url", () => ({ default: "leveler" }));
mock.module("./speech-worklet.ts?worker&url", () => ({ default: "speech" }));

let taken = 0;
class FakeNode {
  readonly port = { onmessage: null };
  connect(next: unknown) {
    return next;
  }
  disconnect() {}
}
class FakeContext {
  state = "running";
  readonly destination = { maxChannelCount: 2, channelCount: 2 };
  readonly audioWorklet = { addModule: async () => undefined };
  async resume() {}
  async close() {}
  createMediaElementSource() {
    taken++;
    return new FakeNode();
  }
}
const g = globalThis as Record<string, unknown>;
g.window = { AudioContext: FakeContext };
g.AudioWorkletNode = FakeNode;
const { speechNode } = await import("./web-audio");

const video = () => ({ addEventListener: () => undefined }) as unknown as HTMLVideoElement;

test("with no Sound choice on, the subtitle timing makes no graph and gets no node", async () => {
  expect(await speechNode(video())).toBeUndefined();
  expect(taken).toBe(0);
});

test("on the graph a Sound choice made, the subtitle timing gets its node", async () => {
  leveling = "night";
  expect(await speechNode(video())).toBeInstanceOf(FakeNode);
  expect(taken).toBe(1);
});
