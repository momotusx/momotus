import { expect, type Page, test } from "./fixture";
import { Client, GOT, PORTS, reseedBbb, startIfPaused, watch } from "./core";
import { patchedContext } from "./patch";
import { BBB_ID, SAMPLE_EPISODE } from "./source";
import { fakeYouTube, ytLog } from "./yt-fake";

test.use({ viewport: { width: 1920, height: 1080 } });

const focused = (page: Page) => page.evaluate(() => (document.activeElement as HTMLElement | null)?.dataset.f ?? null);
const cw = (id: string) => `tile:home:continue-watching:${id}`;

test("remote flow: Home, Title, seasons, Versions and Back restore focus", async ({ page }) => {
  await page.goto("/?form=tv");

  // The hero's Play takes the first focus (tvOS, Android TV); Down reaches Continue Watching.
  await expect(page.locator(`[data-f="${cw(BBB_ID)}"]`)).toBeVisible();
  // The hero's buttons name the title they act on.
  await expect(page.locator('[data-f="hero:details"]')).toHaveAttribute("aria-label", /^Details for \S/);
  await expect.poll(() => focused(page)).toBe("hero:play");
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => focused(page)).toBe(cw(BBB_ID));
  await expect(page.locator(".row").nth(1).locator(".tile").first()).toBeVisible();

  // Down into the next row, Up back (the row remembers its tile), Right, Enter.
  await page.keyboard.press("ArrowDown");
  // Row ids are opaque; the installation tag after the addon id varies.
  await expect.poll(() => focused(page)).toMatch(/^tile:home:com\.linvo\.cinemeta[@:]/);
  await page.keyboard.press("ArrowUp");
  await expect.poll(() => focused(page)).toBe(cw(BBB_ID));
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => focused(page)).toBe(cw(GOT.id));
  // OK plays a Continue Watching tile; held, it opens the title page.
  await page.keyboard.down("Enter");
  await page.waitForTimeout(700);
  await page.keyboard.up("Enter");

  // Real Game of Thrones data from Cinemeta, resuming where the seed left off.
  await expect(page).toHaveURL(/\/title\/series\/tt0944947/);
  // The logo is the picture; the page's heading still says the name.
  await expect(page.locator("img.title-logo")).toBeVisible();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("Game of Thrones");
  // The ratings end the meta line, each number after its service's mark, IMDb first.
  await expect(page.locator(".info .meta .scores .score").first()).toHaveAttribute("aria-label", /^IMDb \d/);
  await expect(page.locator('[data-f="title:play"]')).toContainText("Resume S2:E3");
  await expect(page.locator('[data-f="season:2"]')).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".ep-t").first()).toHaveText("The North Remembers");

  // Season switching keeps focus on the tab.
  await page.locator('[data-f="season:3"]').focus();
  await page.keyboard.press("Enter");
  await expect(page.locator('[data-f="season:3"]')).toHaveAttribute("aria-selected", "true");
  await expect(page.locator(".ep-t").first()).toHaveText("Valar Dohaeris");
  await expect.poll(() => focused(page)).toBe("season:3");
  await page.locator('[data-f="season:2"]').focus();
  await page.keyboard.press("Enter");
  await expect(page.locator(".ep-t").first()).toHaveText("The North Remembers");

  // Versions: the live view from the installed stream addons.
  await page.locator('[data-f="title:versions"]').focus();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/versions\/tt0944947:2:3/);
  await expect(page.locator(".vhead h1")).toContainText("S2:E3 What Is Dead May Never Die");
  // No breadcrumb (plans/versions-web-spec.md 3.1): the header names the video.
  await expect(page.locator(".crumbs")).toHaveCount(0);
  await expect(page.locator(".pick h2")).toBeVisible();
  await expect(page.locator(".vrow").first()).toBeVisible();
  await expect.poll(() => focused(page)).toBe("versions:play");

  // Back twice lands on Home with focus on the tile that opened the title.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/title\/series\/tt0944947/);
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/\?form=tv$|\/$/);
  await expect.poll(() => focused(page)).toBe(cw(GOT.id));
});

test("Continue Watching plays at once: OK on TV and a click on the still; the name opens the title", async ({ page }) => {
  await page.goto("/?form=tv");
  await expect.poll(() => focused(page), { timeout: 30_000 }).toBe("hero:play");
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => focused(page)).toBe(cw(BBB_ID));
  await expect(page.locator(`[data-f="${cw(BBB_ID)}"]`)).toHaveAttribute("aria-label", /^Resume Big Buck Bunny, /);
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(`/play/movie/${BBB_ID}/${BBB_ID}`));
  await page.goBack();

  await page.goto("/?form=desktop");
  const slot = page.locator(".tile-slot", { has: page.locator(`[data-f="${cw(GOT.id)}"]`) });
  await expect(slot.locator(".tile-name")).toHaveAttribute("aria-label", "Details for Game of Thrones", { timeout: 30_000 });
  await slot.locator(".tile-name").click();
  await expect(page).toHaveURL(/\/title\/series\/tt0944947/);
  await page.goBack();
  await slot.locator(".pic").click();
  await expect(page).toHaveURL(/\/play\/series\/tt0944947\/tt0944947:2:3/);
  // Out at once: the seeded places stay for the tests after this one.
  await page.goBack();
});

