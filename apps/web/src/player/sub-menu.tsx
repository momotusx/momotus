/** The C3 subtitle menu (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2, the design page's Round 3 C3): a
 * glass panel anchored over the Subtitles pill on every form, the bar still in sight under it.
 *
 * A search field, Off, then every language with subtitles; a language opens its files in place (one open at a time),
 * one line each with its badges, a check on the file on. The foot: the 0.1 s timing, Style (Size, Position), Second
 * line and All subtitle options (the full picker). OK on a file turns it on and the menu stays. The keys (2.2.6): Up and
 * Down by row, Up from the first row to the field (OK there opens the keyboard on TV), Down from the last row into the
 * foot, Left and Right along it; Back closes an open language, then the menu (player.tsx stepBack). */

import BadgeCheck from "lucide-solid/icons/badge-check";
import Check from "lucide-solid/icons/check";
import ChevronDown from "lucide-solid/icons/chevron-down";
import ChevronRight from "lucide-solid/icons/chevron-right";
import ChevronUp from "lucide-solid/icons/chevron-up";
import Clapperboard from "lucide-solid/icons/clapperboard";
import LoaderCircle from "lucide-solid/icons/loader-circle";
import Search from "lucide-solid/icons/search";
import Timer from "lucide-solid/icons/timer";
import Type from "lucide-solid/icons/type";
import Users from "lucide-solid/icons/users";
import { createEffect, createMemo, createSignal, For, on, Show } from "solid-js";
import type { SubtitleTrack } from "../core/generated/SubtitleTrack";
import { focusEl } from "../focus/dom";
import { form } from "../form";
import { barWords } from "../lib/bar";
import { choiceWords } from "../lib/words";
import { type Badge, fileBadges, menuState, menuWords, searchHint, searchLanguages, spokenFile, trackBadges } from "../lib/sub-menu";
import { fileCount, fileView, languageFiles, optionCount, type PickerLanguage } from "../lib/subtitles";
import { closeButton, StyleRow } from "./bar-strip";
import { DelayStepper, type Timing } from "./delay-stepper";
import type { Track } from "./engine";
import { Flag } from "./flags";

const names = barWords.names;
const BADGE_ICON = { match: BadgeCheck, fit: Users, source: Clapperboard, time: Timer, tag: null } as const;

function BadgeChip(props: { badge: Badge }) {
  const Icon = BADGE_ICON[props.badge.kind];
  return (
    <span class={`smb ${props.badge.kind}`}>
      {Icon ? <Icon aria-hidden /> : null}
      {props.badge.text}
    </span>
  );
}

