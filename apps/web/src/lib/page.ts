import { wasmCore } from "./webos";

/** The page build (`vite build --mode page`): static files only, the core runs in a Worker of the page
 * (core/page/). A flag of its own: neither a TV (`isWebOS`) nor its wasm core (`wasmCore`). */
export const coreInPage = (): boolean => import.meta.env?.MODE === "page";

/** The `<video>`'s `crossorigin`. A wasm core (the page, LG) hands it the host's own link, which need give no CORS
 * permission; the other builds get loopback URLs any origin may read. */
export const videoCrossOrigin = (): "anonymous" | undefined => (wasmCore() || coreInPage() ? undefined : "anonymous");

// Removing the element keeps the policy it set.
const referrer = (content: string) => document.head.appendChild(Object.assign(document.createElement("meta"), { name: "referrer", content })).remove();
let holds = 0;

/** No request of the document names its page while this holds (a `<video>` has no `referrerpolicy` of its own): some
 * hosts refuse a link asked from another site. Returns the way back; the next player may be up before this one is gone. */
export function noReferrer(): () => void {
  if (!holds++) referrer("no-referrer");
  return () => {
    if (!--holds) referrer("strict-origin-when-cross-origin");
  };
}

/** The element has played and decoded no sound: Chromium counts the bytes, Firefox says whether there is sound at all.
 * False where the browser says neither. */
export function silent(video: HTMLVideoElement): boolean {
  const v = video as HTMLVideoElement & { webkitAudioDecodedByteCount?: number; mozHasAudio?: boolean };
  return v.webkitAudioDecodedByteCount === 0 || v.mozHasAudio === false;
}
