/** The subtitle Timing row, as Stremio's stepper (lib/delay.ts): minus, the
 * value, plus, and a Reset by the label while it is away from its rest (the
 * track's automatic timing, else 0); a tap on the value resets too. Under it,
 * while the automatic timing is drawn, one quiet line with Use original timing
 * (plans/2026-12-08-subtitle-auto-timing.md section 6). A press is 0.1 s;
 * held, it repeats and speeds up. On TV the value takes the focus and the
 * remote's held Left and Right move it by the same rules. */

import Minus from "lucide-solid/icons/minus";
import Plus from "lucide-solid/icons/plus";
import { createEffect, createMemo, createSignal, on, onCleanup, Show } from "solid-js";
import { form } from "../form";
import { DELAY_STEP, delayText, delayWords, hold, nudge } from "../lib/delay";
import { choiceWords } from "../lib/words";

const bar = choiceWords.player.bar;

/** One line's timing as the player hands it over: `atRest` says the drawn pair is where `reset` returns (it sends the
 * rest pair at once), `automatic` that the rest is the track's automatic timing, `note` the quiet line while it is
 * drawn. */
export type Timing = {
  value: number;
  set: (sec: number) => void;
  track: string;
  atRest: boolean;
  automatic: boolean;
  reset: () => void;
  note: { text: string; original: () => void } | null;
};

/** `track` names the track the value is for: a new one ends a hold under way. `plain`: minus, the value and plus are
 * each a focus stop on TV too, and the arrows only move the focus, and no quiet line shows (the subtitle strip's row,
 * plans/subtitle-strip.md 2). */
export function DelayStepper(props: Timing & { plain?: boolean }) {
  const tv = () => form() === "tv" && !props.plain;
  const step = (by: number) => props.set(nudge(props.value, by));
  const away = () => !props.atRest;
  let val!: HTMLButtonElement;
  // Reset leaves with the rest it made: the focus it held moves to the value.
  // Reset and Use original timing leave under the focus: it lands on the value.
  const leave = (e: MouseEvent, act: () => void) => {
    const held = e.currentTarget === document.activeElement;
    act();
    if (held) val.focus();
  };
  const reset = (e: MouseEvent) => leave(e, props.reset);

  // One hold at a time, on the button it began on (its blur ends it, not the
  // blur a press on another button causes); another track or a lost pointer ends it too.
  const rule = hold(step);
  let holder: EventTarget | null = null;
  const [holding, setHolding] = createSignal(false);
  const stop = (single: boolean) => {
    rule.stop(single);
    setHolding(false);
  };
  const start = (d: number, el: EventTarget | null) => {
    holder = el;
    setHolding(true);
    rule.start(d);
  };
  // A memo, so a new value for the same track (each tick) is no change of track.
  const track = createMemo(() => props.track);
  createEffect(on(track, () => stop(false), { defer: true }));
  onCleanup(() => rule.stop(false));
  // A screen reader hears the value once it settles, not every tick of a hold.
  const spoken = createMemo<string>((was) => (holding() ? was : delayWords(props.value)), delayWords(props.value));

  /** Minus or plus: the pointer and Enter or Space hold by the stepper's rules (not the
   * system's key repeat); a click with no press behind it (a screen reader's) is one step. */
  const blur = (e: FocusEvent) => e.currentTarget === holder && stop(false);
  const holds = (d: number) => ({
    onPointerDown: (e: PointerEvent & { currentTarget: HTMLElement }) => {
      if (e.button !== 0) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      start(d, e.currentTarget);
    },
    onPointerUp: () => stop(true),
    onPointerCancel: () => stop(false),
    onLostPointerCapture: () => stop(false),
    onContextMenu: (e: MouseEvent) => e.preventDefault(),
    onKeyDown: (e: KeyboardEvent) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      if (!e.repeat) start(d, e.currentTarget);
    },
    onKeyUp: (e: KeyboardEvent) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      stop(true);
    },
    onBlur: blur,
    onClick: (e: MouseEvent) => e.detail === 0 && step(d * DELAY_STEP),
  });

  return (
    <>
      <div class="sub-delay" role="group" aria-label="Subtitle timing">
        <span>Timing</span>
        {/* By the label, so minus and plus stay put while it comes and goes. */}
        <Show when={away()}>
          <button
            class="sub-reset"
            data-f="sub:reset"
            aria-description={props.automatic ? bar.names.resetsToAutomatic : bar.names.resetsToZero}
            onClick={reset}
          >
            Reset
          </button>
        </Show>
        {/* On TV the value holds the focus; these stay for a pointer remote. */}
        <button class="sub-step" data-f={tv() ? undefined : "sub:earlier"} tabIndex={tv() ? -1 : undefined} aria-label="Minus 0.1 seconds" {...holds(-1)}>
          <Minus aria-hidden />
        </button>
        <button
          ref={val}
          class="sub-val num"
          data-f="sub:delay"
          aria-label={away() ? `${delayWords(props.value)}, ${bar.names.pressToReset}` : delayWords(props.value)}
          onClick={() => away() && props.reset()}
          onKeyDown={(e) => {
            if (!tv() || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
            e.preventDefault();
            if (!e.repeat) start(e.key === "ArrowLeft" ? -1 : 1, e.currentTarget);
          }}
          onKeyUp={(e) => {
            if (!tv() || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
            e.preventDefault();
            stop(true);
          }}
          onBlur={blur}
        >
          {delayText(props.value)}
        </button>
        <button class="sub-step" data-f={tv() ? undefined : "sub:later"} tabIndex={tv() ? -1 : undefined} aria-label="Plus 0.1 seconds" {...holds(1)}>
          <Plus aria-hidden />
        </button>
        <span class="sr" aria-live="polite">
          {spoken()}
        </span>
      </div>
      <Show when={!props.plain && props.note}>
        {(note) => (
          <p class="sub-auto">
            <span>{note().text}</span>
            <button class="sub-orig" data-f="sub:original" onClick={(e) => leave(e, note().original)}>
              {bar.useOriginal}
            </button>
          </p>
        )}
      </Show>
    </>
  );
}