test("plays a direct source through the core's stream server", async ({ page }) => {
  await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=tv`);
  await expect(page.locator(".ptitle h1")).toHaveText("Big Buck Bunny");
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await expect.poll(() => focused(page)).toBe("player:toggle");
  await startIfPaused(page);
  // Resumes from saved progress (the seed stopped at 2:30) and keeps playing.
  const time = () => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0);
  await expect.poll(time, { timeout: 30_000 }).toBeGreaterThanOrEqual(150);
  await expect.poll(time, { timeout: 30_000 }).toBeGreaterThan(153);
  const src = await page.evaluate(() => document.querySelector("video")?.src ?? "");
  expect(src).toMatch(/^http:\/\/127\.0\.0\.1:\d+\//);
  // The bar in one order everywhere (plans/player-bar.md 5): Audio, Speed and Versions left of the transport,
  // Subtitles right of it.
  const keys = (sel: string) => page.locator(sel).evaluateAll((els) => els.map((e) => (e as HTMLElement).dataset.f));
  expect(await keys(".osd .bl [data-f]")).toEqual(["player:audio", "player:speed", "player:versionsact"]);
  expect((await keys(".osd .br [data-f]"))[0]).toBe("player:subs");

  // Subtitles from OpenSubtitles load into the video as a text track, all by
  // remote: the first press only wakes the hidden controls (Left and Right
  // skip 10 s then, journey-api.spec).
  await page.waitForTimeout(4500);
  await expect(page.locator(".player-scr")).toHaveClass(/idle/);
  await page.keyboard.press("ArrowUp");
  await expect(page.locator(".player-scr")).not.toHaveClass(/idle/);
  await expect.poll(() => focused(page)).toBe("player:toggle");
  for (let i = 0; i < 4 && (await focused(page)) !== "player:subs"; i++) await page.keyboard.press("ArrowRight");
  await expect.poll(() => focused(page)).toBe("player:subs");
  // OK opens the menu over Subtitles on the playing file (English started on its own); Down walks the rows to the foot,
  // and Right along it to All subtitle options, which opens the picker.
  await page.keyboard.press("Enter");
  await expect.poll(() => focused(page), { timeout: 30_000 }).toMatch(/^menu:(file:|off)/);
  for (let i = 0; i < 30 && !(await focused(page))?.startsWith("sub:") && (await focused(page)) !== "strip:style"; i++) await page.keyboard.press("ArrowDown");
  for (let i = 0; i < 10 && (await focused(page)) !== "strip:all"; i++) await page.keyboard.press("ArrowRight");
  await expect.poll(() => focused(page)).toBe("strip:all");
  await page.keyboard.press("Enter");
  // With no subtitle languages the device's stands in (English here, and the file's audio names no
  // language), so English started on its own and the picker opens on it. Languages go by their tag, so a
  // late addon never renames them; Enter on one turns on its best option at once.
  await expect.poll(() => focused(page), { timeout: 30_000 }).toBe("sublang:en");
  // The right column shows the focused language's options, its tracks by their file's address.
  await expect(page.locator(".subp-opts .opt").first()).toHaveAttribute("data-f", /^sub:http/);
  await page.keyboard.press("Enter");
  // Big Buck Bunny has almost no dialogue, so any cue proves the track loaded.
  await expect
    .poll(() => page.evaluate(() => document.querySelector<HTMLTrackElement>('video track[data-line="1"]')?.track?.cues?.length ?? 0), { timeout: 30_000 })
    .toBeGreaterThan(0);
  expect(await page.evaluate(() => document.querySelector<HTMLTrackElement>('video track[data-line="1"]')?.track?.mode)).toBe("hidden");
  // The picker gives way to the menu again; Back closes the open language, then the menu onto Subtitles.
  await expect.poll(() => focused(page)).toMatch(/^(menu:file:http|strip:all)/);
  if (await page.locator('.smenu [aria-expanded="true"]').count()) {
    await page.keyboard.press("Escape");
    await expect.poll(() => focused(page)).toMatch(/^menu:lang:/);
  }
  await page.keyboard.press("Escape");
  await expect.poll(() => focused(page)).toBe("player:subs");
  await expect(page.locator('[data-f="player:subs"] small')).not.toContainText("Off");

  // Back goes to the title, never an exit dialog.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(new RegExp(`/title/movie/${BBB_ID}`));
});

test("Skip credits from skip data in TheIntroDB's shape, by remote, only on a press", async ({ page }) => {
  await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=tv`);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await startIfPaused(page);
  const time = () => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0);
  const seekTo = (s: number) =>
    page.evaluate((at) => {
      const v = document.querySelector("video");
      if (v) v.currentTime = at;
    }, s);
  await expect.poll(time, { timeout: 30_000 }).toBeGreaterThanOrEqual(150);
  try {
    await skipCredits(page, time, seekTo);
  } finally {
    // Back to the seeded position for the tests that follow, pass or fail.
    await page.evaluate(() => {
      const v = document.querySelector("video");
      if (v) {
        v.currentTime = 150;
        v.pause();
      }
    });
    await expect.poll(time).toBeLessThan(151);
    await page.waitForTimeout(500);
  }
});

