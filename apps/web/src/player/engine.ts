/** The player's one seam to whatever decodes the video: the `<video>` element
 * in the browser (and Playwright), libmpv under a transparent page in the
 * desktop shells (plans/m3-desktop.md section 5). The player screen talks to
 * an Engine only; everything engine-specific stays behind it. */

import type { PlaybackSnapshot } from "../core/generated/PlaybackSnapshot";
import type { Accessor, JSX } from "solid-js";
import type { PlayerFailure } from "../lib/failover";

/** An audio or subtitle track the engine itself knows, as mpv lists them
 * (`track-list`). The `<video>` engine knows none: Chromium lists no audio
 * tracks, and its subtitles are the core's WebVTT list, attached with
 * `setSubtitle`. The player shows these in its Audio and Subtitles panels. */
export interface Track {
  id: string;
  kind: "audio" | "sub";
  /** ISO 639 code when the file names one. */
  lang: string | null;
  /** "English 5.1", "Commentary": what the file calls it. */
  label: string;
  selected: boolean;
  /** The file marks the subtitle forced (mpv's `forced`); unknown when absent. */
  forced?: boolean;
}

/** What the engine reports back; the player decides what each means. */
export interface EngineEvents {
  /** Playback started or resumed. */
  onPlay(): void;
  onPause(): void;
  /** The end of the file. */
  onEnded(): void;
  /** The source cannot play here: the player fails over. */
  onError(failure: PlayerFailure): void;
  /** How an error before the metadata asks the source (`earlyFailure`'s `get`); the page's own fetch when absent. */
  sourceGet?: (url: string, init: RequestInit) => Promise<Response>;
  /** The file's length is known (after any resume seek); may repeat. */
  onLoaded(): void;
  /** A subtitle file did not load. */
  onSubtitleError(lang: string, line: 1 | 2): void;
}

export interface Engine {
  /** "mpv" draws under a transparent page; "video" is an element in it. */
  kind: "video" | "mpv";
  /** What the player renders where the picture goes. */
  view: JSX.Element;
  /** The playhead for display, updated a few times a second. */
  time: Accessor<number>;
  /** The playhead right now (not reactive), for progress reports and
   * relative seeks right after another seek. */
  position(): number;
  duration: Accessor<number>;
  paused: Accessor<boolean>;
  buffered: Accessor<[number, number][]>;
  /** The first frame is on screen. */
  started: Accessor<boolean>;
  /** Playing, the picture stopped for data (a stall), until it moves again. */
  waiting: Accessor<boolean>;
  rate: Accessor<number>;
  tracks: Accessor<Track[]>;
  /** A new source (first start or failover), from `startSec`, then plays unless `hold`: held, it
   * loads and shows its first frame but never plays or sounds until `play`. `from` is the core's word for what the
   * source holds, which the page build's `<video>` needs; `picture`: a film or an episode, never a radio station. */
  load(url: string, startSec: number, hold?: boolean, from?: Pick<PlaybackSnapshot, "container" | "audio" | "fileSound"> & { picture: boolean }): void;
  /** The file turned out to hold a sound track: none decoded is a failure (page build). */
  expectSound?(): void;
  play(): void;
  pause(): void;
  toggle(): void;
  /** Absolute position in seconds. */
  seek(sec: number): void;
  setRate(rate: number): void;
  setVolume(percent: number): void;
  /** One of the core's WebVTT tracks, or none, as subtitle line `line` (the first, the
   * subtitle; the second, plans/dual-subtitles.md). */
  setSubtitle(sub: { url: string; lang: string } | null, line?: 1 | 2): void;
  /** Shows line `line`'s subtitle at `t * ratio + sec` for a cue its file gives at `t` (`sec` later, earlier when
   * negative; `ratio` 1 unless the core converts its frame rate), for this play and every track loaded after on
   * that line. */
  setSubtitleDelay(sec: number, line?: 1 | 2, ratio?: number): void;
  /** The hidden text track that holds line `line`'s cues, once it is in; null for none. */
  cueTrack(line: 1 | 2): TextTrack | null;
  /** The audio languages to start each file in (the core's `audioLanguages`): the first track in one of them turns
   * on as the file opens, or at once when they come later. */
  setAudioLanguages(languages: string[]): void;
  /** One of the engine's own tracks (`tracks`). */
  selectTrack(kind: Track["kind"], id: string): void;
  /** A saved place this source could not be sent to, in seconds, until playing reaches it: the position before it is
   * not progress, and the next source starts from it. 0: none. */
  unreached(): number;
  /** Leaving the player: stop and let go of the source. */
  stop(): void;
}
