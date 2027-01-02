/** First run, the Poster Wall (plans/first-screens.md, round2.html combo A): Welcome over the drifting wall, then
 * sheets over the still wall. The walks are driven by apps/shared/fixtures/first-run-vectors.json: each path's
 * presses on each form, its screens before Home counted against the vectors. The shared core is past first run, so a
 * proxy between page and core makes it fresh, answers the ops that would change it (setPrefs, installDefaults,
 * finishProfileStep) and records every op the page sends. */

import type { Browser, Page, WebSocketRoute } from "@playwright/test";
import { mkdirSync, readFileSync } from "node:fs";
import { drawnContrast, WHITE_PNG } from "./contrast";
import { Client, PORTS } from "./core";
import { expect, test } from "./fixture";

const shared = (path: string) => JSON.parse(readFileSync(new URL(`../../shared/${path}`, import.meta.url), "utf8"));
const vectors = shared("fixtures/first-run-vectors.json") as typeof import("../../shared/fixtures/first-run-vectors.json");
const words = shared("first-run-words.json") as typeof import("../../shared/first-run-words.json");
const streamWords = shared("stream-choice-words.json") as typeof import("../../shared/stream-choice-words.json");

type Form = "phone" | "wide" | "tv";
const SIZE: Record<Form, { width: number; height: number }> = { phone: { width: 390, height: 844 }, wide: { width: 1440, height: 900 }, tv: { width: 1920, height: 1080 } };
const FORM_QUERY: Record<Form, string> = { phone: "phone", wide: "desktop", tv: "tv" };
const SERVER = "https://sync.example.org";
const POSTER = "https://posters.test";
const POSTERS = Array.from({ length: 12 }, (_, i) => `${POSTER}/p${i}.png`);
/** A 2 by 3 grey PNG: a poster that loads. */
const GREY_PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAIAAAA2iEnWAAAAEklEQVR4nGNoaGhgQAMMw1sQAJPvBQG8n9WbAAAAAElFTkSuQmCC", "base64");
const SHOTS = process.env.FIRST_SHOTS ?? "test-results/shots/first-screens";
mkdirSync(SHOTS, { recursive: true });

type Json = any;
interface World {
  /** How long the page's `syncNow` waits before failing: the pull after a join, held. */
  syncDelay?: number;
  fresh: boolean;
  profileStepDone: boolean;
  profiles: Json[] | null;
  locked: boolean;
  subtitleLanguages: string[] | null;
  wall: string[];
  pairing: Json;
  importPhase: Json;
}

/** One device: a context whose socket passes through `world`, with the ops it sent. */
async function device(browser: Browser, form: Form, o: { server?: boolean; reducedMotion?: boolean; locale?: string; world?: Partial<World> } = {}) {
  const world: World = { fresh: true, profileStepDone: false, profiles: null, locked: false, subtitleLanguages: [], wall: POSTERS, pairing: { phase: "waiting", qr: "momotus://pair/e2e" }, importPhase: null, ...o.world };
  const context = await browser.newContext({
    viewport: SIZE[form],
    isMobile: form === "phone",
    hasTouch: form === "phone",
    colorScheme: "dark",
    reducedMotion: o.reducedMotion ? "reduce" : "no-preference",
    locale: o.locale ?? "en-US",
    baseURL: `http://127.0.0.1:${PORTS.vite}`,
  });
  if (o.server !== false) await context.addInitScript((s) => localStorage.setItem("mq.syncServer", s), SERVER);
  await context.route(`${POSTER}/**`, (r) => r.fulfill({ body: GREY_PNG, contentType: "image/png" }));
  const ops: { op: string; args: Json }[] = [];
  const subs = new Map<number, { view: string; last: Json }>();
  const asked = new Map<number, string>();
  let route: WebSocketRoute | null = null;
  const patch = (view: string, s: Json): Json => {
    if (view === "addons") return { ...s, fresh: world.fresh };
    if (view === "profiles") {
      const out = { ...s, profileStepDone: world.profileStepDone, locked: world.locked };
      if (world.profiles) out.profiles = world.profiles;
      return out;
    }
    if (view === "settings" && world.subtitleLanguages) return { ...s, subtitleLanguages: world.subtitleLanguages };
    if (view === "pairing") return world.pairing;
    if (view === "import" && world.importPhase) return world.importPhase;
    return s;
  };
  const stub: Record<string, () => Json> = {
    firstRunWall: () => world.wall,
    relayInfo: () => ({ providers: ["google", "facebook", "email"] }),
    finishProfileStep: () => null,
    createProfile: () => null,
    setPrefs: () => null,
    installDefaults: () => {
      world.fresh = false;
      setTimeout(() => push("addons"), 0);
      return null;
    },
  };
  const fail = new Set(["syncNow"]);
  const FAKE_VIEWS = new Set(["pairing", "import"]);
  let fakeSub = 90_000;
  await context.routeWebSocket(/\/ws$/, (ws) => {
    route = ws;
    // A page load opens a new socket whose subs count from 1 again.
    subs.clear();
    asked.clear();
    const core = new WebSocket(`ws://127.0.0.1:${PORTS.bridge}/ws`);
    const early: string[] = [];
    core.addEventListener("open", () => {
      for (const m of early.splice(0)) core.send(m);
    });
    core.addEventListener("message", (e) => {
      const m = JSON.parse(String(e.data));
      const view = asked.get(m.id);
      if (view && m.ok && m.result && typeof m.result === "object" && "snapshot" in m.result) {
        subs.set(m.result.sub, { view, last: m.result.snapshot });
        m.result.snapshot = patch(view, structuredClone(m.result.snapshot));
      } else if ("sub" in m && Array.isArray(m.updates) && subs.has(m.sub)) {
        const s = subs.get(m.sub) as { view: string; last: Json };
        s.last = m.updates[m.updates.length - 1];
        m.updates = m.updates.map((u: Json) => patch(s.view, structuredClone(u)));
      }
      ws.send(JSON.stringify(m));
    });
    core.addEventListener("close", () => ws.close());
    ws.onMessage((raw) => {
      const m = JSON.parse(String(raw));
      if (m.op === "subscribe") asked.set(m.id, m.view);
      if (m.op && m.op !== "subscribe" && m.op !== "unsubscribe" && m.op !== "ping") ops.push({ op: m.op, args: m });
      // Views that would reach a relay or Stremio: answered here, their snapshots from the world.
      if (m.op === "subscribe" && FAKE_VIEWS.has(m.view)) {
        const sub = ++fakeSub;
        subs.set(sub, { view: m.view, last: {} });
        return ws.send(JSON.stringify({ id: m.id, ok: true, result: { sub, snapshot: patch(m.view, {}) } }));
      }
      if (m.op === "unsubscribe" && m.sub > 90_000) return ws.send(JSON.stringify({ id: m.id, ok: true, result: null }));
      if (m.op in stub) return ws.send(JSON.stringify({ id: m.id, ok: true, result: stub[m.op]?.() }));
      if (fail.has(m.op)) {
        const no = () => ws.send(JSON.stringify({ id: m.id, ok: false, error: "the sync service did not answer" }));
        return void (world.syncDelay ? setTimeout(no, world.syncDelay) : no());
      }
      if (core.readyState === WebSocket.OPEN) core.send(String(raw));
      else early.push(String(raw));
    });
    ws.onClose(() => core.close());
  });
  /** Sends a view's last snapshot again, through the patch as the world stands now. */
  const push = (view: string) => {
    for (const [sub, s] of subs) if (s.view === view) route?.send(JSON.stringify({ sub, updates: [patch(view, structuredClone(s.last))] }));
  };
  const page = await context.newPage();
  page.on("pageerror", (e) => pageErrors.push(`${form}: ${e.message}`));
  return { context, page, world, ops, push, sent: (op: string) => ops.filter((x) => x.op === op) };
}
type Device = Awaited<ReturnType<typeof device>>;

