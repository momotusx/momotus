/** Writes the addon's static files to `free/`, which the page build copies to the site's root. It answers no details:
 * those come from the details addon, as for any title. `bun page-addon/generate.ts` */
import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { fileUrl, films } from "./films";

const out = join(import.meta.dirname, "free");
rmSync(out, { recursive: true, force: true });
for (const dir of ["catalog/movie", "stream/movie"]) mkdirSync(join(out, dir), { recursive: true });
const write = (path: string, body: unknown) => Bun.write(join(out, path), `${JSON.stringify(body, null, 2)}\n`);

// Each id is checked against its name; the year and poster are Cinemeta's as of the run. The row's name must not
// start with the addon's, which Home drops from a row title.
const metas = await Promise.all(
  films.map(async (f) => {
    const res = await fetch(`https://v3-cinemeta.strem.io/meta/movie/${f.id}.json`);
    const { meta } = (await res.json()) as { meta: Record<string, unknown> };
    if (meta?.name !== f.name) throw new Error(`${f.id} is "${String(meta?.name)}", not "${f.name}"`);
    return { id: f.id, type: "movie", name: meta.name, releaseInfo: meta.releaseInfo, poster: meta.poster };
  }),
);

const ids = films.map((f) => f.id);
await write("manifest.json", {
  id: "app.momotus.free",
  version: "1.0.0",
  name: "Free to watch",
  description: "Films in the public domain, played from the Internet Archive.",
  types: ["movie"],
  idPrefixes: ids,
  resources: ["catalog", { name: "stream", types: ["movie"], idPrefixes: ids }],
  catalogs: [{ type: "movie", id: "free", name: "Films free to watch" }],
});
await write("catalog/movie/free.json", { metas });
// No more words in the title: the core reads them as release words ("Internet Archive" lists no version at all).
for (const f of films) {
  await write(`stream/movie/${f.id}.json`, { streams: [{ url: fileUrl(f), name: "Free to watch", title: "480p" }] });
}
console.log(`${films.length} films written to ${out}`);
