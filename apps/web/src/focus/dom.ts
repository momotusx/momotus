/** Spatial focus on the DOM.
 *
 * Focusables carry `data-f="<stable key>"`; an ancestor's `data-fgroup` makes
 * them a group (a row) whose last member is remembered. Candidates are read
 * from the DOM on each key press, so there is nothing to register or leak.
 * Focus moves only on input: arrows, Back restoring the previous screen, or
 * the first focus of a screen. */

import { isWebOS } from "../lib/webos";
import { type Candidate, type Direction, pick } from "./spatial";

const SEL = "[data-f]";
const memory = new Map<string, string>(); // group -> key
const screens = new Map<string, string>(); // path -> last key
const spots = new Map<string, { group: string; index: number }>(); // path -> that key's group and place in it
const content = new Map<string, string>(); // path -> last key outside the rail

// The app's path, not the browser's: in Incognito the address stays "/" (history.ts gives the shell its own reader).
let path = () => location.pathname;
/** Where focus memory reads the screen's path from. */
export const readPathFrom = (read: () => string) => {
  path = read;
};

// The last kind of input: focus may move by itself (autofocus, restore, a
// Skip button taking focus) only on a remote or after keys. On pointer and
// touch builds a ring nobody asked for reads as a glitch.
let lastInput: "keys" | "pointer" | null = null;
// Every key or pointer press, counted: a focus asked for before a press
// never takes over the one the viewer moved since.
let inputs = 0;
export const mayAutoFocus = () => document.documentElement.dataset.form === "tv" || lastInput === "keys";
/** The pointer is in use (a mouse, or the Magic Remote's cursor showing): focus that follows it moves nothing. */
export const pointerInUse = () => lastInput === "pointer";
/** Key and pointer presses so far: a screen compares two readings to know the viewer has not moved. */
export const inputCount = () => inputs;
/** Focuses `el` when focus may move by itself; see `mayAutoFocus`. */
export function autoFocus(el: HTMLElement | null | undefined) {
  if (el && mayAutoFocus()) focusEl(el);
}

/** `autoFocus` once the screen has rendered (a microtask from now), unless
 * the viewer pressed a key or pointed in between: a screen's first focus,
 * or a card's, never takes over the focus the viewer already moved (on a
 * slow core the page settles after the first press). */
export function autoFocusSoon(find: () => HTMLElement | null | undefined) {
  const asked = inputs;
  queueMicrotask(() => {
    if (inputs === asked) autoFocus(find());
  });
}

let recovering = false;
// The element that had the focus last, where it was: when live data takes
// it away, the focus goes to its rebuilt self or its nearest neighbour.
let last: { path: string; key: string; group: string | undefined; x: number; y: number } | null = null;
let backHandler: (() => void) | null = null;
/** The app's one Back: in-app history first, else the screen's parent. */
export const goBack = () => backHandler?.();
const groupOf = (el: Element) => el.closest<HTMLElement>("[data-fgroup]")?.dataset.fgroup;
// Out of reach: an inert region, or a kept screen waiting under another (`data-away`, screens/home.tsx).
const OUT = "[inert], [data-away]";
/** The first element `selector` matches that the viewer can reach: a kept screen waiting under another holds the same keys
 * (a Continue Watching tile under its title page). */
export const reachable = (selector: string) =>
  [...document.querySelectorAll<HTMLElement>(selector)].find((el) => !el.closest(OUT)) ?? null;
export const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

function candidates(): HTMLElement[] {
  const out: HTMLElement[] = [];
  for (const el of document.querySelectorAll<HTMLElement>(SEL)) {
    if (el.closest(OUT) || (el as HTMLButtonElement).disabled) continue;
    if (el.offsetWidth === 0 && el.offsetHeight === 0) continue;
    out.push(el);
  }
  return out;
}

const byKey = (key: string) => candidates().find((el) => el.dataset.f === key) ?? null;

/** The card a strip of controls is laid over (`data-fowner` names its key). */
const ownerOf = (el: Element) => {
  const key = el.closest<HTMLElement>("[data-fowner]")?.dataset.fowner;
  return key ? byKey(key) : null;
};

/** Right from a card to the first control laid over it; Left back to the card. */
function byOwner(current: HTMLElement, dir: Direction): HTMLElement | null {
  if (dir === "left") return ownerOf(current);
  if (dir !== "right" || current.closest("[data-fowner]")) return null;
  const strip = [...document.querySelectorAll<HTMLElement>("[data-fowner]")].find((s) => s.dataset.fowner === current.dataset.f);
  const first = strip?.querySelector<HTMLElement>("[data-f]");
  return first && first.offsetWidth > 0 ? first : null;
}

