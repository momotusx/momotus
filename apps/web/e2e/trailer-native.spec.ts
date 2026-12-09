import { expect, test } from "./fixture";
import { BBB_ID } from "./source";
import { fakeYouTube } from "./yt-fake";

/** The full-screen trailer looks like a native player (plans/native-trailer-player.md): the picture is hidden until it
 * plays, fills the window's width at 16:9, and the controls go after a few idle seconds of playing and come back on input. */
test.use({ viewport: { width: 1440, height: 900 } });

const opacity = (page: import("./fixture").Page, sel: string) => page.locator(sel).evaluate((el) => Number(getComputedStyle(el).opacity));

test("full-screen trailer: picture fades in once it plays, controls hide when idle and return on input", async ({ page }) => {
  await fakeYouTube(page);
  await page.addInitScript(() => ((window as unknown as { ytHold: boolean }).ytHold = true));
  await page.goto(`/title/movie/${BBB_ID}`);
  await page.locator('[data-f="title:trailer"]').click();
  await expect(page.locator(".trailer")).toBeVisible();
  // Waiting: no picture yet, controls shown.
  expect(await opacity(page, ".trailer-player")).toBe(0);
  expect(await opacity(page, ".trailer-bot")).toBe(1);
  // The frame is the window's width at 16:9, not a boxed card.
  const frame = (await page.locator(".trailer-frame").boundingBox())!;
  expect(Math.round(frame.width)).toBe(1440);
  expect(Math.round(frame.width / frame.height)).toBe(Math.round(16 / 9));
  await page.waitForFunction(() => typeof (window as unknown as { ytRelease?: () => void }).ytRelease === "function");
  await page.evaluate(() => (window as unknown as { ytRelease: () => void }).ytRelease());
  await expect.poll(() => opacity(page, ".trailer-player")).toBe(1);
  // Playing and untouched: the controls go.
  await expect(page.locator(".trailer.idle")).toHaveCount(1, { timeout: 8_000 });
  await expect.poll(() => opacity(page, ".trailer-bot")).toBe(0);
  // Input brings them back.
  await page.mouse.move(300, 300);
  await expect(page.locator(".trailer.idle")).toHaveCount(0);
  await expect.poll(() => opacity(page, ".trailer-top")).toBe(1);
  // Paused: they stay.
  await page.locator('[data-f="trailer:toggle"]').click();
  await page.waitForTimeout(3600);
  await expect(page.locator(".trailer.idle")).toHaveCount(0);
});
