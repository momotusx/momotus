/** One tab owns the database: a Web Lock held for as long as the caller lives. */
export interface Locks {
  request(name: string, options: { signal?: AbortSignal }, run: () => Promise<void>): Promise<unknown>;
}

const NAME = "momotus-core";

/** Takes the lock, or answers false when another tab keeps it. `wait` covers a reload, where the old page's Worker
 * may still be ending; `null` waits without a limit. */
export function takeLock(locks: Locks, wait: number | null = 1500): Promise<boolean> {
  return new Promise((answer, fail) => {
    const signal = wait === null ? undefined : AbortSignal.timeout(wait);
    locks
      .request(NAME, signal ? { signal } : {}, () => {
        answer(true);
        return new Promise<void>(() => {});
      })
      .catch((e: unknown) => (signal?.aborted ? answer(false) : fail(e)));
  });
}
