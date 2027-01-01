/** Only the page build has a core of its own: vite.config.ts resolves this file to core/page/transport.ts there. */
import type { Transport } from "./bridge";
import type { Hears } from "./page/transport";

export const pageTransport: (hears: Hears) => Transport = () => {
  throw new Error("not a page build");
};

export const hostedFile: (url: string) => Promise<string | null> | null = () => null;