const open = async (d: Device, form: Form, path = "/welcome") => {
  await d.page.goto(`${path}${path.includes("?") ? "&" : "?"}form=${FORM_QUERY[form]}`);
};
const focused = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? null);

/** The screen on show: a first run step, or home once none is. */
async function screen(page: Page): Promise<string> {
  return page.evaluate(() => {
    if (document.querySelector(".welcome-block")) return "welcome";
    if (document.querySelector(".sheet.who")) return "who";
    if (document.querySelector(".sheet.import")) return "import";
    if (document.querySelector(".sheet.kit-sheet")) return "recoveryKit";
    if (document.querySelector("#setup-q")) return "setup";
    if (document.querySelector("#profile-q")) return "profile";
    if (document.querySelector("#sign-in-q")) return "login";
    return location.pathname === "/" && !document.querySelector(".first") ? "home" : "pending";
  });
}

/** Each press of the vectors, as the control it names. */
const CONTROL: Record<string, string> = {
  getStarted: "welcome:start",
  alreadyUse: "welcome:returning",
  notNow: "signin:not-now",
  useAnotherDevice: "signin:device",
  continue: "profile:continue",
  bringLibrary: "setup:bring",
  startWatching: "setup:start",
};
/** Presses that leave first run on the same screen. */
const STAYS = new Set(["bringLibrary", "useAnotherDevice"]);

const PROFILES = (n: number, pin = false) =>
  [
    { id: "default", name: "Robin", avatar: "", position: 0, hasPin: pin, isOwner: true, syncing: false, kids: false },
    { id: "deniz", name: "Deniz", avatar: "letter:sky", position: 1, hasPin: false, isOwner: false, syncing: false, kids: false },
    { id: "kids", name: "Kids", avatar: "letter:teal", position: 2, hasPin: false, isOwner: false, syncing: false, kids: true },
  ].slice(0, n);

/** The other device approves: the account's profiles arrive, then the join. */
async function join(d: Device, profiles: number, pin = false) {
  d.world.profiles = PROFILES(profiles, pin).map((p, i) => (i === 0 ? { ...p, id: "default" } : p));
  d.world.fresh = false;
  d.push("profiles");
  d.push("addons");
  d.world.pairing = { phase: "joined", by: "Robin's iPhone", record: { server: SERVER, account: "e2e", member: "m1", key: "k" } };
  d.push("pairing");
}

/** Walks one path of the vectors on one form: every press as a click (TV: OK on the focused control, its D-pad moves
 * counted), the screens before Home recorded. */
async function walk(d: Device, form: Form, path: string, at: { profiles?: number; pin?: boolean; onImport?: (d: Device) => Promise<void> } = {}) {
  const v = vectors.paths.find((p) => p.path === path) as unknown as Record<string, { screens: string[]; presses: string[]; moves?: number | null }>;
  const want = v[form] as { screens: string[]; presses: string[]; moves?: number | null };
  const page = d.page;
  const seen: string[] = [];
  const note = async () => {
    await expect.poll(() => screen(page)).not.toBe("pending");
    const s = await screen(page);
    if (s !== "home" && seen[seen.length - 1] !== s) seen.push(s);
    return s;
  };
  await note();
  let moves = 0;
  let pressed = 0;
  for (const [i, press] of want.presses.entries()) {
    // Nothing is written to the profile before Continue on the profile form (no profile before sign-in or Not now).
    if (!want.presses.slice(0, i).includes("continue")) expect(d.sent("finishProfileStep"), `${path} ${form} before ${press}`).toEqual([]);
    const before = await screen(page);
    if (press === "profileTile" && before === "login") {
      await join(d, at.profiles ?? 3, at.pin);
      await expect.poll(() => screen(page), { timeout: 30_000 }).toBe("who");
      await note();
    }
    const control = press === "profileTile" ? "profile:default" : (CONTROL[press] as string);
    const target = page.locator(`[data-f="${control}"]`);
    await expect(target).toBeVisible();
    if (form === "tv") {
      if (v.tv?.moves === null) await target.focus();
      // The first focus lands on its own; a control beside it is reached with the D-pad.
      for (let n = 0; n < 4 && (await focused(page)) !== control; n++) {
        await page.waitForTimeout(400);
        if ((await focused(page)) === control) break;
        await page.keyboard.press(n === 0 && press === "profileTile" ? "ArrowLeft" : "ArrowRight");
        moves++;
      }
      expect(await focused(page), `${path} tv: ${press} focused`).toBe(control);
      await page.keyboard.press("Enter");
    } else await target.click();
    pressed++;
    if (STAYS.has(press)) continue;
    if (i === want.presses.length - 1 && press === "startWatching" && at.onImport) {
      await expect.poll(() => screen(page)).toBe("import");
      await note();
      await at.onImport(d);
      continue;
    }
    await expect.poll(() => screen(page), { timeout: 30_000 }).not.toBe(before);
    await note();
  }
  // A join comes from the other device, with no press here.
  if ((await screen(page)) === "login") {
    await join(d, at.profiles ?? 1, at.pin);
    await expect.poll(() => screen(page), { timeout: 30_000 }).toBe("home");
  }
  expect(seen, `${path} ${form} screens`).toEqual(want.screens);
  expect(pressed, `${path} ${form} presses`).toBe(want.presses.length);
  if (form === "tv" && typeof want.moves === "number") expect(moves, `${path} tv D-pad moves`).toBe(want.moves);
}