// A held arrow key asks for a new scroll about every 120 ms. The browser's smooth scroll starts
// each one from rest, so the page stopped dead between presses (a 105 px step, then 2 px). A
// glide is a critically damped spring: a new aim keeps its speed, so a held key reads as one
// steady movement, and a single press eases in and out in about 350 ms.
const SPRING = 20; // per second
/** `room`: how far the scroller goes; the glide never asks for more, so the browser never clamps it. */
type Axis = { x: number; v: number; to: number; room: number };
/** `at`: where the glide last put the scroller, so a scroll by anything else is seen. */
type Glide = { left: Axis; top: Axis; t: number; at: [number, number] };
const glides = new Map<HTMLElement, Glide>();
/** Where a scroller is heading: its glide's aim, else where it is. */
const aim = (el: HTMLElement) => {
  const g = glides.get(el);
  return { left: g?.left.to ?? el.scrollLeft, top: g?.top.to ?? el.scrollTop };
};

/** The spring's exact step over `dt` seconds; true once it has settled on its aim. */
export function spring(a: Axis, dt: number): boolean {
  const e = a.x - a.to;
  const k = Math.exp(-SPRING * dt);
  const c = a.v + SPRING * e;
  a.x = a.to + (e + c * dt) * k;
  a.v = (a.v - SPRING * c * dt) * k;
  // An aim turned around at full speed can carry past an end: it stops there.
  if (a.x < 0 || a.x > a.room) [a.x, a.v] = [Math.min(Math.max(0, a.x), a.room), 0];
  if (Math.abs(a.x - a.to) > 0.5 || Math.abs(a.v) > 20) return false;
  [a.x, a.v] = [a.to, 0];
  return true;
}

// webOS (plans/webos-smooth.md 2): Chromium 79 runs a scroller's every scroll on the main thread there, so each frame
// of a glide repainted the page and fired its scroll listeners. A scroller whose one child is marked `data-slide`
// (composited by theme/webos.css) instead jumps to its aim at once and its content slides there in a transform the
// compositor runs; a new aim starts from wherever the slide has the content then.
const SLIDE_MS = 300;
const SLIDE_EASE = "cubic-bezier(0.22, 1, 0.36, 1)"; // tokens.css --ease
// Rows join a screen and a half ahead of the page's scroll (components/row.tsx), and the scroll is already at the aim
// while the slide still shows the way there: a longer slide would pass rows that never joined, so it lands at once.
const SLIDE_MAX_SCREENS = 1.4;
const slides = new Map<HTMLElement, Animation>();
/** A slide is under way: the content is not where its scroll says. */
export const sliding = () => slides.size > 0;
const slider = (el: HTMLElement) => {
  const c = el.firstElementChild;
  return isWebOS() && c instanceof HTMLElement && c.hasAttribute("data-slide") ? c : null;
};
/** Where a slide has the scroller's content now, from where the scroll puts it (content pixels). */
function shift(el: HTMLElement): { x: number; y: number } {
  const a = slides.get(el);
  const c = el.firstElementChild;
  if (!a || a.playState !== "running" || !c) return { x: 0, y: 0 };
  const m = /^matrix\((.+)\)$/.exec(getComputedStyle(c).transform)?.[1]?.split(",").map(Number) ?? [];
  return { x: m[4] || 0, y: m[5] || 0 };
}
/** A slide over: its scroller's listeners hear a scroll then, where the content arrived (app.tsx's scrim waits for it). */
function ended(el: HTMLElement) {
  slides.delete(el);
  el.dispatchEvent(new Event("scroll"));
}
// A wheel or a touch scrolls from where the scroll is: the slide gives way at once, or the content would jump back
// under the viewer's own scroll.
const giveWay = () => {
  for (const [el, a] of slides) {
    a.cancel();
    ended(el);
  }
};
let watching = false;

export function slide(el: HTMLElement, content: HTMLElement, to: { left?: number; top?: number }) {
  if (!watching && typeof window.addEventListener === "function") {
    watching = true;
    for (const type of ["wheel", "touchstart"]) window.addEventListener(type, giveWay, { capture: true, passive: true });
  }
  const now = shift(el);
  const [left, top] = [el.scrollLeft, el.scrollTop];
  const was = slides.get(el);
  was?.cancel();
  slides.delete(el);
  el.scrollTo({ left: to.left ?? left, top: to.top ?? top, behavior: "instant" });
  const dx = el.scrollLeft - left + now.x;
  const dy = el.scrollTop - top + now.y;
  const far = Math.abs(dx) > SLIDE_MAX_SCREENS * el.clientWidth || Math.abs(dy) > SLIDE_MAX_SCREENS * el.clientHeight;
  if (reducedMotion() || far || (Math.abs(dx) < 1 && Math.abs(dy) < 1)) {
    if (was) ended(el);
    return;
  }
  const a = content.animate([{ transform: `translate(${dx}px, ${dy}px)` }, { transform: "translate(0px, 0px)" }], {
    duration: SLIDE_MS,
    easing: SLIDE_EASE,
  });
  slides.set(el, a);
  a.onfinish = () => slides.get(el) === a && ended(el);
}

