/** The subtitle strip (plans/subtitle-strip.md 2, design/exploration/subtitle-picker-2026-11-30.html layout 2): along
 * the screen's foot, with the bar hidden meanwhile and the picture never dimmed.
 *
 * Row 1: Off, the languages that have files with their counts (the one on checked), All languages (the full picker,
 * for every language and the second line), then the timing stepper (0.1 s), Style and, off the TV, Close. Row 2: the
 * shown language's files as cards, best fit first, each with its fit line. A language chip with the focus shows its
 * files without turning anything on; OK on a chip turns on its best file, OK on a card that file, at once, and the
 * strip stays open. */

import BadgeCheck from "lucide-solid/icons/badge-check";
import Check from "lucide-solid/icons/check";
import ChevronRight from "lucide-solid/icons/chevron-right";
import FilePlay from "lucide-solid/icons/file-play";
import LoaderCircle from "lucide-solid/icons/loader-circle";
import Timer from "lucide-solid/icons/timer";
import TriangleAlert from "lucide-solid/icons/triangle-alert";
import Type from "lucide-solid/icons/type";
import { createEffect, createMemo, createSignal, For, on, onCleanup, onMount, Show, untrack } from "solid-js";
import type { SubtitleTrack } from "../core/generated/SubtitleTrack";
import { focusEl, pointerInUse } from "../focus/dom";
import { form } from "../form";
import { barWords } from "../lib/bar";
import { type CardPart, fileCount, fileView, languageFiles, MATCHES, optionCount, type PickerLanguage } from "../lib/subtitles";
import { closeButton, StyleRow } from "./bar-strip";
import { DelayStepper } from "./delay-stepper";
import type { Track } from "./engine";
import { Flag } from "./flags";

const names = barWords.names;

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