async function skipCredits(page: Page, time: () => Promise<number>, seekTo: (s: number) => Promise<void>) {
  const skip = page.locator('[data-f="player:skip"]');
  await expect(skip).toHaveCount(0);

  // The skip fixture (synthetic, in TheIntroDB's shape) marks the credits
  // from 8:00 to 9:50; the core looks them up once the player reports the
  // file's length.
  await seekTo(493);
  await expect(skip).toHaveText("Skip credits", { timeout: 30_000 });
  await expect.poll(() => focused(page)).toBe("player:skip");
  // A white pill with no edge: on TV the ring is white (the TV form has no key color).
  const look = () =>
    skip.evaluate((el) => {
      const s = getComputedStyle(el);
      return { fill: s.backgroundColor, edge: s.boxShadow.includes("inset"), ring: s.outlineStyle === "none" || s.outlineColor === "rgba(0, 0, 0, 0)" ? null : s.outlineColor };
    });
  await expect.poll(look).toEqual({ fill: "rgba(255, 255, 255, 0.92)", edge: false, ring: "rgb(255, 255, 255)" });
  // The button says what it skips; no provider is named where a viewer reads it.
  await expect(page.locator(".skip-wrap")).toHaveText("Skip credits");
  await expect(page.locator(".player-scr")).not.toContainText("TheIntroDB");

  // It never jumps by itself: the credits keep playing until the press, and
  // the button stays on screen with the controls hidden.
  await expect(page.locator(".player-scr")).toHaveClass(/idle/, { timeout: 10_000 });
  await expect(skip).toBeVisible();
  // Skip stays on screen with the controls hidden, and keeps the focus there.
  expect(await focused(page)).toBe("player:skip");
  const t = await time();
  expect(t).toBeGreaterThan(494);
  expect(t).toBeLessThan(510);
  // Hidden controls: bottom right, inside the band of the control row (its
  // height follows the action labels, so the band, not one centre line).
  const box = (sel: string) =>
    page.evaluate((s) => {
      const r = document.querySelector(s)?.getBoundingClientRect();
      return r ? { top: r.top, bottom: r.bottom, mid: (r.top + r.bottom) / 2 } : { top: 0, bottom: 0, mid: 0 };
    }, sel);
  const inRow = async () => {
    const [b, row] = [await box('[data-f="player:skip"]'), await box(".osd .transport")];
    return b.mid >= row.top && b.mid <= row.bottom && b.bottom > 1080 * 0.88;
  };
  await expect.poll(inRow).toBe(true);

  // One press acts at once, without first waking the controls.
  await page.keyboard.press("Enter");
  await expect.poll(time).toBeGreaterThanOrEqual(589.9);
  await expect(skip).toHaveCount(0);
  await expect.poll(() => focused(page)).toBe("player:toggle");

  // With the controls up (the press woke them) it sits above the progress bar.
  await seekTo(493);
  await expect(skip).toBeVisible();
  await expect(page.locator(".player-scr")).not.toHaveClass(/idle/);
  await expect.poll(async () => (await box(".scrub")).top - (await box('[data-f="player:skip"]')).bottom).toBeGreaterThan(16);
  // Without the focus, no ring and still no edge.
  await skip.evaluate((el) => (el as HTMLElement).blur());
  await expect.poll(look).toEqual({ fill: "rgba(255, 255, 255, 0.92)", edge: false, ring: null });
}

test("movie page: trailer overlay and Mark watched by remote", async ({ page }) => {
  await page.goto(`/title/movie/${BBB_ID}?form=tv`);
  await expect.poll(() => focused(page)).toBe("title:play");

  // The trailer comes from the meta's trailer list and plays over the page, in YouTube's own player (a stand-in).
  await fakeYouTube(page);
  await page.locator('[data-f="title:trailer"]').focus();
  await page.keyboard.press("Enter");
  await expect.poll(() => ytLog(page)).toContain("new yUQM7H4Swgw https://www.youtube-nocookie.com");
  await expect.poll(() => focused(page)).toBe("trailer:scrub");
  // The page behind is out of reach while the trailer is open.
  await expect(page.locator(".title-main")).toHaveAttribute("inert", /.*/);
  // Up reaches Close at the top, Down the round Play under it, and Right the position bar.
  await page.keyboard.press("ArrowUp");
  await expect.poll(() => focused(page)).toBe("trailer:close");
  await page.keyboard.press("ArrowDown");
  await expect.poll(() => focused(page)).toBe("trailer:toggle");
  await page.keyboard.press("ArrowRight");
  await expect.poll(() => focused(page)).toBe("trailer:scrub");
  // Back closes it and focus returns to the button.
  await page.keyboard.press("Escape");
  await expect(page.locator(".trailer")).toHaveCount(0);
  await expect(page).toHaveURL(new RegExp(`/title/movie/${BBB_ID}`));
  await expect.poll(() => focused(page)).toBe("title:trailer");

  // Mark watched toggles the movie's own flag in the core, both ways, and
  // Play says what it will do: the core's play target label, shown as is.
  const watched = page.locator('[data-f="title:watched"]');
  const play = page.locator('[data-f="title:play"]');
  await expect(watched).toHaveAttribute("aria-pressed", "false");
  await expect(play).toContainText("Resume");
  await expect(play).toContainText("min left");
  const circle = () => watched.locator("svg").evaluate((el) => getComputedStyle(el).backgroundColor);
  const unmarked = await circle();
  await watched.focus();
  await page.keyboard.press("Enter");
  await expect(watched).toHaveAttribute("aria-pressed", "true");
  await expect(watched).toHaveText("Watched");
  // Marked: its circle fills (the owner, 2026-10-23: a small action, not a big pill).
  await expect.poll(circle).not.toBe(unmarked);
  // Watched: start over, with no resume point beside it.
  await expect(play).toHaveText("Play again");
  await page.keyboard.press("Enter");
  await expect(watched).toHaveAttribute("aria-pressed", "false");
  await expect(watched).toHaveText("Watched");
  await expect(play).toContainText("Resume");
});

