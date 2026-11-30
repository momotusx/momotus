/** The Versions views kept open: the one the screens share (playback takes rows by key from it, so it outlives
 * them until a different video asks), and one held for a play still to come, the next episode's while this one
 * plays (plans/idle-prefetch.md 2.1). The held one becomes the shared one when its video asks; an ask for any
 * other video closes it, since the viewer went elsewhere. */
export function versionsSlots<V extends { close(): unknown }>(failed: (v: V) => boolean) {
  let shared: { key: string; view: V } | null = null;
  let held: { key: string; view: V; kept?: boolean } | null = null;
  const dropHeld = () => {
    held?.view.close();
    held = null;
  };
  return {
    shared: () => shared?.view ?? null,
    held: () => held?.view ?? null,
    /** The shared view for `key`, opened with `open` unless it is open already or held. */
    use(key: string, open: () => V): { view: V; fresh: boolean } {
      if (shared?.key === key && !failed(shared.view)) return { view: shared.view, fresh: false };
      shared?.view.close();
      if (held?.key === key && !failed(held.view)) {
        shared = held;
        held = null;
        return { view: shared.view, fresh: true };
      }
      dropHeld();
      shared = { key, view: open() };
      return { view: shared.view, fresh: true };
    },
    /** Holds `key` open beside the shared view; null lets go of the held one. A key the shared view has is left to it. */
    hold(key: string | null, open: () => V) {
      if (held?.key === key) return;
      dropHeld();
      if (key !== null && key !== shared?.key) held = { key, view: open() };
    },
    /** A page for `key` opened (Next's): the held view waits for its ask instead of closing when the last page leaves. */
    keep(key: string) {
      if (held?.key === key) held.kept = true;
    },
    /** The page that held `key` left: the held view closes, unless the page it went to keeps it. */
    release(key: string) {
      if (held?.key === key && !held.kept) dropHeld();
    },
    /** Every view closes (a profile switch). */
    closeAll(): unknown[] {
      const closing = [shared?.view.close(), held?.view.close()];
      shared = null;
      held = null;
      return closing;
    },
  };
}

/** The next episode's Versions to hold while this one plays: from the core's Ready on, so Next and autoplay find
 * its pick settled; none with no next episode, or one downloaded here (it plays from disk). */
export function nextToHold(ready: boolean, next: { videoId: string } | null, downloaded: boolean): string | null {
  return ready && next && !downloaded ? next.videoId : null;
}

/** A player's side of the hold: it changes the hold only for a key of its own (a page that never reached Ready leaves
 * the view the last page held alone), and on leaving lets go of what it held once the next page had its chance to keep
 * it (`later`: after the new page is made). */
export function playerHold(release: (key: string) => void, later: (f: () => void) => void = (f) => setTimeout(f, 0)) {
  let holding: string | null = null;
  return {
    want(key: string | null, hold: () => void) {
      if (key === holding) return;
      holding = key;
      hold();
    },
    leave() {
      const key = holding;
      holding = null;
      if (key !== null) later(() => release(key));
    },
  };
}
