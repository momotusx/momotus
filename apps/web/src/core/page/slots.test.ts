import { expect, test } from "bun:test";
import type { SyncHandle } from "./host";
import { type Directory, openSlots } from "./slots";

const refusal = (name: string) => new DOMException("no", name);

/** An OPFS directory: `sizes` per file, and the names whose sync handle is refused with that error. */
function directory(sizes: Record<string, number>, refuse: Record<string, string> = {}) {
  const closed: string[] = [];
  const dir: Directory = {
    getFileHandle: async (name) => ({
      getFile: async () => ({ size: sizes[name] ?? 0 }),
      createSyncAccessHandle: async () => {
        if (refuse[name]) throw refusal(refuse[name]);
        return { getSize: () => sizes[name] ?? 0, close: () => void closed.push(name) } as unknown as SyncHandle;
      },
    }),
  };
  return { open: async () => dir, closed };
}
const now = async () => {};
const quiet = async <T>(run: () => Promise<T>) => {
  const warn = console.warn;
  console.warn = () => {};
  try {
    return await run();
  } finally {
    console.warn = warn;
  }
};

test("both files open, and what holds data exists", async () => {
  const slots = await openSlots(directory({ "library.sqlite": 4096 }).open, now);
  expect(slots.map((s) => [s.path, s.exists])).toEqual([
    ["/data/library.sqlite", true],
    ["/data/library.sqlite-journal", false],
  ]);
});

test("refused storage with no library there is memory only", async () => {
  const refused = () => Promise.reject(refusal("SecurityError"));
  expect(await quiet(() => openSlots(refused, now))).toEqual([]);
  const handles = directory({}, { "library.sqlite": "SecurityError" });
  expect(await quiet(() => openSlots(handles.open, now))).toEqual([]);
});

test("a library that holds data is never shown as empty", async () => {
  const own = directory({ "library.sqlite": 4096 }, { "library.sqlite": "InvalidStateError" });
  await expect(quiet(() => openSlots(own.open, now))).rejects.toThrow("no");
  const journal = directory({ "library.sqlite": 4096 }, { "library.sqlite-journal": "InvalidStateError" });
  await expect(quiet(() => openSlots(journal.open, now))).rejects.toThrow("no");
  expect(journal.closed).toEqual(["library.sqlite"]);
});

test("a library whose size cannot be read is never shown as empty", async () => {
  const unread: Directory = {
    getFileHandle: async () => ({ getFile: () => Promise.reject(refusal("NotReadableError")), createSyncAccessHandle: () => Promise.reject(refusal("InvalidStateError")) }),
  };
  await expect(quiet(() => openSlots(async () => unread, now))).rejects.toThrow("no");
});

test("a file another holder keeps is not refused storage", async () => {
  const held = directory({}, { "library.sqlite-journal": "NoModificationAllowedError" });
  await expect(quiet(() => openSlots(held.open, now))).rejects.toThrow("no");
  expect(held.closed).toEqual(["library.sqlite"]);
});
