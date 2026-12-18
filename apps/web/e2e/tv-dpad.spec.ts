/** TV, the remote's six keys (plans/tv-dpad.md 1): each rule a walk pins with the keys alone, at 1920 by 1080. */

import { type Browser, expect, type Page, test } from "./fixture";
import { startIfPaused } from "./core";
import { BBB_ID } from "./source";

const focused = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? null);

async function tv(browser: Browser, path: string) {
  const context = await browser.newContext({ viewport: { width: 1920, height: 1080 }, reducedMotion: "reduce" });
  const page = await context.newPage();
  await page.goto(`${path}${path.includes("?") ? "&" : "?"}form=tv`);
  return { context, page };
}

/** A held key: its first press, then `repeats` repeats as the remote sends them, then its release. */
async function hold(page: Page, key: string, repeats: number) {
  await page.keyboard.down(key);
  for (let i = 0; i < repeats; i++) {
    await page.keyboard.down(key);
    await page.waitForTimeout(40);
  }
  await page.keyboard.up(key);
}

test("TV W1: a held OK on an addon's Remove only arms it and every addon stays", async ({ browser }) => {
  const { context, page } = await tv(browser, "/addons");
  const rows = page.locator(".addon-acts");
  await expect.poll(() => focused(page), { timeout: 30_000 }).toBe("addon:0:enabled");
  const count = await rows.count();
  expect(count).toBeGreaterThan(1);
  for (let i = 0; i < 3; i++) await page.keyboard.press("ArrowRight");
  expect(await focused(page)).toBe("addon:0:remove");
  // Forty repeats: the old chain armed, removed, moved to the next row's Remove and went on down the list.
  await hold(page, "Enter", 40);
  await page.waitForTimeout(500);
  await expect(rows).toHaveCount(count);
  await expect(page.locator('[data-f="addon:0:remove"]')).toHaveText("Press again to remove");
  // The confirm lapses by itself and the list is as it was.
  await expect(page.locator('[data-f="addon:0:remove"]')).toHaveText("Remove", { timeout: 6_000 });
  await expect(rows).toHaveCount(count);
  await context.close();
});

test("TV W2: Right from a lone element never leaves the page for the bar (Pair's Advanced, a one-card Calendar day)", async ({ browser }) => {
  const { context, page } = await tv(browser, "/pair");
  const advanced = page.locator('[data-f="pair:advanced"]');
  await expect(advanced).toBeVisible({ timeout: 30_000 });
  await advanced.focus();
  await page.keyboard.press("ArrowRight");
  // It took the Home tab, 98 px away, over anything on the page.
  expect(await focused(page)).toMatch(/^pair:/);
  await page.waitForTimeout(400);
  expect(new URL(page.url()).pathname).toBe("/pair");

  await page.goto("/calendar?form=tv");
  await expect.poll(() => focused(page), { timeout: 30_000 }).toMatch(/^cal:/);
  for (const key of ["ArrowRight", "ArrowRight", "ArrowLeft"]) {
    await page.keyboard.press(key);
    expect(await focused(page)).toMatch(/^cal:/);
  }
  await page.waitForTimeout(400);
  expect(new URL(page.url()).pathname).toBe("/calendar");
  await context.close();
});

const scrolled = (page: Page) => page.evaluate(() => document.activeElement?.closest("[data-vscroll]")?.scrollTop ?? -1);

