/** The adapter that runs these specs on the page build: the core lives in the page's Worker and its storage in the
 * browser context, so every new context is seeded as global-setup.ts seeds the bridge, and `Client` talks to the
 * Worker of the context's page. */

import { type BrowserContext, expect, type Page, test as base, type WebSocketRoute } from "@playwright/test";
import { BBB_ID } from "./source";
import { Client, GOT, PORTS, until, watch, wires, type Wire } from "./core";

/** A public name the browser resolves to this machine: the core refuses a private address. */
export const SOURCE_HOST = "films.example.net";

/** Ids of the fixture's own `Client`s start here: far from any the app or a spec numbers its messages with. */
const CLIENT = 1_000_000_000;

type PageWorld = {
  __mqCore?: Worker;
  __mqLoad?: string;
  /** To the Worker, past the routing. */
  __mqPost?: (message: unknown) => void;
  /** From the Worker to the app, past the routing. */
  __mqDeliver?: (data: unknown) => void;
  /** Set by an init script of a routed context or page. */
  __mqRouted?: boolean;
  __mqWire?: (said: { load: string; open?: true; app?: string; core?: string }) => void;
  __mqSay?: (text: string) => void;
};

/** Keeps the core's Worker and stands between it and the app: what a `Client` asked goes back to the test, and on a
 * routed page the app's and the core's texts go to the test in place of each other. */
function hook(client: number) {
  const w = window as unknown as PageWorld;
  const Real = window.Worker;
  const load = (w.__mqLoad = String(Math.random()));
  window.Worker = class extends Real {
    private core = false;
    constructor(url: string | URL, options?: WorkerOptions) {
      super(url, options);
      if (w.__mqCore) return;
      this.core = true;
      w.__mqCore = this;
      const injected = new WeakSet<Event>();
      const subs = new Set<number>();
      w.__mqPost = (message) => Real.prototype.postMessage.call(this, message);
      w.__mqDeliver = (data) => {
        const e = new MessageEvent("message", { data });
        injected.add(e);
        this.dispatchEvent(e);
      };
      // Added before the app sets `onmessage`, so it can keep a message from the app.
      this.addEventListener("message", (e) => {
        const d = e.data as { kind?: string; text?: string };
        if (injected.has(e) || d.kind !== "text" || !d.text) return;
        const m = JSON.parse(d.text) as { id?: number; sub?: number; result?: { sub?: number } };
        const asked = m.id !== undefined ? m.id >= client : subs.has(m.sub as number);
        if (asked) {
          if (m.result?.sub !== undefined) subs.add(m.result.sub);
          w.__mqSay?.(d.text);
        } else if (w.__mqRouted) w.__mqWire?.({ load, core: d.text });
        else return;
        e.stopImmediatePropagation();
      });
      if (w.__mqRouted) w.__mqWire?.({ load, open: true });
    }
    postMessage(message: unknown, options?: unknown) {
      const m = message as { kind?: string; text?: string };
      if (this.core && w.__mqRouted && m.kind === "text") w.__mqWire?.({ load, app: m.text });
      else super.postMessage(message, options as StructuredSerializeOptions);
    }
  };
}

/** One page load's socket to the core, as a spec's `routeWebSocket` handler sees it. */
type Conn = { page: Page; load: string; app?: (text: string) => void; forward?: boolean; servers: Set<(text: string) => void>; closers: (() => void)[] };
type Handler = (ws: WebSocketRoute) => unknown;

const routes = new WeakMap<BrowserContext | Page, Handler>();
const conns = new WeakMap<Page, Conn>();
/** The connection whose handler is running: a socket it opens is that connection's upstream. */
let connecting: Conn | null = null;

function inPage(conn: Conn, how: "__mqPost" | "__mqDeliver", data: unknown) {
  // A page that has gone, or loaded again, hears nothing of its old socket.
  void conn.page
    .evaluate(([load, how, data]) => {
      const w = window as unknown as PageWorld;
      if (w.__mqLoad === load) w[how as "__mqPost"]?.(data);
    }, [conn.load, how, data] as const)
    .catch(() => {});
}
const toCore = (conn: Conn, text: string | Buffer) => inPage(conn, "__mqPost", { kind: "text", text: String(text) });

function route(conn: Conn): WebSocketRoute {
  const url = () => `ws://127.0.0.1:${PORTS.vite}/ws`;
  const ws = {
    url,
    onMessage: (h: (text: string) => void) => void (conn.app = h),
    send: (text: string | Buffer) => inPage(conn, "__mqDeliver", { kind: "text", text: String(text) }),
    onClose: (h: () => void) => void conn.closers.push(h),
    close: async () => inPage(conn, "__mqDeliver", { kind: "died", message: "closed by the test" }),
    connectToServer() {
      let on: ((text: string) => void) | undefined;
      conn.forward = true;
      conn.servers.add((text) => (on ? on(text) : ws.send(text)));
      return { url, send: (text: string | Buffer) => toCore(conn, text), onMessage: (h: (text: string) => void) => void (on = h) };
    },
  };
  return ws as unknown as WebSocketRoute;
}