function glide(el: HTMLElement, to: { left?: number; top?: number }) {
  const content = slider(el);
  if (content) return slide(el, content, to);
  // A snapping scroller (the phone's rows) pulls every step back to a snap point: the browser's own
  // smooth scroll lands it.
  if (getComputedStyle(el).scrollSnapType !== "none") {
    el.scrollTo({ ...to, behavior: reducedMotion() ? "instant" : "smooth" });
    return;
  }
  const room = { left: el.scrollWidth - el.clientWidth, top: el.scrollHeight - el.clientHeight };
  const axis = (x: number): Axis => ({ x, v: 0, to: x, room: 0 });
  const g = glides.get(el) ?? { left: axis(el.scrollLeft), top: axis(el.scrollTop), t: 0, at: [el.scrollLeft, el.scrollTop] };
  for (const side of ["left", "top"] as const) {
    g[side].room = Math.max(0, room[side]);
    const want = to[side];
    if (want !== undefined) g[side].to = Math.min(Math.max(0, want), g[side].room);
    // Farther than three screens (a far jump): a glide would race past rows still mounting, so it jumps.
    const screen = side === "left" ? el.clientWidth : el.clientHeight;
    if (Math.abs(g[side].to - g[side].x) > 3 * screen) [g[side].x, g[side].v] = [g[side].to, 0];
  }
  if (reducedMotion()) {
    glides.delete(el);
    el.scrollTo({ left: g.left.to, top: g.top.to, behavior: "instant" });
    return;
  }
  if (glides.has(el)) return;
  glides.set(el, g);
  const step = (now: number) => {
    if (glides.get(el) !== g) return;
    // Something else scrolled it (a wheel, a touch, the page's own code): that scroll stands.
    if (Math.abs(el.scrollLeft - g.at[0]) > 1 || Math.abs(el.scrollTop - g.at[1]) > 1) return void glides.delete(el);
    // A frame the main thread held up resumes the glide, never jumps it.
    const dt = Math.min(g.t ? now - g.t : 1000 / 60, 1000 / 30) / 1000;
    g.t = now;
    const settled = [spring(g.left, dt), spring(g.top, dt)].every(Boolean);
    if (settled || !el.isConnected) glides.delete(el);
    else requestAnimationFrame(step);
    g.at = [Math.round(g.left.x), Math.round(g.top.x)];
    el.scrollTo({ left: g.at[0], top: g.at[1], behavior: "instant" });
  };
  requestAnimationFrame(step);
}

/** Scrolls the focused element into view inside the scrollers we own:
 * rows scroll sideways with a peek, pages bring the focused row to the top.
 * Each is judged where its scroller is heading, not where a glide has it now. */
export function reveal(el: HTMLElement) {
  const track = el.closest<HTMLElement>("[data-hscroll]");
  if (track && el.offsetParent) {
    const pad = Number(track.dataset.hscroll) || 0;
    // A lane may reach past its row to give a lifted tile room (its padding), so positions are
    // taken in the lane's content box: where the element sits from the content's start, and the
    // width the content box shows. Rects are scaled with the canvas (desktop), so they unscale.
    const s = getComputedStyle(track);
    const padL = parseFloat(s.paddingLeft) || 0;
    const t = track.getBoundingClientRect();
    const k = t.width / track.offsetWidth || 1;
    const left = (el.getBoundingClientRect().left - t.left) / k - track.clientLeft - padL + track.scrollLeft;
    const right = left + el.offsetWidth;
    const view = track.clientWidth - padL - (parseFloat(s.paddingRight) || 0);
    const at = aim(track).left;
    let target: number | null = null;
    if (left - pad < at) target = left - pad;
    else if (right + pad > at + view) target = right + pad - view;
    if (target !== null) glide(track, { left: target });
  }
  const page = el.closest<HTMLElement>("[data-vscroll]");
  if (!page) return;
  if (el.closest("[data-reveal-top]")) {
    if (aim(page).top > 0) glide(page, { top: 0 });
    return;
  }
  // Scroll margins keep a target clear of the floating navigation, the TV
  // safe area and a list's fade. They are canvas pixels while rects are
  // scaled (desktop), so they scale too.
  const p = page.getBoundingClientRect();
  const k = p.height / page.offsetHeight || 1;
  const margins = (x: HTMLElement) => {
    const s = getComputedStyle(x);
    return [(parseFloat(s.scrollMarginTop) || 0) * k, (parseFloat(s.scrollMarginBottom) || 0) * k] as const;
  };
  // A row brings its top into view when it fits; a taller one (a long group
  // of versions) reveals the focused element itself.
  const fits = (x: HTMLElement) => {
    const [a, b] = margins(x);
    return x.getBoundingClientRect().height <= p.height - a - b;
  };
  const row = el.closest<HTMLElement>("[data-row]");
  const block = row && page.contains(row) && fits(row) ? row : el;
  const [above, below] = margins(block);
  // A slide under way has the content off its scroll position: rects count from where the scroll puts it.
  const lag = shift(page).y * k;
  const r = block.getBoundingClientRect();
  const b = { top: r.top - lag, bottom: r.bottom - lag, height: r.height };
  // Where the block will sit once the page's glide lands.
  const ahead = (aim(page).top - page.scrollTop) * k;
  const top = b.top - ahead;
  const bottom = b.bottom - ahead;
  if (top >= p.top + above && bottom <= p.bottom - below) return;
  // A page that does not scroll itself (the phone's, where the document does): the browser finds the scroller.
  if (page.scrollHeight <= page.clientHeight) {
    block.scrollIntoView({ block: block === el ? "nearest" : "start", behavior: reducedMotion() ? "auto" : "smooth" });
    return;
  }
  // An element taller than the view shows its top, as scrollIntoView's nearest does.
  const alignTop = block !== el || top < p.top + above || b.height > p.height - above - below;
  glide(page, { top: page.scrollTop + (alignTop ? b.top - p.top - above : b.bottom - p.bottom + below) / k });
}

