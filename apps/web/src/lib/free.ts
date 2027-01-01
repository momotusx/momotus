/** "Free to watch", the page build's own addon (page-addon/, plans/web-app.md "First run"): a browser plays no
 * torrent, so its first run turns the default stream addons off and puts this one at the top. */

import type { DefaultAddonInfo } from "../core/generated/DefaultAddonInfo";
import { firstRunWords } from "./first-run";
import { coreInPage } from "./page";

/** The defaults' switches that start off in this build: besides the stream addons the subtitle site whose pages the
 * core reads, which no page may, so each film would say a source did not answer. */
export const offHere = (addons: DefaultAddonInfo[]): Set<string> => new Set(coreInPage() ? addons.filter((a) => a.group === "streams" || a.key === "turkcealtyazi").map((a) => a.key) : []);

/** What first run's setup says is on. */
export const sourcesOn = (): string => (coreInPage() ? "Films free to watch are on." : firstRunWords.sourcesOn);

/** Best effort: without the site's own files the first run still ends, as with any addon that does not answer. */
export async function addFreeFilms(op: (name: string, fields: Record<string, unknown>) => Promise<unknown>, origin: string): Promise<void> {
  if (!coreInPage()) return;
  const url = `${origin}/free/manifest.json`;
  try {
    await op("installAddon", { url });
    await op("moveAddon", { url, to: 0 });
  } catch (e) {
    console.warn("the free films could not be added", e);
  }
}
