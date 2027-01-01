/** What `mq-wasm` imports as `mqHost` (apps/webos/service/host.d.ts), for a browser Worker: fetch, timers and the
 * database's files on OPFS sync handles. The Worker (worker.ts) owns the handles and the core; this file has no
 * globals of its own, so tests run it with fakes. */

import type { HostRequest, HostResponse, MqHost } from "../../../../webos/service/host";

/** An OPFS sync access handle, as far as the host uses one. */
export interface SyncHandle {
  read(buf: Uint8Array, options: { at: number }): number;
  write(buf: Uint8Array, options: { at: number }): number;
  truncate(size: number): void;
  flush(): void;
  getSize(): number;
  close(): void;
}

/** A file the core may open, its handle taken before the core starts: SQLite asks synchronously. */
export interface Slot {
  path: string;
  handle: SyncHandle;
  exists: boolean;
}

/** The exports the host answers through. */
export interface HostCore {
  fire(id: number): void;
  fetched(id: number, response: string): void;
  resolved(id: number, addresses: string): void;
}

export interface HostDeps {
  core: () => HostCore;
  /** Empty when storage is refused: the core then runs in memory and asks for no file. */
  slots: Slot[];
  died: (message: string) => void;
  log?: (level: number, line: string) => void;
  fetch?: typeof fetch;
}

// A page has no DNS: one public address passes the core's scope rules, and the browser's own local-network rules hold.
const PUBLIC_ADDRESS = '["93.184.216.34"]';

// Headers a page may not set, plus User-Agent: one a browser does take would force a preflight most hosts refuse.
const FORBIDDEN = /^(accept-charset|accept-encoding|access-control-request-.*|connection|content-length|cookie2?|date|dnt|expect|host|keep-alive|origin|permissions-policy|proxy-.*|referer|sec-.*|set-cookie|te|trailer|transfer-encoding|upgrade|user-agent|via)$/i;
// Anything beyond these may be a credential, which a redirect must not carry elsewhere.
const PLAIN = /^(accept|accept-language|content-type|range)$/i;

/** Whether `hostname` (as `URL` writes it) is written as a private address. Names are not resolved. */
export function writtenPrivate(hostname: string): boolean {
  const h = hostname.toLowerCase().replace(/\.$/, "");
  if (h === "localhost" || /\.(localhost|local)$/.test(h)) return true;
  const v6 = /^\[(.*)\]$/.exec(h)?.[1];
  if (v6 !== undefined) return v6 === "::" || v6 === "::1" || /^(f[cd]|fe[89ab])/.test(v6) || v6.startsWith("::ffff:");
  const v4 = /^(\d+)\.(\d+)\.\d+\.\d+$/.exec(h);
  if (!v4) return false;
  const [a, b] = [Number(v4[1]), Number(v4[2])];
  return a === 0 || a === 10 || a === 127 || (a === 100 && b >= 64 && b < 128) || (a === 169 && b === 254) || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168);
}

const toBase64 = (bytes: Uint8Array) => {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
};
const fromBase64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

/** The body up to the request's cap: a prefix read stops there, a whole read past `maxBytes` fails. */
async function read(res: Response, req: HostRequest): Promise<{ body: Uint8Array; truncated: boolean } | null> {
  const cap = req.prefixBytes ?? req.maxBytes;
  const parts: Uint8Array[] = [];
  let size = 0;
  let truncated = false;
  const reader = res.body?.getReader();
  // A stream that breaks while it is dropped is no error of the core's.
  const drop = () => void reader?.cancel().catch(() => {});
  while (reader) {
    const { done, value } = await reader.read();
    if (done) break;
    if (value.length > cap - size) {
      if (req.prefixBytes === undefined) return (drop(), null);
      parts.push(value.subarray(0, cap - size));
      size = cap;
      truncated = true;
    } else {
      parts.push(value);
      size += value.length;
    }
    if (truncated || (req.prefixBytes !== undefined && size >= cap)) {
      drop();
      break;
    }
  }
  const body = new Uint8Array(size);
  let at = 0;
  for (const part of parts) {
    body.set(part, at);
    at += part.length;
  }
  return { body, truncated };
}

