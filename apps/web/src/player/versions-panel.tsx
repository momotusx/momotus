/** The B11 versions panel (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3, the design page's Round 3 B11): every
 * in-player way into versions opens it over the paused film, a glass panel at the right with the film in sight.
 *
 * Filters on top (All, the qualities, Direct links), each with its count, switched on OK; then a column header and one
 * line per version in fixed columns that never wrap; the size filter's foot under them. It opens on the playing
 * quality's filter with the focus on the playing row. Keys (2.3.5): Up from the first row to the filters, Left and
 * Right along them, Down past the last row to Show them; OK on a row plays it; Back closes (player.tsx). */

import Check from "lucide-solid/icons/check";
import CircleCheck from "lucide-solid/icons/circle-check";
import Eye from "lucide-solid/icons/eye";
import EyeOff from "lucide-solid/icons/eye-off";
import OctagonAlert from "lucide-solid/icons/octagon-alert";
import TriangleAlert from "lucide-solid/icons/triangle-alert";
import X from "lucide-solid/icons/x";
import Zap from "lucide-solid/icons/zap";
import { createEffect, createSignal, For, on, onMount, Show } from "solid-js";
import { Dynamic } from "solid-js/web";
import { prefsView, showLarger } from "../core/client";
import type { VersionRow } from "../core/generated/VersionRow";
import type { VersionsSnapshot } from "../core/generated/VersionsSnapshot";
import { focusEl } from "../focus/dom";
import { form } from "../form";
import { bytes } from "../lib/format";
import { emptiedLine, type Filter, filterRows, footLine, holdOrder, openFilter, panelFilters, sharedBy, showingLine } from "../lib/versions-panel";
import { choiceWords, languageName, lineWords, qualityCell, qualityText, versionsWords } from "../lib/words";

const page = choiceWords.page;
const TONE = { ok: Zap, warn: TriangleAlert, bad: OctagonAlert };

/** The Show them button under a list (the foot) or in a filter the size filter emptied; none from an older core,
 * which sends no `showingLarger` and has no `showLarger` command. */
export function ShowThem(props: { at: string; snap: Pick<VersionsSnapshot, "showingLarger"> | null }) {
  return (
    <Show when={props.snap?.showingLarger !== undefined}>
      <button class="btn vpshow" data-f={`larger:${props.at}`} onClick={() => void showLarger(true)?.catch(() => undefined)}>
        {page.larger.show}
      </button>
    </Show>
  );
}

/** The size filter's foot (2.4.6): every versions list shows it while the filter left a version out, with Show them;
 * once they are listed (`showingLarger`), the cap with Hide them in its place. */
export function LargerFoot(props: { snap: Pick<VersionsSnapshot, "largerHidden" | "showingLarger"> | null; at: string }) {
  const prefs = prefsView();
  const hidden = () => footLine(props.snap?.largerHidden);
  const showing = () => !hidden() && showingLine(props.snap?.showingLarger, prefs.state.data?.streams.hideOverBytes);
  return (
    <Show when={hidden() ?? showing()}>
      {(l) => (
        <div class="vpfoot" role="group" aria-label={l()}>
          <span class="vpfl">
            <Show when={showing()} fallback={<EyeOff aria-hidden />}>
              <Eye aria-hidden />
            </Show>
            {l()}
          </span>
          <Show when={showing()} fallback={<ShowThem at={props.at} snap={props.snap} />}>
            <button class="btn vpshow" data-f={`larger:${props.at}`} onClick={() => void showLarger(false)?.catch(() => undefined)}>
              {page.larger.hide}
            </button>
          </Show>
        </div>
      )}
    </Show>
  );
}

