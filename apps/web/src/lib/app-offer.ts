/** A title with no version that plays in the page (plans/web-app.md, "When the app is offered"): one line and,
 * where this device has an app, one button. Page build only. */
import type { EmptyKind } from "../core/generated/EmptyKind";
import type { EmptyVersions } from "../core/generated/EmptyVersions";
import type { VersionsSnapshot } from "../core/generated/VersionsSnapshot";

export type AppDevice = "android" | "windows" | "lg" | "none";

/** Android phones, tablets, Android TV and Fire TV are one app. Fire TV with Vega names no Android. */
export function appDevice(ua: string = navigator.userAgent): AppDevice {
  if (/Web0S/.test(ua)) return "lg";
  if (/Android/.test(ua)) return "android";
  return /Windows NT/.test(ua) && !/Xbox/.test(ua) ? "windows" : "none";
}

export const appButton = (d: AppDevice): string | null => (d === "none" ? null : d === "lg" ? "How to install" : "Get the app");

/** The empty states that mean nothing plays here. A dead link or an unreachable source keeps its own words. */
export const offersApp = (kind: EmptyKind | undefined): boolean => kind === "needsAccount" || kind === "noSource" || kind === "noResults" || kind === "nothingPlaysHere";

export const appLine = (d: AppDevice, kind: string): string =>
  `This ${kind === "movie" ? "film" : "title"} isn't free to watch here. ` +
  (d === "none" ? "There is no app for this device yet. Momotus runs on Android, Android TV, Fire TV, Windows and LG." : "In the app you can add your own sources.");

/** Not out yet by the day the meta names (`YYYY-MM-DD`, UTC); no day counts as out. */
export const unreleased = (day: string | null | undefined, now = new Date()): boolean => !!day && day.slice(0, 10) > now.toISOString().slice(0, 10);

/** The page's empty state: "no source has this" with an addon that failed is not known, so it reads as a failed load.
 * ponytail: the snapshot does not count the addons that answered, so one failure among empty answers reads so too. */
export function pageEmpty(s: VersionsSnapshot | null | undefined): EmptyVersions | null {
  const e = s?.empty ?? null;
  return e?.kind === "noResults" && s?.failedAddons.length ? { ...e, kind: "unreachable", action: "tryAgain" } : e;
}
