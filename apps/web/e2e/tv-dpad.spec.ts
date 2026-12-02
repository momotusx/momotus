/** TV, the remote's six keys (plans/tv-dpad.md 1): each rule a walk pins with the keys alone, at 1920 by 1080. */

import { type Browser, expect, type Page, test } from "./fixture";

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
