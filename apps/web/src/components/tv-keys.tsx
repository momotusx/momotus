/** The TV's drawn keyboard: one button per key in a group the arrows walk. The language picker draws it under its
 * query; Search and the link fields draw it where no system keyboard comes up (a TV browser off webOS, plans/tv-dpad.md
 * W5). webOS brings up its own keyboard on a focused field and keeps it. */

import Delete from "lucide-solid/icons/delete";
import { For, onMount, Show } from "solid-js";
import { remember } from "../focus/dom";
import { form } from "../form";
import { isWebOS } from "../lib/webos";
import "./tv-keys.css";

/** Letters and digits for a title. */
export const TITLE_KEYS = ["space", ..."abcdefghijklmnopqrstuvwxyz0123456789", "delete"];
/** What a link is made of (no space). */
export const LINK_KEYS = [..."abcdefghijklmnopqrstuvwxyz0123456789", ".", "/", ":", "-", "_", "?", "=", "&", "delete"];

/** A TV with no system keyboard of its own: the screen draws one. */
export const drawsKeys = () => form() === "tv" && !isWebOS();

export { press } from "../lib/language-picker";

export function TvKeys(props: {
  /** The data-f prefix: keys are `<fkey>:kb:<key>`, their group `<fkey>-kb`. */
  fkey: string;
  keys: readonly string[];
  onKey: (key: string) => void;
  /** The key that took the focus (the picker brings the focus back to it). */
  onFocusKey?: (key: string) => void;
  /** Lines that wrap in a narrow panel (Search, a link field); the picker keeps one line. */
  wrap?: boolean;
}) {
  // The first key the arrows enter on is "a", not the one nearest to where the focus comes from.
  onMount(() => remember(`${props.fkey}-kb`, `${props.fkey}:kb:a`));
  return (
    <div
      class="lp-kb"
      classList={{ wrap: props.wrap }}
      data-fgroup={`${props.fkey}-kb`}
      role="group"
      aria-label="Keyboard"
      onFocusIn={(e) => {
        const k = (e.target as HTMLElement).dataset.key;
        if (k) props.onFocusKey?.(k);
      }}
    >
      <For each={props.keys}>
        {(k) => (
          <button
            type="button"
            class="lp-key"
            classList={{ wide: k === "space" || k === "delete" }}
            data-f={`${props.fkey}:kb:${k}`}
            data-key={k}
            aria-label={k === "space" ? "Space" : k === "delete" ? "Delete" : k}
            onClick={() => props.onKey(k)}
          >
            <Show when={k === "delete"} fallback={k === "space" ? "space" : k}>
              <Delete aria-hidden />
            </Show>
          </button>
        )}
      </For>
    </div>
  );
}
