/** Plays every film's own link in a bare `<video>` of Chromium and Firefox, one film at a time in each: it starts,
 * shows a picture and is a whole film. `bun page-addon/check.ts [part of a name]`. CHROME names another Chromium
 * binary (Playwright's own build lacks H.264). Needs the internet; no test suite runs it. */
import { chromium, firefox } from "@playwright/test";
import { fileUrl, films } from "./films";

const only = process.argv[2]?.toLowerCase() ?? "";
const chosen = films.filter((f) => f.name.toLowerCase().includes(only));

const failed = await Promise.all(
  [chromium, firefox].map(async (type) => {
    const browser = await type.launch(type === chromium && process.env.CHROME ? { executablePath: process.env.CHROME } : {});
    const bad: string[] = [];
    for (const film of chosen) {
      const page = await browser.newPage();
      await page.setContent('<video muted autoplay playsinline></video>');
      const got = await page.evaluate(
        (src) =>
          new Promise<string>((done) => {
            const v = document.querySelector("video") as HTMLVideoElement;
            setTimeout(() => done(`no start in 120 s (ready ${v.readyState}, error ${v.error?.code ?? "none"})`), 120_000);
            v.onerror = () => done(`media error ${v.error?.code} ${v.error?.message}`);
            v.ontimeupdate = () => v.currentTime > 1 && done(v.videoWidth && v.duration > 3000 ? `ok ${v.videoWidth}x${v.videoHeight} ${Math.round(v.duration / 60)} min` : `wrong: width ${v.videoWidth}, ${v.duration} s`);
            v.src = src;
          }),
        fileUrl(film),
      );
      await page.close();
      console.log(`${type.name()}\t${film.name}\t${got}`);
      if (!got.startsWith("ok")) bad.push(`${type.name()}: ${film.name}`);
    }
    await browser.close();
    return bad;
  }),
);
const bad = failed.flat();
console.log(bad.length ? `FAILED\n${bad.join("\n")}` : `all ${chosen.length} start in both`);
process.exit(bad.length ? 1 : 0);