test("TV W3: Back on a page scrolled down goes to its top and first focus, then to the tab (Home, Discover)", async ({ browser }) => {
  const { context, page } = await tv(browser, "/");
  await expect.poll(() => focused(page), { timeout: 30_000 }).toBe("hero:play");
  for (let i = 0; i < 6; i++) await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toMatch(/^tile:/);
  expect(await scrolled(page)).toBeGreaterThan(0);
  // It took six Ups to the hero and seven to the bar; on webOS this Back left the app.
  await page.keyboard.press("Escape");
  expect(await focused(page)).toBe("hero:play");
  await expect.poll(() => scrolled(page)).toBe(0);
  await page.keyboard.press("Escape");
  expect(await focused(page)).toBe("nav:/");

  await page.goto("/discover?form=tv");
  // The grid in, and the screen's first focus landed on it or above it.
  await expect(page.locator('[data-f^="g:discover:"]').nth(20)).toBeAttached({ timeout: 30_000 });
  await expect.poll(async () => (await focused(page)) ?? "nav:none", { timeout: 30_000 }).not.toMatch(/^nav:/);
  const first = await focused(page);
  for (let i = 0; i < 6; i++) await page.keyboard.press("ArrowDown");
  await expect.poll(() => scrolled(page)).toBeGreaterThan(0);
  await page.keyboard.press("Escape");
  expect(await focused(page)).toBe(first);
  await page.keyboard.press("Escape");
  expect(await focused(page)).toBe("nav:/discover");
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/(\?.*)?$/);
  await context.close();
});

test("TV W4: Left and Right leave a field at the caret's end; Back clears a link field's text, then leaves", async ({ browser }) => {
  const { context, page } = await tv(browser, "/pair");
  const name = page.locator('[data-f="pair:name"]');
  const start = page.locator('[data-f="pair:start"]');
  await expect(start).toBeVisible({ timeout: 30_000 });
  const text = await name.inputValue();
  expect(text.length).toBeGreaterThan(1);
  await start.focus();
  await page.keyboard.press("ArrowLeft");
  expect(await focused(page)).toBe("pair:name");
  // The caret at the end of the text: Right leaves. A field used to keep every Left and Right.
  await page.keyboard.press("ArrowRight");
  expect(await focused(page)).toBe("pair:start");
  await page.keyboard.press("ArrowLeft");
  // Inside the text Left moves the caret (nothing lies left of the field to leave for).
  for (let i = 0; i < text.length; i++) {
    await page.keyboard.press("ArrowLeft");
    expect(await focused(page)).toBe("pair:name");
  }
  // A held Right only walks the caret back to the end; a fresh press there leaves.
  await page.keyboard.press("Home");
  await hold(page, "ArrowRight", text.length + 4);
  expect(await focused(page)).toBe("pair:name");
  await page.keyboard.press("ArrowRight");
  expect(await focused(page)).toBe("pair:start");
  // Back in a field with a draft of its own (the device's name) keeps the draft and leaves.
  await name.focus();
  await page.keyboard.press("Escape");
  await expect(page).not.toHaveURL(/\/pair/);

  // A link field (data-fclear): the first Back clears what was typed and stays, the next leaves.
  await page.goto("/addons?form=tv");
  const paste = page.locator('[data-f="addons:paste"]');
  await expect(paste).toBeVisible({ timeout: 30_000 });
  await paste.focus();
  await page.keyboard.press("Enter");
  const link = page.locator('[data-f="install:url"]');
  await expect.poll(() => focused(page)).toBe("install:url");
  await page.keyboard.type("abc");
  await page.keyboard.press("Escape");
  await expect(link).toHaveValue("");
  expect(await focused(page)).toBe("install:url");
  expect(new URL(page.url()).pathname).toBe("/addons");
  await page.keyboard.press("Escape");
  await expect(page).not.toHaveURL(/\/addons/);
  await context.close();
});


