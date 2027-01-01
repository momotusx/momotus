/** The device's own Sound choices (plans/audio-leveling.md 2): never synced, read when a film starts. */
import type { Leveling, Speakers } from "../audio/leveler";
import { coreInPage } from "./page";
import { isWebOS } from "./webos";

const SPEAKERS = "mq.soundSpeakers";
const LEVELING = "mq.soundLeveling";

const SPEAKER_VALUES: readonly Speakers[] = ["auto", "stereo", "mono", "surround"];
const LEVELING_VALUES: readonly Leveling[] = ["off", "balanced", "night"];

function read<T extends string>(key: string, allowed: readonly T[], fallback: T): T {
  try {
    const value = localStorage.getItem(key) as T | null;
    return value && allowed.includes(value) ? value : fallback;
  } catch {
    return fallback;
  }
}

export const speakersChoice = (): Speakers => read(SPEAKERS, SPEAKER_VALUES, "auto");
export const levelingChoice = (): Leveling => read(LEVELING, LEVELING_VALUES, "off");

export function setSpeakers(value: Speakers) {
  try {
    localStorage.setItem(SPEAKERS, value);
  } catch {
    // Storage blocked: the choice holds for this page only.
  }
}

export function setLeveling(value: Leveling) {
  try {
    localStorage.setItem(LEVELING, value);
  } catch {
    // Storage blocked: the choice holds for this page only.
  }
}

/**
 * Whether this browser can apply the choices. Needs an audio worklet; Safari plays HLS natively and its media elements
 * fall silent through Web Audio (WebKit bug 180696); a webOS TV's hardware pipeline is unproven (plans/audio-leveling.md
 * 1.3); the page build's element reads the host without CORS, so Web Audio would hear silence. Where it cannot,
 * Settings does not show the rows.
 */
export function soundSupported(ua = typeof navigator === "undefined" ? "" : navigator.userAgent, webos = isWebOS()): boolean {
  if (webos || coreInPage()) return false;
  const safari = /Safari\//.test(ua) && !/Chrome\/|Chromium\/|Android|CriOS|FxiOS|Edg\//.test(ua);
  return !safari && typeof AudioWorkletNode === "function";
}

export const SOUND_WORDS = {
  speakers: "Speakers",
  speakersHelp: "Auto follows what this device plays. Stereo and Mono mix surround films down for you. Surround never mixes.",
  leveling: "Sound leveling",
  levelingHelp: "Balanced and Night make speech easier to hear and loud scenes softer. Night is the strongest.",
  note: "Applies from the next film.",
} as const;
