/** The page build (`vite build --mode page`): static files only, the core runs in a Worker of the page
 * (core/page/). A flag of its own: neither a TV (`isWebOS`) nor its wasm core (`wasmCore`). */
export const coreInPage = (): boolean => import.meta.env?.MODE === "page";
