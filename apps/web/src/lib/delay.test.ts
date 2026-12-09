import { expect, test } from "bun:test";
import { atRest, autoNote, type Clock, delayText, delayWords, fpsOf, hold, holdStep, MAX_DELAY, nudge, QUICK, QUICK_STEP, restOf } from "./delay";

/** A clock that only moves when told to, running each timer at its time. */
function testClock() {
  let at = 0;
  let next = 1;
  const timers = new Map<number, { due: number; f: () => void }>();
  const clock: Clock = {
    after: (ms, f) => (timers.set(next, { due: at + ms, f }), next++),
    cancel: (id) => void timers.delete(id),
    now: () => at,
  };
  const run = (ms: number) => {
    const end = at + ms;
    for (;;) {
      const [id, t] = [...timers].sort((a, b) => a[1].due - b[1].due)[0] ?? [];
      if (!t || id === undefined || t.due > end) break;
      timers.delete(id);
      at = t.due;
      t.f();
    }
    at = end;
  };
  return { clock, run };
}

/** What a press held `ms` and then released moves, step by step, rounded to a tenth. */
function pressed(ms: number) {
  const { clock, run } = testClock();
  const moves: number[] = [];
  const h = hold((by) => moves.push(Math.round(by * 10) / 10), clock);
  h.start(1);
  run(ms);
  h.stop(true);
  return moves;
}

test("the first repeat comes at 350 ms, as Stremio's 250 ms wait and its first 100 ms tick", () => {
  // Released at 300 ms: a press, one 0.1 s step.
  expect(pressed(300)).toEqual([0.1]);
  // Released at 400 ms: the tick at 350 ms moved 0.3 s, and the release adds nothing.
  expect(pressed(400)).toEqual([0.3]);
  // Then one every 100 ms, 0.4 s a tick from the first second on.
  expect(pressed(1050)).toEqual([0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.3, 0.4]);
});

test("a hold cut off (blur, a lost pointer, another track) moves nothing more", () => {
  const { clock, run } = testClock();
  const moves: number[] = [];
  const h = hold((by) => moves.push(by), clock);
  h.start(-1);
  run(200);
  h.stop(false);
  run(2000);
  expect(moves).toEqual([]);
});

test("a held press speeds up as Stremio's: 0.3 s a tick, then 0.4, 0.5 and 0.6 from the third second", () => {
  expect(holdStep(350)).toBeCloseTo(0.3, 10);
  expect(holdStep(999)).toBeCloseTo(0.3, 10);
  expect(holdStep(1000)).toBeCloseTo(0.4, 10);
  expect(holdStep(2500)).toBeCloseTo(0.5, 10);
  expect(holdStep(3000)).toBeCloseTo(0.6, 10);
  expect(holdStep(60_000)).toBeCloseTo(0.6, 10);
});

test("a step lands on the 0.05 s grid and stays within 60 s either way", () => {
  // 0.2 + 0.1 is 0.30000000000000004 in floating point: the value is on the grid.
  expect(nudge(0.2, 0.1)).toBe(0.3);
  expect(nudge(0.1, -0.1)).toBe(0);
  expect(Object.is(nudge(0.1, -0.1), -0)).toBe(false);
  expect(nudge(-1.1, -0.6)).toBe(-1.7);
  // Both steps on one grid: an old 0.1 value takes a quarter, and back.
  expect(nudge(0.1, 0.25)).toBe(0.35);
  expect(nudge(0.35, -0.1)).toBe(0.25);
  expect(nudge(0.123, 0)).toBe(0.1);
  expect(nudge(59.9, 0.6)).toBe(MAX_DELAY);
  expect(nudge(-59.9, -0.6)).toBe(-MAX_DELAY);
  expect(nudge(60, 0.1)).toBe(60);
  expect(nudge(59.9, QUICK_STEP)).toBe(60);
});

test("the value shows its sign, at least one decimal and at most two, and reads in words", () => {
  expect(delayText(0)).toBe("0.0 s");
  expect(delayText(0.25)).toBe("+0.25 s");
  expect(delayText(0.5)).toBe("+0.5 s");
  expect(delayText(1)).toBe("+1.0 s");
  expect(delayText(0.3)).toBe("+0.3 s");
  expect(delayText(-0.25)).toBe("−0.25 s");
  expect(delayText(-1.2)).toBe("−1.2 s");
  expect(delayText(60)).toBe("+60.0 s");
  expect(delayWords(0)).toBe("0.0 seconds");
  expect(delayWords(0.3)).toBe("Plus 0.3 seconds");
  expect(delayWords(-1.25)).toBe("Minus 1.25 seconds");
});