export function SubtitleMenu(props: {
  /** Every language with subtitles, in the menu's order (lib/sub-menu.ts menuLanguages). */
  languages: PickerLanguage<Track>[];
  /** The language on now, or null for Off. */
  chosen: string | null;
  on: string | null;
  onFile: string | null;
  pending: boolean;
  notes: string[];
  timing: Timing | null;
  /** The language open in place (player.tsx keeps it, so Back closes it first). */
  open: string | null;
  setOpen: (language: string | null) => void;
  style: boolean;
  toggleStyle: () => void;
  look: Parameters<typeof StyleRow>[0];
  /** The second line's value ("Off", or its language) and the full picker on its Second line tab. */
  second: string;
  openSecond: () => void;
  all: () => void;
  pickOff: () => void;
  pick: (t: SubtitleTrack) => void;
  pickFile: (id: string) => void;
  close: () => void;
}) {
  let box!: HTMLElement;
  let field: HTMLInputElement | undefined;
  const [typed, setTyped] = createSignal("");
  // On TV the field takes the focus without the keyboard; OK opens it (2.2.6).
  const [editing, setEditing] = createSignal(form() !== "tv");
  const state = () => menuState(props.languages.length, props.pending);
  const shown = createMemo(() => searchLanguages(props.languages, typed()));
  // A search that leaves one language opens it (2.2.1), once per query: a new track or a pick never reopens one the
  // viewer closed.
  createEffect(
    on(typed, (t) => {
      const s = shown();
      if (t.trim() && s.length === 1 && s[0]) props.setOpen(s[0].language);
    }, { defer: true }),
  );
  // A language the search hid is closed too: Back never closes something out of sight.
  createEffect(on(shown, (s) => props.open && !s.some((l) => l.language === props.open) && props.setOpen(null)));

  const stops = (sel: string) => [...box.querySelectorAll<HTMLElement>(sel)].filter((el) => !(el as HTMLButtonElement).disabled && el.offsetWidth > 0);
  // OK on the TV field blurs and refocuses it to raise the keyboard: that blur must not end the editing it starts.
  let refocusing = false;
  const keys = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey) return;
    const at = document.activeElement as HTMLElement | null;
    if (!at) return;
    if (at === field && e.key === "Enter" && !editing()) {
      e.preventDefault();
      setEditing(true);
      // Again, now editable: a TV's own keyboard opens on an editable field's focus.
      refocusing = true;
      field.blur();
      field.focus();
      refocusing = false;
      return;
    }
    if (!e.key.startsWith("Arrow")) return;
    // Top to bottom: the list, Style's row while open, the foot.
    const rows = stops(".smlist [data-f]");
    const style = stops(".smstyle [data-f]");
    const foot = stops(".smfoot [data-f]");
    const go = (el: HTMLElement | null | undefined) => {
      e.preventDefault();
      if (el) {
        focusEl(el);
        el.scrollIntoView({ block: "nearest" });
      }
    };
    if (at === field) {
      if (e.key === "ArrowDown") go(rows[0] ?? style[0] ?? foot[0]);
      else if (e.key === "ArrowUp") e.preventDefault();
      return;
    }
    const r = rows.indexOf(at);
    if (r >= 0) {
      if (e.key === "ArrowDown") go(rows[r + 1] ?? style[0] ?? foot[0]);
      else if (e.key === "ArrowUp") go(rows[r - 1] ?? field);
      else e.preventDefault();
      return;
    }
    const line = style.includes(at) ? style : foot;
    const f = line.indexOf(at);
    if (f < 0) return;
    if (e.key === "ArrowLeft") go(line[f - 1]);
    else if (e.key === "ArrowRight") go(line[f + 1]);
    else if (e.key === "ArrowUp") go(line === foot ? (style[0] ?? rows[rows.length - 1]) : (rows[rows.length - 1] ?? field));
    else if (e.key === "ArrowDown" && line === style) go(foot[0]);
    else e.preventDefault();
  };

  const toggle = (tag: string) => props.setOpen(props.open === tag ? null : tag);
  return (
    <section ref={box} class="smenu" role="dialog" aria-label={names.subtitles} data-fgroup="smenu" onKeyDown={keys}>
      <Show when={state() === "list"}>
        <label class="smsearch">
          <Search aria-hidden />
          <input
            ref={field}
            type="search"
            data-f="menu:search"
            placeholder={searchHint(props.languages.length)}
            aria-label={searchHint(props.languages.length)}
            readOnly={!editing()}
            value={typed()}
            onInput={(e) => setTyped(e.currentTarget.value)}
            // Leaving the field ends editing on TV: the next arrow moves the focus again.
            onBlur={() => !refocusing && form() === "tv" && setEditing(false)}
            autocomplete="off"
            spellcheck={false}
          />
        </label>
      </Show>
      <div class="smlist" data-vscroll>
        <button class="smrow" aria-pressed={props.chosen === null} data-f="menu:off" onClick={() => props.pickOff()}>
          <span class="smfl" />
          <span class="smn">{barWords.off}</span>
          <Check class="ck" aria-hidden />
        </button>
        {/* One status line, mounted from the start: only its words change. */}
        <p class="sr" role="status">
          {state() === "looking" ? menuWords.stillLooking : state() === "none" ? menuWords.none : shown().length ? "" : menuWords.noMatch}
        </p>
        <Show when={state() !== "list"}>
          <p class="smstate">
            <Show when={state() === "looking"}>
              <LoaderCircle class="spin" aria-hidden />
            </Show>
            {state() === "looking" ? menuWords.stillLooking : menuWords.none}
          </p>
          <For each={props.notes}>{(n) => <p class="smstate note">{n}</p>}</For>
        </Show>
        <Show when={state() === "list" && !shown().length}>
          <p class="smstate">{menuWords.noMatch}</p>
        </Show>
        <For each={shown()}>
          {(l) => {
            const open = () => props.open === l.language;
            const isOn = () => props.chosen === l.language;
            const files = createMemo(() => languageFiles(l));
            return (
              <>
                <button
                  class="smrow lang"
                  classList={{ open: open(), on: isOn() }}
                  aria-expanded={open()}
                  aria-current={isOn() || undefined}
                  aria-label={`${l.name}, ${fileCount(optionCount(l))}`}
                  data-f={`menu:lang:${l.language}`}
                  onClick={() => toggle(l.language)}
                >
                  <Flag language={l.language} />
                  <span class="smn">{l.name}</span>
                  <span class="smct num">{optionCount(l)}</span>
                  <span class="smsp" />
                  <Show when={isOn() && !open()}>
                    <Check class="ck on" aria-hidden />
                  </Show>
                  {open() ? <ChevronUp class="chev" aria-hidden /> : <ChevronDown class="chev" aria-hidden />}
                </button>
                <Show when={open()}>
                  <div class="smfiles" role="group" aria-label={names.files.replace("{language}", l.name)}>
                    <For each={files()}>
                      {(f) => {
                        const view = () => fileView(f, l.name);
                        const badges = () => ("file" in f ? fileBadges(f.file) : trackBadges(f.track));
                        const on = () => ("file" in f ? props.onFile === f.file.id : props.on === f.track.url);
                        return (
                          <button
                            class="smrow file"
                            aria-pressed={on()}
                            aria-label={spokenFile(view().name, badges())}
                            data-f={`menu:file:${"file" in f ? `file:${f.file.id}` : f.track.url}`}
                            onClick={() => ("file" in f ? props.pickFile(f.file.id) : props.pick(f.track))}
                          >
                            <span class="smn">{view().name}</span>
                            <span class="smbs">
                              <For each={badges()}>{(b) => <BadgeChip badge={b} />}</For>
                            </span>
                            <Check class="ck" aria-hidden />
                          </button>
                        );
                      }}
                    </For>
                  </div>
                </Show>
              </>
            );
          }}
        </For>
      </div>
      <Show when={props.style}>
        <div class="smstyle">
          <StyleRow {...props.look} />
        </div>
      </Show>
      <div class="smfoot">
        <Show when={props.timing}>{(d) => <DelayStepper {...d()} plain />}</Show>
        <button class="smf" data-f="strip:style" aria-expanded={props.style} onClick={() => props.toggleStyle()}>
          <Type aria-hidden />
          {barWords.style}
        </button>
        <button class="smf" data-f="menu:second" onClick={() => props.openSecond()}>
          {choiceWords.player.secondLine}: {props.second}
          <ChevronRight aria-hidden />
        </button>
        <button class="smf" data-f="strip:all" onClick={() => props.all()}>
          {menuWords.allOptions}
          <ChevronRight aria-hidden />
        </button>
        <Show when={form() !== "tv"}>{closeButton(props.close)}</Show>
      </div>
    </section>
  );
}

/** Where the focus lands as the menu opens (2.2.6, 2.2.9): the file on (its language open), else Off. */
export const menuEntry = () =>
  document.querySelector<HTMLElement>('.smenu .smrow.file[aria-pressed="true"]') ?? document.querySelector<HTMLElement>('.smenu [data-f="menu:off"]');
