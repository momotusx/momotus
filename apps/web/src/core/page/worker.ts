/** The core's Worker in the page build: takes the one-tab lock and the database's OPFS handles, loads the wasm and
 * runs one Session for the page. */

import init, * as core from "mq-page-core";
import { pageHost } from "./host";
import { takeLock } from "./lock";
import type { FromWorker, ToWorker } from "./protocol";
import { DATA, type Directory, openSlots } from "./slots";

const scope = self as unknown as {
  postMessage(message: FromWorker): void;
  onmessage: ((e: { data: ToWorker }) => void) | null;
  close(): void;
  mqHost: unknown;
  addEventListener(type: "unhandledrejection", listener: (e: { reason: unknown }) => void): void;
};

// Subtitle and logo URLs name this origin, which serves nothing yet: a port browsers block, so a request for one
// fails at once and never asks for the local network.
const ORIGIN = "http://0.0.0.0:1";

function died(message: string) {
  scope.postMessage({ kind: "died", message: message.slice(0, 500) });
  scope.close();
}

// A trap in a task of the core's is a rejection nobody handles: the core is dead.
scope.addEventListener("unhandledrejection", (e) => died(String((e.reason as Error)?.stack ?? e.reason)));

async function start(seed: string): Promise<void> {
  if (!(await takeLock(navigator.locks))) {
    scope.postMessage({ kind: "elsewhere" });
    await takeLock(navigator.locks, null);
    scope.postMessage({ kind: "free" });
  }
  const slots = await openSlots(() => navigator.storage.getDirectory() as unknown as Promise<Directory>);
  if (!slots.length) scope.postMessage({ kind: "memoryOnly" });
  scope.mqHost = pageHost({
    core: () => core,
    slots,
    died,
    log: (level, line) => level <= 2 && console.warn(line),
  });
  await init();
  core.onMessage((_, text) => scope.postMessage({ kind: "text", text }));
  core.open(JSON.stringify({ dataDir: DATA, deviceSeed: seed, node: "browser", origin: ORIGIN, memoryOnly: !slots.length }));
}

// Messages are handled in the order they came, once the core is open.
let ready: Promise<void> = Promise.reject(new Error("not open"));
ready.catch(() => {});
scope.onmessage = ({ data }) => {
  if (data.kind === "open") {
    ready = start(data.seed);
    ready.catch((e) => died(String((e as Error)?.stack ?? e)));
  } else {
    void ready.then(
      () => core.send(1, data.text),
      () => {},
    );
  }
};