test("TV W5: with no system keyboard Search draws its keys; they type, and Back on them clears before it closes", async ({ browser }) => {
  const { context, page } = await tv(browser, "/");
  const tab = page.locator('[data-f="nav:/search"]');
  await expect(tab).toBeVisible({ timeout: 30_000 });
  await expect.poll(() => focused(page), { timeout: 30_000 }).not.toBeNull();
  await tab.focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => focused(page)).toBe("search:input");
  const input = page.locator('[data-f="search:input"]');
  // Down enters the keys on "a"; a remote with no keyboard of its own could type nothing here.
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe("search:kb:a");
  await page.keyboard.press("Enter");
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("Enter");
  await expect(input).toHaveValue("ab");
  // A held OK on Delete deletes on: its repeats are the keyboard's own (the held-OK guard passes them).
  await page.locator('[data-f="search:kb:delete"]').focus();
  await hold(page, "Enter", 1);
  await expect(input).toHaveValue("");
  await page.locator('[data-f="search:kb:b"]').focus();
  await page.keyboard.press("Enter");
  await expect(input).toHaveValue("b");
  await page.keyboard.press("Escape");
  await expect(input).toHaveValue("");
  expect(await focused(page)).toBe("search:kb:b");
  await page.keyboard.press("Escape");
  await expect(input).toBeHidden();

  // A link field draws the link's keys.
  await page.goto("/pair?form=tv");
  const server = page.locator('[data-f="pair:server"]');
  await expect(server).toBeVisible({ timeout: 30_000 });
  await server.focus();
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe("pair:server:kb:a");
  await page.locator('[data-f="pair:server:kb:."]').focus();
  await page.keyboard.press("Enter");
  await expect(server).toHaveValue(".");
  await context.close();
});

test("TV W6: moving into a row lands on its first or checked member (title actions, Discover filters, a Settings choice)", async ({ browser }) => {
  const { context, page } = await tv(browser, "/title/series/tt0944947");
  const play = page.locator('[data-f="title:play"]');
  await expect(play).toBeVisible({ timeout: 30_000 });
  await expect(page.locator('[data-f="title:versions"]')).toBeVisible({ timeout: 30_000 });
  await play.focus();
  // Down from Play took Trailer, the action nearest its centre, one Left away from Versions.
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe("title:versions");

  await page.goto("/discover?form=tv");
  const kinds = page.locator('[data-f="kinds:movie"]');
  await expect(page.locator('[data-f="genres:menu"]')).toBeVisible({ timeout: 30_000 });
  await kinds.focus();
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe("genres:menu");

  await page.goto("/settings/subtitles?form=tv");
  const large = page.locator('[data-f="pref-subsize:extraLarge"]');
  await expect(large).toBeVisible({ timeout: 30_000 });
  const checked = await page.locator('[data-fgroup="pref-subpos"] [aria-checked="true"]').getAttribute("data-f");
  await large.focus();
  // It took the chip under Extra large, three Lefts from the position that is set.
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe(checked);
  await context.close();
});

test("TV W7: Down into Discover's grid keeps the column when the remembered tile is scrolled off screen", async ({ browser }) => {
  const { context, page } = await tv(browser, "/discover");
  await expect(page.locator('[data-f^="g:discover:"]').nth(30)).toBeAttached({ timeout: 30_000 });
  const genre = page.locator('[data-f="genres:menu"]');
  await genre.focus();
  await page.keyboard.press("ArrowDown");
  const under = await focused(page);
  expect(under).toMatch(/^g:discover:/);
  await page.keyboard.press("ArrowRight");
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowDown");
  // Back to the top: the tile the grid remembers is four rows down, off the screen.
  await page.keyboard.press("Escape");
  await expect.poll(() => scrolled(page)).toBe(0);
  await genre.focus();
  await page.keyboard.press("ArrowDown");
  // It took that tile, four Ups and a Left from the one under Genre.
  expect(await focused(page)).toBe(under);
  await context.close();
});

