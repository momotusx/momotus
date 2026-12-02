/** The TV's drawn keyboard: one button per key in a group the arrows walk. The language picker draws it under its
 * query; Search and the link and key fields draw it where no system keyboard comes up (a TV browser off webOS and Tizen,
 * plans/tv-dpad.md W5). webOS and Tizen bring up their own keyboard on a focused field and keep it. */

import ArrowBigUp from "lucide-solid/icons/arrow-big-up";
import Delete from "lucide-solid/icons/delete";
import { createSignal, For, type JSX, onMount, Show } from "solid-js";
import { remember } from "../focus/dom";
import { form } from "../form";
import { isWebOS } from "../lib/webos";
import "./tv-keys.css";

export { press } from "../lib/language-picker";

/** Letters and digits for a title. */
export const TITLE_KEYS = ["space", ..."abcdefghijklmnopqrstuvwxyz0123456789", "delete"];
/** What a link or a key is made of (no space); Shift gives the capitals a path or a key may need. */
export const LINK_KEYS = ["shift", ..."abcdefghijklmnopqrstuvwxyz0123456789", ..."./:-_?=&%@+,~", "delete"];

/** A TV with no system keyboard of its own: the screen draws one. */
export const drawsKeys = () => form() === "tv" && !isWebOS() && !(typeof navigator !== "undefined" && /Tizen/.test(navigator.userAgent));

/** What a reader says for a key. */
const NAMES: Record<string, string> = {
  space: "Space",
  delete: "Delete",
  shift: "Capitals",
  ".": "Dot",
  "/": "Slash",
  ":": "Colon",
  "-": "Hyphen",
  _: "Underscore",
  "?": "Question mark",
  "=": "Equals",
  "&": "Ampersand",
  "%": "Percent",
  "@": "At",
  "+": "Plus",
  ",": "Comma",
  "~": "Tilde",
};
const WIDE = new Set(["space", "delete", "shift"]);

export function TvKeys(props: {
  /** The data-f prefix: keys are `<fkey>:kb:<key>`, their group `<fkey>-kb`. */
  fkey: string;
  keys: readonly string[];
  /** A typed character, "space" or "delete" (Shift is the keyboard's own). */
  onKey: (key: string) => void;
  /** The key that took the focus (the picker brings the focus back to it). */
  onFocusKey?: (key: string) => void;
  /** Lines that wrap in a narrow panel (Search, a link field); the picker keeps one line. */
  wrap?: boolean;
  /** Down from the last line: true when it took the focus somewhere (Search's first result). */
  onDownOut?: () => boolean;
  /** The text as typed, said by a reader after each key (a field's value is not a live region's); none for a secret. */
  echo?: string;
}): JSX.Element {
  const [upper, setUpper] = createSignal(false);
  const letter = (k: string) => k.length === 1 && k.toLowerCase() !== k.toUpperCase();
  const shown = (k: string) => (letter(k) && upper() ? k.toUpperCase() : k);
  let root!: HTMLDivElement;
  // The first key the arrows enter on is "a", not the one nearest to where the focus comes from.
  onMount(() => remember(`${props.fkey}-kb`, `${props.fkey}:kb:a`));
  const lastLine = (el: HTMLElement) => {
    const keys = [...root.querySelectorAll<HTMLElement>("[data-key]")];
    return el.offsetTop >= Math.max(...keys.map((k) => k.offsetTop));
  };
  return (
    <div
      ref={root}
      class="lp-kb"
      classList={{ wrap: props.wrap }}
      data-fgroup={`${props.fkey}-kb`}
      role="group"
      aria-label="Keyboard"
      onFocusIn={(e) => {
        const k = (e.target as HTMLElement).dataset.key;
        if (k) props.onFocusKey?.(k);
      }}
      onKeyDown={(e) => {
        if (e.key !== "ArrowDown" || !props.onDownOut || !(e.target instanceof HTMLElement) || !lastLine(e.target)) return;
        if (props.onDownOut()) e.preventDefault();
      }}
    >
      <For each={props.keys}>
        {(k) => (
          <button
            type="button"
            class="lp-key"
            classList={{ wide: WIDE.has(k) }}
            data-f={`${props.fkey}:kb:${k}`}
            data-key={k}
            // A held OK types on or deletes on (focus/dom.ts lets these repeat).
            data-repeat
            aria-label={NAMES[k] ?? shown(k)}
            aria-pressed={k === "shift" ? upper() : undefined}
            onClick={() => (k === "shift" ? setUpper(!upper()) : props.onKey(shown(k)))}
          >
            <Show when={k === "delete"} fallback={<Show when={k === "shift"} fallback={k === "space" ? "space" : shown(k)}><ArrowBigUp aria-hidden /></Show>}>
              <Delete aria-hidden />
            </Show>
          </button>
        )}
      </For>
      <Show when={props.echo !== undefined}>
        <span class="sr" aria-live="polite">
          {props.echo}
        </span>
      </Show>
    </div>
  );
}
