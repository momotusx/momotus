import { type Browser, expect, type Page, test } from "./fixture";

/** Search is a palette over the screen you are on (design/DECISION.md):
 * the navigation opens it on every form, Back or the scrim closes it, the
 * keyboard and remote walk from the field to the scope pill to the results,
 * and /search still works as a deep link. */

const FORMS = { tv: [1920, 1080, 1], desktop: [1440, 900, 1], phone: [390, 844, 2] } as const;
type Form = keyof typeof FORMS;

async function open(browser: Browser, form: Form, path: string) {
  const [width, height, scale] = FORMS[form];
  const context = await browser.newContext({
    viewport: { width, height },
    deviceScaleFactor: scale,
    isMobile: form === "phone",
    hasTouch: form === "phone",
    reducedMotion: "reduce",
  });
  const page = await context.newPage();
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.goto(`${path}${path.includes("?") ? "&" : "?"}form=${form}`);
  return { context, page, errors };
}

const focused = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? "");

/** TV off webOS: Down from the field crosses the drawn keyboard's two lines, and Down from the last goes straight to the
 * first result (plans/tv-dpad.md W5). */
async function downPastKeys(page: Page) {
  for (let line = 0; line < 2; line++) {
    await page.keyboard.press("ArrowDown");
    await expect.poll(() => focused(page)).toMatch(/^search:kb:/);
  }
  await page.keyboard.press("ArrowDown");
}

/** Opens the palette from the navigation, as a person on that form would. */
async function openFromNav(page: Page, form: Form) {
  if (form === "phone") await page.locator('.tabs a[href="/search"]').tap();
  else if (form === "tv") {
    await page.locator('[data-f="nav:/search"]').focus();
    await page.keyboard.press("Enter");
  } else await page.locator('[data-f="nav:/search"]').click();
  await expect(page.locator(".palette-layer .palette")).toBeVisible();
}