test("a profile past first run: /welcome opens Home; Review and the setup check keep their pages", async ({ page }) => {
  await page.goto("/welcome?form=tv");
  await expect(page).toHaveURL(/\/(\?form=tv)?$/);
  await expect(page.locator(".first")).toHaveCount(0);
  await page.goto("/welcome?step=2&review=1&form=tv");
  await expect(page.locator("h1")).toHaveText("Recommended addons");
  // No typing first on a remote: focus lands on Continue, and there is no link field.
  await expect.poll(() => focused(page)).toBe("welcome:next");
  await expect(page.locator('[data-f="welcome:url"]')).toHaveCount(0);
  // Review lists only what the profile does not have, each with its switch.
  await expect(page.locator(".drow.fixed")).toHaveCount(0);
  await expect(page.locator('[data-f="welcome:default:trakt"]')).toHaveAttribute("aria-checked", "true");
  await page.goto("/welcome?step=3&form=tv");
  await expect(page.locator(".check li").first()).toBeVisible();
  await expect(page.locator(".check")).not.toContainText("Core");
});

test("no dead ends: an inert Play with the reason under it, a card with Back when nothing plays in the player", async ({ page }) => {
  // Tom & Cherry: no source has it (the core's noResults, whose only action is Back). Play keeps its
  // place but is inert, the note under the actions says why, and TV's first focus is the next action
  // (plans/play-every-version.md, the title page's row).
  await page.goto("/title/movie/tt43718175?form=tv");
  const none = "No source has this yet";
  await expect(page.locator(".vnote")).toHaveText(none, { timeout: 60_000 });
  // An owner's page offers Add to Library (the core's librarySettable; a kids profile's hides it).
  await expect(page.locator('[data-f="title:library"]')).toBeVisible();
  const play = page.locator(".play-row .btn.primary");
  await expect(play).toHaveAttribute("aria-disabled", "true");
  await expect(play).not.toHaveAttribute("href", /.*/);
  await expect(page.locator('[data-f="title:play"], [data-f="title:startover"], [data-f="title:addsource"]')).toHaveCount(0);
  await expect.poll(() => focused(page)).toBe("title:versions");
  // Not focusable: no key for the remote, no place in the Tab order.
  expect(await play.evaluate((el) => ({ f: (el as HTMLElement).dataset.f ?? null, tab: (el as HTMLElement).tabIndex }))).toEqual({ f: null, tab: -1 });
  await play.click({ force: true });
  await expect(page).toHaveURL(/\/title\/movie\/tt43718175/);

  // Straight into the player: a centered card with the line and Back, its one action.
  await page.goto("/play/movie/tt43718175/tt43718175?form=tv");
  await expect(page.locator(".endcard .st")).toHaveText(none, { timeout: 60_000 });
  await expect(page.locator(".endcard .acts .btn")).toHaveText(["Back"]);
  await expect.poll(() => focused(page)).toBe("player:back");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/\/title\/movie\/tt43718175/);
});

test("a movie ends on a card: Back, or Play again", async ({ page }) => {
  await page.goto(`/play/movie/${BBB_ID}/${BBB_ID}?form=tv`);
  await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
  await startIfPaused(page);
  const time = () => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0);
  await expect.poll(time, { timeout: 30_000 }).toBeGreaterThan(150);
  try {
    await page.evaluate(() => {
      const v = document.querySelector("video");
      if (v) v.currentTime = v.duration - 2;
    });
    const card = page.locator(".endcard");
    await expect(card).toBeVisible({ timeout: 15_000 });
    await expect(card.locator("h2")).toHaveText("Big Buck Bunny");
    await expect.poll(() => focused(page)).toBe("end:back");
    await expect(page.locator('[data-f="end:back"]')).toHaveText("Back");
    await expect(page.locator(".osd")).toHaveCount(0);
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => focused(page)).toBe("end:again");
    await page.keyboard.press("Enter");
    await expect(card).toHaveCount(0);
    await expect.poll(time).toBeLessThan(5);
  } finally {
    await page.evaluate(() => document.querySelector("video")?.pause());
    await reseedBbb(page);
  }
});

