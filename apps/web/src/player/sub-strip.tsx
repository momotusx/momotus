/** A file's fit line as the quick swap's toast shows it (plans/subtitle-strip.md 2); the subtitle menu that replaced the
 * strip is player/sub-menu.tsx. */

import BadgeCheck from "lucide-solid/icons/badge-check";
import FilePlay from "lucide-solid/icons/file-play";
import Timer from "lucide-solid/icons/timer";
import TriangleAlert from "lucide-solid/icons/triangle-alert";
import { For, Show } from "solid-js";
import { barWords } from "../lib/bar";
import { type CardPart, MATCHES } from "../lib/subtitles";

/** The line under a name: the fit first, each part after a separator that starts a wrapped line, never ends one. */
export function PartsLine(props: { parts: CardPart[] }) {
  const icon = (p: CardPart) =>
    p.kind === "warn" ? <TriangleAlert aria-hidden /> : p.text === MATCHES ? <BadgeCheck aria-hidden /> : p.text === barWords.inTheFile ? <FilePlay aria-hidden /> : p.kind === "time" ? <Timer aria-hidden /> : null;
  return (
    <span class="dt">
      <For each={props.parts}>
        {(p, i) => (
          <>
            {i() ? " " : ""}
            <span class={`part ${p.kind}`}>
              <Show when={i()}>
                <span class="sep" aria-hidden="true">
                  ·
                </span>
              </Show>
              {icon(p)}
              {p.text}
            </span>
          </>
        )}
      </For>
    </span>
  );
}
