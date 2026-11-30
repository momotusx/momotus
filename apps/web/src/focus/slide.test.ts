import { describe, expect, test } from "bun:test";

// dom.ts listens on window when it loads; a test run has none, so it gets a stub first. The slide is webOS's: the
// agent says so, and the scroller's content is an element.
(globalThis as unknown as { window?: unknown }).window ??= { addEventListener: () => undefined };
class FakeElement {}
let reduce = false;
let transform = "none";
Object.defineProperty(globalThis, "navigator", { value: { userAgent: "Mozilla/5.0 (Web0S; Linux/SmartTV)" }, configurable: true });
Object.assign(globalThis, { HTMLElement: FakeElement, matchMedia: () => ({ matches: reduce }), getComputedStyle: () => ({ transform }) });
const { reveal, slide, sliding } = await import("./dom");

type Anim = { from: string; to: string; playState: string; cancel(): void; onfinish: (() => void) | null };
/** A 1080 px page scrolled to `top` that can go down to `room`, and its one content child that records its slides. */
function page(top: number, room = 10_000) {
  const anims: Anim[] = [];
  const events: string[] = [];
  const content = Object.assign(new FakeElement(), {
    hasAttribute: (name: string) => name === "data-slide",
    animate(kf: { transform: string }[]) {
      const a: Anim = { from: kf[0]!.transform, to: kf[1]!.transform, playState: "running", onfinish: null, cancel: () => void (a.playState = "idle") };
      anims.push(a);
      return a;
    },
  });
  const el = {
    scrollLeft: 0, scrollTop: top, clientWidth: 1920, clientHeight: 1080, offsetHeight: 1080, scrollHeight: room + 1080,
    firstElementChild: content,
    scrollTo(to: { left: number; top: number }) {
      el.scrollLeft = to.left;
      el.scrollTop = Math.min(Math.max(0, to.top), room);
    },
    dispatchEvent: (e: Event) => void events.push(e.type),
    getBoundingClientRect: () => ({ top: 0, bottom: 1080, height: 1080 }),
    contains: () => true,
  };
  const go = (to: { top: number }) => slide(el as unknown as HTMLElement, content as unknown as HTMLElement, to);
  const finish = () => anims[anims.length - 1]!.onfinish?.();
  return { el, anims, events, go, finish };
}

describe("webOS slide", () => {
  test("the page jumps to its aim and its content slides there from where it showed", () => {
    transform = "none";
    const p = page(0);
    p.go({ top: 500 });
    expect(p.el.scrollTop).toBe(500);
    expect(p.anims.map((a) => [a.from, a.to])).toEqual([["translate(0px, 500px)", "translate(0px, 0px)"]]);
    // Its end tells the page's scroll listeners the content arrived.
    expect(sliding()).toBe(true);
    p.finish();
    expect(sliding()).toBe(false);
    expect(p.events).toEqual(["scroll"]);
  });

  test("a new aim mid-slide starts from where the slide has the content, never from the old scroll", () => {
    transform = "none";
    const p = page(0);
    p.go({ top: 500 });
    // 200 px of the first slide still to go.
    transform = "matrix(1, 0, 0, 1, 0, 200)";
    p.go({ top: 1000 });
    expect(p.anims[0]!.playState).toBe("idle");
    expect(p.anims[1]!.from).toBe("translate(0px, 700px)");
    p.finish();
  });

  test("an aim past the end slides only as far as the page went", () => {
    transform = "none";
    const p = page(0, 300);
    p.go({ top: 500 });
    expect(p.anims[0]!.from).toBe("translate(0px, 300px)");
    p.finish();
  });

  test("reduced motion and a jump past the rows that joined (over 1.4 screens) land at once", () => {
    transform = "none";
    reduce = true;
    const p = page(0);
    p.go({ top: 500 });
    reduce = false;
    p.go({ top: 500 + 1.5 * 1080 });
    expect(p.el.scrollTop).toBe(500 + 1.5 * 1080);
    expect(p.anims).toHaveLength(0);
  });

  test("reveal counts a row from where the scroll puts it, not where the slide shows it", () => {
    transform = "none";
    const p = page(0);
    p.go({ top: 500 });
    // The next row: 1700 px down the content, so 1200 px under the page's top once the slide lands, 1400 px while
    // 200 px of the slide are still to go.
    transform = "matrix(1, 0, 0, 1, 0, 200)";
    const row = { getBoundingClientRect: () => ({ top: 1400, bottom: 1800, height: 400 }) };
    const tile = { closest: (s: string) => (s === "[data-vscroll]" ? p.el : s === "[data-row]" ? row : null) };
    reveal(tile as unknown as HTMLElement);
    // The row's top goes to the page's top: 500 + 1200, not 500 + 1400.
    expect(p.el.scrollTop).toBe(1700);
    expect(p.anims[1]!.from).toBe("translate(0px, 1400px)");
    p.finish();
  });
});