// Who moved the focus. `focusEl` is the app's own move; any other focus move, from any source, counts as the viewer's
// input (`placedElsewhere`), so a first focus still waiting for its list (`restore`, `autoFocusSoon`, Home's hero)
// never takes it back:
// - Tab, a switch device, a script, a browser-placed focus (a `<dialog>`'s first control), and a screen reader that
//   moves real DOM focus (NVDA on a link or a field, VoiceOver with focus following its cursor). A reader's virtual
//   cursor fires no focusin, so its position is not protected: this guards real DOM focus only.
// - A screen's own `.focus()` (calendar's first card, versions' rows and sheet, profiles, the player's offer, the
//   subtitle picker's search, stream choice, the delay stepper): each is that screen's own choice or a reaction to a
//   key, and counting it ends the wait. Calendar re-places its focus on each update until a key is pressed, so
//   `inputCount()` rises then too: it says something moved since a screen opened, not that a viewer did.
// A focusin on the element the app placed last is no move (the window or tab regaining focus re-announces it, and a
// focus placed while the document had none arrives late): it is not counted.
let placing = 0;
// A Tab key is under way: the focus it moves is the browser's, which scrolls a row only as far as it thinks needed.
let tabbing = false;
window.addEventListener(
  "keydown",
  (e) => {
    if (e.key !== "Tab") return;
    tabbing = true;
    setTimeout(() => (tabbing = false));
  },
  { capture: true },
);
let placed: Element | null = null;
/** The app is placing the focus now ([focusEl]): the focusin it causes is the app's move, not the viewer's. */
export const placingFocus = () => placing > 0;

export function focusEl(el: HTMLElement) {
  // A depth, not a flag: a focus handler that places focus in turn keeps the outer move the app's own.
  placing++;
  try {
    el.focus({ preventScroll: true });
  } finally {
    placing--;
  }
  // Only a focus that took effect is the app's (an inert or hidden element takes none; the viewer may reach it later).
  if (document.activeElement === el) placed = el;
  reveal(el);
}

/** Whether a focusin is a move the app did not make: counted as the viewer's input. */
function placedElsewhere(target: EventTarget | null): boolean {
  if (placing > 0 || target === placed) return false;
  placed = null;
  return true;
}

/** Autofocus target, else the first content element, else the rail item of
 * the current section. */
function initial(): HTMLElement | null {
  const all = candidates();
  return (
    all.find((el) => el.hasAttribute("data-autofocus")) ??
    all.find((el) => groupOf(el) !== "rail") ??
    all.find((el) => el.classList.contains("on")) ??
    all[0] ??
    null
  );
}

// A move the viewer makes (an arrow, or Back to the bar) is under way; `railByViewer`: the rail has the focus because
// such a move put it there, not a first focus or a stopgap that fell back on the lit tab.
let viewerMove = false;
let railByViewer = false;
/** True while a viewer's move (an arrow, or Back to the bar) is placing the focus: a focus event now is theirs. */
export const viewerMoving = () => viewerMove;
/** Puts the focus where a viewer's own action sends it (a menu they closed hands it back to its button): on the bar,
 * the place that shows next keeps it there, as after an arrow. */
export function focusByViewer(el: HTMLElement) {
  viewerMove = true;
  try {
    focusEl(el);
  } finally {
    viewerMove = false;
  }
}

export function move(dir: Direction): boolean {
  viewerMove = true;
  try {
    return step(dir);
  } finally {
    viewerMove = false;
  }
}

/** Where moving into a stack (`data-fentry`) lands: its first member; on TV its checked one first (a radio row's
 * choice, plans/tv-dpad.md W6). */
