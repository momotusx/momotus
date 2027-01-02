import { createSignal } from "solid-js";
import type { Tile } from "../core/generated/Tile";
import { coreInPage } from "./page";

const KEY = "mq.posterScores";

const kept = (): boolean => {
  try {
    return localStorage.getItem(KEY) === "on";
  } catch {
    return false;
  }
};

const [on, setOn] = createSignal(!coreInPage() || kept());

/** Rows draw the cover with its scores in it. The page build starts without: those pictures are three times the size
 * of the plain poster. This device's own choice, in Settings of the page build only. */
export const posterScores = on;

export function setPosterScores(value: boolean) {
  try {
    localStorage.setItem(KEY, value ? "on" : "off");
  } catch {
    // Storage blocked: the switch holds for this page only.
  }
  setOn(value);
}

/** The title's plain poster where its addon's own has the scores drawn in already. */
const plainOf = (poster: string | null): string | null => {
  const imdb = poster?.match(/^https:\/\/api\.ratingposterdb\.com\/.*\/(tt\d+)\.jpg/)?.[1];
  return imdb ? `https://images.metahub.space/poster/small/${imdb}/img` : null;
};

/** A tile's 2:3 poster and what stands in when it does not load. */
export const posterOf = (t: Pick<Tile, "poster" | "posterFallback">): { src: string | null; fallback: string | null } => {
  const plain = posterScores() ? null : (t.posterFallback ?? plainOf(t.poster));
  return plain ? { src: plain, fallback: t.poster } : { src: t.poster, fallback: t.posterFallback };
};