async function routing(context: BrowserContext) {
  await context.exposeBinding("__mqWire", ({ page }, said: { load: string; open?: true; app?: string; core?: string }) => {
    let conn = conns.get(page);
    if (said.open) {
      conn?.closers.forEach((c) => c());
      conns.set(page, (conn = { page, load: said.load, servers: new Set(), closers: [] }));
      const handler = routes.get(page) ?? routes.get(context);
      connecting = conn;
      handler?.(route(conn));
      connecting = null;
    }
    if (conn?.load !== said.load) return;
    if (said.app !== undefined) {
      if (conn.app) conn.app(said.app);
      else if (conn.forward) toCore(conn, said.app);
    }
    if (said.core !== undefined) for (const s of conn.servers) s(said.core);
  });
  const routed = (on: BrowserContext | Page) => async (_url: unknown, handler: Handler) => {
    routes.set(on, handler);
    await on.addInitScript(() => void ((window as unknown as PageWorld).__mqRouted = true));
  };
  context.routeWebSocket = routed(context) as BrowserContext["routeWebSocket"];
  context.on("page", (page) => {
    page.routeWebSocket = routed(page) as Page["routeWebSocket"];
    // A test that only watches what the page sends: a route that passes everything on.
    const on = page.on.bind(page) as (event: string, fn: (arg: any) => void) => Page;
    page.on = ((event: string, fn: (arg: any) => void) => {
      if (event !== "websocket") return on(event, fn);
      void page.routeWebSocket(/\/ws$/, (ws) => {
        const server = ws.connectToServer();
        const watching: ((frame: { payload: string }) => void)[] = [];
        fn({ on: (what: string, h: (frame: { payload: string }) => void) => what === "framesent" && watching.push(h) });
        ws.onMessage((m) => {
          for (const h of watching) h({ payload: String(m) });
          server.send(m);
        });
      });
      return page;
    }) as Page["on"];
  });
}

/** The socket a spec opens to the bridge from the test's own process: the upstream of the route whose handler is
 * running, else a client of its own on the current page's core. */
function socketToPage(Real: typeof WebSocket) {
  return class extends EventTarget {
    static CONNECTING = 0;
    static OPEN = 1;
    static CLOSING = 2;
    static CLOSED = 3;
    readyState = 0;
    send: (text: string) => void = () => {};
    close: () => void = () => {};
    constructor(url: string | URL) {
      super();
      if (String(url) !== `ws://127.0.0.1:${PORTS.bridge}/ws`) return new Real(url) as never;
      const hear = (text: string) => void this.dispatchEvent(new MessageEvent("message", { data: text }));
      const conn = connecting;
      let ready = Promise.resolve();
      if (conn) {
        conn.servers.add(hear);
        this.send = (text) => toCore(conn, text);
        this.close = () => {
          conn.servers.delete(hear);
          this.readyState = 3;
        };
      } else {
        const wire = wires.make(String(url));
        ready = wire.ready;
        wire.onText(hear);
        this.send = (text) => wire.send(text);
        this.close = () => {
          wire.close();
          this.readyState = 3;
        };
      }
      // After the caller has added its listeners.
      void ready.then(() => setTimeout(() => {
        this.readyState = 1;
        this.dispatchEvent(new Event("open"));
      }));
    }
  } as unknown as typeof WebSocket;
}

const heard = new WeakMap<Page, Set<(text: string) => void>>();
// Ids far from the app's own, so neither takes the other's replies.
let clients = 0;
/** The test's newest open context, whose core a `Client` talks to. */
let current: BrowserContext | null = null;
/** Prefs a test set before it had a context: every context's core is its own, so each one made after gets them. */
let ahead: object[] = [];

async function listen(page: Page) {
  let all = heard.get(page);
  if (all) return all;
  heard.set(page, (all = new Set()));
  await page.exposeFunction("__mqSay", (text: string) => heard.get(page)?.forEach((h) => h(text)));
  return all;
}

function pageWire(page: () => Promise<Page>): Wire {
  const base = CLIENT + ++clients * 1_000_000;
  let on: (text: string) => void = () => {};
  let to: Page | undefined;
  // The bridge drops a socket's views with it; the page's core has one session, so `close` drops them itself.
  const subs = new Set<number>();
  let closes = 0;
  let out = Promise.resolve();
  const mine = (text: string) => {
    const m = JSON.parse(text) as { id?: number; sub?: number; result?: { sub?: number } };
    if (m.result?.sub !== undefined && m.id !== undefined && m.id > base && m.id < base + 1_000_000) subs.add(m.result.sub);
    if (m.id === undefined) return on(text);
    if (m.id > base && m.id < base + 1_000_000) on(JSON.stringify({ ...m, id: m.id - base }));
  };
  const post = (m: object) => {
    out = out
      .then(async () => {
        const next = await page();
        if (next !== to) {
          (await listen(next)).add(mine);
          to = next;
          if (to.url() === "about:blank") await to.goto("/");
          await to.waitForFunction(() => !!(window as unknown as PageWorld).__mqCore);
        }
        await to.evaluate((t) => (window as unknown as PageWorld).__mqPost?.({ kind: "text", text: t }), JSON.stringify(m));
      })
      .catch(() => {});
  };
  return {
    ready: Promise.resolve(),
    send(text) {
      const m = JSON.parse(text) as { id: number; op?: string; sub?: number; patch?: object };
      if (m.op === "unsubscribe") subs.delete(m.sub as number);
      if (!current && m.op === "setPrefs" && Object.keys(m.patch ?? {}).length) ahead.push(m.patch as object);
      post({ ...m, id: base + m.id });
    },
    onText: (handler) => void (on = handler),
    close: () => {
      for (const sub of subs) post({ id: base + 900_000 + ++closes, op: "unsubscribe", sub });
      subs.clear();
      void out.then(() => void (to && heard.get(to)?.delete(mine)));
    },
  };
}