function entryKey(stack: HTMLElement, tv: boolean): string | undefined {
  const checked = tv ? stack.querySelector<HTMLElement>('[data-f][aria-checked="true"]') : null;
  return (checked ?? stack.querySelector<HTMLElement>("[data-f]"))?.dataset.f;
}

// The move under way: its focusin reads these candidates and rects, taken before the focus moved, instead of laying the
// page out again for them (plans/webos-smooth.md 4).
let stepping: { els: HTMLElement[]; list: Candidate<string>[] } | null = null;

function step(dir: Direction): boolean {
  cancelRestore();
  const els = candidates();
  const active = document.activeElement;
  const current = els.find((el) => el === active);
  if (!current) {
    const first = initial();
    if (first) focusEl(first);
    return !!first;
  }
  // Controls laid over their card (an episode's actions) sit inside the
  // card's own box, where spatial search cannot see them: Right from the card
  // enters them, Left leaves them for the card.
  const over = byOwner(current, dir);
  if (over) {
    focusEl(over);
    return true;
  }
  // TV: the box of each candidate's row or list (W8), as much of it as shows: a lane or the hero's track (`data-hscroll`)
  // stands for its tiles or pages, which slide through it. The bar has none, being the top of every column.
  // Only Up and Down read them.
  const tv = document.documentElement.dataset.form === "tv";
  const vertical = dir === "up" || dir === "down";
  const boxes = new Map<HTMLElement, DOMRect>();
  const areaOf = (el: HTMLElement) => {
    const g = el.closest<HTMLElement>("[data-fgroup]");
    if (!tv || !vertical || !g || g.dataset.fgroup === "rail") return undefined;
    const box = g.closest<HTMLElement>("[data-hscroll]") ?? g;
    const r = boxes.get(box) ?? box.getBoundingClientRect();
    boxes.set(box, r);
    return r;
  };
  // Each stack's entry, read once per move.
  const entries = new Map<HTMLElement, string | undefined>();
  const entryOf = (el: HTMLElement) => {
    const stack = el.closest<HTMLElement>("[data-fentry]");
    if (!stack) return undefined;
    if (!entries.has(stack)) entries.set(stack, entryKey(stack, tv));
    return entries.get(stack);
  };
  const list: Candidate<string>[] = els.map((el) => ({
    key: el.dataset.f as string,
    rect: el.getBoundingClientRect(),
    group: groupOf(el),
    entry: entryOf(el),
    area: areaOf(el),
  }));
  const here = list[els.indexOf(current)] as Candidate<string>;
  let target: string | null = null;
  // Leaving the navigation (a pill along the top) returns to where you were
  // on this screen.
  if (here.group === "rail" && dir === "down") {
    const back = content.get(path());
    if (back && list.some((c) => c.key === back)) target = back;
  }
  // Up from the content stays in the content while there is some above (Home's first row back to
  // the hero's Play, scrolled away under the floating navigation); the navigation is the top.
  // TV: Left and Right from the content never reach the bar (plans/tv-dpad.md W2): a lone element's sideways reach (a
  // Calendar day of one card, Pair's Advanced) found the tab above nearer than anything on the page and left it.
  const sidewaysInContent = tv && (dir === "left" || dir === "right") && here.group !== "rail";
  // TV: a row's remembered tile scrolled off the screen is passed over (W7).
  const view = tv ? { left: 0, top: 0, width: innerWidth, height: innerHeight } : undefined;
  if (target === null && here.group !== "rail" && (dir === "up" || sidewaysInContent))
    target = pick(here, list.filter((c) => c === here || c.group !== "rail"), dir, memory, view);
  if (!sidewaysInContent) target ??= pick(here, list, dir, memory, view);
  // TV: Up out of the content enters the bar on the lit tab, as Android and tvOS do; the nearest tab would show its
  // own place once the focus rested there.
  if (target !== null && dir === "up" && here.group !== "rail" && tv) {
    const lit = els.find((el) => groupOf(el) === "rail" && el.classList.contains("on"));
    if (lit && list.find((c) => c.key === target)?.group === "rail") target = lit.dataset.f as string;
  }
  const el = target === null ? null : els[list.findIndex((c) => c.key === target)];
  if (!el) return false;
  stepping = { els, list };
  try {
    focusEl(el);
  } finally {
    stepping = null;
  }
  return true;
}

const railOf = (el: Element | null) => el?.closest<HTMLElement>('[data-fgroup="rail"]') ?? null;

/** True while the bar (the rail) has the focus. */
export const railHasFocus = () => !!railOf(document.activeElement);

/** Puts the focus on the bar's tab of the place shown; false when the bar has it already or is not there. */
export function focusRail(): boolean {
  if (railOf(document.activeElement)) return false;
  const tab = document.querySelector<HTMLElement>('[data-fgroup="rail"] [data-f].on');
  if (!tab || tab.closest("[inert]")) return false;
  cancelRestore();
  viewerMove = true;
  focusEl(tab);
  viewerMove = false;
  return true;
}

