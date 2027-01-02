/** The page walk of these specs needs no bridge: only the sample source and the browser's recorder. */
import { replayed, startBrowserRecorder } from "./replay";
import { startSource } from "./source";
import { BROWSER_PORTS, PORTS } from "./core";

export default async function pageSetup() {
  const source = await startSource(PORTS.source);
  const browser = await startBrowserRecorder(BROWSER_PORTS);
  return () => {
    source.close();
    for (const s of browser) s.close();
    console.log(`replay: ${replayed.asked} answer(s) asked live, ${replayed.missed.size} missing`);
  };
}
