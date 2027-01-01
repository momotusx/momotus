/** Between the page (transport.ts) and its core Worker (worker.ts). */
export type ToWorker = { kind: "open"; seed: string } | { kind: "text"; text: string };
export type FromWorker =
  /** A reply or push of the core's session; `null`: it stopped past its output budget. */
  | { kind: "text"; text: string | null }
  /** Another tab holds the database. */
  | { kind: "elsewhere" }
  /** That tab is gone: the core opens here. */
  | { kind: "free" }
  /** Storage is refused: the library lives in memory. */
  | { kind: "memoryOnly" }
  | { kind: "died"; message: string };
