import type { Slot, SyncHandle } from "./host";

export interface LibraryFile {
  getFile(): Promise<{ size: number }>;
  createSyncAccessHandle(): Promise<SyncHandle>;
}
export interface Directory {
  getFileHandle(name: string, options: { create: boolean }): Promise<LibraryFile>;
}

export const DATA = "/data";
const pause = () => new Promise<void>((ok) => setTimeout(ok, 200));

/** The database and its journal, or none where storage is refused (some private windows) and no library is there:
 * a library that exists and cannot be opened fails instead, so it is never shown as empty. */
export async function openSlots(directory: () => Promise<Directory>, wait: () => Promise<void> = pause): Promise<Slot[]> {
  const slots: Slot[] = [];
  let kept = false;
  try {
    const dir = await directory();
    for (const name of ["library.sqlite", "library.sqlite-journal"]) {
      const file = await dir.getFileHandle(name, { create: true });
      kept ||= name === "library.sqlite" && (await file.getFile().then((f) => f.size > 0, () => true));
      // A reload may find the old page's handle not yet released.
      let handle: SyncHandle | undefined;
      for (let attempt = 1; !handle; attempt++) {
        try {
          handle = await file.createSyncAccessHandle();
        } catch (e) {
          if (attempt === 10) throw e;
          await wait();
        }
      }
      slots.push({ path: `${DATA}/${name}`, handle, exists: handle.getSize() > 0 });
    }
    return slots;
  } catch (e) {
    for (const s of slots) s.handle.close();
    // Held by another holder (NoModificationAllowedError) is no refusal of storage.
    if (kept || (e as Error).name === "NoModificationAllowedError") throw e;
    console.warn("storage refused, nothing is kept:", e);
    return [];
  }
}