export function VersionsPanel(props: { snap: VersionsSnapshot | null; playing: string | null; name: string | null; onPlay: (key: string) => void; onClose: () => void }) {
  let box!: HTMLElement;
  // The filter it opens on, read once the list has rows: the playing quality's, else All (2.3.3).
  const [chosen, setChosen] = createSignal<Filter | null>(null);
  const filter = (): Filter => chosen() ?? (props.snap ? openFilter(props.snap, props.playing) : "all");
  createEffect(on(() => !!props.snap?.rows.length, (has) => has && chosen() === null && setChosen(openFilter(props.snap as VersionsSnapshot, props.playing))));
  const filters = () => (props.snap ? panelFilters(props.snap) : []);
  const seen: string[] = [];
  const rows = () => (props.snap ? holdOrder(filterRows(props.snap, filter()), seen) : []);
  const emptied = () => (props.snap ? emptiedLine(props.snap, filter()) : null);
  const status = () => {
    const s = props.snap;
    if (!s || (!s.rows.length && !s.done)) return versionsWords.finding;
    return s.pendingAddons.length || s.slowAddons.length ? versionsWords.slow : "";
  };

  const at = (sel: string) => box.querySelector<HTMLElement>(sel);
  const stops = (sel: string) => [...box.querySelectorAll<HTMLElement>(sel)].filter((el) => !(el as HTMLButtonElement).disabled && el.offsetWidth > 0);
  // Opens on the playing row, else the first, else the chosen filter.
  const entry = () => at(".vprow.playing") ?? at(".vprow") ?? at('.vpf [aria-pressed="true"]');
  onMount(() => queueMicrotask(() => entry()?.focus({ preventScroll: false })));
  // A live snapshot redraws chips and rows (and turns Show them into Hide them), and a redrawn button takes the focus
  // with it: it goes back to the same key, else to the size filter's other button when that had it, else to the entry
  // (rows that arrive after the open too). At once, in the same update: the app's own focus keeper (focus/dom.ts) runs
  // after it and would put it on a neighbour instead.
  let kept: HTMLElement | undefined;
  const same = (f: string | undefined) => (f ? (at(`[data-f="${CSS.escape(f)}"]`) ?? (f.startsWith("larger:") ? at("[data-f^='larger:']") : null)) : null);
  createEffect(
    on(
      () => [filters(), rows(), props.snap?.showingLarger],
      () => ((kept && !kept.isConnected) || !box.contains(document.activeElement)) && (same(kept?.dataset.f) ?? entry())?.focus(),
      { defer: true },
    ),
  );

  const keys = (e: KeyboardEvent) => {
    if (e.defaultPrevented || e.altKey || e.ctrlKey || e.metaKey || !e.key.startsWith("Arrow")) return;
    const el = document.activeElement as HTMLElement | null;
    if (!el) return;
    const fs = stops(".vpf [data-f]");
    const list = stops(".vplist [data-f]");
    const foot = stops(".vpfoot [data-f], .vphead [data-f]");
    const go = (to: HTMLElement | null | undefined) => {
      e.preventDefault();
      if (to) {
        focusEl(to);
        to.scrollIntoView({ block: "nearest" });
      }
    };
    const f = fs.indexOf(el);
    if (f >= 0) {
      if (e.key === "ArrowLeft") go(fs[f - 1]);
      else if (e.key === "ArrowRight") go(fs[f + 1]);
      else if (e.key === "ArrowDown") go(list[0] ?? foot[0]);
      else e.preventDefault();
      return;
    }
    const r = list.indexOf(el);
    if (r >= 0) {
      if (e.key === "ArrowUp") go(list[r - 1] ?? at('.vpf [aria-pressed="true"]'));
      else if (e.key === "ArrowDown") go(list[r + 1] ?? foot[0]);
      else e.preventDefault();
      return;
    }
    if (foot.includes(el) && e.key === "ArrowUp") go(list[list.length - 1] ?? fs[0]);
    else if (foot.includes(el)) e.preventDefault();
  };

  const cols = page.columns;
  return (
    <div class="vpanel-scr" onClick={(e) => e.target === e.currentTarget && props.onClose()}>
      <section ref={box} class="vpanel" role="dialog" aria-modal="true" aria-labelledby="vp-h" data-fgroup="vpanel" onKeyDown={keys} onFocusIn={(e) => (kept = e.target as HTMLElement)}>
        <header class="vphead">
          <h2 id="vp-h">{choiceWords.player.bar.names.versions}</h2>
          <Show when={props.name}>{(n) => <span class="vpname">{n()}</span>}</Show>
          <span class="vpsp" />
          <Show when={form() !== "tv"}>
            <button class="qb" data-f="vpanel:close" aria-label={choiceWords.player.bar.close} title={choiceWords.player.bar.close} onClick={() => props.onClose()}>
              <X aria-hidden />
            </button>
          </Show>
        </header>
        <div class="vpf" role="group" aria-label={choiceWords.kind.label}>
          <For each={filters()}>
            {(c) => (
              <>
                <Show when={c.id === "direct"}>
                  <span class="vpdiv" aria-hidden="true" />
                </Show>
                <button class="chip3" aria-pressed={filter() === c.id} aria-label={c.a11y} disabled={c.dim} data-f={`vpf:${c.id}`} onClick={() => setChosen(c.id)}>
                  {c.label}
                  <span class="n num">{c.count.toLocaleString("en-US")}</span>
                </button>
              </>
            )}
          </For>
        </div>
        <p class="vpstatus" role="status">
          {status()}
        </p>
        <div class="vpcols" aria-hidden="true">
          <span>{cols.features}</span>
          <span class="r">{cols.sharedBy}</span>
          <span>{cols.starts}</span>
          <span class="r">{cols.size}</span>
          <span />
        </div>
        <div class="vplist" role="list" data-vscroll>
          <For each={rows()}>{(r) => <PanelRow row={r} playing={r.key === props.playing} play={props.onPlay} />}</For>
          <Show when={emptied()}>
            {(line) => (
              <div class="vpempty">
                <p>{line()}</p>
                <ShowThem at="emptied" snap={props.snap ?? null} />
              </div>
            )}
          </Show>
        </div>
        <LargerFoot snap={props.snap} at="panel" />
      </section>
    </div>
  );
}