test("an episode row plays that episode, not the resume target", async ({ page }) => {
  await page.goto(`/title/series/${GOT.id}?form=tv`);
  // The resume target is S2:E3 (seeded); pick S1:E5 instead, by remote.
  await expect.poll(() => focused(page)).toBe("title:play");
  await page.locator('[data-f="season:1"]').focus();
  await page.keyboard.press("Enter");
  const row = page.locator(`[data-f="ep:${SAMPLE_EPISODE}"]`);
  await expect(row).toBeVisible({ timeout: 30_000 });
  const title = /\/title\/series\/tt0944947(\?|$)/;
  const toTitle = async () => {
    // One Escape at a time: each one lands (the address changes) before the
    // next is decided. A second Escape sent while the first was still on its
    // way reached the title page and went on to Home.
    for (let i = 0; i < 3 && !title.test(page.url()); i++) {
      const from = page.url();
      await page.keyboard.press("Escape");
      await expect.poll(() => page.url(), { timeout: 10_000 }).not.toBe(from);
    }
    await expect(page).toHaveURL(title);
  };
  try {
    // Primary action: play this episode with the core's pick for it (the
    // Sample Source's file for S1:E5), not the S2:E3 resume target.
    await row.focus();
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/play\/series\/tt0944947\/tt0944947(:|%3A)1(:|%3A)5/);
    await expect(page.locator(".ptitle p")).toContainText("S1:E5 The Wolf and the Lion");
    await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
    await startIfPaused(page);
    const time = () => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0);
    await expect.poll(time, { timeout: 30_000 }).toBeGreaterThan(3);
    await toTitle();
    // Back lands on the season being browsed. The test film (10:34) is more than three times shorter than the
    // series' runtime, so the core takes it for another title and saves no progress for S1:E5 (3eb55d088, QA r1
    // Q5 row 23): the resume target stays S2:E3's.
    await expect(page.locator('[data-f="season:1"]')).toHaveAttribute("aria-selected", "true");
    await page.waitForTimeout(2_000);
    await expect(page.locator("li.ep.now", { has: row })).toHaveCount(0);

    // Secondary action: this episode's Versions, to choose another release.
    await row.focus();
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => focused(page)).toBe(`epv:${SAMPLE_EPISODE}`);
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/versions\/tt0944947(:|%3A)1(:|%3A)5/);
    await expect(page.locator("h1")).toContainText("S1:E5 The Wolf and the Lion");
    await expect.poll(() => focused(page), { timeout: 30_000 }).toBe("versions:play");
    await toTitle();

    // Secondary action: Mark watched, both ways, by remote.
    await row.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("ArrowDown");
    await expect.poll(() => focused(page)).toBe(`mark:${SAMPLE_EPISODE}`);
    const mark = page.locator(`[data-f="mark:${SAMPLE_EPISODE}"]`);
    await page.keyboard.press("Enter");
    await expect(mark).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press("Enter");
    await expect(mark).toHaveAttribute("aria-pressed", "false");

    // Back lands on the season being browsed even when it holds neither the
    // resume target nor anything watched (season 3 here).
    await page.locator('[data-f="season:3"]').focus();
    await page.keyboard.press("Enter");
    const s3 = page.locator('[data-f="ep:tt0944947:3:1"]');
    await expect(s3).toBeVisible({ timeout: 30_000 });
    await s3.focus();
    await page.keyboard.press("ArrowRight");
    await page.keyboard.press("Enter");
    await expect(page).toHaveURL(/\/versions\/tt0944947(:|%3A)3(:|%3A)1/);
    await toTitle();
    await expect(page.locator('[data-f="season:3"]')).toHaveAttribute("aria-selected", "true");
    await expect(s3).toBeVisible();
  } finally {
    // Put the seeded order back: S2:E3 resumes Game of Thrones, BBB leads.
    const c = new Client();
    await watch(c, { kind: "series", itemId: GOT.id, videoId: GOT.resume, title: "Game of Thrones", season: 2, episode: 3 }, 21 * 60_000, 57 * 60_000);
    await watch(c, { kind: "movie", itemId: BBB_ID, videoId: BBB_ID, title: "Big Buck Bunny", via: "Sample Source" }, 150_000, 596_000);
    c.close();
  }
});