/** A quick-shift press held `ms` and released, the value it leaves (from 0). */
function quick(ms: number, dir = 1) {
  const { clock, run } = testClock();
  let value = 0;
  const h = hold((by) => (value = nudge(value, by)), clock, QUICK);
  h.start(dir);
  run(ms);
  h.stop(true);
  return value;
}

test("the quick shift: 0.25 s a tap, four taps read +1.0 s, a reset reads 0.0 s", () => {
  let v = 0;
  for (let i = 0; i < 4; i++) v = nudge(v, QUICK_STEP);
  expect(delayText(v)).toBe("+1.0 s");
  expect(delayText(nudge(0, -QUICK_STEP))).toBe("−0.25 s");
  expect(quick(100)).toBe(0.25);
  expect(quick(100, -1)).toBe(-0.25);
});

test("a held quick shift: first repeat at 400 ms, then every 150 ms, faster each second, 2.0 s moves exactly 4.5 s", () => {
  // Released before the first repeat: one tap.
  expect(quick(300)).toBe(0.25);
  // Ticks at 400, 550, 700 and 850 ms, a quarter each: the release at 990 ms adds nothing.
  expect(quick(990)).toBe(1);
  // Then half a second a tick through the second second: 4 x 0.25 + 7 x 0.5.
  expect(quick(2000)).toBe(4.5);
  expect(quick(2000, -1)).toBe(-4.5);
  // At most a second a tick from the fourth second on; within 60 s.
  expect(QUICK.ramp(3000)).toBe(4);
  expect(QUICK.ramp(60_000)).toBe(4);
  expect(quick(60_000)).toBe(MAX_DELAY);
});

const film = 24000 / 1001;

test("a track rests at its automatic timing, else at 0 and ratio 1", () => {
  expect(restOf({ timing: { ratio: 25 / film, offsetMs: 1950 } })).toEqual({ sec: 1.95, ratio: 25 / film });
  expect(restOf({ timing: null })).toEqual({ sec: 0, ratio: 1 });
  expect(restOf(undefined)).toEqual({ sec: 0, ratio: 1 });
});

test("a conversion names the subtitle's own frame rate, the ratio's numerator", () => {
  expect(fpsOf(25 / film)).toBe("25");
  expect(fpsOf(film / 25)).toBe("23.976");
  expect(fpsOf(24 / film)).toBe("24");
  expect(fpsOf(film / 24)).toBe("23.976");
  expect(fpsOf(25 / 24)).toBe("25");
  expect(fpsOf(24 / 25)).toBe("24");
  // The bridge's Float-rounded ratio still reads.
  expect(fpsOf(Math.fround(25 / film))).toBe("25");
  expect(fpsOf(1)).toBeNull();
  expect(fpsOf(1.5)).toBeNull();
});

test("Reset's rest is the pair, ratio included", () => {
  const pal = { timing: { ratio: 25 / film, offsetMs: 0 } };
  expect(atRest(pal, 0, 25 / film)).toBe(true);
  // Original timing on a conversion whose offset is 0: same offset, other ratio, so Reset shows.
  expect(atRest(pal, 0, 1)).toBe(false);
  expect(atRest(pal, 0.1, 25 / film)).toBe(false);
  expect(atRest({ timing: null }, 0, 1)).toBe(true);
  expect(atRest({ timing: null }, -0.5, 1)).toBe(false);
});

test("the quiet line shows only while the automatic timing is drawn", () => {
  const shifted = { timing: { ratio: 1, offsetMs: 1950 } };
  const pal = { timing: { ratio: 25 / film, offsetMs: 300 } };
  expect(autoNote(shifted, 1.95, 1)).toBe("Timing adjusted to this video");
  expect(autoNote(pal, 0.3, 25 / film)).toBe("Converted from 25 fps");
  // Moved by the viewer, or back on the file's own timing: no line.
  expect(autoNote(shifted, 2.05, 1)).toBeNull();
  expect(autoNote(pal, 0, 1)).toBeNull();
  expect(autoNote(pal, 0.3, 1)).toBeNull();
  // Not checked, or it fits: no line.
  expect(autoNote({ timing: null }, 0, 1)).toBeNull();
});