const FORMS: Form[] = ["phone", "wide", "tv"];

// No page throws, in any test (code review 2026-11-10 P2.2: a TypeError on the Name field went unseen).
const pageErrors: string[] = [];
test.beforeEach(() => {
  pageErrors.length = 0;
});
test.afterEach(() => {
  expect(pageErrors).toEqual([]);
});

for (const form of FORMS) {
  test(`${form}: New, Not now: the vectors' screens and presses, nothing written before Not now, an untouched Continue sends empties`, async ({ browser }) => {
    const d = await device(browser, form);
    await open(d, form);
    await walk(d, form, "newNotNow");
    expect(d.sent("createProfile")).toEqual([]);
    const finish = d.sent("finishProfileStep");
    expect(finish.map((f) => ({ name: f.args.name, avatar: f.args.avatar }))).toEqual([{ name: "", avatar: "" }]);
    // Start watching wrote the shown chip, English on an English device, and no stream patch for Start fast.
    expect(d.sent("setPrefs").map((p) => p.args.patch)).toEqual([{ subtitleLanguages: ["en"] }]);
    expect(d.sent("installDefaults")).toHaveLength(1);
    await expect(d.page).toHaveURL(/\/(\?form=\w+)?$/);
    await d.context.close();
  });

  test(`${form}: no sync server: Welcome, profile, setup`, async ({ browser }) => {
    const d = await device(browser, form, { server: false });
    await open(d, form);
    await expect(d.page.locator('[data-f="welcome:returning"]')).toHaveCount(0);
    await walk(d, form, "noServer");
    await d.context.close();
  });

  test(`${form}: joining with one profile opens Home; with three, Who's watching over the wall`, async ({ browser }) => {
    const one = await device(browser, form);
    await open(one, form);
    await walk(one, form, "joinOneProfile", { profiles: 1 });
    expect(one.sent("finishProfileStep")).toEqual([]);
    await one.context.close();
    const many = await device(browser, form);
    await open(many, form);
    await walk(many, form, "joinManyProfilesOrPin", { profiles: 3 });
    expect(many.sent("createProfile")).toEqual([]);
    await many.context.close();
  });

  test(`${form}: I use Stremio: setup's Bring my Stremio library opens the import sheet, its Done installs and goes Home`, async ({ browser }) => {
    const d = await device(browser, form, { world: { importPhase: { phase: "waitingForLink", code: "AB12", linkUrl: "https://link.example.org" } } });
    await open(d, form);
    await walk(d, form, "newStremio", {
      onImport: async (dd) => {
        await expect(dd.page.locator(".sheet.import h1")).toHaveText("Import from Stremio");
        dd.world.importPhase = { phase: "done", summary: { addonsImported: 3, addonsSkipped: ["Own Addon"], titles: 12, inProgress: 2, watched: 40, seriesUnmatched: 0 } };
        dd.push("import");
        await dd.page.locator('[data-f="import:home"]').click();
        await expect.poll(() => screen(dd.page)).toBe("home");
      },
    });
    expect(d.sent("installDefaults")).toHaveLength(1);
    await d.context.close();
  });
}

test("a joined account whose one profile has a PIN shows Who's watching", async ({ browser }) => {
  const d = await device(browser, "wide");
  await open(d, "wide");
  await d.page.locator('[data-f="welcome:returning"]').click();
  await expect.poll(() => screen(d.page)).toBe("login");
  await join(d, 1, true);
  await expect.poll(() => screen(d.page), { timeout: 30_000 }).toBe("who");
  await expect(d.page.locator(".sheet.who .sub")).toHaveText("Signed in from Robin's iPhone.");
  await d.page.waitForTimeout(500);
  await d.page.screenshot({ path: `${SHOTS}/wide-who.png` });
  await d.context.close();
  const phone = await device(browser, "phone");
  await open(phone, "phone");
  await phone.page.locator('[data-f="welcome:returning"]').click();
  await phone.page.locator('[data-f="signin:device"]').click();
  await join(phone, 3);
  await expect.poll(() => screen(phone.page), { timeout: 30_000 }).toBe("who");
  await expect(phone.page.locator('.sheet.who [data-f="profile:add"]')).toBeVisible();
  await phone.page.waitForTimeout(500);
  await phone.page.screenshot({ path: `${SHOTS}/phone-who.png` });
  await phone.context.close();
});

for (const phase of ["failed", "expired"] as const) {
  test(`import ${phase}: Skip import installs the defaults and opens Home; Back returns to setup with the answers kept`, async ({ browser }) => {
    const d = await device(browser, "phone", { world: { profileStepDone: true, importPhase: { phase: "waitingForLink", code: "AB12", linkUrl: "https://link.example.org" } } });
    await open(d, "phone", "/welcome?step=setup");
    await d.page.locator('[data-f="setup:bring"]').click();
    await d.page.locator('[data-f="setup:best"]').click();
    await d.page.locator('[data-f="setup:start"]').click();
    await expect.poll(() => screen(d.page)).toBe("import");
    await expect(d.page.locator('[data-f="import:skip"]')).toBeVisible();
    await d.page.goBack();
    await expect.poll(() => screen(d.page)).toBe("setup");
    await expect(d.page.locator('[data-f="setup:bring"]')).toHaveAttribute("aria-checked", "true");
    await expect(d.page.locator('[data-f="setup:best"]')).toHaveAttribute("aria-checked", "true");
    await d.page.locator('[data-f="setup:start"]').click();
    await expect.poll(() => screen(d.page)).toBe("import");
    // The answers were written once: the second Start watching sends no second write.
    expect(d.sent("setPrefs")).toHaveLength(1);
    d.world.importPhase = phase === "failed" ? { phase: "failed", reason: "Stremio did not answer." } : { phase: "expired" };
    d.push("import");
    await expect(d.page.locator('[data-f="import:skip"]')).toBeVisible();
    await d.page.waitForTimeout(500);
    await d.page.waitForTimeout(500);
    await d.page.screenshot({ path: `${SHOTS}/phone-import-${phase}.png` });
    await d.page.locator('[data-f="import:skip"]').click();
    await expect.poll(() => screen(d.page)).toBe("home");
    expect(d.sent("installDefaults")).toHaveLength(1);
    await d.context.close();
  });
}