function PanelRow(props: { row: VersionRow; playing: boolean; play: (key: string) => void }) {
  const r = () => props.row;
  const line = () => (r().onDevice ? { tone: "ok" as const, text: r().onDevice as string } : lineWords(r().line));
  const shared = () => sharedBy(r());
  const other = () => (r().group === "otherLanguages" ? r().languages.map(languageName).join(", ") : "");
  const spoken = () =>
    [
      `${qualityText(r().quality)}${r().features.length ? ` ${r().features.join(" ")}` : ""}`,
      r().pick ? page.bestPick : null,
      other() || null,
      shared().spoken,
      line().text,
      r().sizeBytes ? bytes(r().sizeBytes as number) : null,
      props.playing ? page.playing : null,
    ]
      .filter(Boolean)
      .join(", ");
  return (
    <div role="listitem">
      <button class="vprow" classList={{ playing: props.playing }} aria-label={spoken()} data-f={`v:${r().key}`} onClick={() => props.play(r().key)}>
        <span class="vpb">
          <Show when={qualityCell(r().quality)}>{(q) => <span class="vbd q">{q()}</span>}</Show>
          <For each={r().features}>{(f) => <span class="vbd">{f}</span>}</For>
          <Show when={other()}>{(l) => <span class="vbd lang">{l()}</span>}</Show>
          <Show when={r().pick}>
            <span class="tagb">{page.bestPick}</span>
          </Show>
        </span>
        <span class="r num">{shared().text}</span>
        <span class={`vpst ${line().tone}`}>
          <Dynamic component={r().onDevice ? CircleCheck : TONE[line().tone]} aria-hidden />
          <span>{line().text}</span>
        </span>
        <span class="r num sz">{r().sizeBytes ? bytes(r().sizeBytes as number) : ""}</span>
        <span class="vpon">
          <Show when={props.playing}>
            <Check aria-hidden />
            {page.playing}
          </Show>
        </span>
      </button>
    </div>
  );
}