test("Home rows: move by remote, Back drops, hide one, Home follows", async ({ page }) => {
  const titles = () => page.locator(".hrow-text b").allTextContents();
  const homeRows = async () => {
    await page.goto("/?form=tv");
    await expect(page.locator(".row").first()).toHaveAttribute("aria-label", "Continue Watching", { timeout: 30_000 });
    return (await page.locator(".row").evaluateAll((els) => els.map((e) => e.getAttribute("aria-label")))).filter((t) => t !== "Continue Watching");
  };
  try {
    await page.goto("/home-rows?form=tv");
    await expect(page.locator(".hrow-main").first()).toBeVisible({ timeout: 30_000 });
    const before = await titles();
    expect(before.length).toBeGreaterThan(3);
    expect((await homeRows()).slice(0, 3)).toEqual(before.slice(0, 3));
    await page.goto("/home-rows?form=tv");
    await expect(page.locator(".hrow-main").first()).toBeVisible({ timeout: 30_000 });

    // Select picks the first row up; down twice moves it; select drops it.
    await expect.poll(() => focused(page)).toMatch(/^hrow:/);
    const picked = await focused(page);
    await page.keyboard.press("Enter");
    await expect(page.locator(".hrow.moving")).toHaveCount(1);
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await expect.poll(titles).toEqual([before[1], before[2], before[0], ...before.slice(3)]);
    await expect.poll(() => focused(page)).toBe(picked);
    await page.keyboard.press("Enter");
    await expect(page.locator(".hrow.moving")).toHaveCount(0);

    // Back drops a picked-up row and stays on the screen.
    await page.keyboard.press("Enter");
    await page.keyboard.press("ArrowUp");
    await expect.poll(titles).toEqual([before[1], before[0], before[2], ...before.slice(3)]);
    await page.keyboard.press("Escape");
    await expect(page.locator(".hrow.moving")).toHaveCount(0);
    await expect(page).toHaveURL(/\/home-rows/);

    // Right reaches the row's switch; select hides the row.
    await page.keyboard.press("ArrowRight");
    await expect.poll(() => focused(page)).toBe(`${picked}:shown`);
    await page.keyboard.press("Enter");
    await expect(page.locator(`[data-f="${picked}:shown"]`)).toHaveAttribute("aria-pressed", "false");
    await expect(page.locator(".hrow.off")).toHaveCount(1);

    // Home follows: the hidden row is gone, the order is the new one.
    const now = await homeRows();
    expect(now).not.toContain(before[0]);
    expect(now.slice(0, 2)).toEqual([before[1], before[2]]);
  } finally {
    const c = new Client();
    await c.req("setPrefs", { patch: { homeRows: { order: [], hidden: [] } } });
    c.close();
  }
});

test("Calendar: days in order, today's day first, an episode opens its season", async ({ page }) => {
  const sent: string[] = [];
  page.on("websocket", (ws) => ws.on("framesent", (f) => String(f.payload).includes("setToday") && sent.push(String(f.payload))));
  await page.goto("/calendar?form=tv");
  await expect(page.locator(".cal-card").first()).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cal-head .st.warn")).toHaveCount(0, { timeout: 60_000 });

  const days = await page.locator(".cal-day").evaluateAll((els) => els.map((e) => e.getAttribute("data-day") ?? ""));
  expect(days.length).toBeGreaterThan(0);
  expect([...days].sort()).toEqual(days);
  const today = await page.evaluate(() => {
    const d = new Date();
    return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  });
  const first = days.find((d) => d >= today);
  test.skip(!first, "no seeded series has a day from today on (live data)");
  // The first day on or after today has focus and sits at the top, or as high as the page's end lets it.
  await expect.poll(() => page.evaluate(() => document.activeElement?.closest(".cal-day")?.getAttribute("data-day"))).toBe(first);
  const place = await page.locator(`.cal-day[data-day="${first}"]`).evaluate((el) => {
    const page = el.closest("[data-vscroll]")!;
    return { top: el.getBoundingClientRect().top, left: page.scrollHeight - page.clientHeight - page.scrollTop };
  });
  if (place.left > 2) expect(place.top).toBeLessThan(400);

  // Every item reads series, episode and title.
  const card = page.locator(".cal-card:focus");
  await expect(card.locator(".cal-text b")).not.toHaveText("");
  await expect(card.locator(".cal-ep .num")).toHaveText(/^S\d+:E\d+$/);

  // Foreground sends the local date again.
  await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
  await expect.poll(() => sent.some((t) => t.includes(`"today":"${today}"`))).toBe(true);

  // Another card than today's first, then select: the title on that episode's season.
  const firstKey = await focused(page);
  await page.keyboard.press("ArrowDown");
  if ((await focused(page)) === firstKey) await page.keyboard.press("ArrowUp");
  const opened = await focused(page);
  expect(opened).not.toBe(firstKey);
  const season = await card.evaluate((a) => /season=(\d+)/.exec(a.getAttribute("href") ?? "")?.[1] ?? "");
  expect(season).not.toBe("");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(`/title/series/[^?]+\\?season=${season}`));
  await expect(page.locator(`[data-f="season:${season}"]`)).toHaveAttribute("aria-selected", "true", { timeout: 30_000 });

  // Back lands on the card that opened it and stays there while the schedule loads again.
  await page.keyboard.press("Escape");
  await expect(page).toHaveURL(/\/calendar/);
  await expect.poll(() => focused(page), { timeout: 30_000 }).toBe(opened);
  await expect(page.locator(".cal-head .st.warn")).toHaveCount(0, { timeout: 60_000 });
  await page.waitForTimeout(1000);
  expect(await focused(page)).toBe(opened);
});