test("back from Best quality to the fast choice writes the fast one over it", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { profileStepDone: true, importPhase: { phase: "waitingForLink", code: "AB12", linkUrl: "https://link.example.org" } } });
  await open(d, "phone", "/welcome?step=setup");
  await d.page.locator('[data-f="setup:bring"]').click();
  await d.page.locator('[data-f="setup:best"]').click();
  await d.page.locator('[data-f="setup:start"]').click();
  await expect.poll(() => screen(d.page)).toBe("import");
  await d.page.goBack();
  await expect.poll(() => screen(d.page)).toBe("setup");
  await d.page.locator('[data-f="setup:fast"]').click();
  await d.page.locator('[data-f="setup:start"]').click();
  await expect.poll(() => screen(d.page)).toBe("import");
  expect(d.sent("setPrefs").map((p) => (p.args.patch as { streams?: unknown }).streams)).toEqual([streamWords.question.best.patch, streamWords.question.fast.patch]);
  await d.context.close();
});

test("Get started never writes a profile: nothing but the wall before Login", async ({ browser }) => {
  const d = await device(browser, "phone");
  await open(d, "phone");
  await d.page.locator('[data-f="welcome:start"]').click();
  await expect.poll(() => screen(d.page)).toBe("login");
  expect(d.sent("finishProfileStep")).toEqual([]);
  expect(d.sent("createProfile")).toEqual([]);
  expect(d.sent("updateProfile")).toEqual([]);
  await d.context.close();
});

test("a typed name and a pressed colour are what Continue sends", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { profileStepDone: false } });
  await open(d, "phone", "/welcome?step=profile");
  await expect(d.page.locator('[data-f="profile:name"]')).toBeVisible();
  // Never focused on open: no keyboard over Continue.
  expect(await focused(d.page)).not.toBe("profile:name");
  await expect(d.page.locator('[data-f="profile:name"]')).toHaveValue("");
  await expect(d.page.locator('[data-f="profile:name"]')).toHaveAttribute("placeholder", "Main");
  await d.page.locator('[data-f="profile:name"]').fill("Deniz");
  await d.page.locator('[data-f="profile:colour:sky"]').click();
  await d.page.locator('[data-f="profile:continue"]').click();
  await expect.poll(() => screen(d.page)).toBe("setup");
  expect(d.sent("finishProfileStep").map((f) => ({ name: f.args.name, avatar: f.args.avatar }))).toEqual([{ name: "Deniz", avatar: "letter:sky" }]);
  await d.context.close();
});

test("setup's subtitle chips: the vectors' order and pre-chosen chip (D11)", async ({ browser }) => {
  for (const row of vectors.chips) {
    const d = await device(browser, "wide", { locale: row.device ?? "xx", world: { profileStepDone: true, subtitleLanguages: row.chosen } });
    await open(d, "wide", "/welcome?step=setup");
    const chips = d.page.locator('[data-fgroup="setup:subs"] [data-f]');
    await expect(chips.first()).toBeVisible();
    const keys = (await chips.evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset.f))).map((f) => (f as string).replace("setup:sub:", ""));
    expect(keys, JSON.stringify(row)).toEqual(row.chips);
    await expect(d.page.locator(`[data-f="setup:sub:${row.selected}"]`)).toHaveAttribute("aria-checked", "true");
    await expect(d.page.locator('[data-fgroup="setup:subs"] [aria-checked="true"]')).toHaveCount(1);
    await d.context.close();
  }
});

test("No subtitles writes an empty list; Best quality adds its stream patch", async ({ browser }) => {
  const d = await device(browser, "wide", { world: { profileStepDone: true } });
  await open(d, "wide", "/welcome?step=setup");
  await d.page.locator('[data-f="setup:sub:none"]').click();
  await d.page.locator('[data-f="setup:best"]').click();
  await d.page.locator('[data-f="setup:start"]').click();
  await expect.poll(() => screen(d.page)).toBe("home");
  const q = streamWords.question;
  expect(d.sent("setPrefs").map((p) => p.args.patch)).toEqual([{ subtitleLanguages: [], streams: q.best.patch }]);
  await d.context.close();
});

test("Skip on setup installs the defaults and writes no preference", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { profileStepDone: true } });
  await open(d, "phone", "/welcome?step=setup");
  await d.page.locator('[data-f="setup:skip"]').click();
  await expect.poll(() => screen(d.page)).toBe("home");
  expect(d.sent("setPrefs")).toEqual([]);
  expect(d.sent("installDefaults")).toHaveLength(1);
  await d.context.close();
});

/** QA r5, R5-10: Home is the history root once first run ends, by Start watching and by Skip alike. */
for (const [form, end] of [["wide", "setup:start"], ["phone", "setup:skip"]] as const) {
  test(`Back from Home after first run (${end}, ${form}) never returns to a first run step`, async ({ browser }) => {
    const d = await device(browser, form, { world: { profileStepDone: false } });
    const page = d.page;
    await open(d, form);
    await page.locator('[data-f="welcome:start"]').click();
    await page.locator('[data-f="signin:not-now"]').click();
    await page.locator('[data-f="profile:continue"]').click();
    await page.locator(`[data-f="${end}"]`).click();
    await expect.poll(() => screen(page)).toBe("home");
    for (let i = 0; i < 3; i++) {
      await page.goBack();
      await page.waitForTimeout(400);
      expect(await screen(page), `Back ${i + 1}`).toBe("home");
      expect(new URL(page.url()).pathname).toBe("/");
    }
    await d.context.close();
  });
}