/** TV Back's first step on a long page (plans/tv-dpad.md W3): the page glides back to its top and the screen's first
 * focus (Home's Play) takes the focus. False when the page is at its top already or the bar has the focus. */
export function focusTop(): boolean {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement) || railOf(active)) return false;
  const page = active.closest<HTMLElement>("[data-vscroll]");
  if (!page || aim(page).top <= 0) return false;
  const first = initial();
  if (!first || first === active) return false;
  cancelRestore();
  focusEl(first);
  glide(page, { top: 0 });
  return true;
}

/** A profile switch: where focus was belongs to the old profile's screens. */
export function forgetFocus() {
  cancelRestore();
  memory.clear();
  screens.clear();
  spots.clear();
  content.clear();
  last = null;
}

/** Makes `key` the member a group restores to (for example the selected tab). */
export function remember(group: string, key: string) {
  memory.set(group, key);
}

let stopRestore: (() => void) | null = null;
// How long Back waits for the remembered element before taking its place's.
const NEAR_AFTER_MS = 800;

export function cancelRestore() {
  stopRestore?.();
  stopRestore = null;
}

/** Focuses what this screen had last (after Back) or its autofocus target,
 * waiting for live data to render it. A key or pointer press after it was
 * asked for (`asked`, the input count then) ends it: the viewer's own move
 * stands, even when the screen's first focus comes a frame late. */
export function restore(back: boolean, asked = inputs) {
  cancelRestore();
  if (!mayAutoFocus() || inputs !== asked) return;
  // TV: a place shown from the bar (focus rested on its tab, or Back on the bar went Home) leaves the focus on the
  // bar, on that place's tab: Down goes in. A first focus or a stopgap that fell back on the lit tab is not that.
  const rail = railOf(document.activeElement);
  if (rail && railByViewer && document.documentElement.dataset.form === "tv") {
    const tab = rail.querySelector<HTMLElement>("[data-f].on");
    viewerMove = true;
    if (tab && tab !== document.activeElement) focusEl(tab);
    viewerMove = false;
    return;
  }
  const want = back ? screens.get(path()) : undefined;
  const spot = back ? spots.get(path()) : undefined;
  const started = performance.now();
  const attempt = () => {
    if (inputs !== asked) return true;
    const late = performance.now() - started > 4000;
    const el = want && !late ? byKey(want) : initialIfMarked(late);
    if (!el) return false;
    focusEl(el);
    return true;
  };
  if (attempt()) return;
  // The remembered element is gone (a title removed from the list, a row
  // folded): once its group is back without it, the focus goes to the member
  // in its place, near where the viewer was, not to the top of the screen.
  const near = spot
    ? setTimeout(() => {
        if (inputs !== asked || (want && byKey(want))) return;
        const members = candidates().filter((el) => groupOf(el) === spot.group);
        const el = members[Math.min(spot.index, members.length - 1)];
        if (!el) return;
        focusEl(el);
        cancelRestore();
      }, NEAR_AFTER_MS)
    : undefined;
  const observer = new MutationObserver(() => {
    if (attempt()) cancelRestore();
  });
  observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ["data-autofocus"] });
  const timer = setTimeout(() => {
    attempt();
    cancelRestore();
  }, 4100);
  stopRestore = () => {
    observer.disconnect();
    clearTimeout(timer);
    clearTimeout(near);
  };
}

/** Where a lost focus goes: the element with the key that had it (live data
 * rebuilt it: a chip, a subtitle track, a search hit that moved rows),
 * else the nearest member of its group (it left the list), else the
 * screen's first focus. */
function replacement(): HTMLElement | null {
  const was = last;
  if (was && was.path === path()) {
    const all = candidates();
    const same = all.find((el) => el.dataset.f === was.key);
    if (same) return same;
    const near = nearest(
      all.filter((el) => was.group !== undefined && groupOf(el) === was.group),
      was.x,
      was.y,
    );
    if (near) return near;
  }
  // A screen whose first focus target is still coming (Home's hero, `data-focus-wait`) keeps nothing
  // focused meanwhile; restore's late fallback still lands after its 4 s. A kept Home under a title is out of reach: its
  // hero waits for nobody there.
  const waiting = [...document.querySelectorAll("[data-focus-wait]")].some((el) => !el.closest(OUT));
  return initialIfMarked(!waiting);
}

function nearest(els: HTMLElement[], x: number, y: number): HTMLElement | null {
  let best: HTMLElement | null = null;
  let distance = Infinity;
  for (const el of els) {
    const r = el.getBoundingClientRect();
    const d = Math.hypot(r.left + r.width / 2 - x, r.top + r.height / 2 - y);
    if (d < distance) [best, distance] = [el, d];
  }
  return best;
}

/** Before data arrives, only an explicit autofocus target counts. */
function initialIfMarked(late: boolean): HTMLElement | null {
  const marked = candidates().find((el) => el.hasAttribute("data-autofocus"));
  return marked ?? (late ? initial() : null);
}

