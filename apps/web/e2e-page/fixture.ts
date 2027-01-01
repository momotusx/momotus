/** The network of the page walk: a made-up Cinemeta and empty default addons, answered here. No test needs the
 * internet. */
import type { BrowserContext, Route } from "@playwright/test";

export const FILM = { id: "tt0063350", name: "Night of the Living Dead" };

const meta = { id: FILM.id, type: "movie", name: FILM.name, releaseInfo: "1968", description: "A house, a night, the dead outside.", genres: ["Horror"] };
const PIXEL = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGOwAgAAPAA7Rl0XFwAAAABJRU5ErkJggg==", "base64");

const json = (route: Route, body: unknown, status = 200) => route.fulfill({ status, headers: { "access-control-allow-origin": "*" }, contentType: "application/json", body: JSON.stringify(body) });

function answer(route: Route) {
  const url = new URL(route.request().url());
  if (route.request().resourceType() === "image") return route.fulfill({ contentType: "image/png", body: PIXEL });
  const cinemeta = url.hostname === "v3-cinemeta.strem.io";
  if (url.pathname.endsWith("/manifest.json")) {
    const catalogs = cinemeta ? [{ type: "movie", id: "top", name: "Popular" }] : [];
    const resources = cinemeta ? ["catalog", "meta"] : [];
    return json(route, { id: `fixture.${url.hostname}`, version: "1.0.0", name: cinemeta ? "Cinemeta" : url.hostname, description: "fixture", types: ["movie"], idPrefixes: ["tt"], resources, catalogs });
  }
  if (cinemeta && url.pathname.startsWith("/catalog/movie/top")) return json(route, { metas: url.pathname.includes("skip=") ? [] : [meta] });
  if (cinemeta && url.pathname === `/meta/movie/${FILM.id}.json`) return json(route, { meta });
  return json(route, { error: "not in the fixture" }, 404);
}

/** Every request off this machine is answered by the fixture. */
export const serveNetwork = (context: BrowserContext) => context.route((u) => u.hostname !== "127.0.0.1" && u.protocol !== "blob:" && u.protocol !== "data:", answer);