/** QA r5, R5-11: every sign-in sheet has a visible way out, and its form sits under its heading, at the left. */
test("the email and Other ways sheets have a visible Back, and the form starts under the heading", async ({ browser }) => {
  const d = await device(browser, "wide");
  const page = d.page;
  await open(d, "wide");
  await page.locator('[data-f="welcome:start"]').click();
  await expect.poll(() => screen(page)).toBe("login");
  await page.locator('[data-f="signin:email"]').click();
  const back = page.locator('[data-f="signin:back"]');
  await expect(back).toBeVisible();
  const box = async (sel: string) => (await page.locator(sel).first().boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };
  const h = await box(".sheet h1");
  const label = await box(".email-form .kicker");
  const field = await box('.email-form input[name="email"]');
  expect(label.y, "label under the heading").toBeGreaterThanOrEqual(h.y + h.height + 8);
  expect(Math.abs(field.x - h.x), "field at the heading's left").toBeLessThanOrEqual(2);
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${SHOTS}/r5-email-wide.png` });
  await back.click();
  await expect.poll(() => screen(page)).toBe("login");
  await page.locator('[data-f="signin:other"]').click();
  await expect(page.locator('[data-f="signin:back"]')).toBeVisible();
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${SHOTS}/r5-other-wide.png` });
  await page.locator('[data-f="signin:back"]').click();
  await expect.poll(() => screen(page)).toBe("login");
  await d.context.close();
});

test("a start lands where the run stopped: the profile form in an account, setup once answered, none when not fresh", async ({ browser }) => {
  const done = await device(browser, "wide", { world: { profileStepDone: true } });
  await open(done, "wide");
  await expect(done.page).toHaveURL(/step=setup/);
  await done.context.close();
  const stale = await device(browser, "wide", { world: { fresh: false } });
  await open(stale, "wide");
  await expect.poll(() => screen(stale.page)).toBe("home");
  await stale.context.close();
});

test("the wall op is never sent on a cold start of a profile that is not fresh", async ({ browser }) => {
  for (const form of FORMS) {
    const d = await device(browser, form, { world: { fresh: false } });
    await open(d, form, "/");
    await expect(d.page.locator(".app")).toBeVisible();
    await d.page.waitForTimeout(2000);
    expect(d.sent("firstRunWall"), form).toEqual([]);
    await d.context.close();
  }
  // Nor when /welcome itself opens on such a profile (an old link): it leaves for Home without asking.
  const late = await device(browser, "wide", { world: { fresh: false } });
  await open(late, "wide", "/welcome");
  await expect.poll(() => screen(late.page)).toBe("home");
  await late.page.waitForTimeout(1000);
  expect(late.sent("firstRunWall")).toEqual([]);
  await late.context.close();
});

test("no default addon's name on any first run step", async ({ browser }) => {
  const c = new Client();
  await c.ready;
  const names = (await c.req<{ addons: { name: string }[] }>("defaultAddons")).addons.map((a) => a.name);
  c.close();
  expect(names.length).toBeGreaterThan(3);
  for (const form of FORMS) {
    const d = await device(browser, form, { world: { profileStepDone: false } });
    for (const step of ["", "?step=login", "?step=profile", "?step=setup"]) {
      await open(d, form, `/welcome${step}`);
      await expect.poll(() => screen(d.page)).not.toBe("pending");
      await d.page.waitForTimeout(300);
      const text = await d.page.locator("main").innerText();
      for (const n of names) expect(text, `${form} ${step || "welcome"}: ${n}`).not.toContain(n);
    }
    await d.context.close();
  }
});

test("phone: every control of every step is a 48 px target", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { profileStepDone: false } });
  for (const step of ["", "?step=login", "?step=profile", "?step=setup"]) {
    await open(d, "phone", `/welcome${step}`);
    await expect.poll(() => screen(d.page)).not.toBe("pending");
    await d.page.waitForTimeout(400);
    const small = await d.page.locator("main :is(button, a, input)").evaluateAll((els) =>
      els
        .map((e) => (e.tagName === "INPUT" ? (e.closest("label") ?? e) : e))
        .filter((e) => (e as HTMLElement).offsetParent !== null)
        .map((e) => ({ f: (e as HTMLElement).dataset.f ?? e.textContent, r: e.getBoundingClientRect() }))
        .filter((x) => x.r.width > 0 && Math.min(x.r.width, x.r.height) < 48)
        .map((x) => `${x.f} ${Math.round(x.r.width)}x${Math.round(x.r.height)}`),
    );
    expect(small, step || "welcome").toEqual([]);
  }
  await d.context.close();
});

test("the wall: decorative, drifting on Welcome only, still under every sheet, for reduced motion and the pause toggle", async ({ browser }) => {
  const d = await device(browser, "wide", { world: { profileStepDone: false } });
  const page = d.page;
  const state = () =>
    page.locator(".wall-col").first().evaluate((c) => {
      const s = getComputedStyle(c);
      return s.animationName === "none" ? "none" : s.animationPlayState;
    });
  await open(d, "wide");
  await expect(page.locator(".wall-frame")).toHaveAttribute("aria-hidden", "true");
  expect(await page.locator(".wall-frame [data-f], .wall-frame button, .wall-frame a").count()).toBe(0);
  await expect.poll(state).toBe("running");
  await expect(page.locator(".wall-tile img.in").first()).toBeVisible();
  for (const step of ["login", "profile", "setup"]) {
    await open(d, "wide", `/welcome?step=${step}`);
    await expect(page.locator(".sheet")).toBeVisible();
    await expect.poll(state, step).toBe("paused");
  }
  // The toggle: a pressed state, kept on the device.
  await open(d, "wide");
  const toggle = page.locator('[data-f="welcome:motion"]');
  await expect(toggle).toHaveAttribute("aria-pressed", "false");
  await toggle.click();
  await expect(toggle).toHaveAttribute("aria-pressed", "true");
  await expect.poll(state).toBe("paused");
  await page.reload();
  await expect(page.locator('[data-f="welcome:motion"]')).toHaveAttribute("aria-pressed", "true");
  await expect.poll(state).toBe("paused");
  await d.context.close();
  const reduced = await device(browser, "wide", { reducedMotion: true });
  await open(reduced, "wide");
  await expect(reduced.page.locator(".welcome-block")).toBeVisible();
  expect(await reduced.page.locator(".wall-col").first().evaluate((c) => getComputedStyle(c).animationName)).toBe("none");
  await reduced.context.close();
});

