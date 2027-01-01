import { expect, test } from "bun:test";
import { Bridge } from "../bridge";
import type { FromWorker, ToWorker } from "./protocol";
import { type CoreWorker, deviceSeed, pageTransport } from "./transport";

const deaf = { elsewhere() {}, free() {}, memoryOnly() {} };

function fake() {
  const got: ToWorker[] = [];
  let ended = false;
  const worker: CoreWorker = { postMessage: (m) => void got.push(m), terminate: () => void (ended = true), onmessage: null, onerror: null };
  const say = (data: FromWorker) => worker.onmessage?.({ data });
  return { worker, got, say, ended: () => ended };
}

test("what is sent before the Worker starts waits, then goes in order after open", async () => {
  const w = fake();
  let start = () => {};
  const bridge = new Bridge(pageTransport(deaf, () => w.worker, (run) => (start = run), () => "seed"));
  const reply = bridge.request("ping");
  expect(w.got).toEqual([]);
  start();
  void bridge.request("ping2").catch(() => {});
  expect(w.got.map((m) => m.kind)).toEqual(["open", "text", "text"]);
  w.say({ kind: "text", text: JSON.stringify({ id: 1, ok: true, result: "pong" }) });
  expect(await reply).toBe("pong");
});

test("another tab, its end and memory only are told; a dead core closes the link", async () => {
  const w = fake();
  const heard: string[] = [];
  const hears = { elsewhere: () => heard.push("elsewhere"), free: () => heard.push("free"), memoryOnly: () => heard.push("memoryOnly") };
  const bridge = new Bridge(pageTransport(hears, () => w.worker, (run) => run(), () => "seed"));
  w.say({ kind: "elsewhere" });
  w.say({ kind: "free" });
  w.say({ kind: "memoryOnly" });
  expect(heard).toEqual(["elsewhere", "free", "memoryOnly"]);
  expect(w.ended()).toBe(false);
  const reply = bridge.request("ping");
  const error = console.error;
  console.error = () => {};
  w.say({ kind: "died", message: "boom" });
  console.error = error;
  await expect(reply).rejects.toThrow("connection closed");
  expect(w.ended()).toBe(true);
});

test("the seed is kept, and made anew where storage is refused", () => {
  const kept = new Map<string, string>();
  const store = () => ({ getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v) });
  const seed = deviceSeed(store);
  expect(seed).toMatch(/^[0-9a-f]{64}$/);
  expect(deviceSeed(store)).toBe(seed);
  const refused = () => {
    throw new Error("SecurityError");
  };
  expect(deviceSeed(refused)).toMatch(/^[0-9a-f]{64}$/);
});