for (const form of Object.keys(FORMS) as Form[]) {
  test(`${form}: the navigation opens the palette over the screen, and it closes again`, async ({ browser }) => {
    const { context, page, errors } = await open(browser, form, "/");
    await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
    await openFromNav(page, form);
    // Over Home, not instead of it: same address, the page behind is inert.
    expect(new URL(page.url()).pathname).toBe("/");
    await expect(page.locator(".screen")).toHaveAttribute("inert", "");
    await expect.poll(() => focused(page)).toBe("search:input");

    await page.locator('[data-f="search:input"]').fill("thrones");
    const hit = page.locator(".hit").first();
    await expect(hit).toBeVisible({ timeout: 30_000 });
    // A result row reads "Movie · 2019 · IMDb 8.0 · RT 87%" (kind, then the year and the scores there are).
    await expect(hit.locator(".hit-meta")).toHaveText(/^(Movie|Series)(\s*·\s*[^·\s][^·]*)*$/);

    if (form === "phone") {
      // Touch: a result opens its title, and the palette goes with the screen.
      await hit.tap();
      await expect(page).toHaveURL(/\/title\//);
      await expect(page.locator(".palette-layer")).toHaveCount(0);
    } else {
      // Remote and keyboard: Down from the field reaches the scope pill, then the results; on TV the drawn keys lead to
      // the first result, and Up from it reaches the pill.
      if (form === "tv") {
        await downPastKeys(page);
        await expect.poll(() => focused(page)).toMatch(/^hit:/);
        await page.keyboard.press("ArrowUp");
        await expect.poll(() => focused(page)).toBe("search:scope");
      } else {
        await page.keyboard.press("ArrowDown");
        await expect.poll(() => focused(page)).toBe("search:scope");
      }
      await page.keyboard.press("ArrowDown");
      await expect.poll(() => focused(page)).toMatch(/^hit:/);
      if (form === "tv") {
        // Back closes it and gives focus back where it was.
        await page.keyboard.press("Escape");
        await expect(page.locator(".palette-layer")).toHaveCount(0);
        await expect.poll(() => focused(page)).toBe("nav:/search");
        // Back took the palette's history entry with it.
        expect(await page.evaluate(() => !!(history.state as { _palette?: boolean } | null)?._palette)).toBe(false);
      } else {
        // A pointer closes it on the scrim.
        await page.locator(".palette-scrim").click({ position: { x: 20, y: 600 } });
        await expect(page.locator(".palette-layer")).toHaveCount(0);
      }
      expect(new URL(page.url()).pathname).toBe("/");
      await expect(page.locator(".screen")).not.toHaveAttribute("inert", "");
    }
    expect(errors).toEqual([]);
    await context.close();
  });
}

test("tv: Up and Down leave the field when its arrows never bubble, as on webOS", async ({ browser }) => {
  const { context, page } = await open(browser, "tv", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  // webOS hands a focused field's arrows to the field alone: nothing above it on the way back up hears them.
  await page.evaluate(() =>
    document.addEventListener("keydown", (e) => e.target instanceof HTMLInputElement && e.key.startsWith("Arrow") && e.stopPropagation(), { capture: true }),
  );
  await openFromNav(page, "tv");
  await expect.poll(() => focused(page)).toBe("search:input");
  await page.keyboard.type("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  // Left and Right stay the caret's; the text is as typed.
  await page.keyboard.press("ArrowLeft");
  expect(await focused(page)).toBe("search:input");
  await expect(page.locator('[data-f="search:input"]')).toHaveValue("thrones");
  // Down leaves for the drawn keys (on webOS itself the system keyboard stands in for them), Up comes back.
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => focused(page)).toBe("search:kb:a");
  await page.keyboard.press("ArrowUp");
  await expect.poll(() => focused(page)).toBe("search:input");
  await expect(page.locator('[data-f="search:input"]')).toHaveValue("thrones");
  await context.close();
});

test("desktop: a query nothing matches repeats it and offers Recommended addons, the addons can search", async ({ browser }) => {
  const { context, page } = await open(browser, "desktop", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "desktop");
  await page.locator('[data-f="search:input"]').fill("zqxjvkwpqzv");
  await expect(page.locator(".none-search p")).toHaveText('No matches for "zqxjvkwpqzv" in your catalogs.', { timeout: 30_000 });
  const addons = page.locator('[data-f="search:addons"]');
  await expect(addons).toHaveText("Recommended addons");
  await addons.click();
  await expect(page).toHaveURL(/\/recommended-addons/);
  await context.close();
});

test("desktop: the scope pill steps through the kinds the results hold", async ({ browser }) => {
  const { context, page } = await open(browser, "desktop", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "desktop");
  await page.locator('[data-f="search:input"]').fill("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  // A hit is known by its row and its title: Top results may repeat a title.
  expect(await page.locator(".hit").first().getAttribute("data-f")).toMatch(/^hit:.+:[^:]+$/);
  const scope = page.locator('[data-f="search:scope"]');
  const kinds = async () => [...new Set((await page.locator(".hit-meta").allInnerTexts()).map((t) => t.split("·")[0]?.trim()))];
  await expect(scope).toHaveText("All");
  // The list builds its first screenful and more as it nears its end, so the kinds are read from the pill's steps: each
  // one leaves only hits of its kind, and the pill comes back to All after the last.
  const steps: string[] = [];
  for (let i = 0; i < 5; i++) {
    await scope.click();
    const label = (await scope.innerText()).trim();
    if (label === "All") break;
    steps.push(label);
    expect(await kinds()).toEqual([label]);
  }
  expect(steps.length).toBeGreaterThan(1);
  await expect(scope).toHaveText("All");
  await context.close();
});

test("tv: /search is still a deep link to the same panel", async ({ browser }) => {
  const { context, page } = await open(browser, "tv", "/search");
  await expect(page.locator(".search-page .palette")).toBeVisible({ timeout: 30_000 });
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  await page.locator('[data-f="search:input"]').fill("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  await context.close();
});

test("tv: a query typed while the search view is still opening is not lost", async ({ browser }) => {
  const context = await browser.newContext({ viewport: { width: 1920, height: 1080 }, reducedMotion: "reduce" });
  const page = await context.newPage();
  // The core's answer to the search subscription arrives late, as on a slow link.
  await page.routeWebSocket(/\/ws$/, (ws) => {
    const server = ws.connectToServer();
    const held = new Set<number>();
    ws.onMessage((m) => {
      const msg = JSON.parse(String(m)) as { id?: number; op?: string; view?: string };
      if (msg.op === "subscribe" && msg.view === "search" && msg.id !== undefined) held.add(msg.id);
      server.send(m);
    });
    server.onMessage((m) => {
      const msg = JSON.parse(String(m)) as { id?: number };
      if (msg.id !== undefined && held.has(msg.id)) setTimeout(() => ws.send(m), 1500);
      else ws.send(m);
    });
  });
  await page.goto("/?form=tv");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await page.locator('[data-f="nav:/search"]').click();
  // Typed at once, before the view has opened.
  await page.locator('[data-f="search:input"]').fill("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  await context.close();
});

const onPaletteEntry = (page: Page) => page.evaluate(() => !!(history.state as { _palette?: boolean } | null)?._palette);

test("desktop: browser Back closes the palette and stays on the screen under it", async ({ browser }) => {
  const { context, page } = await open(browser, "desktop", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await page.locator('[data-f="nav:/discover"]').click();
  await expect(page).toHaveURL(/\/discover/);
  await openFromNav(page, "desktop");
  expect(await onPaletteEntry(page)).toBe(true);
  await page.goBack();
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  expect(new URL(page.url()).pathname).toBe("/discover");
  // Its entry is gone: the next Back leaves Discover for Home, as before.
  await page.goBack();
  await expect.poll(() => new URL(page.url()).pathname).toBe("/");
  await context.close();
});

test("phone: a labelled Close closes the palette and takes its history entry with it", async ({ browser }) => {
  const { context, page } = await open(browser, "phone", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "phone");
  const close = page.getByRole("button", { name: "Close search" });
  await expect(close).toBeVisible();
  await close.tap();
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  expect(new URL(page.url()).pathname).toBe("/");
  await expect.poll(() => onPaletteEntry(page)).toBe(false);
  await context.close();
});

test("phone: Back from a result returns to the results, Back again to the screen", async ({ browser }) => {
  const { context, page } = await open(browser, "phone", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "phone");
  await page.locator('[data-f="search:input"]').fill("thrones");
  await page.locator(".hit").first().tap({ timeout: 30_000 });
  await expect(page).toHaveURL(/\/title\//);
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  // The title went over the palette: Back opens it again on its results.
  await page.goBack();
  await expect.poll(() => new URL(page.url()).pathname).toBe("/");
  await expect(page.locator(".palette-layer .palette")).toBeVisible();
  await expect(page.locator('[data-f="search:input"]')).toHaveValue("thrones");
  await expect(page.locator(".palette-layer .hit").first()).toBeVisible({ timeout: 30_000 });
  expect(await onPaletteEntry(page)).toBe(true);
  // Back again closes it and stays on the screen under it.
  await page.goBack();
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  expect(new URL(page.url()).pathname).toBe("/");
  expect(await onPaletteEntry(page)).toBe(false);
  await context.close();
});

test("tv: Back from a result reopens the palette on the result that was opened", async ({ browser }) => {
  const { context, page } = await open(browser, "tv", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "tv");
  await page.keyboard.type("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  await downPastKeys(page);
  await expect.poll(() => focused(page)).toMatch(/^hit:/);
  const opened = await focused(page);
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/title\//);
  await page.keyboard.press("Escape");
  await expect(page.locator(".palette-layer .palette")).toBeVisible();
  await expect.poll(() => focused(page), { timeout: 10_000 }).toBe(opened);
  // Back once more closes it, focus on the navigation's Search.
  await page.keyboard.press("Escape");
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  await expect.poll(() => focused(page)).toBe("nav:/search");
  await context.close();
});

test("desktop: one status region carries Searching, the count and No matches, and Tab stays inside the palette", async ({ browser }) => {
  const { context, page } = await open(browser, "desktop", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "desktop");
  // One region, there from the start and empty until there is something to say.
  const status = page.locator('.palette [role="status"]');
  await expect(status).toHaveCount(1);
  await expect(status).toHaveText("");
  // What it says follows the search: a query that finds titles ends on their count, one that finds none on No matches.
  const said: string[] = [];
  await page.exposeFunction("said", (t: string) => said.push(t));
  await page.evaluate(() => {
    const el = document.querySelector('.palette [role="status"]') as HTMLElement;
    new MutationObserver(() => (window as unknown as { said: (t: string) => void }).said(el.textContent ?? "")).observe(el, { childList: true, characterData: true, subtree: true });
  });
  await page.locator('[data-f="search:input"]').fill("thrones");
  await expect(status).toHaveText(/^\d+ results?$/, { timeout: 30_000 });
  expect(said).toContain("Searching");
  await page.locator('[data-f="search:input"]').fill("zzqxjkvv");
  await expect(status).toHaveText('No matches for "zzqxjkvv" in your catalogs.', { timeout: 30_000 });
  await page.locator('[data-f="search:input"]').fill("");
  await expect(status).toHaveText("");

  // Tab past the last control and Shift+Tab before the first wrap inside the dialog.
  await page.locator('[data-f="search:input"]').fill("thrones");
  await expect(status).toHaveText(/^\d+ results?$/, { timeout: 30_000 });
  const inside = () => page.evaluate(() => !!document.activeElement?.closest(".palette"));
  const first = () => page.evaluate(() => (document.activeElement as HTMLElement).dataset.f ?? "");
  await page.locator('[data-f="search:input"]').focus();
  await page.keyboard.press("Shift+Tab");
  expect(await inside()).toBe(true);
  const last = await first();
  expect(last).toMatch(/^hit:/);
  await page.keyboard.press("Tab");
  expect(await first()).toBe("search:input");
  // And all the way round, one Tab at a time, never out.
  const count = await page.locator(".palette a[href], .palette button:not(:disabled), .palette input").count();
  for (let i = 0; i < count + 2; i++) {
    await page.keyboard.press("Tab");
    expect(await inside()).toBe(true);
  }
  // Close gives the focus back to the control that opened it.
  // By key: a mouse takes no focus back (a ring nobody asked for), a key does.
  await page.locator('[data-f="search:close"]').focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  await expect.poll(() => focused(page)).toBe("nav:/search");
  await context.close();
});

test("tv: the search field keeps its height under a long list of results", async ({ browser }) => {
  const { context, page } = await open(browser, "tv", "/search");
  const field = page.locator(".palette .field");
  await expect(field).toBeVisible({ timeout: 30_000 });
  const before = (await field.boundingBox())?.height ?? 0;
  await page.locator('[data-f="search:input"]').fill("thrones");
  await expect(page.locator(".hit").nth(4)).toBeVisible({ timeout: 30_000 });
  expect((await field.boundingBox())?.height).toBe(before);
  expect(before).toBeGreaterThanOrEqual(84);
  await context.close();
});

/** An empty Search gives the user something to do (owner, 2026-11-02): the core's shelf of titles under the field,
 * Recent with a Clear, and a cleared field (the button, Escape) lands on that page with the cursor still in the field. */
test("desktop: an empty search shows a shelf and Recent, and clearing the field lands on them", async ({ browser }) => {
  const { context, page, errors } = await open(browser, "desktop", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "desktop");
  const input = page.locator('[data-f="search:input"]');
  const shelf = page.locator(".hits.start");
  // Titles to start from, titled as Home titles the row, never with an addon's name.
  await expect(shelf.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  await expect(shelf.locator(".kicker")).not.toHaveText(/cinemeta|trakt|stremio/i);
  await expect(page.locator(".palette-body")).not.toContainText("Type a title");
  await expect(page.locator('[data-f="search:clear"]')).toHaveCount(0);

  // A query takes the shelf away; the field's clear button brings it back, the cursor still in the field.
  await input.fill("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  await expect(shelf).toHaveCount(0);
  await page.locator('[data-f="search:clear"]').click();
  await expect(input).toHaveValue("");
  await expect.poll(() => focused(page)).toBe("search:input");
  await expect(shelf.locator(".hit").first()).toBeVisible();

  // Escape with text clears the field and keeps the palette; on an empty field it closes.
  await input.fill("thrones");
  await expect(page.locator(".hits:not(.start) .hit").first()).toBeVisible({ timeout: 30_000 });
  await page.keyboard.press("Escape");
  await expect(input).toHaveValue("");
  await expect(page.locator(".palette-layer")).toHaveCount(1);
  await expect.poll(() => focused(page)).toBe("search:input");
  await expect(shelf.locator(".hit").first()).toBeVisible();
  // Select all and delete is the same: no blank page.
  await input.fill("thrones");
  await expect(page.locator(".hits:not(.start) .hit").first()).toBeVisible({ timeout: 30_000 });
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.press("Backspace");
  await expect(shelf.locator(".hit").first()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.locator(".palette-layer")).toHaveCount(0);

  // A result opened keeps its query in Recent: a chip searches it again, Clear forgets them all.
  await openFromNav(page, "desktop");
  await input.fill("thrones");
  await page.locator(".hits:not(.start) .hit").first().click();
  await expect(page).toHaveURL(/\/title\//);
  await page.goBack();
  await expect(page.locator(".palette-layer .palette")).toBeVisible();
  await page.locator('[data-f="search:clear"]').click();
  const chip = page.locator('[data-f="recent:thrones"]');
  await expect(chip).toBeVisible();
  await expect(shelf.locator(".hit").first()).toBeVisible();
  await chip.click();
  await expect(input).toHaveValue("thrones");
  await expect(page.locator(".hits:not(.start) .hit").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('[data-f="search:clear"]').click();
  await page.locator('[data-f="recent:clear"]').click();
  await expect(page.locator(".recent")).toHaveCount(0);
  await expect(shelf.locator(".hit").first()).toBeVisible();
  expect(errors).toEqual([]);
  await context.close();
});

test("phone: the clear button and Clear are 48 px targets", async ({ browser }) => {
  const { context, page } = await open(browser, "phone", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "phone");
  await expect(page.locator(".hits.start .hit").first()).toBeVisible({ timeout: 30_000 });
  await page.locator('[data-f="search:input"]').fill("thrones");
  const clear = page.locator('[data-f="search:clear"]');
  const box = await clear.boundingBox();
  expect(box && Math.min(box.width, box.height)).toBeGreaterThanOrEqual(48);
  await clear.tap();
  await expect(page.locator('[data-f="search:input"]')).toHaveValue("");
  await expect(page.locator(".hits.start .hit").first()).toBeVisible();
  await context.close();
});

test("tv: the remote reaches the shelf, with focus on a title, and Back closes", async ({ browser }) => {
  const { context, page } = await open(browser, "tv", "/");
  await expect(page.locator(".hero-page.on .reason")).toBeVisible({ timeout: 30_000 });
  await openFromNav(page, "tv");
  await expect(page.locator(".hits.start .hit").first()).toBeVisible({ timeout: 30_000 });
  await expect(page.locator('[data-f="search:clear"]')).toHaveCount(0);
  await expect.poll(() => focused(page)).toBe("search:input");
  await downPastKeys(page);
  await expect.poll(() => focused(page)).toMatch(/^(start|recent):/);
  await page.keyboard.press("Escape");
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  await context.close();
});

test("tv: a new query builds its first screenful of hits, not as many as the last query reached", async ({ browser }) => {
  const { context, page } = await open(browser, "tv", "/search");
  const input = page.locator('[data-f="search:input"]');
  await input.fill("thrones");
  await expect(page.locator(".hit").first()).toBeVisible({ timeout: 30_000 });
  // Scrolled to its end, the list builds its later hits.
  const body = page.locator(".palette-body");
  await expect
    .poll(async () => {
      await body.evaluate((el) => el.scrollTo(0, el.scrollHeight));
      return page.locator(".hit").count();
    })
    .toBeGreaterThan(12);
  await body.evaluate((el) => el.scrollTo(0, 0));
  await page.evaluate(() => {
    const w = window as unknown as { added: number };
    w.added = 0;
    new MutationObserver((records) => {
      for (const r of records)
        for (const n of r.addedNodes) if (n instanceof Element) w.added += (n.matches(".hit") ? 1 : 0) + n.querySelectorAll(".hit").length;
    }).observe(document.body, { childList: true, subtree: true });
  });
  await input.fill("Game of Thrones");
  await expect(page.locator(".palette-count")).not.toHaveText("21 results", { timeout: 30_000 });
  await page.waitForTimeout(1500);
  const results = Number((await page.locator(".palette-count").textContent())?.match(/\d+/)?.[0]);
  expect(results, "the second query needs more hits than one screenful").toBeGreaterThan(12);
  expect(await page.evaluate(() => (window as unknown as { added: number }).added)).toBeLessThanOrEqual(12);
  await context.close();
});

test("desktop: a space around the query still ends in a count, or in No matches", async ({ browser }) => {
  const { page, context } = await open(browser, "desktop", "/search");
  const status = page.locator('.palette [role="status"]');
  await page.locator('[data-f="search:input"]').fill("thrones ");
  await expect(status).toHaveText(/^\d+ results?$/);
  await page.locator('[data-f="search:input"]').fill(" zqxjvkwpqzv");
  await expect(page.locator(".none-search p")).toHaveText('No matches for "zqxjvkwpqzv" in your catalogs.');
  await context.close();
});