export function pageHost({ core, slots, died, log = () => {}, fetch: send = fetch }: HostDeps): MqHost {
  const timers = new Map<number, ReturnType<typeof setTimeout>>();
  const inflight = new Map<number, AbortController>();
  const slot = (path: string) => slots.findIndex((s) => s.path === path);
  // A file call answers false or -1, never throws (host.d.ts).
  const tried = <T>(fd: number, no: T, use: (h: SyncHandle) => T): T => {
    const s = slots[fd];
    if (!s) return no;
    try {
      return use(s.handle);
    } catch (e) {
      console.warn("file:", e);
      return no;
    }
  };

  async function run(req: HostRequest, signal: AbortSignal): Promise<HostResponse> {
    const url = new URL(req.url);
    const headers = req.headers.filter(([name]) => !FORBIDDEN.test(name));
    const sent = send(req.url, {
      method: req.method,
      headers,
      body: req.body ? fromBase64(req.body) : undefined,
      signal,
      credentials: "omit",
      referrerPolicy: "no-referrer",
      redirect: headers.every(([name]) => PLAIN.test(name)) ? "follow" : "error",
    });
    // A page cannot tell "refused by CORS" from "host down": both reject. The core lets the player try such a video.
    const res = await sent.catch((e) => {
      if (signal.aborted) throw e;
      return null;
    });
    if (!res) return { error: "blocked" };
    // The browser followed the redirects: none may have led from a public host to a private one.
    const final = res.url || req.url;
    if (writtenPrivate(new URL(final).hostname) && !writtenPrivate(url.hostname)) return { error: "refused" };
    const got = await read(res, req);
    if (!got) return { error: "cap" };
    return { status: res.status, headers: [...res.headers], body: toBase64(got.body), truncated: got.truncated, finalUrl: final };
  }

  return {
    fsOpen(path, create) {
      const i = slot(path);
      const s = slots[i];
      if (!s || (!s.exists && !create)) return -1;
      s.exists = true;
      return i;
    },
    fsExists: (path) => slots[slot(path)]?.exists === true,
    fsRead: (fd, buf, at) => tried(fd, -1, (h) => h.read(buf, { at })),
    fsWrite: (fd, buf, at) => tried(fd, false, (h) => h.write(buf, { at }) === buf.length),
    fsSync: (fd) => tried(fd, false, (h) => (h.flush(), true)),
    fsTruncate: (fd, size) => tried(fd, false, (h) => (h.truncate(size), true)),
    fsSize: (fd) => tried(fd, -1, (h) => h.getSize()),
    // The handles stay open for the Worker's life.
    fsClose() {},
    fsUnlink(path) {
      const i = slot(path);
      const s = slots[i];
      if (!s) return false;
      // The OPFS entry stays: an empty file reads back as absent at the next start.
      // Flushed: deleting the journal is SQLite's commit point.
      return tried(i, false, (h) => (h.truncate(0), h.flush(), (s.exists = false), true));
    },
    setTimer(ms, id) {
      timers.set(
        id,
        setTimeout(() => {
          timers.delete(id);
          core().fire(id);
        }, ms),
      );
    },
    clearTimer(id) {
      clearTimeout(timers.get(id));
      timers.delete(id);
    },
    resolve(id, host) {
      // `localhost` names are the one kind a page knows, so the core's own guard sees where they lead.
      const local = /(^|\.)localhost\.?$/i.test(host);
      setTimeout(() => core().resolved(id, local ? '["127.0.0.1"]' : PUBLIC_ADDRESS));
    },
    interfaces: () => "{}",
    fetch(id, request) {
      const abort = new AbortController();
      inflight.set(id, abort);
      let timedOut = false;
      let timer: ReturnType<typeof setTimeout> | undefined;
      // One answer, on a later turn, and none after `abort`.
      const answer = (response: HostResponse) => {
        clearTimeout(timer);
        if (inflight.get(id) !== abort) return;
        inflight.delete(id);
        core().fetched(id, JSON.stringify(response));
      };
      void (async () => {
        const req = JSON.parse(request) as HostRequest;
        timer = setTimeout(() => {
          timedOut = true;
          abort.abort();
        }, req.timeoutMs);
        return run(req, abort.signal);
      })().then(answer, () => answer({ error: timedOut ? "timeout" : "reset" }));
    },
    abort(id) {
      inflight.get(id)?.abort();
      inflight.delete(id);
    },
    log,
    died,
  };
}
