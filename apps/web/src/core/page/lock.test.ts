import { expect, test } from "bun:test";
import { type Locks, takeLock } from "./lock";

/** Web Locks for one name: one holder at a time, waiters in order, a waiter's signal takes it out. */
function locks(): Locks & { release(): void } {
  let held = false;
  const waiting: (() => void)[] = [];
  return {
    request(_, { signal }, run) {
      if (!held) {
        held = true;
        return run();
      }
      return new Promise((ok, no) => {
        const grant = () => ok(run());
        waiting.push(grant);
        signal?.addEventListener("abort", () => (waiting.splice(waiting.indexOf(grant), 1), no(signal.reason)));
      });
    },
    release() {
      const next = waiting.shift();
      held = !!next;
      next?.();
    },
  };
}

test("the first tab takes the lock and keeps it, the second does not", async () => {
  const shared = locks();
  expect(await takeLock(shared, 20)).toBe(true);
  expect(await takeLock(shared, 20)).toBe(false);
});

test("a lock that cannot be asked for is an error, not another tab", async () => {
  const broken: Locks = { request: () => Promise.reject(new Error("SecurityError")) };
  await expect(takeLock(broken, 1000)).rejects.toThrow("SecurityError");
});

test("a wait without a limit is answered when the holder is gone", async () => {
  const shared = locks();
  await takeLock(shared, 20);
  let got: boolean | undefined;
  void takeLock(shared, null).then((ok) => (got = ok));
  await Bun.sleep(40);
  expect(got).toBeUndefined();
  shared.release();
  await Bun.sleep(5);
  expect(got).toBe(true);
});
