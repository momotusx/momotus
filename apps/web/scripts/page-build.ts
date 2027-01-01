/** The page build (`vite build --mode page`, after scripts/build-page-core.sh): `dist-page/` is static files only,
 * the core in a Worker of the page. The other builds never load this file. */

import { copyFileSync, existsSync } from "node:fs";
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
    plugins: [...(config.plugins ?? []), spaFallback()],
    worker: { format: "es" },
    build: { ...config.build, outDir: "dist-page", emptyOutDir: true },
  };
}

/** A plain static server knows no routes: `404.html` is the app again, so a reload on a title page opens it. */
function spaFallback(): Plugin {
  return { name: "momotus-page-fallback", closeBundle: () => copyFileSync(join(ROOT, "dist-page/index.html"), join(ROOT, "dist-page/404.html")) };
}