const DIRS: Record<string, Direction> = { ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right" };
// An arrow's move is waiting for its frame.
let drawing = false;
// Tizen and webOS remotes send these for Back.
const BACK_CODES = new Set([10009, 461]);

/** Back on a keyboard or a remote; Backspace only outside a text field and outside the language picker, where
 * it deletes the query's last character (screens/language-picker.tsx). */
export const isBackKey = (e: KeyboardEvent) =>
  e.key === "Escape" ||
  e.key === "GoBack" ||
  e.key === "BrowserBack" ||
  BACK_CODES.has(e.keyCode) ||
  (e.key === "Backspace" && !typing(e.target) && !inPicker(e.target));

/** In the language picker: inside it, or with the focus nowhere while it is open; on TV, anywhere while it is
 * open (its keys type wherever the focus is). */
const inPicker = (t: EventTarget | null) =>
  t instanceof Element &&
  (!!t.closest("[data-lp]") || ((t === document.body || document.documentElement.dataset.form === "tv") && !!document.querySelector("[data-lp]")));

const typing = (t: EventTarget | null) =>
  t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement || (t instanceof HTMLElement && t.isContentEditable);

/** The caret is at the end of the text that Left or Right points to (mirrored right to left), with nothing selected.
 * A field whose caret the page cannot read (an email or number input) is at its end only while it is empty: the
 * arrows move a caret there too. */
function atEnd(f: HTMLInputElement | HTMLTextAreaElement, dir: Direction): boolean {
  const [from, to] = [f.selectionStart, f.selectionEnd];
  if (from == null || to == null) return !f.value;
  if (from !== to) return false;
  const start = getComputedStyle(f).direction === "rtl" ? "right" : "left";
  return dir === start ? from === 0 : to === f.value.length;
}

/** Empties a field marked `data-fclear` that holds text, as typing would (its screen hears an input); false when there
 * was none or the field keeps its draft. */
function clearField(f: HTMLInputElement | HTMLTextAreaElement): boolean {
  if (!f.value || f.readOnly || !f.hasAttribute("data-fclear")) return false;
  f.value = "";
  f.dispatchEvent(new Event("input", { bubbles: true }));
  return true;
}

/** `restore` on the next frame (the new screen has rendered by then),
 * unless the viewer pressed something in between. */
export function restoreSoon(back: boolean) {
  const asked = inputs;
  requestAnimationFrame(() => restore(back, asked));
}

/** LG's Magic Remote: the pointer focuses what it is over, without scrolling (a shelf scrolls on the wheel or at its
 * edge, not on hover), and the system's `cursorStateChange` says whether the pointer or the 5-way keys are in use. */
function magicRemote() {
  document.addEventListener("pointerover", (e) => {
    // A slide moves the page under a still cursor: that is no pointing, and the remote keeps its focus.
    if (sliding()) return;
    const el = e.target instanceof Element ? e.target.closest<HTMLElement>(SEL) : null;
    if (el && el !== document.activeElement && !el.matches("input, textarea, select")) el.focus({ preventScroll: true });
  });
  document.addEventListener("cursorStateChange", (e) => {
    lastInput = (e as CustomEvent<{ visibility?: boolean }>).detail?.visibility ? "pointer" : "keys";
  });
}

export function installFocus(onBack: () => void) {
  backHandler = onBack;
  window.addEventListener(
    "keydown",
    () => {
      lastInput = "keys";
      inputs++;
    },
    { capture: true },
  );
  window.addEventListener(
    "pointerdown",
    () => {
      lastInput = "pointer";
      inputs++;
    },
    { capture: true },
  );
  if (isWebOS()) magicRemote();
  // Live data can replace the focused element (a chip rebuilt, a row that
  // moved, Play becoming "Add a source" once every addon answered). Focus
  // then falls to the page; on a remote that is a dead end, so it goes to
  // the element with the same key, else its nearest neighbour, else the
  // screen's autofocus target (`replacement`).
  // This stopgap focus is not a choice the viewer made, so it is not
  // remembered: Back still restores what they had.
  new MutationObserver(() => {
    const active = document.activeElement;
    if (!mayAutoFocus() || (active && active !== document.body && active.isConnected)) return;
    const el = replacement();
    if (!el) return;
    recovering = true;
    focusEl(el);
    recovering = false;
  }).observe(document.body, { childList: true, subtree: true });
  document.addEventListener("focusin", (e) => {
    const el = e.target as HTMLElement;
    if (placedElsewhere(e.target)) {
      inputs++;
      // Tab's own focus (R5-13): the browser leaves a row's tile that is partly in view where it is (Top 10's ninth,
      // 16 px of 153 on a desktop window), so the row's scroll rule runs for it as it does for a key's move.
      if (tabbing) reveal(el);
    }
    const key = el.dataset?.f;
    if (!key) return;
    const group = groupOf(el);
    const s = stepping;
    const i = s ? s.els.indexOf(el) : -1;
    const r = s && i >= 0 ? (s.list[i] as Candidate<string>).rect : el.getBoundingClientRect();
    last = { path: path(), key, group, x: r.left + r.width / 2, y: r.top + r.height / 2 };
    railByViewer = group === "rail" && viewerMove;
    if (recovering) return;
    if (group) memory.set(group, key);
    screens.set(path(), key);
    if (group) spots.set(path(), { group, index: candidates().filter((c) => groupOf(c) === group).indexOf(el) });
    else spots.delete(path());
    if (group !== "rail") content.set(path(), key);
  });
  // The focus is placed before `reveal` scrolls it into view: once a page or
  // list has scrolled, the point the nearest-member step measures from is
  // where the focused element is now.
  document.addEventListener(
    "scrollend",
    () => {
      const el = document.activeElement as HTMLElement | null;
      if (!last || el?.dataset?.f !== last.key) return;
      const r = el.getBoundingClientRect();
      last = { ...last, x: r.left + r.width / 2, y: r.top + r.height / 2 };
    },
    { capture: true },
  );
  document.addEventListener("pointerdown", cancelRestore, { capture: true });
  // A held OK acts once. Its repeats would press whatever has the focus next: a Remove's "Press again" confirmed, the
  // row below took the focus, and the repeats went on down the list removing every addon (plans/tv-dpad.md W1). Every
  // confirm, Remove and Disconnect is covered here on TV, before any screen's own handler; a hold that means something
  // (a tile's menu, a stepper) times its first press and its keyup, never the repeats. A key marked `data-repeat`
  // (the drawn keyboard: a held Delete deletes on) keeps them; off TV a keyboard's held Enter is the page's own.
  window.addEventListener(
    "keydown",
    (e) => {
      if (e.key !== "Enter" || !e.repeat || document.documentElement.dataset.form !== "tv") return;
      if (e.target instanceof Element && e.target.closest("[data-repeat]")) return;
      e.preventDefault();
      e.stopImmediatePropagation();
    },
    { capture: true },
  );
  // Up and Down leave a text field from the capture phase: webOS hands a focused field's arrows to the field alone,
  // and they never bubble up to the window (LG Simulators 6.0 and 26), where Back still arrives. Left and Right stay
  // the caret's; on TV a fresh press (not a held one, which only walks the caret) leaves once the caret is at that end
  // of the text (plans/tv-dpad.md W4), and Back in a field marked `data-fclear` (Search, a link) with text clears it
  // before it goes anywhere (the next Back leaves). A field with a draft of its own (a name, a key) keeps it.
  // Keys an input method is composing are its own.
  window.addEventListener(
    "keydown",
    (e) => {
      const t = e.target;
      if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || e.isComposing || e.keyCode === 229 || !typing(t)) return;
      const dir = DIRS[e.key];
      const tv = document.documentElement.dataset.form === "tv";
      if (dir === "up" || dir === "down" || (tv && dir && !e.repeat && atEnd(t as HTMLInputElement, dir))) {
        e.preventDefault();
        move(dir);
      } else if (tv && isBackKey(e) && clearField(t as HTMLInputElement)) {
        e.preventDefault();
        e.stopImmediatePropagation();
      }
    },
    { capture: true },
  );
  window.addEventListener("keydown", (e) => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const dir = DIRS[e.key];
    const inField = typing(e.target);
    if (dir) {
      if (inField) return;
      e.preventDefault();
      // A held arrow repeats faster than an old TV draws a move (plans/webos-smooth.md 5): a repeat before the last move's
      // frame is dropped, so the focus never runs on past what the screen shows, nor after the key is let go.
      if (e.repeat && drawing) return;
      drawing = true;
      requestAnimationFrame(() => (drawing = false));
      move(dir);
      return;
    }
    if (isBackKey(e)) {
      e.preventDefault();
      cancelRestore();
      // Back from controls laid over a card returns to the card first.
      const card = e.target instanceof Element ? ownerOf(e.target) : null;
      if (card) focusEl(card);
      else onBack();
      return;
    }
    // TV: OK with nothing focused (a first focus still waiting for its target) lands the first focus, as an arrow
    // does, and opens nothing (its repeats never get here, see `installFocus`).
    if (e.key === "Enter" && (document.activeElement ?? document.body) === document.body && document.documentElement.dataset.form === "tv") {
      e.preventDefault();
      cancelRestore();
      const first = initial();
      if (first) focusEl(first);
      return;
    }
    // Buttons and links activate on Enter natively; other focusables click.
    const t = e.target as HTMLElement;
    if (e.key === "Enter" && t.dataset?.f && !(t instanceof HTMLButtonElement || t instanceof HTMLAnchorElement || inField)) {
      e.preventDefault();
      t.click();
    }
  });
}