test("an empty wall answer: the empty tiles, no image, nothing broken", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { wall: [] } });
  const failed: string[] = [];
  d.page.on("requestfailed", (r) => failed.push(r.url()));
  await open(d, "phone");
  await expect(d.page.locator(".welcome-block")).toBeVisible();
  expect(await d.page.locator(".wall-tile").count()).toBe(4 * 12);
  await expect(d.page.locator(".wall-tile img")).toHaveCount(0);
  // Asked again at the next step.
  await d.page.locator('[data-f="welcome:start"]').click();
  await expect.poll(() => d.sent("firstRunWall").length).toBeGreaterThanOrEqual(2);
  expect(failed.filter((u) => u.startsWith(POSTER))).toEqual([]);
  await d.context.close();
});

for (const form of FORMS) {
  test(`${form}: every word keeps 4.5:1 over a white wall, and focused TV controls too`, async ({ browser }) => {
    const d = await device(browser, form, { world: { profileStepDone: false } });
    await d.context.route(`${POSTER}/**`, (r) => r.fulfill({ body: WHITE_PNG, contentType: "image/png" }));
    await open(d, form);
    await expect(d.page.locator(".wall-tile img.in").first()).toBeVisible();
    const welcome = await drawnContrast(d.page, ".welcome-block", ["h1", "p"], []);
    expect(welcome.length).toBeGreaterThanOrEqual(2);
    for (const m of welcome) expect(m.ratio, `welcome ${m.what}`).toBeGreaterThanOrEqual(m.floor);
    for (const step of ["login", "profile", "setup"]) {
      await open(d, form, `/welcome?step=${step}`);
      await expect(d.page.locator(".sheet h1").first()).toBeVisible();
      await d.page.waitForTimeout(400);
      const sheet = await drawnContrast(d.page, ".sheet", ["h1", ".sub", "h2.sect", ".fr-opt b", ".fr-opt small", ".hint", ".srcl"], []);
      for (const m of sheet) expect(m.ratio, `${step} ${m.what}`).toBeGreaterThanOrEqual(m.floor);
    }
    if (form === "tv") {
      await open(d, form, "/welcome?step=setup");
      for (const f of ["setup:start", "setup:fresh", "setup:fast", "setup:sub:en"]) {
        await d.page.locator(`[data-f="${f}"]`).focus();
        await d.page.waitForTimeout(250);
        const m = await drawnContrast(d.page, `[data-f="${f}"]`, ["", "b", "small"], []);
        for (const x of m) expect(x.ratio, `focused ${f} ${x.what}`).toBeGreaterThanOrEqual(x.floor);
      }
    }
    await d.context.close();
  });
}

test("TV: first focus per step, Up reaches the pause toggle, and Settings' Sign in opens the Login sheet", async ({ browser }) => {
  const d = await device(browser, "tv", { world: { profileStepDone: false } });
  const page = d.page;
  await open(d, "tv");
  await expect.poll(() => focused(page)).toBe("welcome:start");
  await page.keyboard.press("ArrowUp");
  await expect.poll(() => focused(page)).toBe("welcome:motion");
  for (const [step, first] of [["login", "signin:not-now"], ["profile", "profile:continue"], ["setup", "setup:start"]] as const) {
    await open(d, "tv", `/welcome?step=${step}`);
    await expect.poll(() => focused(page), step).toBe(first);
  }
  await page.goto("/settings/account?form=tv");
  const row = page.locator('[data-f="settings:sign-in"]');
  await expect(row).toHaveAttribute("href", "/welcome?step=login");
  await row.focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/step=login/);
  await expect(page.locator(".sheet.tv .tvl ol li")).toHaveText(words.tvSteps);
  await d.context.close();
});

test("TV without a QR: one line, Try again and Not now, Not now first", async ({ browser }) => {
  const d = await device(browser, "tv", { server: false });
  await open(d, "tv", "/welcome?step=login");
  await expect(d.page.locator(".sheet.tv .sub")).toHaveText(words.tvNoQr);
  await expect(d.page.locator(".sheet.tv .acts .btn")).toHaveText([words.tryAgain, "Not now"]);
  await expect.poll(() => focused(d.page)).toBe("signin:not-now");
  // Try again asks again and keeps the focus on itself while the answer stays the same.
  await d.page.locator('[data-f="signin:retry"]').focus();
  await d.page.keyboard.press("Enter");
  await d.page.waitForTimeout(600);
  expect(await focused(d.page)).toBe("signin:retry");
  await expect(d.page.locator(".sheet.tv .sub")).toHaveText(words.tvNoQr);
  await d.page.locator('[data-f="signin:not-now"]').focus();
  await d.page.keyboard.press("Enter");
  await expect.poll(() => screen(d.page)).toBe("profile");
  await d.context.close();
});

test("Back and Escape: Login to Welcome, profile to Login, setup to profile; a grabber drag goes back too", async ({ browser }) => {
  const d = await device(browser, "wide", { world: { profileStepDone: false } });
  const page = d.page;
  await open(d, "wide");
  await page.locator('[data-f="welcome:start"]').click();
  await expect.poll(() => screen(page)).toBe("login");
  await page.keyboard.press("Escape");
  await expect.poll(() => screen(page)).toBe("welcome");
  await page.locator('[data-f="welcome:start"]').click();
  await page.locator('[data-f="signin:not-now"]').click();
  await expect.poll(() => screen(page)).toBe("profile");
  await page.goBack();
  await expect.poll(() => screen(page)).toBe("login");
  await page.goForward();
  await page.locator('[data-f="profile:continue"]').click();
  await expect.poll(() => screen(page)).toBe("setup");
  await page.keyboard.press("Escape");
  await expect.poll(() => screen(page)).toBe("profile");
  await d.context.close();
  const phone = await device(browser, "phone");
  await open(phone, "phone");
  await phone.page.locator('[data-f="welcome:start"]').click();
  await expect.poll(() => screen(phone.page)).toBe("login");
  const grab = await phone.page.locator(".sheet-grab").boundingBox();
  if (!grab) throw new Error("no grabber");
  await phone.page.mouse.move(grab.x + grab.width / 2, grab.y + 10);
  await phone.page.mouse.down();
  await phone.page.mouse.move(grab.x + grab.width / 2, grab.y + 200, { steps: 5 });
  await phone.page.mouse.up();
  await expect.poll(() => screen(phone.page)).toBe("welcome");
  await phone.context.close();
});

