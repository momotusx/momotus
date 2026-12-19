/** The loading deck's card (plans/loading-deck-build.md 2, design/loading-ideas/deck.html): one renderer for every
 * kind, drawing the sections the core filled in one order (deck-rules.ts), a thin bar for the card's time, and a
 * crossfade from one card to the next (a cut under reduced motion: the fades run on --motion-panel). Nothing in it
 * takes the focus or a key, and it sits outside every live region: a new card is never announced. */

import { createEffect, createMemo, createSignal, For, type JSX, Match, on, onCleanup, Show, Switch } from "solid-js";
import type { DeckCard } from "../core/generated/DeckCard";
import type { DeckMap } from "../core/generated/DeckMap";
import type { DeckView } from "../core/generated/DeckView";
import { form } from "../form";
import { barShown, cardKey, leadLines, labelLeft, mapSizes, ringPath, routePath, type Section, sections } from "./deck-rules";

// The crossfade's length, as --motion-panel: the card going out is dropped after it.
const FADE_MS = 260;

type Shown = { key: string; card: DeckCard; out: boolean };

export function Deck(props: { view: DeckView | null }) {
  const [shown, setShown] = createSignal<Shown[]>([]);
  createEffect(
    on(
      () => (props.view ? cardKey(props.view) : null),
      (key) => {
        const view = props.view;
        if (!key || !view) return setShown([]);
        setShown((prev) => [...prev.filter((s) => !s.out).map((s) => ({ ...s, out: true })), { key, card: view.card, out: false }]);
        const t = setTimeout(() => setShown((prev) => prev.filter((s) => !s.out)), FADE_MS);
        onCleanup(() => clearTimeout(t));
      },
    ),
  );
  const bar = createMemo(() => (props.view && barShown(props.view) ? { key: cardKey(props.view), ms: props.view.card.dwellMs } : null));
  return (
    <div class="dk">
      <For each={shown()}>{(s) => <Card card={s.card} out={s.out} />}</For>
      <Show when={bar()} keyed>
        {(b) => (
          <div class="dk-bar" aria-hidden="true">
            <i style={{ "animation-duration": `${b.ms}ms` }} />
          </div>
        )}
      </Show>
    </div>
  );
}

function Card(props: { card: DeckCard; out: boolean }) {
  const parts = () => sections(props.card);
  const col = (list: Section[]) => <For each={list}>{(s) => <Part card={props.card} s={s} />}</For>;
  return (
    // The card going out is a picture of the one before: hidden from screen readers.
    <div class="dk-card" classList={{ out: props.out }} data-kind={props.card.kind} aria-hidden={props.out || undefined}>
      <Show when={parts().side.length} fallback={<div class="dk-col">{col(parts().main)}</div>}>
        <div class="dk-two" data-side={parts().side[0]}>
          <div class="dk-col">{col(parts().main)}</div>
          <div class="dk-col dk-side">{col(parts().side)}</div>
        </div>
      </Show>
    </div>
  );
}

function Part(props: { card: DeckCard; s: Section }): JSX.Element {
  const c = props.card;
  return (
    <Switch>
      <Match when={props.s === "eyebrow"}>
        <p class="dk-eyebrow">{c.eyebrow}</p>
      </Match>
      <Match when={props.s === "title"}>
        <p class={c.big ? "dk-big" : "dk-title"}>{c.title}</p>
      </Match>
      <Match when={props.s === "strip" && c.strip}>
        {(strip) => (
          <div class="dk-strip" aria-hidden="true">
            <For each={Array.from({ length: strip().count }, (_, i) => i === strip().index)}>{(on) => <i classList={{ on }} />}</For>
          </div>
        )}
      </Match>
      <Match when={props.s === "body"}>
        <p class="dk-body">{c.body}</p>
      </Match>
      <Match when={props.s === "scores"}>
        <div class="dk-scores">
          <For each={c.scores}>
            {(x) => (
              <div class="dk-score">
                <b>{x.value}</b>
                <span>{x.source}</span>
                <Show when={x.note}>
                  <small>{x.note}</small>
                </Show>
              </div>
            )}
          </For>
        </div>
      </Match>
      <Match when={props.s === "lines"}>
        <div class="dk-lines" classList={{ lead: leadLines(c) }}>
          <For each={c.lines}>{(line) => <p>{line.map((sp) => (sp.strong ? <b>{sp.text}</b> : sp.text))}</p>}</For>
        </div>
      </Match>
      <Match when={props.s === "chips"}>
        <div class="dk-chips">
          <For each={c.chips}>{(chip) => <span class="dk-chip">{chip}</span>}</For>
        </div>
      </Match>
      <Match when={props.s === "list" && c.list}>
        {(list) => (
          <div class="dk-list">
            <p class="dk-eyebrow">{list().heading}</p>
            <For each={list().rows}>
              {(r) => (
                <div>
                  <span>{r.text}</span>
                  <span>{r.value}</span>
                </div>
              )}
            </For>
          </div>
        )}
      </Match>
      <Match when={props.s === "facts"}>
        <dl class="dk-facts">
          <For each={c.facts}>
            {(f) => (
              <div>
                <dt>{f.label}</dt>
                <dd>{f.value}</dd>
              </div>
            )}
          </For>
        </dl>
      </Match>
      <Match when={props.s === "cover" && c.cover}>
        {(cover) => (
          <div class="dk-cover" aria-hidden="true">
            <b>{cover().title}</b>
            <span>{cover().author ?? ""}</span>
          </div>
        )}
      </Match>
      <Match when={props.s === "map" && c.map}>{(map) => <MapSvg map={map()} />}</Match>
    </Switch>
  );
}

/** The core's map: land as its integer rings, the filming place as a larger dot with a halo, the release places
 * with their numbers and the dashed route through them. Its places are named in the card's text too. */
function MapSvg(props: { map: DeckMap }) {
  const m = () => props.map;
  const size = () => mapSizes(m(), form() === "phone");
  return (
    <div class="dk-map" style={{ "aspect-ratio": `${m().w} / ${m().h}` }}>
      <svg viewBox={`${m().x} ${m().y} ${m().w} ${m().h}`} aria-hidden="true">
        <path class="dk-land" d={m().land.map(ringPath).join("")} />
        <Show when={routePath(m())}>{(d) => <path class="dk-route" d={d()} />}</Show>
        <For each={m().points}>
          {(p) => (
            <>
              <Show when={p.main}>
                <circle class="dk-halo" cx={p.x} cy={p.y} r={size().halo} />
              </Show>
              <circle class="dk-pin" classList={{ main: p.main }} cx={p.x} cy={p.y} r={p.main ? size().main : size().dot} />
              <Show when={p.label}>
                {(label) => (
                  <text
                    x={labelLeft(m(), p.x, label(), size()) ? p.x - size().dx : p.x + size().dx}
                    y={p.y - size().dy}
                    text-anchor={labelLeft(m(), p.x, label(), size()) ? "end" : undefined}
                    font-size={String(size().font)}
                  >
                    {label()}
                  </text>
                )}
              </Show>
            </>
          )}
        </For>
      </svg>
    </div>
  );
}
