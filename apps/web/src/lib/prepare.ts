import type { HomeRow } from "../core/generated/HomeRow";
import type { PlayTarget } from "../core/generated/PlayTarget";

/** What the app asks the core to get ready while the device is idle (plans/idle-prefetch.md 2.3.1): Continue
 * Watching's first item as Home shows, and a title page's resume. The core checks the rest (a torrent played here
 * before, what the device holds, the network and the setting). */
export type Prepare = { kind: string; itemId: string; videoId: string };

/** Continue Watching's first tile, when it is Home's first row and names its video. */
export function continueFirst(rows: HomeRow[]): Prepare | null {
  const first = rows[0];
  const tile = first?.rowId === "continue-watching" ? first.tiles[0] : undefined;
  return tile?.videoId ? { kind: tile.kind, itemId: tile.id, videoId: tile.videoId } : null;
}

/** A title page's Play target when it resumes. */
export const resumeOf = (kind: string, itemId: string, target: PlayTarget | null | undefined): Prepare | null =>
  target?.resumeMs != null ? { kind, itemId, videoId: target.videoId } : null;

/** One key per target, so an effect asks once for each. */
export const prepareKey = (p: Prepare | null): string => (p ? `${p.kind}\u001f${p.itemId}\u001f${p.videoId}` : "");

const asked = new Set<string>();
/** True the first time `p` is asked on this page load: Home and a title page come back often, and the core keeps what
 * it prepared or gave up on. A TV on the wasm core has no engine to prepare with. */
export function firstAsk(p: Prepare | null, wasm: boolean): p is Prepare {
  const key = prepareKey(p);
  if (!key || wasm || asked.has(key)) return false;
  asked.add(key);
  return true;
}
