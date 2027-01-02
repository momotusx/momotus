import { describe, expect, test } from "bun:test";
import { appButton, appDevice, appLine, appReason, linksApp, offersApp, pageEmpty, unreleased } from "./app-offer";

const UA = {
  android: "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 Chrome/140.0 Mobile Safari/537.36",
  androidTv: "Mozilla/5.0 (Linux; Android 12; BRAVIA 4K VH2) AppleWebKit/537.36 Chrome/140.0 Safari/537.36",
  fireTv: "Mozilla/5.0 (Linux; Android 9; AFTMM Build/PS7633) AppleWebKit/537.36 Silk/120.0 like Chrome/120.0 Safari/537.36",
  windows: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/140.0 Safari/537.36",
  lg: "Mozilla/5.0 (Web0S; Linux/SmartTV) AppleWebKit/537.36 Chrome/87.0 Safari/537.36",
  iphone: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Version/18.0 Mobile Safari/604.1",
  mac: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:144.0) Gecko/20100101 Firefox/144.0",
  linux: "Mozilla/5.0 (X11; Linux x86_64; rv:144.0) Gecko/20100101 Firefox/144.0",
  vega: "Mozilla/5.0 (Linux; Kepler 1.1; AFTCA002) AppleWebKit/537.36 Silk/130.0 Safari/537.36",
  xbox: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; Xbox; Xbox One) AppleWebKit/537.36 Chrome/140.0 Safari/537.36",
};

describe("the app offered for this device", () => {
  test("names the device", () => {
    expect(Object.fromEntries(Object.entries(UA).map(([name, ua]) => [name, appDevice(ua)]))).toEqual({
      android: "android", androidTv: "android", fireTv: "android", windows: "windows", lg: "lg",
      iphone: "none", mac: "none", linux: "none", vega: "none", xbox: "none",
    });
  });

  test("offers a button only where there is an app", () => {
    expect([appButton("android"), appButton("windows"), appButton("lg"), appButton("none")]).toEqual(["Get the app", "Get the app", "How to install", null]);
  });

  test("says a film or a title, and names the apps where this device has none", () => {
    expect(appLine("android", "movie")).toBe("This film isn't free to watch here. In the app you can add your own sources.");
    expect(appLine("lg", "series")).toBe("This title isn't free to watch here. In the app you can add your own sources.");
    expect(appLine("none", "movie")).toBe("This film isn't free to watch here. There is no app for this device yet. Momotus runs on Android, Android TV, Fire TV, Windows and LG.");
  });
});

test("only a title with no version here offers the app, never a kids profile's empty state or a dead link", () => {
  expect((["needsAccount", "noSource", "noResults", "nothingPlaysHere", "kidsNothing", "unreachable", "notStarted", undefined] as const).map(offersApp)).toEqual([true, true, true, true, false, false, false, false]);
});

test("a day to come is not out yet; no day counts as out", () => {
  const now = new Date("2027-01-02T10:00:00Z");
  expect(["2027-01-03", "2027-01-02", "1968-10-01T00:00:00.000Z", null, undefined].map((d) => unreleased(d, now))).toEqual([true, false, false, false, false]);
});

test("nothing found with an addon that failed reads as a failed load", () => {
  const of = (kind: string, failedAddons: string[]) => pageEmpty({ empty: { kind, action: "none" }, failedAddons } as never)?.kind;
  expect([of("noResults", ["a"]), of("noResults", []), of("needsAccount", ["a"])]).toEqual(["unreachable", "noResults", "needsAccount"]);
});

test("says why a found version does not play: the browser cannot load it, or cannot play its format", () => {
  const e = (kind: string, rows: unknown[] = []) => appReason({ kind, rows } as never);
  expect([e("needsAccount", [{}]), e("nothingPlaysHere"), e("nothingPlaysHere", [{}]), e("noResults"), e("noSource")]).toEqual(["browser", "browser", "format", "none", "none"]);
  expect(appLine("lg", "movie", "browser")).toBe("These versions can't play in a browser. The app can.");
  expect(appLine("android", "movie", "format")).toBe("Your browser can't play this version. It may play in the app.");
  expect(appLine("windows", "movie", "format")).toBe("Your browser can't play this version.");
  expect(appLine("none", "movie", "browser")).toBe("These versions can't play in a browser. There is no app for this device yet. Momotus runs on Android, Android TV, Fire TV, Windows and LG.");
  expect([linksApp("windows", "format"), linksApp("windows", "browser"), linksApp("android", "format"), linksApp("none", "format")]).toEqual([false, true, true, true]);
});
