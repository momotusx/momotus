import { wasmCore } from "./webos";

/** The page build (`vite build --mode page`): static files only, the core runs in a Worker of the page
 * (core/page/). A flag of its own: neither a TV (`isWebOS`) nor its wasm core (`wasmCore`). */
export const coreInPage = (): boolean => import.meta.env?.MODE === "page";

/** The `<video>`'s `crossorigin`. A wasm core (the page, LG) hands it the host's own link, which need give no CORS
 * permission; the other builds get loopback URLs any origin may read. */
export const videoCrossOrigin = (): "anonymous" | undefined => (wasmCore() || coreInPage() ? undefined : "anonymous");
