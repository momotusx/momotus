/** A plain static server for dist-page on 127.0.0.1: files, and `404.html` for a path that is none. */
import { join, normalize } from "node:path";

const root = join(import.meta.dirname, "../dist-page");
Bun.serve({
  hostname: "127.0.0.1",
  port: Number(process.env.PORT),
  async fetch(req) {
    const path = normalize(decodeURIComponent(new URL(req.url).pathname));
    const file = Bun.file(join(root, path === "/" ? "index.html" : path));
    return (await file.exists()) ? new Response(file) : new Response(Bun.file(join(root, "404.html")), { status: 404 });
  },
});
