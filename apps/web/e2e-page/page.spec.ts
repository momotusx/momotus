/** The built page (`bun run build:page`) with no bridge: the core runs in a Worker of the page. First run, Home, a
 * title, a reload that keeps the library, and a second tab. */
import { expect, type Page, test } from "@playwright/test";
import { FILM, serveNetwork } from "./fixture";

const link = (page: Page, name: string) => page.getByRole("link", { name }).first();

test("Home, a title, a reload and a second tab", async ({ context, page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await serveNetwork(context);

  const t0 = Date.now();
  await page.goto("/");
  await page.getByRole("button", { name: "Get started" }).or(link(page, "Get started")).click();
  await page.getByRole("textbox").first().fill("Ada");
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("button", { name: "Start watching" }).click();
  await expect(link(page, FILM.name)).toBeVisible();
  console.log(`first visit to Home, through first run: ${Date.now() - t0} ms`);

  await link(page, FILM.name).click();
  await expect(page).toHaveURL(new RegExp(`/title/movie/${FILM.id}`));
  await expect(page.getByText("A house, a night")).toBeVisible();
  await page.getByRole("button", { name: "Add to Library" }).click();
  await expect(page.getByRole("button", { name: /In Library|Remove from Library/ })).toBeVisible();

  const t1 = Date.now();
  await page.goto("/");
  await expect(link(page, FILM.name)).toBeVisible();
  console.log(`reload to Home: ${Date.now() - t1} ms`);
  await link(page, "Library").click();
  await expect(link(page, FILM.name)).toBeVisible();

  const second = await context.newPage();
  await second.goto("/");
  await expect(second.getByText("Momotus is open in another tab.")).toBeVisible();
  await expect(link(page, FILM.name)).toBeVisible();

  // The first tab gone, the second opens by itself.
  await page.close();
  await expect(link(second, FILM.name)).toBeVisible();
  expect(errors).toEqual([]);
});

test("without storage the app still opens, in memory", async ({ context, page }) => {
  await serveNetwork(context);
  // As a private window that refuses OPFS: the Worker's getDirectory fails.
  await context.route("**/assets/worker-*.js", async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, body: `navigator.storage.getDirectory = () => Promise.reject(new DOMException("refused", "SecurityError"));\n${await res.text()}` });
  });
  const said: string[] = [];
  page.on("console", (m) => said.push(m.text()));
  await page.goto("/");
  await expect(page.getByRole("button", { name: "Get started" }).or(link(page, "Get started"))).toBeVisible();
  await expect.poll(() => said.some((m) => m.startsWith("storage refused"))).toBe(true);
  await expect(page.getByRole("status").filter({ hasText: "This window keeps nothing. Your library is gone when you close it." })).toBeVisible();
  await page.screenshot({ path: test.info().outputPath("memory-only.png") });
});