test("TV W8: Down at a column's end stays there (a title's Add to Library, a Settings section's last row)", async ({ browser }) => {
  const { context, page } = await tv(browser, "/title/series/tt0944947");
  const library = page.locator('[data-f="title:library"]');
  await expect(library).toBeVisible({ timeout: 30_000 });
  await expect(page.locator('[data-f^="ep:"]').first()).toBeVisible({ timeout: 30_000 });
  await library.focus();
  // It took an episode at the far right of the screen.
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe("title:library");

  // A section page: its rows on the right, the sections menu on the left running further down.
  // The first section whose last row sits above the menu's foot (Playback grew past it with the Sound rows).
  const rows = page.locator(".set-list [data-f]");
  let key: string | null = null;
  for (const section of ["playback", "subtitles", "home", "device"]) {
    await page.goto(`/settings/${section}?form=tv`);
    await expect(rows.first()).toBeVisible({ timeout: 30_000 });
    const candidate = await rows.last().getAttribute("data-f");
    // The menu reaches below the section's last row: Down had somewhere to go there, and took the menu.
    const below = await page.evaluate((k) => {
      const row = document.querySelector(`[data-f="${k}"]`)!.getBoundingClientRect();
      return [...document.querySelectorAll(".set-menu [data-f]")].some((m) => m.getBoundingClientRect().top >= row.bottom);
    }, candidate);
    if (below) {
      key = candidate;
      break;
    }
  }
  expect(key).not.toBeNull();
  const last = page.locator(`[data-f="${key}"]`);
  await last.focus();
  await page.keyboard.press("ArrowDown");
  expect(await focused(page)).toBe(key);
  await context.close();
});

test("TV W9: Versions from the player's bar opens over the paused play, and Back resumes it", async ({ browser }) => {
  const { context, page } = await tv(browser, `/play/movie/${BBB_ID}/${BBB_ID}`);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await startIfPaused(page);
  const playing = () => page.evaluate(() => { const v = document.querySelector("video"); return !!v && !v.paused; });
  await expect.poll(playing, { timeout: 30_000 }).toBe(true);
  await page.locator('[data-f="player:versionsact"]').focus();
  await page.keyboard.press("Enter");
  // The versions panel over the paused play, the focus on the playing row; Back plays on.
  await expect(page).toHaveURL(/\/play\/.*[?&]versions/);
  await expect(page.locator(".vpanel")).toBeVisible();
  await expect.poll(() => focused(page)).toMatch(/^v:/);
  expect(await playing()).toBe(false);
  await page.keyboard.press("Escape");
  await expect(page.locator(".vpanel")).toHaveCount(0);
  await expect(page).not.toHaveURL(/versions/);
  await expect.poll(playing, { timeout: 10_000 }).toBe(true);
  // The focus is back on the bar's Versions, which opened it.
  await expect.poll(() => focused(page)).toBe("player:versionsact");
  await context.close();
});

test("TV W10: OK on the Search tab while Search is the place shown goes into it", async ({ browser }) => {
  const { context, page } = await tv(browser, "/search");
  const tab = page.locator('[data-f="nav:/search"]');
  await expect(tab).toBeVisible({ timeout: 30_000 });
  await expect(page.locator('[data-f="search:input"]')).toBeVisible();
  await tab.focus();
  // OK did nothing here: the link to the page already shown.
  await page.keyboard.press("Enter");
  await expect.poll(() => focused(page)).toBe("search:input");
  await expect(page.locator(".palette-layer")).toHaveCount(0);
  await context.close();
});

test("TV W10: an addon's armed Remove keeps its row of actions on one line", async ({ browser }) => {
  const { context, page } = await tv(browser, "/addons");
  const remove = page.locator('[data-f="addon:0:remove"]');
  await expect(remove).toBeVisible({ timeout: 30_000 });
  await remove.focus();
  await page.keyboard.press("Enter");
  await expect(remove).toHaveText("Press again to remove");
  // It wrapped "Press again to remove" onto a line of its own under the other three.
  const [row, button] = await Promise.all([remove.locator("..").boundingBox(), remove.boundingBox()]);
  // One line: the row no taller than the focused button, which its lift scales a little.
  expect(row?.height ?? Infinity).toBeLessThan((button?.height ?? 0) * 1.5);
  await context.close();
});
