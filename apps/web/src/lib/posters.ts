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

/** A tile's 2:3 poster and what stands in when it does not load. */
export const posterOf = (t: Pick<Tile, "poster" | "posterFallback">): { src: string | null; fallback: string | null } =>
  posterScores() || !t.posterFallback ? { src: t.poster, fallback: t.posterFallback } : { src: t.posterFallback, fallback: t.poster };