test("a file the core finds far off the title's runtime leaves the saved position for its start", async ({ browser }) => {
  // The core drops resumeMs once the first progress reports show a file far off the runtime (the Rust test
  // a_file_far_off_the_runtime_does_not_start_at_the_saved_position, QA r2 Q5 row 10). Here the page is told
  // S1:E5 resumes at 300 s until the core's own snapshot (no resume) comes again.
  let resumed = true;
  const { context, repush } = await patchedContext(browser, PORTS.bridge, { viewport: { width: 1440, height: 900 } }, (view, s) =>
    view === "playback" && s && resumed ? { ...s, resumeMs: 300_000 } : s,
  );
  const page = await context.newPage();
  const time = () => page.evaluate(() => document.querySelector("video")?.currentTime ?? 0);
  try {
    await page.goto(`/play/series/${GOT.id}/${SAMPLE_EPISODE}?form=desktop`);
    await expect(page.locator('[data-f="player:toggle"]')).toBeVisible({ timeout: 30_000 });
    await startIfPaused(page);
    await expect.poll(time, { timeout: 30_000 }).toBeGreaterThan(299);
    resumed = false;
    repush("playback");
    await expect.poll(time, { timeout: 10_000 }).toBeLessThan(30);
  } finally {
    await page.evaluate(() => document.querySelector("video")?.pause());
    await context.close();
  }
});

test("Calendar: each series that could not load has its own Try again, which asks the core for that one", async ({ browser }) => {
  // The shared core loads both series; the page is told two of them failed until one is retried.
  let retried: string[] = [];
  const failed = [
    { itemId: "tt0096697", name: "The Simpsons", reason: "the addon did not answer" },
    { itemId: "tt0121955", name: "South Park", reason: null },
  ];
  const { context, commands, repush } = await patchedContext(browser, PORTS.bridge, { viewport: { width: 1440, height: 900 } }, (view, s) =>
    view === "calendar" && s ? { ...s, failed: failed.filter((f) => !retried.includes(f.itemId)) } : s,
  );
  const page = await context.newPage();
  await page.goto("/calendar?form=desktop");
  const rows = page.locator(".cal-failed li");
  await expect(rows).toHaveCount(2, { timeout: 60_000 });
  await expect(rows.first()).toContainText("Could not load The Simpsons.");
  const again = page.getByRole("button", { name: "Try again for The Simpsons" });
  await expect(again).toHaveText("Try again");
  await again.click();
  await expect.poll(() => commands.filter((c) => c.view === "calendar" && c.command?.type === "retry").map((c) => c.command.itemId)).toEqual(["tt0096697"]);
  retried = ["tt0096697"];
  repush("calendar");
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText("Could not load South Park.");
  await expect(page.getByRole("button", { name: "Try again for South Park" })).toBeVisible();
  await context.close();
});

test("Calendar on a TV: a series line that leaves after its Try again hands the focus to the next line's, then to the list", async ({ browser }) => {
  let retried: string[] = [];
  const failed = [
    { itemId: "tt0096697", name: "The Simpsons", reason: null },
    { itemId: "tt0121955", name: "South Park", reason: null },
  ];
  const { context, commands, repush } = await patchedContext(browser, PORTS.bridge, { viewport: { width: 1920, height: 1080 } }, (view, s) =>
    view === "calendar" && s ? { ...s, failed: failed.filter((f) => !retried.includes(f.itemId)) } : s,
  );
  const page = await context.newPage();
  await page.goto("/calendar?form=tv");
  const simpsons = page.getByRole("button", { name: "Try again for The Simpsons" });
  await expect(simpsons).toBeVisible({ timeout: 60_000 });
  await expect(page.locator(".cal-head .st.warn")).toHaveCount(0, { timeout: 60_000 });
  const retries = () => commands.filter((c) => c.view === "calendar" && c.command?.type === "retry").map((c) => c.command.itemId);
  // A key first: from then on the screen stops placing its first episode, so a late update cannot take the focus.
  await page.keyboard.press("Shift");
  await simpsons.focus();
  await page.keyboard.press("Enter");
  await expect.poll(retries).toEqual(["tt0096697"]);
  // The line leaves with its button: the remote lands on the next line's Try again, not on nothing.
  retried = ["tt0096697"];
  repush("calendar");
  const southPark = page.getByRole("button", { name: "Try again for South Park" });
  await expect(southPark).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(retries).toEqual(["tt0096697", "tt0121955"]);
  // The last line leaves: the list's first episode, where the screen starts.
  retried = ["tt0096697", "tt0121955"];
  repush("calendar");
  await expect(page.locator(".cal-failed li")).toHaveCount(0);
  test.skip(!(await page.locator(".cal-day:not(.past)").count()), "no seeded series has a day from today on (live data)");
  await expect(page.locator(".cal-card[data-autofocus]")).toBeFocused();
  await context.close();
});