export function SubtitleStrip(props: {
  languages: PickerLanguage<Track>[];
  /** Row 1's languages by tag, in the order they had when the strip opened (a pick never moves a chip). */
  chips: string[];
  /** The language on now, or null for Off. */
  chosen: string | null;
  /** The core's track on, by URL; the file's track on, by id. */
  on: string | null;
  onFile: string | null;
  /** The core still asks for subtitles. */
  pending: boolean;
  notes: string[];
  timing: { value: number; set: (sec: number) => void; track: string } | null;
  style: boolean;
  toggleStyle: () => void;
  look: Parameters<typeof StyleRow>[0];
  pickOff: () => void;
  pickLanguage: (language: string) => void;
  pick: (t: SubtitleTrack) => void;
  pickFile: (id: string) => void;
  all: () => void;
  close: () => void;
  /** The strip changed its height (a wrapped row, the Style row, late cards): the lines are placed again over it. */
  onSize: () => void;
}) {
  let box: HTMLElement | undefined;
  onMount(() => {
    const sizes = new ResizeObserver(() => props.onSize());
    if (box) sizes.observe(box);
    onCleanup(() => sizes.disconnect());
  });
  const byTag = createMemo(() => new Map(props.languages.map((l) => [l.language, l])));
  // The language whose files row 2 shows: the one on, then the one a chip's focus shows.
  const [shown, setShown] = createSignal(untrack(() => props.chosen));
  // A pick shows its language; a late one (the core's start pick, the quick swap) never takes the row from a language
  // the viewer is looking at.
  // The language on before this change, kept here: `on` with `defer` hands its first run no previous value.
  let was = untrack(() => props.chosen);
  createEffect(
    on(
      () => props.chosen,
      (c) => {
        if (c && (!shown() || shown() === was)) setShown(c);
        was = c;
      },
    ),
  );
  const lang = () => byTag().get(shown() ?? "") ?? byTag().get(props.chosen ?? "") ?? byTag().get(props.chips[0] ?? "") ?? null;
  // Another language's files start at their first card.
  createEffect(on(() => lang()?.language, () => cards && (cards.scrollLeft = 0), { defer: true }));
  /** A language chip's press: the one on, or one whose files are not shown yet, shows its files (a pointer gives no
   * focus first on every browser); one already shown turns on its best file, as OK after its focus does on a remote. */
  const pressChip = (tag: string) => {
    if (props.chosen === tag || lang()?.language !== tag) return setShown(tag);
    props.pickLanguage(tag);
  };
  // Cards go by key (a file's id, a track's URL), so a late addon adds cards without rebuilding the one in focus.
  const files = createMemo(() => {
    const l = lang();
    return new Map((l ? languageFiles(l) : []).map((f) => ["file" in f ? `file:${f.file.id}` : f.track.url, f] as const));
  });
  let cards: HTMLDivElement | undefined;
  let chipRow: HTMLDivElement | undefined;
  let styleRow: HTMLDivElement | undefined;
  // A mouse wheel scrolls a row sideways, as a trackpad already does.
  const wheel = (e: WheelEvent & { currentTarget: HTMLElement }) => {
    const el = e.currentTarget;
    if (Math.abs(e.deltaY) <= Math.abs(e.deltaX) || el.scrollWidth <= el.clientWidth) return;
    e.preventDefault();
    el.scrollLeft += e.deltaY;
  };
  const stops = (row: Element) => [...row.querySelectorAll<HTMLElement>("[data-f]")].filter((el) => !(el as HTMLButtonElement).disabled && el.offsetWidth > 0);
  /** The strip's own D-pad (plans/subtitle-strip.md 2). Left and Right walk a row in its order, wherever a wrapped line
   * put a control (QA r5 R5-3), and stop at its ends, held keys included. Down from row 1 lands on the shown language's
   * playing file, else its first; Up from a card on that language's chip. Up from row 1 reaches Style's row only while
   * it is open, Down from it comes back to Style. Nothing else leaves the strip: Back closes it. */
  const keys = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || !e.key.startsWith("Arrow")) return;
    const at = document.activeElement as HTMLElement | null;
    const row = at?.closest<HTMLElement>(".ss1, .sscards, .ssstyle");
    if (!at || !row) return;
    e.preventDefault();
    const go = (el: HTMLElement | null | undefined) => el && focusEl(el);
    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      const list = stops(row);
      const i = list.indexOf(at);
      if (i >= 0) go(list[i + (e.key === "ArrowLeft" ? -1 : 1)]);
    } else if (row.matches(".sscards")) {
      if (e.key === "ArrowUp") go(chipRow?.querySelector<HTMLElement>(".chip3.shown") ?? chipRow?.querySelector<HTMLElement>('.chip3[aria-pressed="true"]'));
    } else if (row.matches(".ss1")) {
      if (e.key === "ArrowDown") go(cards?.querySelector<HTMLElement>('.sscard[aria-pressed="true"]') ?? cards?.querySelector<HTMLElement>(".sscard"));
      else if (styleRow) go(stops(styleRow)[0]);
    } else if (e.key === "ArrowDown") go(chipRow?.parentElement?.querySelector<HTMLElement>('[data-f="strip:style"]'));
  };

  const allChip = () => (
    <button class="chip3 ghost" data-f="strip:all" onClick={() => props.all()}>
      <span class="cl">{barWords.allLanguages}</span>
      <ChevronRight aria-hidden />
    </button>
  );

  const cardsId = "subtitle-files";
  return (
    <section ref={box} class="sstrip" aria-label={names.subtitles} data-fgroup="sstrip" onKeyDown={keys}>
      <Show when={props.style}>
        <div class="ssstyle" ref={styleRow}>
          <StyleRow {...props.look} />
        </div>
      </Show>
      <div class="ss1">
        {/* The tools first, one or two presses from the chosen language (Left from its chip passes Off). */}
        <div class="sstools">
          <Show when={props.timing}>{(d) => <DelayStepper value={d().value} set={d().set} track={d().track} plain />}</Show>
          <button class="chip3 ghost sty" data-f="strip:style" aria-label={barWords.style} aria-expanded={props.style} onClick={() => props.toggleStyle()}>
            <Type aria-hidden />
            <span class="cl">{barWords.style}</span>
          </button>
        </div>
        <div class="sschips" ref={chipRow} role="group" aria-label={names.subtitleLanguage} data-fgroup="sschips" data-hscroll="48" onWheel={wheel}>
          <button class="chip3" aria-pressed={props.chosen === null} data-f="strip:sub:off" onClick={() => props.pickOff()}>
            <svg class="fs" viewBox="0 0 26 26" aria-hidden="true">
              <circle cx="13" cy="13" r="12" fill="none" stroke="currentColor" stroke-opacity=".3" stroke-width="2" />
            </svg>
            <span class="cl">{barWords.off}</span>
          </button>
          <For each={props.chips}>
            {(tag) => {
              const l = () => byTag().get(tag);
              return (
                <Show when={l()}>
                  {(x) => (
                    <button
                      class="chip3"
                      classList={{ shown: lang()?.language === tag }}
                      aria-pressed={props.chosen === tag}
                      aria-controls={cardsId}
                      aria-label={`${x().name}, ${fileCount(optionCount(x()))}`}
                      data-f={`strip:sub:${tag}`}
                      onClick={() => pressChip(tag)}
                      // The keys' focus shows its files; a pointer's press does that itself (pressChip), so a tap never applies.
                      onFocus={() => !pointerInUse() && setShown(tag)}
                    >
                      <Flag language={tag} />
                      <span class="cl">{x().name}</span>
                      <span class="ct num">{optionCount(x())}</span>
                    </button>
                  )}
                </Show>
              );
            }}
          </For>
          {/* After the languages, wrapping with them; a phone sideways keeps it whole beside its scrolling chips. */}
          <Show when={form() !== "phone"}>{allChip()}</Show>
        </div>
        <div class="sstail">
          <Show when={form() === "phone"}>{allChip()}</Show>
          <Show when={form() !== "tv"}>{closeButton(props.close)}</Show>
        </div>
      </div>
      {/* One status line, mounted from the start: only its words change (still searching, none found). */}
      <p class="sr" role="status">
        {files().size ? "" : props.pending ? barWords.stillSearching : barWords.noneFound}
      </p>
      <Show
        when={files().size}
        fallback={
          <div class="ss2 ssempty">
            <Show when={props.pending} fallback={<p>{barWords.noneFound}</p>}>
              <p>
                <LoaderCircle class="spin" aria-hidden />
                {barWords.stillSearching}
              </p>
            </Show>
            <For each={props.notes}>{(n) => <p class="ssnote">{n}</p>}</For>
          </div>
        }
      >
        <div
          class="ss2 sscards"
          ref={cards}
          id={cardsId}
          role="group"
          aria-label={names.files.replace("{language}", lang()?.name ?? "")}
          data-fgroup="sscards"
          data-hscroll="96"
          onWheel={wheel}
        >
          <For each={[...files().keys()]}>
            {(key) => {
              const f = () => files().get(key);
              const view = () => {
                const x = f();
                return x ? fileView(x, lang()?.name ?? "") : { name: "", parts: [] };
              };
              const on = () => {
                const x = f();
                return !!x && ("file" in x ? props.onFile === x.file.id : props.on === x.track.url);
              };
              return (
                <button
                  class="sscard"
                  classList={{ on: on() }}
                  aria-pressed={on()}
                  aria-label={[view().name, ...view().parts.map((p) => p.text)].join(", ")}
                  data-f={`card:${key}`}
                  onClick={() => {
                    const x = f();
                    if (x) "file" in x ? props.pickFile(x.file.id) : props.pick(x.track);
                  }}
                >
                  <b class="nm">{view().name}</b>
                  <PartsLine parts={view().parts} />
                  <Check class="ck" aria-hidden />
                </button>
              );
            }}
          </For>
        </div>
      </Show>
    </section>
  );
}

/** Where the focus lands as the strip opens: the playing file's card, else the checked chip, else Off. */
export const subsEntry = () =>
  document.querySelector<HTMLElement>('.sstrip .sscard[aria-pressed="true"]') ??
  document.querySelector<HTMLElement>('.sstrip .chip3[aria-pressed="true"]') ??
  document.querySelector<HTMLElement>(".sstrip [data-f]");
