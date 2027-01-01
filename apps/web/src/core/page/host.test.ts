import { describe, expect, test } from "bun:test";
import type { HostRequest, HostResponse } from "../../../../webos/service/host";
import { type HostCore, pageHost, type Slot, type SyncHandle, writtenPrivate } from "./host";

/** An OPFS handle over an array. */
function memory(): SyncHandle & { bytes: number[] } {
  const h = {
    bytes: [] as number[],
    read(buf: Uint8Array, { at }: { at: number }) {
      const got = h.bytes.slice(at, at + buf.length);
      buf.set(got);
      return got.length;
    },
    write(buf: Uint8Array, { at }: { at: number }) {
      for (let i = 0; i < buf.length; i++) h.bytes[at + i] = buf[i] as number;
      return buf.length;
    },
    truncate: (size: number) => void (h.bytes.length = size),
    flush() {},
    getSize: () => h.bytes.length,
    close() {},
  };
  return h;
}

const request = (over: Partial<HostRequest> = {}): string =>
  JSON.stringify({ method: "GET", url: "https://addon.example/x", headers: [], addresses: [], timeoutMs: 1000, maxBytes: 100, ...over });

/** Runs one fetch and answers with what the core got. */
async function fetched(send: (url: string, init: RequestInit) => Promise<Response>, over: Partial<HostRequest> = {}): Promise<HostResponse> {
  return new Promise((ok) => {
    const core: HostCore = { fire() {}, resolved() {}, fetched: (_, json) => ok(JSON.parse(json) as HostResponse) };
    pageHost({ core: () => core, slots: [], died() {}, fetch: send as typeof fetch }).fetch(1, request(over));
  });
}
const body = (r: HostResponse) => atob(r.body ?? "");

describe("fetch", () => {
  test("answers status, headers, body and the final address", async () => {
    const r = await fetched(async () => new Response("hello", { status: 201, headers: { "x-a": "b" } }));
    expect([r.status, body(r), r.truncated, r.finalUrl]).toEqual([201, "hello", false, "https://addon.example/x"]);
    expect(r.headers).toContainEqual(["x-a", "b"]);
  });

  test("drops the headers a page may not set, and follows redirects only without private ones", async () => {
    const seen: RequestInit[] = [];
    const send = async (_: string, init: RequestInit) => (seen.push(init), new Response(""));
    await fetched(send, { headers: [["User-Agent", "m"], ["Host", "a"], ["Referer", "r"], ["Sec-Fetch-Mode", "x"], ["Accept", "a/b"]] });
    await fetched(send, { headers: [["Authorization", "Bearer t"]] });
    expect(seen[0]?.headers).toEqual([["Accept", "a/b"]]);
    expect([seen[0]?.redirect, seen[1]?.redirect]).toEqual(["follow", "error"]);
  });

  test("a whole read past the cap fails, a prefix read stops at it", async () => {
    const long = async () => new Response("0123456789");
    expect(await fetched(long, { maxBytes: 4 })).toEqual({ error: "cap" });
    const prefix = await fetched(long, { prefixBytes: 4 });
    expect([body(prefix), prefix.truncated]).toEqual(["0123", true]);
  });

  test("a redirect from a public to a private address is refused", async () => {
    const send = async () => Object.defineProperty(new Response("secret"), "url", { value: "http://192.168.1.1/" });
    expect(await fetched(send)).toEqual({ error: "refused" });
  });

  test("a rejected fetch is blocked; a timeout and a broken body keep their kinds", async () => {
    // A page cannot tell "refused by CORS" from "host down": both reject with a TypeError.
    expect(await fetched(async () => Promise.reject(new TypeError("no")))).toEqual({ error: "blocked" });
    const broken = async () => new Response(new ReadableStream({ pull: (c) => c.error(new TypeError("cut")) }));
    expect(await fetched(broken)).toEqual({ error: "reset" });
    const hang = (_: string, init: RequestInit) => new Promise<Response>((_, no) => init.signal?.addEventListener("abort", () => no(new Error("aborted"))));
    expect(await fetched(hang, { timeoutMs: 5 })).toEqual({ error: "timeout" });
  });

  test("an aborted fetch answers nothing", async () => {
    let answers = 0;
    const core: HostCore = { fire() {}, resolved() {}, fetched: () => void answers++ };
    const host = pageHost({ core: () => core, slots: [], died() {}, fetch: (async () => new Response("x")) as unknown as typeof fetch });
    host.fetch(1, request());
    host.abort(1);
    await Bun.sleep(10);
    expect(answers).toBe(0);
  });
});

test("private addresses as written", () => {
  for (const url of ["http://localhost/", "http://a.local/", "http://127.1/", "http://10.0.0.1/", "http://172.20.0.1/", "http://192.168.0.2/", "http://[::1]/", "http://[fd00::1]/", "http://[::ffff:127.0.0.1]/", "http://2130706433/"]) {
    expect([url, writtenPrivate(new URL(url).hostname)]).toEqual([url, true]);
  }
  for (const url of ["https://example.com/", "https://172.32.0.1/", "https://8.8.8.8/", "https://fcdn.example/", "https://[2606:4700::1]/"]) {
    expect([url, writtenPrivate(new URL(url).hostname)]).toEqual([url, false]);
  }
});

test("timers fire once and a cleared one never does", async () => {
  const fired: number[] = [];
  const host = pageHost({ core: () => ({ fire: (id: number) => fired.push(id), fetched() {}, resolved() {} }), slots: [], died() {} });
  host.setTimer(1, 7);
  host.setTimer(1, 8);
  host.clearTimer(8);
  await Bun.sleep(10);
  expect(fired).toEqual([7]);
});

test("files are the slots the Worker opened; nothing else exists", () => {
  const slots: Slot[] = [{ path: "/data/library.sqlite", handle: memory(), exists: false }];
  const host = pageHost({ core: () => ({ fire() {}, fetched() {}, resolved() {} }), slots, died() {} });
  expect(host.fsOpen("/data/other", true)).toBe(-1);
  expect(host.fsOpen("/data/library.sqlite", false)).toBe(-1);
  const fd = host.fsOpen("/data/library.sqlite", true);
  expect(host.fsExists("/data/library.sqlite")).toBe(true);
  expect(host.fsWrite(fd, new Uint8Array([1, 2, 3]), 0)).toBe(true);
  expect(host.fsSize(fd)).toBe(3);
  const back = new Uint8Array(8);
  expect(host.fsRead(fd, back, 1)).toBe(2);
  expect(host.fsUnlink("/data/library.sqlite")).toBe(true);
  expect([host.fsExists("/data/library.sqlite"), host.fsSize(fd)]).toEqual([false, 0]);
  expect(host.fsSize(9)).toBe(-1);
});

test("localhost names resolve to the loopback address, so the core's own guard sees them", async () => {
  const got: string[] = [];
  const host = pageHost({ core: () => ({ fire() {}, fetched() {}, resolved: (_, list) => got.push(list) }), slots: [], died() {} });
  for (const [id, name] of ["localhost", "a.localhost", "LocalHost.", "addon.example", "localhost.example"].entries()) host.resolve(id, name);
  await Bun.sleep(5);
  expect(got).toEqual(['["127.0.0.1"]', '["127.0.0.1"]', '["127.0.0.1"]', '["93.184.216.34"]', '["93.184.216.34"]']);
});
