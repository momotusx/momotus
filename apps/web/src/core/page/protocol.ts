/** Between the page (transport.ts) and its core Worker (worker.ts). */
export type ToWorker =
  | { kind: "open"; seed: string }
  | { kind: "text"; text: string }
  /** A subtitle file of the core's, by its path: answered with a `blob:` address. */
  | { kind: "file"; id: number; path: string };
export type FromWorker =
  /** A reply or push of the core's session; `null`: it stopped past its output budget. */
  | { kind: "text"; text: string | null }
  /** The file asked for; `null`: the core has none (the playback ended). */
  | { kind: "file"; id: number; url: string | null }
  /** Another tab holds the database. */
  | { kind: "elsewhere" }
  /** That tab is gone: the core opens here. */
  | { kind: "free" }
  /** Storage is refused: the library lives in memory. */
  | { kind: "memoryOnly" }
  | { kind: "died"; message: string };
