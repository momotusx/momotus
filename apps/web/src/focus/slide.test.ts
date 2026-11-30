import { describe, expect, test } from "bun:test";

// dom.ts listens on window when it loads; a test run has none, so it gets a stub first.
(globalThis as unknown as { window?: unknown }).window ??= { addEventListener: () => undefined };
let reduce = false;
let transform = "none";
Object.assign(globalThis, { matchMedia: () => ({ matches: reduce }), getComputedStyle: () => ({ transform }) });
const { slide } = await import("./dom");

type Anim = { from: string; to: string; playState: string; cancel(): void };
/** A page scrolled to `top` that can go down to `room`, and its one content child that records its slides. */
function page(top: number, room = 10_000) {
  const anims: Anim[] = [];
  const content = {
    animate(kf: { transform: string }[]) {
      const a: Anim = { from: kf[0]!.transform, to: kf[1]!.transform, playState: "running", cancel: () => void (a.playState = "idle") };
      anims.push(a);
      return a;
    },
  };
  const el = {
    scrollLeft: 0, scrollTop: top, clientWidth: 1920, clientHeight: 1080, firstElementChild: content,
    scrollTo(to: { left: number; top: number }) {
      el.scrollLeft = to.left;
      el.scrollTop = Math.min(Math.max(0, to.top), room);
    },
  };
  const go = (to: { top: number }) => slide(el as unknown as HTMLElement, content as unknown as HTMLElement, to);
  return { el, anims, go };
}

describe("webOS slide", () => {
  test("the page jumps to its aim and its content slides there from where it showed", () => {
    transform = "none";
    const p = page(0);
    p.go({ top: 500 });
    expect(p.el.scrollTop).toBe(500);
    expect(p.anims.map((a) => [a.from, a.to])).toEqual([["translate(0px, 500px)", "translate(0px, 0px)"]]);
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
  });

  test("an aim past the end slides only as far as the page went", () => {
    transform = "none";
    const p = page(0, 300);
    p.go({ top: 500 });
    expect(p.anims[0]!.from).toBe("translate(0px, 300px)");
  });

  test("reduced motion and a far jump land at once", () => {
    transform = "none";
    reduce = true;
    const p = page(0);
    p.go({ top: 500 });
    reduce = false;
    p.go({ top: 500 + 4 * 1080 });
    expect(p.el.scrollTop).toBe(500 + 4 * 1080);
    expect(p.anims).toHaveLength(0);
  });
});
