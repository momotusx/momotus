/** Rows of the page build start with the addon's plain poster; a switch in Settings brings the cover with its scores. */
import { expect, type Page, test } from "@playwright/test";
import { FILM, firstRun, serveNetwork } from "./fixture";

const poster = (page: Page) => page.getByRole("link", { name: FILM.name }).first().locator("img").first();

test.setTimeout(30_000);
test("posters are plain until Settings asks for the scores", async ({ context, page }) => {
  const rated: string[] = [];
  context.on("request", (r) => r.url().includes("ratingposterdb.com") && rated.push(r.url()));
  await serveNetwork(context);
  await firstRun(page);
  await expect(poster(page)).toHaveAttribute("src", new RegExp(`images\\.metahub\\.space/poster/.*${FILM.id}`));
  expect(rated).toEqual([]);

  await page.goto("/settings/playback");
  const scores = page.getByRole("radiogroup", { name: "Scores on posters" });
  await scores.getByRole("radio", { name: "On" }).click();
  await page.goto("/");
  await expect(poster(page)).toHaveAttribute("src", new RegExp(`ratingposterdb\\.com/.*${FILM.id}`));
});