test("desktop, keyboard only: Not now's path with Tab and Enter", async ({ browser }) => {
  const d = await device(browser, "wide");
  const page = d.page;
  await open(d, "wide");
  await expect(page.locator('[data-f="welcome:start"]')).toBeVisible();
  const tabTo = async (f: string) => {
    // The step's own first focus (its heading) lands first; the walk starts from there.
    await page.waitForTimeout(300);
    for (let i = 0; i < 20 && (await focused(page)) !== f; i++) await page.keyboard.press("Tab");
    expect(await focused(page)).toBe(f);
    const ring = await page.evaluate(() => getComputedStyle(document.activeElement as Element).outlineStyle);
    expect(ring, `${f} shows its focus`).not.toBe("none");
    await page.keyboard.press("Enter");
  };
  await tabTo("welcome:start");
  await expect.poll(() => screen(page)).toBe("login");
  await tabTo("signin:not-now");
  await expect.poll(() => screen(page)).toBe("profile");
  await tabTo("profile:continue");
  await expect.poll(() => screen(page)).toBe("setup");
  await tabTo("setup:start");
  await expect.poll(() => screen(page)).toBe("home");
  await d.context.close();
});

test("the wall's settle line: first poster ms and the tiles filled at 6 s, once", async ({ browser }) => {
  const d = await device(browser, "wide");
  const lines: string[] = [];
  d.page.on("console", (m) => m.text().startsWith("first-wall") && lines.push(m.text()));
  await open(d, "wide");
  await expect.poll(() => lines.length, { timeout: 10_000 }).toBe(1);
  expect(lines[0]).toMatch(/^first-wall poster \d+ tiles6s (\d+)\/(\d+)$/);
  const [, filled, visible] = /tiles6s (\d+)\/(\d+)/.exec(lines[0] as string) ?? [];
  expect(Number(visible)).toBeGreaterThan(10);
  expect(Number(filled)).toBe(Number(visible));
  await d.page.locator('[data-f="welcome:start"]').click();
  await d.page.waitForTimeout(6500);
  expect(lines).toHaveLength(1);
  await d.context.close();
});

test("into Home the wall and its sheet fade out in 260 ms; none for reduced motion", async ({ browser }) => {
  for (const reduced of [false, true]) {
    const d = await device(browser, "wide", { reducedMotion: reduced, world: { profileStepDone: true } });
    await open(d, "wide", "/welcome?step=setup");
    await expect(d.page.locator('[data-f="setup:start"]')).toBeVisible();
    await d.page.evaluate(() => {
      const w = window as unknown as { faded: string | null };
      w.faded = null;
      new MutationObserver(() => {
        const p = document.querySelector(".first.page.leaving");
        if (p) w.faded = getComputedStyle(p).transition;
      }).observe(document.body, { subtree: true, attributes: true, attributeFilter: ["class"] });
    });
    await d.page.locator('[data-f="setup:start"]').click();
    await expect.poll(() => screen(d.page)).toBe("home");
    const faded = await d.page.evaluate(() => (window as unknown as { faded: string | null }).faded);
    if (reduced) expect(faded).toBeNull();
    else expect(faded).toContain("0.26s");
    await d.context.close();
  }
});

test("Who's watching: Add profile is a form inside the sheet; it adds one profile, then Home", async ({ browser }) => {
  const d = await device(browser, "wide");
  const page = d.page;
  await open(d, "wide");
  await page.locator('[data-f="welcome:returning"]').click();
  await expect.poll(() => screen(page)).toBe("login");
  await join(d, 3);
  await expect.poll(() => screen(page), { timeout: 30_000 }).toBe("who");
  await page.locator('[data-f="profile:add"]').click();
  const sheet = page.locator(".sheet.who .add-in-sheet");
  await expect(sheet.locator("h1")).toHaveText("Add profile");
  await expect(page).toHaveURL(/\/(\?form=desktop)?$/);
  // Escape returns to the tiles; an empty name says so under the field.
  await page.keyboard.press("Escape");
  await expect(page.locator('.sheet.who [data-f="profile:add"]')).toBeVisible();
  await page.locator('[data-f="profile:add"]').click();
  await page.locator('[data-f="add:save"]').click();
  await expect(sheet.locator("#add-name-error")).toHaveText("Names are 1 to 30 characters.");
  await page.locator('[data-f="add:name"]').fill("Ada");
  await page.locator('[data-f="add:colour:sky"]').click();
  await page.waitForTimeout(400);
  await page.screenshot({ path: `${SHOTS}/wide-add-profile.png` });
  await page.locator('[data-f="add:save"]').dblclick();
  await expect.poll(() => screen(page)).toBe("home");
  expect(d.sent("createProfile").map((c) => ({ name: c.args.name, avatar: c.args.avatar }))).toEqual([{ name: "Ada", avatar: "letter:sky" }]);
  await d.context.close();
});

test("a Norwegian device's subtitle chip is Norwegian, as the core lists it", async ({ browser }) => {
  const d = await device(browser, "wide", { locale: "nb-NO", world: { profileStepDone: true } });
  await open(d, "wide", "/welcome?step=setup");
  await expect(d.page.locator('[data-f="setup:sub:no"]')).toHaveAttribute("aria-checked", "true");
  await expect(d.page.locator('[data-f="setup:sub:nb"]')).toHaveCount(0);
  await d.page.locator('[data-f="setup:start"]').click();
  await expect.poll(() => screen(d.page)).toBe("home");
  expect(d.sent("setPrefs").map((p) => p.args.patch)).toEqual([{ subtitleLanguages: ["no"] }]);
  await d.context.close();
});

