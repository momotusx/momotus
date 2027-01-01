/** "Free to watch": the page's first run adds the site's own addon at the top, with the default stream addons off,
 * and Watch plays a film from it. The film's own link is swapped for a local one: no test needs the internet. */
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, serveNetwork } from "./fixture";

const film = readFileSync(join(import.meta.dirname, "film.webm"));
let server: Server;
let url = "";

test.beforeAll(async () => {
  server = createServer((_, res) => void res.writeHead(200, { "content-type": "video/webm", "content-length": film.length }).end(film));
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  url = `http://${FILM_HOST}:${(server.address() as { port: number }).port}/film.webm`;
});
test.afterAll(() => {
  server.closeAllConnections();
  server.close();
});

test("Home opens with the free films, and Watch plays one", async ({ context, page }) => {
  const torrent: string[] = [];
  context.on("request", (r) => /torrentio.*\/stream\//.test(r.url()) && torrent.push(r.url()));
  await serveNetwork(context);
  await context.route(`**/free/stream/movie/${FILM.id}.json`, (route) => route.fulfill({ contentType: "application/json", body: JSON.stringify({ streams: [{ url, name: "Free to watch" }] }) }));
  await firstRun(page);

  const row = page.locator("section[data-row]").first();
  await expect(row).toHaveAttribute("aria-label", "Films free to watch");
  await row.getByRole("link", { name: FILM.name }).first().click();
  await expect(page).toHaveURL(new RegExp(`/title/movie/${FILM.id}`));
  await page.evaluate(() => {
    document.addEventListener("timeupdate", (e) => void ((e.target as HTMLVideoElement).currentTime > 1 && ((window as { played?: string }).played ??= (e.target as HTMLVideoElement).currentSrc)), true);
  });
  await page.getByRole("link", { name: /^(Play|Watch)/ }).or(page.getByRole("button", { name: /^(Play|Watch)/ })).first().click();
  await expect.poll(() => page.evaluate(() => (window as { played?: string }).played), { timeout: 30_000 }).toBe(url);
  expect(torrent).toEqual([]);
});

test("the films come too when first run ends at the review of the addons", async ({ context, page }) => {
  await serveNetwork(context);
  await page.goto("/");
  await page.getByRole("button", { name: "Get started" }).or(page.getByRole("link", { name: "Get started" })).first().click();
  await page.getByRole("textbox").first().fill("Ada");
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByText("Films free to watch are on.")).toBeVisible();
  await page.getByRole("link", { name: "Review" }).click();
  await page.getByRole("button", { name: "Continue" }).click();
  await expect(page.getByRole("button", { name: "Start watching" })).toBeVisible();
  await page.goto("/");
  await expect(page.locator("section[data-row]").first()).toHaveAttribute("aria-label", "Films free to watch");
});
