import { beforeEach, describe, expect, test } from "bun:test";

// The shared key rules of focus/dom.ts (plans/tv-dpad.md W1, W4), driven through the listeners `installFocus` puts on
// the window, on stand-ins for the page: a run has no DOM.
type Listener = { fn: (e: Key) => void; capture: boolean };
const listeners: Listener[] = [];
const form = { value: "tv" };
class FakeElement {
  attrs = new Set<string>();
  closest(sel: string) {
    return sel === "[data-repeat]" && this.attrs.has("data-repeat") ? this : null;
  }
  hasAttribute(name: string) {
    return this.attrs.has(name);
  }
}
class FakeInput extends FakeElement {
  value = "";
  readOnly = false;
  selectionStart: number | null = 0;
  selectionEnd: number | null = 0;
  isContentEditable = false;
  dispatchEvent() {
    return true;
  }
}
const noop = () => undefined;
Object.assign(globalThis, {
  window: {
    addEventListener: (type: string, fn: (e: Key) => void, opts?: { capture?: boolean }) => type === "keydown" && listeners.push({ fn, capture: !!opts?.capture }),
  },
  document: {
    documentElement: { dataset: { get form() { return form.value; } } },
    body: {},
    addEventListener: noop,
    querySelector: () => null,
    querySelectorAll: () => [],
    activeElement: null,
  },
  navigator: { userAgent: "Mozilla/5.0" },
  Element: FakeElement,
  HTMLElement: FakeElement,
  HTMLInputElement: FakeInput,
  HTMLTextAreaElement: class {},
  HTMLButtonElement: class {},
  HTMLAnchorElement: class {},
  MutationObserver: class {
    observe = noop;
  },
  getComputedStyle: () => ({ direction: "ltr" }),
  requestAnimationFrame: noop,
  matchMedia: () => ({ matches: false }),
});
const { installFocus } = await import("./dom");
installFocus(noop);

type Key = {
  key: string;
  keyCode: number;
  repeat: boolean;
  isComposing: boolean;
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  target: unknown;
  defaultPrevented: boolean;
  stopped: boolean;
  preventDefault(): void;
  stopImmediatePropagation(): void;
};
/** One keydown through the window's listeners, capture first, as the browser sends it. */
function press(target: unknown, key: string, opts: Partial<Key> = {}): Key {
  const e: Key = {
    key, keyCode: 0, repeat: false, isComposing: false, altKey: false, ctrlKey: false, metaKey: false, target,
    defaultPrevented: false, stopped: false,
    preventDefault() { e.defaultPrevented = true; },
    stopImmediatePropagation() { e.stopped = true; },
    ...opts,
  };
  for (const l of [...listeners.filter((l) => l.capture), ...listeners.filter((l) => !l.capture)]) {
    if (e.stopped) break;
    l.fn(e);
  }
  return e;
}
const field = (value: string, at: number | null = value.length) =>
  Object.assign(new FakeInput(), { value, selectionStart: at, selectionEnd: at });

beforeEach(() => {
  form.value = "tv";
});

describe("a held OK (W1)", () => {
  test("on TV its repeats stop at the window, before any screen's handler", () => {
    const e = press(new FakeElement(), "Enter", { repeat: true });
    expect(e.stopped && e.defaultPrevented).toBe(true);
    expect(press(new FakeElement(), "Enter").stopped).toBe(false);
  });

  test("a drawn key marked data-repeat keeps its repeats: a held Delete deletes on", () => {
    const key = new FakeElement();
    key.attrs.add("data-repeat");
    expect(press(key, "Enter", { repeat: true }).stopped).toBe(false);
  });

  test("off TV a keyboard's held Enter is the page's own", () => {
    form.value = "desktop";
    const e = press(field("text"), "Enter", { repeat: true });
    expect(e.stopped || e.defaultPrevented).toBe(false);
  });
});

describe("a field's ends (W4)", () => {
  test("a fresh Right at the end leaves; a held one only walks the caret", () => {
    expect(press(field("abc"), "ArrowRight").defaultPrevented).toBe(true);
    expect(press(field("abc"), "ArrowRight", { repeat: true }).defaultPrevented).toBe(false);
    expect(press(field("abc", 1), "ArrowRight").defaultPrevented).toBe(false);
    expect(press(field("abc", 0), "ArrowLeft").defaultPrevented).toBe(true);
  });

  test("a field whose caret cannot be read (type=email) leaves only while it is empty", () => {
    expect(press(field("a@b.c", null), "ArrowLeft").defaultPrevented).toBe(false);
    expect(press(field("", null), "ArrowLeft").defaultPrevented).toBe(true);
  });

  test("keys an input method is composing are its own", () => {
    expect(press(field(""), "ArrowRight", { isComposing: true }).defaultPrevented).toBe(false);
    expect(press(field(""), "ArrowRight", { keyCode: 229 }).defaultPrevented).toBe(false);
  });

  test("off TV Left and Right stay the caret's", () => {
    form.value = "desktop";
    expect(press(field(""), "ArrowRight").defaultPrevented).toBe(false);
  });

  test("Back clears only a field marked data-fclear; a draft of its own is kept", () => {
    const draft = field("Living room");
    press(draft, "Escape");
    expect(draft.value).toBe("Living room");
    const query = field("bat");
    query.attrs.add("data-fclear");
    const e = press(query, "Escape");
    expect(query.value).toBe("");
    expect(e.stopped).toBe(true);
  });
});