test("after a join, the sheet says Getting your profiles and holds nothing to press until the pull is in", async ({ browser }) => {
  for (const form of ["wide", "tv"] as const) {
    const d = await device(browser, form, { world: { syncDelay: 2500 } });
    await open(d, form, "/welcome?step=login");
    await expect.poll(() => screen(d.page)).toBe("login");
    await join(d, 1);
    const line = d.page.locator(".sheet .wait.pulling");
    await expect(line, form).toHaveText(words.gettingProfiles);
    await expect(d.page.locator(".sheet")).toHaveAttribute("aria-busy", "true");
    await expect(d.page.locator('.sheet :is(button, a, input)')).toHaveCount(0);
    await expect.poll(() => screen(d.page), { timeout: 30_000 }).toBe("home");
    expect(d.sent("finishProfileStep")).toEqual([]);
    await d.context.close();
  }
});

test("a start whose picker was answered goes on: no bare wall when the account has more profiles", async ({ browser }) => {
  // An account made here, the app closed before the profile form, a second profile added elsewhere, a restart.
  const d = await device(browser, "wide", { world: { profiles: PROFILES(2) } });
  await open(d, "wide");
  await d.page.locator('[data-f="profile:default"]').click();
  await expect.poll(() => screen(d.page)).toBe("welcome");
  await expect(d.page.locator('[data-f="welcome:start"]')).toBeVisible();
  await d.context.close();
});

test("Welcome by Tab: Get started, I already use Momotus, then Pause motion", async ({ browser }) => {
  const d = await device(browser, "wide");
  await open(d, "wide");
  await expect(d.page.locator('[data-f="welcome:start"]')).toBeVisible();
  await d.page.locator('[data-f="welcome:start"]').focus();
  const order = ["welcome:start"];
  for (let i = 0; i < 2; i++) {
    await d.page.keyboard.press("Tab");
    order.push((await focused(d.page)) ?? "");
  }
  expect(order).toEqual(["welcome:start", "welcome:returning", "welcome:motion"]);
  await d.context.close();
});

/** Every control on screen under 48 px on a side, by its data-f (an input counts its label). */
const smallTargets = (page: Page, scope = "main") =>
  page.locator(`${scope} :is(button, a, input)`).evaluateAll((els) =>
    els
      .map((e) => (e.tagName === "INPUT" ? (e.closest("label") ?? e) : e))
      .filter((e) => (e as HTMLElement).offsetParent !== null)
      .map((e) => ({ f: (e as HTMLElement).dataset.f ?? e.textContent, r: e.getBoundingClientRect() }))
      .filter((x) => x.r.width > 0 && Math.min(x.r.width, x.r.height) < 48)
      .map((x) => `${x.f} ${Math.round(x.r.width)}x${Math.round(x.r.height)}`),
  );

test("phone: Who's watching, Add profile, Use another device's code and the import sheet are 48 px targets too", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { importPhase: { phase: "failed", reason: "Stremio did not answer." }, profileStepDone: true } });
  const page = d.page;
  await open(d, "phone", "/welcome?step=login&returning=1");
  await page.locator('[data-f="signin:device"]').click();
  await expect(page.locator(".sheet .qrbox")).toBeVisible();
  await page.waitForTimeout(400);
  expect(await smallTargets(page), "login with the code").toEqual([]);
  await join(d, 3);
  await expect.poll(() => screen(page), { timeout: 30_000 }).toBe("who");
  await page.waitForTimeout(400);
  expect(await smallTargets(page), "who").toEqual([]);
  await page.locator('[data-f="profile:add"]').click();
  await expect(page.locator(".add-in-sheet")).toBeVisible();
  expect(await smallTargets(page), "add profile").toEqual([]);
  await d.context.close();
  const imp = await device(browser, "phone", { world: { importPhase: { phase: "failed", reason: "Stremio did not answer." } } });
  await open(imp, "phone", "/import?from=welcome");
  await expect(imp.page.locator('[data-f="import:skip"]')).toBeVisible();
  await imp.page.waitForTimeout(400);
  expect(await smallTargets(imp.page), "import").toEqual([]);
  await imp.context.close();
});

test("one write per press: a double tap on Continue, Start watching and Skip import, and Enter twice during the fade", async ({ browser }) => {
  const d = await device(browser, "phone", { world: { profileStepDone: false } });
  await open(d, "phone", "/welcome?step=profile");
  await d.page.locator('[data-f="profile:continue"]').dblclick();
  await expect.poll(() => screen(d.page)).toBe("setup");
  await d.page.waitForTimeout(400);
  expect(d.sent("finishProfileStep")).toHaveLength(1);
  await d.page.locator('[data-f="setup:start"]').dblclick();
  await expect.poll(() => screen(d.page)).toBe("home");
  await d.page.waitForTimeout(400);
  expect([d.sent("setPrefs").length, d.sent("installDefaults").length]).toEqual([1, 1]);
  await d.context.close();
  const keys = await device(browser, "wide", { world: { profileStepDone: true } });
  await open(keys, "wide", "/welcome?step=setup");
  await keys.page.locator('[data-f="setup:start"]').focus();
  await keys.page.keyboard.press("Enter");
  await keys.page.waitForTimeout(80);
  await keys.page.keyboard.press("Enter");
  await expect.poll(() => screen(keys.page)).toBe("home");
  await keys.page.waitForTimeout(400);
  expect(keys.sent("installDefaults")).toHaveLength(1);
  await keys.context.close();
  const imp = await device(browser, "phone", { world: { importPhase: { phase: "expired" } } });
  await open(imp, "phone", "/import?from=welcome");
  await imp.page.locator('[data-f="import:skip"]').dblclick();
  await expect.poll(() => screen(imp.page)).toBe("home");
  await imp.page.waitForTimeout(400);
  expect(imp.sent("installDefaults")).toHaveLength(1);
  await imp.context.close();
});

test("shots: each step on the phone, desktop and TV", async ({ browser }) => {
  for (const form of FORMS) {
    const d = await device(browser, form, { reducedMotion: true, world: { profileStepDone: false } });
    for (const step of ["", "login", "profile", "setup"]) {
      await open(d, form, step ? `/welcome?step=${step}` : "/welcome");
      await expect.poll(() => screen(d.page)).not.toBe("pending");
      await expect(d.page.locator(".wall-tile img.in").first()).toBeVisible();
      await d.page.waitForTimeout(400);
      await d.page.screenshot({ path: `${SHOTS}/${form}-${step || "welcome"}.png` });
    }
    await d.context.close();
  }
});
