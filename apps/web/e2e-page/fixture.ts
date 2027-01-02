/** The network of the page walk: a made-up Cinemeta and empty default addons, answered here. No test needs the
 * internet. */
import type { BrowserContext, Page, Route } from "@playwright/test";

export const FILM = { id: "tt0063350", name: "Night of the Living Dead" };

/** The film's poster as its addon gives it, no scores drawn in. */
export const PLAIN_POSTER = "https://images.example.net/night.jpg";

const meta = { id: FILM.id, type: "movie", name: FILM.name, poster: PLAIN_POSTER, releaseInfo: "1968", description: "A house, a night, the dead outside.", genres: ["Horror"] };
const PIXEL = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGOwAgAAPAA7Rl0XFwAAAABJRU5ErkJggg==", "base64");

const json = (route: Route, body: unknown, status = 200) => route.fulfill({ status, headers: { "access-control-allow-origin": "*" }, contentType: "application/json", body: JSON.stringify(body) });

/** A made-up public name the browsers resolve to this machine (playwright.page.config.ts): a private address is
 * refused by the core's rules on purpose. */
export const FILM_HOST = "films.example.net";

/** The first run, up to Home. */
export async function firstRun(page: Page) {
  await page.goto("/");
  await page.getByRole("button", { name: "Get started" }).or(page.getByRole("link", { name: "Get started" })).first().click();
  await page.getByRole("textbox").first().fill("Ada");
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByRole("button", { name: "Start watching" }).click();
}

/** A link, or a link with the release name its addon gives it. */
export type Offered = string | { url: string; title: string };

function answer(route: Route, streams: Offered[]) {
  const url = new URL(route.request().url());
  if (route.request().resourceType() === "image") return route.fulfill({ contentType: "image/png", body: PIXEL });
  const cinemeta = url.hostname === "v3-cinemeta.strem.io";
  if (url.pathname.endsWith("/manifest.json")) {
    const catalogs = cinemeta ? [{ type: "movie", id: "top", name: "Popular" }] : [];
    const resources = cinemeta ? ["catalog", "meta", ...(streams.length ? ["stream"] : [])] : [];
    return json(route, { id: `fixture.${url.hostname}`, version: "1.0.0", name: cinemeta ? "Cinemeta" : url.hostname, description: "fixture", types: ["movie"], idPrefixes: ["tt"], resources, catalogs });
  }
  if (cinemeta && url.pathname.startsWith("/catalog/movie/top")) return json(route, { metas: url.pathname.includes("skip=") ? [] : [meta] });
  if (cinemeta && url.pathname === `/meta/movie/${FILM.id}.json`) return json(route, { meta });
  if (cinemeta && url.pathname === `/stream/movie/${FILM.id}.json`) return json(route, { streams: streams.map((s) => ({ name: "Fixture", ...(typeof s === "string" ? { url: s, title: "1080p" } : s) })) });
  return json(route, { error: "not in the fixture" }, 404);
}

/** Every request off this machine is answered by the fixture, but the film host's, which a local server answers.
 * `streams` are the links the fixture addon offers for the film. */
export async function serveNetwork(context: BrowserContext, streams: Offered[] = []) {
  await context.route(
    (u) => u.hostname !== "127.0.0.1" && u.hostname !== FILM_HOST && u.protocol !== "blob:" && u.protocol !== "data:",
    (route) => answer(route, streams),
  );
  // The site's own free films have this film too: only the links a test names are offered.
  await context.route("**/free/stream/**", (route) => json(route, { streams: [] }));
}
