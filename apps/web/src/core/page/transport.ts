/** The core in this page's Worker, behind the Bridge's `Transport` (core/bridge.ts). The Worker starts once the
 * shell has painted; what is sent before then waits in order. */

import type { Transport } from "../bridge";
import { ORIGIN } from "./hosted";
import type { FromWorker, ToWorker } from "./protocol";

export interface CoreWorker {
  postMessage(message: ToWorker): void;
  terminate(): void;
  onmessage: ((e: { data: FromWorker }) => void) | null;
  onerror: ((e: unknown) => void) | null;
}

const spawn = (): CoreWorker => new Worker(new URL("./worker.ts", import.meta.url), { type: "module" }) as unknown as CoreWorker;

/** After the first paint; the timer covers a tab in the background, which paints none. */
const afterPaint = (run: () => void) => {
  let done = false;
  const once = () => {
    if (!done) ((done = true), run());
  };
  requestAnimationFrame(() => setTimeout(once));
  setTimeout(once, 500);
};

/** The device seed (64 hex characters) the core takes its id from, kept where storage allows. */
export function deviceSeed(store: () => Pick<Storage, "getItem" | "setItem"> = () => localStorage): string {
  const fresh = () => Array.from(crypto.getRandomValues(new Uint8Array(32)), (b) => b.toString(16).padStart(2, "0")).join("");
  try {
    const kept = store().getItem("mqDeviceSeed");
    if (kept && /^[0-9a-f]{64}$/.test(kept)) return kept;
    const seed = fresh();
    store().setItem("mqDeviceSeed", seed);
    return seed;
  } catch {
    return fresh();
  }
}

/** What the Worker tells the page besides the core's own messages. */
export interface Hears {
  elsewhere(): void;
  free(): void;
  memoryOnly(): void;
}

let askFile: (path: string) => Promise<string | null> = async () => null;

/** For a file the core hands out itself, the `blob:` address to load in its place (the caller revokes it); `null`
 * for any other address, which loads as it is. */
export function hostedFile(url: string): Promise<string | null> | null {
  return url.startsWith(`${ORIGIN}/`) ? askFile(url.slice(ORIGIN.length)) : null;
}

export function pageTransport(hears: Hears, start: () => CoreWorker = spawn, later: (run: () => void) => void = afterPaint, seed = deviceSeed): Transport {
  let worker: CoreWorker | null = null;
  let closed = false;
  const waiting: string[] = [];
  let receive: (text: string) => void = () => {};
  const closers: (() => void)[] = [];
  const files = new Map<number, (url: string | null) => void>();
  let asked = 0;
  askFile = (path) =>
    new Promise((ok) => {
      if (closed || !worker) return ok(null);
      files.set(++asked, ok);
      worker.postMessage({ kind: "file", id: asked, path });
    });
  const close = () => {
    if (closed) return;
    closed = true;
    for (const ok of files.values()) ok(null);
    files.clear();
    waiting.length = 0;
    worker?.terminate();
    for (const c of closers) c();
  };
  later(() => {
    if (closed) return;
    try {
      worker = start();
    } catch (e) {
      console.error(e);
      return close();
    }
    worker.onmessage = ({ data }) => {
      if (data.kind === "elsewhere" || data.kind === "free" || data.kind === "memoryOnly") hears[data.kind]();
      else if (data.kind === "text" && data.text !== null) receive(data.text);
      else if (data.kind === "file") (files.get(data.id)?.(data.url), files.delete(data.id));
      else {
        if (data.kind === "died") console.error(data.message);
        close();
      }
    };
    worker.onerror = (e) => {
      console.error(e);
      close();
    };
    worker.postMessage({ kind: "open", seed: seed() });
    for (const text of waiting.splice(0)) worker.postMessage({ kind: "text", text });
  });
  return {
    send(text) {
      if (closed) return;
      if (worker) worker.postMessage({ kind: "text", text });
      else waiting.push(text);
    },
    onMessage: (handler) => void (receive = handler),
    onClose: (handler) => void closers.push(handler),
  };
}
