/** The normal suite's specs on the page build (`bun run build:page` first), through e2e/page-fixture.ts.
 * Chromium only, as the normal suite. What is left out is listed below, each with why. A test that rewrites the
 * bridge's WebSocket runs, the fixture standing at both ends of it (page-fixture.ts). */
import { defineConfig } from "@playwright/test";
import { BROWSER_ARGS, PORTS } from "./e2e/core";

process.env.MQ_E2E_PAGE = "1";

/** Whole spec files, by why. */
const FILES: Record<string, string[]> = {
  "accounts and sync are not in the first version": ["account-alerts", "accounts", "sync", "sign-in-stage", "trakt"],
  "downloads are not in the first version": ["downloads", "versions-on-device", "versions-perf"],
  "torrent and debrid are not in a browser": ["debrid"],
  "TV is not in the first version": ["tv-dpad", "tv-tabs", "trailer-native"],
  "paint and press budgets belong to the Mac gate": ["perf", "home-perf", "nav-budget"],
  "they start a bridge of their own (the page's CI job builds no Rust), most beside local addons the page's core refuses": [
    "addon-names", "defaults", "discover-v2", "dual-subtitles", "journey-api", "next-version", "player-bar",
    "player-loading", "plugins", "ratings", "search-top", "speech-tap", "subtitle-auto", "subtitle-languages",
    "subtitle-notes", "subtitle-timing", "title-scores", "zap",
  ],
  "tools for the bridge suite, not tests of the app": ["replay", "shots"],
  "a DASH source plays as HLS through the core's stream server, which the page has not": ["dash"],
  "they set the core up once for the file, in beforeAll, and here each context has its own": ["kids", "nav-profile"],
  "it installs an addon from this machine, which the page's core refuses": ["walk"],
};

/** Single tests, by a part of their title. */
const TITLES: [title: string, why: string][] = [
  ["the wall's settle line", "only development and walk builds print the line; the page is a production build"],
  ["a lost core is said in words", "a core that stops is said in the page's own words"],
  ["a pasted link is read, shown in the sheet", "installs an addon on 127.0.0.1, refused by the page's core"],
  ["a directory addon's list", "installs an addon on 127.0.0.1, refused by the page's core"],
  ["Settings > Stream choice", "each starts a bridge of its own; the page's CI job builds no Rust"],
  ["Versions: kind chips", "they start a bridge of their own; the page's CI job builds no Rust"],
  ["a saved site zoom is seen from the first load", "opens a Chrome profile of its own, whose core has no addons"],
  ["profiles: the browser's Forward never reopens", "switches the profile from the test while the app's views are open; the page's core has one session"],
  ["profiles: the Delete key on an empty keypad", "switches the profile from the test while the app's views are open; the page's core has one session"],
  ["the leave question comes into view", "makes a profile before the page it opens exists, and each context has its own core"],
  ["every zero-playable state", "a list where nothing plays is said in the page's own words, e2e-page/apps.spec.ts"],
  ["blocked, nothing plays here", "a list where nothing plays is said in the page's own words, e2e-page/apps.spec.ts"],
  ["blocked, needs an account", "a list where nothing plays is said in the page's own words, e2e-page/apps.spec.ts"],
  ["blocked for an account", "accounts are not in the first version"],
  ["a download asked in Incognito", "downloads are not in the first version"],
  ["in Incognito the address, the title and history", "opens a second tab, and the page core runs in one"],
  ["the ended notice survives reloads", "a reload starts the page's core again, which keeps nothing of the scope"],
  ["a reload ends Incognito", "a reload starts the page's core again, which keeps nothing of the scope"],
  ["plays a direct source through the core's stream server", "the page has no stream server"],
  ["Skip credits from skip data", "the skip data fixture comes through a bridge dev hook"],
  ["no dead ends: an inert Play", "the page says its own words, e2e-page/apps.spec.ts"],
  ["the second tap of a double tap on a sheet's button", "installs an addon on 127.0.0.1, refused by the page's core"],
  ["Back closes the newest overlay only", "imports a source module from the dev server"],
  ["the version note's slot", "imports a source module from the dev server"],
  ["the chooser enters Incognito, and Leave", "sets the core up before any page is open"],
  ["on the chooser the ended line stays", "sets the core up before any page is open"],
  ["the profile switcher shows Back", "sets the core up before any page is open"],
];

export default defineConfig({
  testDir: "e2e",
  testIgnore: new RegExp(`/(${Object.values(FILES).flat().join("|")})\\.spec\\.ts$`),
  grepInvert: TITLES.map(([title]) => new RegExp(title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))),
  timeout: 120_000,
  expect: { timeout: 20_000 },
  workers: 1,
  retries: 1,
  reporter: [["list"]],
  globalSetup: "./e2e/page-setup.ts",
  use: {
    baseURL: `http://127.0.0.1:${PORTS.vite}`,
    colorScheme: "dark",
    trace: "on-first-retry",
    // The sample source answers on a public name: the core refuses a private address.
    launchOptions: { args: BROWSER_ARGS.map((a) => a.replace("=MAP ", "=MAP films.example.net 127.0.0.1, MAP ")) },
  },
  webServer: { command: "bun e2e-page/serve.ts", url: `http://127.0.0.1:${PORTS.vite}`, reuseExistingServer: false, env: { PORT: String(PORTS.vite) } },
});