test("Calendar sends the new date at local midnight", async ({ page }) => {
  const now = new Date();
  await page.clock.install({ time: new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 55) });
  const sent: string[] = [];
  page.on("websocket", (ws) => ws.on("framesent", (f) => String(f.payload).includes("setToday") && sent.push(String(f.payload))));
  await page.goto("/calendar?form=tv");
  const lede = page.locator(".cal .lede");
  await expect(page.locator(".cal-day").first()).toBeVisible({ timeout: 60_000 });
  const was = await lede.textContent();
  await page.clock.fastForward("00:10");
  const t = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
  const tomorrow = `${t.getFullYear()}-${String(t.getMonth() + 1).padStart(2, "0")}-${String(t.getDate()).padStart(2, "0")}`;
  await expect.poll(() => sent.some((s) => s.includes(`"today":"${tomorrow}"`))).toBe(true);
  // The core answers with the new window: the date span moves by a day.
  await expect(lede).not.toHaveText(was ?? "");
});

const FORMS = { tv: [1920, 1080, 1], desktop: [1440, 900, 1], phone: [390, 844, 2] } as const;

for (const [form, [width, height, scale]] of Object.entries(FORMS)) {
  test(`layout rhythm on ${form}: hero gap and one row of title actions`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width, height }, deviceScaleFactor: scale, isMobile: form === "phone", hasTouch: form === "phone" });
    const page = await context.newPage();

    // The hero's buttons sit at least as far above "Continue Watching" as a
    // row's content sits above the next row's heading.
    await page.goto(`/?form=${form}`);
    // Continue Watching can land after the catalogs (its tiles wait on metas).
    await expect(page.locator(".row").first()).toHaveAttribute("aria-label", "Continue Watching", { timeout: 30_000 });
    await expect(page.locator(".hero-page.on .acts .btn").first()).toBeVisible();
    await expect(page.locator(".row").nth(1).locator(".tile").first()).toBeVisible({ timeout: 30_000 });
    // Focus moves by itself only on TV: pointer and touch get no ring on load.
    if (form === "tv") await expect.poll(() => focused(page)).not.toBeNull();
    else {
      await page.waitForTimeout(500);
      expect(await focused(page)).toBeNull();
    }
    const gaps = await page.evaluate(() => {
      const bottom = (els: Element[]) => Math.max(...els.map((e) => e.getBoundingClientRect().bottom));
      const rows = [...document.querySelectorAll(".row")];
      const heading = (i: number) => rows[i]?.querySelector(".row-head h2")?.getBoundingClientRect().top ?? 0;
      const hero = bottom([...document.querySelectorAll(".hero-page.on .acts .btn")]);
      const firstRow = bottom([...(rows[0]?.querySelectorAll(".tile") ?? [])]);
      return { hero: heading(0) - hero, row: heading(1) - firstRow };
    });
    expect(gaps.hero).toBeGreaterThanOrEqual(gaps.row - 1);
    // The top of the hero's stack (its logo) stays clear of the navigation, even over a
    // synopsis that runs to its three lines (24 canvas px, 15 at desktop scale).
    if (form !== "phone") {
      const clear = await page.evaluate(() => {
        const syn = document.querySelector(".hero-page.on .hero-syn");
        if (syn) syn.textContent = "A long synopsis. ".repeat(40);
        const top = document.querySelector(".hero-page.on .hero-logo:not(.sr)")?.getBoundingClientRect().top ?? 0;
        const nav = document.querySelector(".topnav .tabbar")?.getBoundingClientRect().bottom ?? 0;
        return top - nav;
      });
      expect(clear).toBeGreaterThan(12);
    }

    // Title actions never leave one button alone on a second row: a movie
    // with a trailer has the most secondary actions.
    await page.goto(`/title/movie/${BBB_ID}?form=${form}`);
    await expect(page.locator('[data-f="title:trailer"]')).toBeVisible({ timeout: 30_000 });
    const row = await page.locator(".info .acts").evaluate((acts) => {
      const box = (acts.closest(".info") as HTMLElement).getBoundingClientRect();
      const buttons = [...acts.querySelectorAll(".btn")].map((e) => e.getBoundingClientRect());
      return {
        tops: new Set(buttons.map((b) => Math.round(b.top))).size,
        // One row that also fits its column: nothing spills past the edge.
        overflow: Math.max(...buttons.map((b) => b.right)) - box.right,
      };
    });
    expect(row.tops).toBe(1);
    expect(row.overflow).toBeLessThanOrEqual(1);
    // Watched is a small action in this row, beside Library, never a pill beside Play (the owner, 2026-10-23).
    await expect(page.locator('.info .acts [data-f="title:watched"]')).toHaveText("Watched");
    await expect(page.locator('.play-row [data-f="title:watched"]')).toHaveCount(0);
    // Versions shows no device line (plans/versions-web-spec.md 3.1): the count, then the status line.
    await page.goto(`/title/series/${GOT.id}/versions/${GOT.resume}?form=${form}`);
    await expect(page.locator(".vstate")).toContainText(/\d+ versions?/, { timeout: 30_000 });
    await expect(page.locator(".device")).toHaveCount(0);
    await expect(page.locator(".versions-scr")).not.toContainText(/This (TV|computer|phone):/);
    await context.close();
  });
}
