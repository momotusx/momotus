/** The page build (`vite build --mode page`, after scripts/build-page-core.sh): `dist-page/` is static files only,
 * the core in a Worker of the page. The other builds never load this file. */

import { copyFileSync, cpSync, existsSync } from "node:fs";
import { join } from "node:path";
import type { Plugin, UserConfig } from "vite";

const ROOT = join(import.meta.dirname, "..");
const GLUE = join(ROOT, "page-core/mq_wasm.js");

export function page(config: UserConfig): UserConfig {
  if (!existsSync(GLUE)) throw new Error("no page core: run scripts/build-page-core.sh first");
  return {
    ...config,
    base: "/",
    resolve: {
      alias: [
        { find: "mq-page-core", replacement: GLUE },
        { find: /^\.{1,2}(\/core)?\/page-transport$/, replacement: join(ROOT, "src/core/page/transport.ts") },
      ],
    },
    plugins: [...(config.plugins ?? []), siteFiles()],
    worker: { format: "es" },
    build: { ...config.build, outDir: "dist-page", emptyOutDir: true },
  };
}

/** The page's own static files. `404.html` is the app again (a plain static server knows no routes, and a reload
 * on a title page opens it); `free/` is the "Free to watch" addon (page-addon/). */
function siteFiles(): Plugin {
  return {
    name: "momotus-page-site",
    closeBundle: () => {
      copyFileSync(join(ROOT, "dist-page/index.html"), join(ROOT, "dist-page/404.html"));
      cpSync(join(ROOT, "page-addon/free"), join(ROOT, "dist-page/free"), { recursive: true });
    },
  };
}