/** global-setup.ts's profile, made in this context's own core. */
async function seed(context: BrowserContext) {
  // The seed's own writes are not the test's.
  const patches = [...ahead];
  const page = await context.newPage();
  await page.goto("/");
  wires.make = () => pageWire(async () => page);
  const c = new Client();
  for (const url of [
    "https://v3-cinemeta.strem.io/manifest.json",
    "https://opensubtitles-v3.strem.io/manifest.json",
    "https://torrentio.strem.fun/manifest.json",
    `http://${SOURCE_HOST}:${PORTS.source}/manifest.json`,
  ]) {
    // Public addons sometimes miss the core's fetch limit; try thrice, as global-setup.ts.
    for (let attempt = 1; ; attempt++) {
      try {
        await c.req("installAddon", { url });
        break;
      } catch (e) {
        if (attempt === 3) throw e;
      }
    }
  }
  await c.req("setPrefs", { patch: { defaultsSeen: 1 } });
  for (const patch of patches) await c.req("setPrefs", { patch });
  await watch(c, { kind: "series", itemId: GOT.id, videoId: GOT.resume, title: "Game of Thrones", season: 2, episode: 3 }, 21 * 60_000, 57 * 60_000);
  await watch(c, { kind: "movie", itemId: BBB_ID, videoId: BBB_ID, title: "Big Buck Bunny", via: "Sample Source" }, 150_000, 596_000);
  for (const [kind, id] of [["series", GOT.id], ["movie", BBB_ID], ["series", "tt0096697"], ["series", "tt0121955"]] as const) {
    const title = await c.subscribe<{ header?: { state: { state: string } } }>("title", { kind, id });
    await until(`details for ${id}`, () => (c.header<{ state: { state: string } }>(title.sub) ?? title.now().header)?.state.state === "ready");
    await c.command(title.sub, { type: "setInLibrary", value: true });
    await c.req("unsubscribe", { sub: title.sub });
  }
  // A new open of the page's core adds the recommended addons, which the bridge's core never does: off again.
  await page.reload();
  const again = new Client();
  const addons = await again.subscribe<{ addons: { url: string }[] }>("addons");
  const extra = addons.now().addons.slice(4);
  for (const a of extra) await again.req("removeAddon", { url: a.url });
  again.close();
  c.close();
  // A reload lets the core save before the tab goes, and frees the one-tab lock.
  await page.close({ runBeforeUnload: false });
  ahead = patches;
}

async function prepare(context: BrowserContext) {
  await context.addInitScript(hook, CLIENT);
  await seed(context);
  await routing(context);
}

const firstPage = async (context: BrowserContext) => context.pages()[0] ?? (await context.newPage());

export const pageTest = base.extend<{ seededContexts: void }>({
  seededContexts: [
    async ({ browser }, use) => {
      // The core hands logos and subtitles out at a local address no page can load: no picture may ask for one.
      const local: string[] = [];
      const real = browser.newContext;
      ahead = [];
      current = null;
      const make = (options?: Parameters<typeof real>[0]) => real.call(browser, { baseURL: `http://127.0.0.1:${PORTS.vite}`, colorScheme: "dark", ...options });
      // Until the test has a context of its own, a `Client` talks to the core of one made for it alone.
      let early: Promise<BrowserContext> | undefined;
      const wire = () => pageWire(async () => firstPage(current ?? (await (early ??= alone()))));
      const alone = async () => {
        const context = await make();
        await prepare(context);
        wires.make = wire;
        return context;
      };
      wires.make = wire;
      browser.newContext = async function (options) {
        // The test's own `use` options are for its `context` fixture; a spec's contexts get the address here.
        const context = await make(options);
        await prepare(context);
        context.on("request", (r) => {
          const url = new URL(r.url());
          if (r.resourceType() === "image" && url.hostname === "127.0.0.1" && url.port !== String(PORTS.vite)) local.push(url.href);
        });
        context.on("close", () => void (current === context && (current = null)));
        current = context;
        wires.make = wire;
        return context;
      };
      const Real = globalThis.WebSocket;
      globalThis.WebSocket = socketToPage(Real);
      await use();
      globalThis.WebSocket = Real;
      browser.newContext = real;
      await (await early)?.close();
      expect(local, "pictures asked at a local address").toEqual([]);
    },
    { auto: true },
  ],
});
