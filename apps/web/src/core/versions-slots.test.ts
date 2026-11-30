import { expect, test } from "bun:test";
import { nextToHold, playerHold, versionsSlots } from "./versions-slots";

/** A view that records whether it closed. */
const views: { key: string; closed: boolean; close(): void }[] = [];
const opener = (key: string) => () => {
  const v = { key, closed: false, close: () => void (v.closed = true) };
  views.push(v);
  return v;
};
const slots = () => {
  views.length = 0;
  return versionsSlots<(typeof views)[number]>(() => false);
};

test("nothing is held before Ready; from Ready on, the next episode is", () => {
  const next = { videoId: "tt1:1:4" };
  expect(nextToHold(false, next, false)).toBeNull();
  expect(nextToHold(true, next, false)).toBe("tt1:1:4");
});

test("no next episode, or one downloaded here, holds nothing", () => {
  expect(nextToHold(true, null, false)).toBeNull();
  expect(nextToHold(true, { videoId: "tt1:1:4" }, true)).toBeNull();
});

test("a held view leaves the playing one open, and Next takes it over without opening another", () => {
  const s = slots();
  const playing = s.use("e3", opener("e3")).view;
  s.hold("e4", opener("e4"));
  expect(playing.closed).toBe(false);
  const held = s.held();
  // Next: the next play asks for the held video, gets the very view, and nothing new opens.
  const { view, fresh } = s.use("e4", opener("e4-again"));
  expect(view).toBe(held!);
  expect(fresh).toBe(true);
  expect(views.map((v) => v.key)).toEqual(["e3", "e4"]);
  expect(s.held()).toBeNull();
});

test("the held view closes when another video asks, or when it is let go", () => {
  const s = slots();
  s.use("e3", opener("e3"));
  s.hold("e4", opener("e4"));
  s.use("other", opener("other"));
  expect(views.find((v) => v.key === "e4")?.closed).toBe(true);
  s.hold("e5", opener("e5"));
  s.hold(null, opener("never"));
  expect(views.find((v) => v.key === "e5")?.closed).toBe(true);
  expect(views.some((v) => v.key === "never")).toBe(false);
});

test("a key the shared view has is not held twice", () => {
  const s = slots();
  s.use("e4", opener("e4"));
  s.hold("e4", opener("e4-held"));
  expect(s.held()).toBeNull();
  expect(views.map((v) => v.key)).toEqual(["e4"]);
});

test("a player that leaves lets go of its hold, unless Next's page kept it first", () => {
  const s = slots();
  s.use("e3", opener("e3"));
  s.hold("e4", opener("e4"));
  s.keep("e4");
  s.release("e4");
  expect(s.held()?.key).toBe("e4");
  // Its ask, once the title's name is known, takes it over.
  expect(s.use("e4", opener("e4-again")).view.key).toBe("e4");
  s.hold("e5", opener("e5"));
  s.release("e5");
  expect(views.find((v) => v.key === "e5")?.closed).toBe(true);
});

test("the player page: a play that never reached Ready leaves the last hold alone, and leaving releases later", () => {
  const calls: string[] = [];
  const queued: (() => void)[] = [];
  const page = () => playerHold((key) => calls.push(`release ${key}`), (f) => queued.push(f));
  // Next's page before its Ready: nothing to hold, and it must not close the view it is about to take over.
  const fresh = page();
  fresh.want(null, () => calls.push("hold null"));
  expect(calls).toEqual([]);
  // At Ready it holds its own next episode; the same key again changes nothing.
  fresh.want("e5", () => calls.push("hold e5"));
  fresh.want("e5", () => calls.push("hold e5"));
  expect(calls).toEqual(["hold e5"]);
  // Leaving: the release waits until the new page was made, then runs.
  fresh.leave();
  expect(calls).toEqual(["hold e5"]);
  queued.forEach((f) => f());
  expect(calls).toEqual(["hold e5", "release e5"]);
  // A page that held nothing releases nothing.
  const idle = page();
  idle.leave();
  expect(queued.length).toBe(1);
});
