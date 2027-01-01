/** A title with no version that plays here: the app's line and the button for this device, and the Apps page. */
import { type BrowserContext, expect, type Page, type Route, test } from "@playwright/test";
import { FILM, firstRun, serveNetwork } from "./fixture";

const LINE = "This film isn't free to watch here. In the app you can add your own sources.";
const NO_APP = "This film isn't free to watch here. There is no app for this device yet. Momotus runs on Android, Android TV, Fire TV, Windows and LG.";

const DEVICES = [
  { name: "Android phone", ua: "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/140.0 Mobile Safari/537.36", line: LINE, button: "Get the app" },
  { name: "Android TV", ua: "Mozilla/5.0 (Linux; Android 12; BRAVIA 4K VH2) AppleWebKit/537.36 Chrome/140.0 Safari/537.36", line: LINE, button: "Get the app" },
  { name: "Fire TV", ua: "Mozilla/5.0 (Linux; Android 9; AFTMM Build/PS7633) AppleWebKit/537.36 Silk/120.0 like Chrome/120.0 Safari/537.36", line: LINE, button: "Get the app" },
  { name: "Windows", ua: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36", line: LINE, button: "Get the app" },
  { name: "LG", ua: "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 Chrome/87.0 Safari/537.36", line: LINE, button: "How to install" },
  { name: "iPhone", ua: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile Safari/604.1", line: NO_APP, button: null },
];

/** The fixture's film with one torrent version, which a page cannot play. */
async function serve(context: BrowserContext) {
  await serveNetwork(context, ["https://unused.invalid/x.mp4"]);
  await context.route(`**/stream/movie/${FILM.id}.json`, (route) =>
    route.fulfill({ headers: { "access-control-allow-origin": "*" }, contentType: "application/json", body: JSON.stringify({ streams: [{ infoHash: "0123456789abcdef0123456789abcdef01234567", name: "Fixture", title: "1080p" }] }) }),
  );
}

const open = async (page: Page) => {
  await firstRun(page);
  await page.getByRole("link", { name: FILM.name }).first().click();
};

for (const d of DEVICES) {
  test.describe(d.name, () => {
    test.use({ userAgent: d.ua });
    test("the line on the title page and above the versions", async ({ context, page }) => {
      await serve(context);
      await open(page);
      await expect(page.getByRole("status").filter({ hasText: d.line })).toBeVisible();
      await expect(page.getByRole("link", { name: /^(Play|Watch)/ })).toHaveCount(0);
      const go = page.getByRole("link", { name: d.button ?? "See the apps" });
      await expect(go).toBeVisible();
      await page.screenshot({ path: test.info().outputPath("title.png") });

      await page.getByRole("link", { name: /^Versions/ }).click();
      await expect(page.locator(".vstatus").filter({ hasText: d.line })).toBeVisible();
      await expect(page.locator(".vrow.dim")).toHaveCount(1);
      await page.screenshot({ path: test.info().outputPath("versions.png") });
      await page.getByRole("link", { name: d.button ?? "See the apps" }).click();
      await expect(page).toHaveURL(/\/apps$/);
      await expect(page.getByRole("heading", { name: "Apps", level: 1 })).toBeVisible();
      await expect(page.getByText("It has not been tried on a real TV.")).toBeVisible();
      await expect(page.getByRole("link", { name: "Releases on GitHub" })).toHaveAttribute("href", "https://github.com/momotusx/momotus/releases/latest");
      await page.screenshot({ path: test.info().outputPath("apps.png") });
    });
  });
}

const json = (route: Route, body: unknown, status = 200) => route.fulfill({ status, headers: { "access-control-allow-origin": "*" }, contentType: "application/json", body: JSON.stringify(body) });
const by = (name: string) => DEVICES.find((d) => d.name === name) as (typeof DEVICES)[number];
const offered = (page: Page) => page.getByText("isn't free to watch here");
const versions = async (page: Page) => page.getByRole("link", { name: /^Versions/ }).click();

test.describe("LG remote", () => {
  test.use({ userAgent: by("LG").ua });
  test("the Apps page opens at its top and Down reaches its end", async ({ context, page }) => {
    await serve(context);
    await firstRun(page);
    // The pointer out of the way: on a TV it focuses whatever scrolls under it (the Magic Remote).
    await page.mouse.move(0, 0);
    await page.goto("/apps");
    const h1 = page.getByRole("heading", { name: "Apps", level: 1 });
    await expect(page.getByRole("link", { name: "Releases on GitHub" })).toBeFocused();
    await expect(h1).toBeInViewport();
    for (let i = 0; i < 6; i++) await page.keyboard.press("ArrowDown");
    await expect(page.getByText("then search for the title again")).toBeInViewport({ ratio: 1 });
    await page.screenshot({ path: test.info().outputPath("apps-lg-end.png") });
    for (let i = 0; i < 6; i++) await page.keyboard.press("ArrowUp");
    await expect(h1).toBeInViewport();
    await page.screenshot({ path: test.info().outputPath("apps-lg.png") });
  });
});

for (const name of ["Android phone", "iPhone"]) {
  test.describe(`${name} at 390 px`, () => {
    test.use({ userAgent: by(name).ua, viewport: { width: 390, height: 844 } });
    test("the line on the versions page is whole", async ({ context, page }) => {
      await serve(context);
      await open(page);
      await versions(page);
      const line = page.locator(".vstatus").filter({ hasText: by(name).line });
      await expect(line).toBeVisible();
      expect(await line.evaluate((e) => e.scrollWidth - e.clientWidth)).toBeLessThanOrEqual(0);
      await page.screenshot({ path: test.info().outputPath("versions-390.png") });
    });
  });
}

test("a film that is not out yet offers no app", async ({ context, page }) => {
  await serve(context);
  const meta = { id: FILM.id, type: "movie", name: FILM.name, description: "A house.", releaseInfo: String(new Date().getFullYear()), released: "2999-01-01T00:00:00.000Z" };
  await context.route(`**/meta/movie/${FILM.id}.json`, (route) => json(route, { meta }));
  await open(page);
  await expect(page.locator(".vnote .vtext")).toBeVisible();
  await expect(offered(page)).toHaveCount(0);
  await versions(page);
  await expect(page.locator(".vrow")).toHaveCount(1);
  await expect(offered(page)).toHaveCount(0);
});

test("addons that answer with an error offer no app", async ({ context, page }) => {
  await serve(context);
  await context.route(`**/stream/movie/${FILM.id}.json`, (route) => json(route, {}, 500));
  await open(page);
  await expect(page.locator(".vnote")).toHaveText("Can't reach any source");
  await expect(offered(page)).toHaveCount(0);
  await versions(page);
  await expect(page.locator(".vstatus").filter({ hasText: "Can't reach any source" })).toBeVisible();
  await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
  await expect(offered(page)).toHaveCount(0);
});

const SHOW = { id: "tt0000001", name: "A Made Up Show" };

test("a series episode says title, on the title page and above its versions", async ({ context, page }) => {
  await serve(context);
  const videos = [{ id: `${SHOW.id}:1:1`, season: 1, episode: 1, title: "Pilot", released: "2000-01-01T00:00:00.000Z" }];
  await context.route("**/v3-cinemeta.strem.io/manifest.json", (route) =>
    json(route, { id: "fixture.cinemeta", version: "1.0.0", name: "Cinemeta", description: "fixture", types: ["movie", "series"], idPrefixes: ["tt"], resources: ["catalog", "meta", "stream"], catalogs: [{ type: "movie", id: "top", name: "Popular" }] }),
  );
  await context.route(`**/meta/series/${SHOW.id}.json`, (route) => json(route, { meta: { id: SHOW.id, type: "series", name: SHOW.name, videos } }));
  await context.route("**/stream/series/**", (route) => json(route, { streams: [{ infoHash: "0123456789abcdef0123456789abcdef01234567", name: "Fixture", title: "1080p" }] }));
  await firstRun(page);
  await expect(page.getByRole("link", { name: FILM.name }).first()).toBeVisible();
  await page.goto(`/title/series/${SHOW.id}`);
  const line = "This title isn't free to watch here. In the app you can add your own sources.";
  await expect(page.locator(".vnote")).toHaveText(line);
  await versions(page);
  await expect(page.locator(".vstatus").filter({ hasText: line })).toBeVisible();
});

test("a kids profile is offered no app", async ({ context, page }) => {
  await serve(context);
  await firstRun(page);
  await expect(page.getByRole("link", { name: FILM.name }).first()).toBeVisible();
  /** As e2e/kids.spec.ts: a PIN locks a fresh load, which shows the picker first. */
  const openAs = async (path: string) => {
    await page.goto(path);
    const picker = page.locator(".picker, .keypad");
    await expect(picker.or(page.locator(".screen")).first()).toBeVisible();
    if (!(await picker.first().isVisible())) return;
    await page.locator('[data-f="profile:default"]').click();
    await expect(page.locator(".keypad")).toBeVisible();
    await page.keyboard.type("2580");
    await expect(page.locator(".screen")).toBeVisible();
  };
  await page.goto("/profiles/edit/default");
  await page.locator('[data-f="pedit:pin:set"]').click();
  await page.keyboard.type("2580");
  await page.keyboard.type("2580");
  await expect(page.locator(".st.ok")).toHaveText("PIN saved");
  await openAs("/profiles/new");
  await page.locator('[data-f="pedit:name"]').fill("Kid");
  await page.locator('[data-f="pedit:kids"]').click();
  await page.locator('[data-f="pedit:save"]').click();
  await expect(page).toHaveURL(/\/profiles\/manage/);
  await openAs(`/title/movie/${FILM.id}`);
  await page.locator('[data-f="title:kids"]').click();
  await expect(page.locator('[data-f="title:kids"]')).toHaveText("Allowed for Kid");
  await openAs("/profiles");
  await page.getByText("Kid", { exact: true }).click();
  await expect(page).toHaveURL(/\/$/);
  await page.goto(`/title/movie/${FILM.id}`);
  await expect(page.locator(".vnote .vtext")).toBeVisible();
  await expect(offered(page)).toHaveCount(0);
  await expect(page.locator('a[href="/apps"]')).toHaveCount(0);
});
