/** The files the core hands out itself, subtitles (`/sub/`) and its logos (`/logo/`). The service builds serve them
 * on an address of theirs; the page has none, so its Worker asks the core and hands out `blob:` addresses. */

/** The origin the page's core writes into those addresses: a port browsers block, so one asked by mistake fails at
 * once and never asks for the local network. */
export const ORIGIN = "http://0.0.0.0:1";

// The core writes a logo's address with the loopback host and this origin's port.
const LOGO = /http:\/\/127\.0\.0\.1:1\/logo\/[^"\\]+/g;

/** A `blob:` address for `path` as `serve` (mq-wasm) answers it, or `null` for a 404. */
export async function blobFor(serve: (path: string) => Promise<unknown>, path: string): Promise<string | null> {
  const answer = (await serve(path)) as { headers: [string, string][]; body: Uint8Array<ArrayBuffer> } | null;
  if (!answer) return null;
  const type = answer.headers.find(([name]) => name.toLowerCase() === "content-type")?.[1];
  return URL.createObjectURL(new Blob([answer.body], { type }));
}

/** A message of the core's with its logo addresses swapped. Each is made once and kept as long as the Worker. */
export function logoSwap(make: (path: string) => Promise<string | null>): (text: string) => Promise<string> {
  const made = new Map<string, string>();
  return async (text) => {
    const urls = text.match(LOGO);
    if (!urls) return text;
    for (const url of new Set(urls)) if (!made.has(url)) made.set(url, (await make(new URL(url).pathname)) ?? url);
    return text.replace(LOGO, (url) => made.get(url) ?? url);
  };
}
