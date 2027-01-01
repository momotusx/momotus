/** Watch in the page: the film's host gives no CORS permission, so the core cannot read it (`blocked`), and the
 * page's `<video>` plays its own link. */
import { readFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { join } from "node:path";
import { expect, type Page, test } from "@playwright/test";
import { FILM, FILM_HOST, firstRun, serveNetwork } from "./fixture";

const film = readFileSync(join(import.meta.dirname, "film.webm"));
let server: Server;
let host = "";
const asked: string[] = [];

test.beforeAll(async () => {
  // Ranges, and not one CORS header. Anything but the film is a dead link.
  server = createServer((req, res) => {
    asked.push(req.url ?? "");
    if (req.url !== "/film.webm") return void res.writeHead(404).end();
    const range = /^bytes=(\d+)-(\d*)$/.exec(req.headers.range ?? "");
    const from = Number(range?.[1] ?? 0);
    const to = range?.[2] ? Math.min(Number(range[2]), film.length - 1) : film.length - 1;
    res.writeHead(range ? 206 : 200, {
      "content-type": "video/webm",
      "accept-ranges": "bytes",
      "content-length": to - from + 1,
      ...(range && { "content-range": `bytes ${from}-${to}/${film.length}` }),
    });
    res.end(film.subarray(from, to + 1));
  });
  await new Promise<void>((ok) => server.listen(0, "127.0.0.1", ok));
  host = `http://${FILM_HOST}:${(server.address() as { port: number }).port}`;
});
test.afterAll(() => {
  server.closeAllConnections();
  server.close();
});

/** From Home: the title, Play, and the film running with no media error. */
async function watch(page: Page) {
  await page.getByRole("link", { name: FILM.name }).first().click();
  // Noted as it happens: the film is 6 s long, and the player may be gone by the time a slow runner looks.
  await page.evaluate(() => {
    document.addEventListener(
      "timeupdate",
      (e) => {
        const v = e.target as HTMLVideoElement;
        if (v.currentTime > 1) (window as { played?: unknown }).played ??= [v.currentSrc, v.error, v.getAttribute("crossorigin")];
      },
      true,
    );
  });
  await page.getByRole("link", { name: /^(Play|Watch)/ }).or(page.getByRole("button", { name: /^(Play|Watch)/ })).first().click();
  await expect.poll(() => page.evaluate(() => (window as { played?: unknown }).played), { timeout: 30_000 }).toEqual([`${host}/film.webm`, null, null]);
}

test("Watch plays a film whose host gives no permission", async ({ context, page }) => {
  await serveNetwork(context, [`${host}/film.webm`]);
  await firstRun(page);
  await watch(page);
});

test("a dead link moves on to the same version's next source", async ({ context, page }) => {
  asked.length = 0;
  await serveNetwork(context, [`${host}/gone.webm`, `${host}/film.webm`]);
  await firstRun(page);
  await watch(page);
  expect(asked).toContain("/gone.webm");
});
