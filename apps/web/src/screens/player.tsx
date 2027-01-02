import { useLocation, useNavigate, useParams, useSearchParams } from "@solidjs/router";
import ArrowLeft from "lucide-solid/icons/arrow-left";
import AudioLines from "lucide-solid/icons/audio-lines";
import Captions from "lucide-solid/icons/captions";
import CaptionsOff from "lucide-solid/icons/captions-off";
import CircleAlert from "lucide-solid/icons/circle-alert";
import Gauge from "lucide-solid/icons/gauge";
import Layers from "lucide-solid/icons/layers";
import ListVideo from "lucide-solid/icons/list-video";
import LoaderCircle from "lucide-solid/icons/loader-circle";
import Pause from "lucide-solid/icons/pause";
import Maximize from "lucide-solid/icons/maximize";
import Minimize from "lucide-solid/icons/minimize";
import Play from "lucide-solid/icons/play";
import RefreshCw from "lucide-solid/icons/refresh-cw";
import RotateCcw from "lucide-solid/icons/rotate-ccw";
import RotateCw from "lucide-solid/icons/rotate-cw";
import SkipForward from "lucide-solid/icons/skip-forward";
import Info from "lucide-solid/icons/info";
import Shuffle from "lucide-solid/icons/shuffle";
import { createEffect, createMemo, createSignal, For, Match, on, onCleanup, onMount, Show, Switch, untrack } from "solid-js";
import { createSpeechTap } from "../audio/speech-tap";
import { joined, syncNow } from "../core/sync";
import { Backdrop } from "../components/art";
import { played } from "../components/row";
import { EmptyActs } from "../components/empty-acts";
import { AppLink } from "../components/app-link";
import { profiles } from "../core/profiles";
import { appDevice, appLine, type AppReason, appReason, linksApp, offersApp, pageEmpty, unreleased } from "../lib/app-offer";
import { kidsSession } from "../lib/kids";
import { Why } from "../components/why";
import { KeyedPage } from "../components/keyed-page";
import { holdVersions, liveView, op, prefsView, probeSource, rawOf, releaseVersions, serverMoves, showLarger, versionsKey } from "../core/client";
import type { EmptyVersions } from "../core/generated/EmptyVersions";
import type { PlaybackSnapshot } from "../core/generated/PlaybackSnapshot";
import type { Segment } from "../core/generated/Segment";
import type { SegmentKind } from "../core/generated/SegmentKind";
import type { SubtitleSize } from "../core/generated/SubtitleSize";
import type { SubtitleTrack } from "../core/generated/SubtitleTrack";
import { versionsParams, videoContext } from "../core/video";
import { nextToHold, playerHold } from "../core/versions-slots";
import { autoFocusSoon, focusEl, goBack, isBackKey, restoreSoon } from "../focus/dom";
import { touchChangedScreen } from "../focus/ghost-tap";
import { form, scale as canvasScale, viewport } from "../form";
import { backThenReplace, entryFrom, historyBase, historyDepth, markBack, ownState, takeBack } from "../history";
import { setMuted as setTrailerMuted } from "../components/yt-player";
import { Loading, type Wait } from "../player/loading";
import type { Dial } from "../core/generated/Dial";
import { ZAP_TRIES, zapPath, zapWords } from "./zap";
import { SubtitlePicker } from "../player/subtitle-picker";
import { AudioStrip, inStrip, QuickShift, type ShiftAt, stripEntry } from "../player/bar-strip";
import { PartsLine } from "../player/sub-strip";
import { menuEntry, SubtitleMenu } from "../player/sub-menu";
import { VersionsPanel } from "../player/versions-panel";
import { hlsLease } from "../player/hls";
import { createVideoEngine } from "../player/video-engine";
import { loadedSource, probeGet, type Retry, sourceStart, TRYING_AGAIN_MS, tryingAgain } from "../lib/failover";
import { bytes, clock, decoded, startsText, episodeLabel, groupFailures, playPath, playState, titlePath, versionsPath } from "../lib/format";
import { atRest, autoNote, DELAY_SETTLE_MS, nudge, QUICK_STEP, restOf } from "../lib/delay";
import { barWords, desktopFit, type Fit, nextShown, phoneFit, positionStep, positionText, shiftSaid, shiftShown } from "../lib/bar";
import { cueSize, firstPicture, lookOf, lookPosition, lookVars, wrapMarkup } from "../lib/looks";
import { menuLanguages } from "../lib/sub-menu";
import { cuePlace, cueSpot, cueTop, SAFE_LINE } from "../lib/cues";
import { bufferShare, loadingLines, pickedListed, STALL_AHEAD_S, startFill } from "../lib/loading";
import { type CardPart, fileChoice, fileView, languageFiles, offSummary, pickerLanguages, sameLanguage, startOption, swapKey } from "../lib/subtitles";
import { NOTICE_MS, noticeShows, noticeSince, traktWords } from "../lib/trakt";
import { audioTrackName, choiceWords, emptyWords, languageName, nextVersion, qualityCell, qualityText, restartLine, subtitleNote, subtitleNoteLines } from "../lib/words";
import { VersionsPage } from "./versions";
import "../player/cues.css";
import "./player.css";
import { coreInPage } from "../lib/page";
import { isWebOS, mediaKey } from "../lib/webos";
import { setTitle } from "../incognito";
import { RouteA } from "../components/route-link";

const SPEEDS = [1, 1.25, 1.5, 2, 0.75];
const HIDE_MS = 4000;
// The quick swap's toast (plans/subtitle-strip.md 2): it only names the change, so it may go by itself.
const SWAP_MS = 3000;
const PROGRESS_MS = 5000;
/** Past the core's own five seconds between saves. */
const SAVED_BY_MS = 5500;
// Up Next appears this many seconds before the end.
const NEXT_AT = 20;
// A wait for data this long after the first frame is a stall (a seek's short wait is not).
const STALL_MS = 500;
/** How long the loading screen waits before it offers another version (plans/play-every-version.md 2e). */
// The profile's subtitle sizes in order, as the picker steps them.
const SIZES: { size: SubtitleSize; text: string }[] = [
  { size: "small", text: "80%" },
  { size: "medium", text: "100%" },
  { size: "large", text: "125%" },
  { size: "extraLarge", text: "150%" },
];
const SKIP: Record<SegmentKind, string> = { intro: "Skip intro", recap: "Skip recap", credits: "Skip credits", preview: "Skip preview" };

/** A cue's markup (VTTCue.getCueAsHTML) cut at its line breaks, each line keeping the tags around it (<i>, <c.yellow>).
 * A line over the look's `limit` wraps at spaces first (lib/looks.ts wrapMarkup, plans/2026-12-18-subtitle-menu-versions-panel.md 2.1.4). */
function cueLines(cue: VTTCue, limit: number | null = null): Node[][] {
  const html = cue.getCueAsHTML();
  // A <c.NAME> is a class the addon's file names: only WebVTT's colours stay, never one of the page's own (.vlayer, .toast).
  for (const el of html.querySelectorAll("[class]")) el.className = [...el.classList].filter((c) => CUE_COLOURS.has(c)).join(" ");
  const box = document.createElement("div");
  box.append(html);
  if (limit !== null) box.innerHTML = wrapMarkup(box.innerHTML, limit);
  // Each line's own nodes, not a fragment: a fragment empties as it is drawn, and the lines draw again after a wait.
  return cut(box).map((line) => Array.from(line.childNodes));
}

const CUE_COLOURS = new Set(["white", "lime", "cyan", "red", "yellow", "magenta", "blue", "black"].flatMap((c) => [c, `bg_${c}`]));

function cut(node: Node): Node[] {
  if (node.nodeType === Node.TEXT_NODE) return (node.textContent ?? "").split("\n").map((t) => document.createTextNode(t));
  const out: Node[] = [];
  let line = node.cloneNode(false);
  for (const child of Array.from(node.childNodes)) {
    const [first, ...rest] = cut(child);
    if (first) line.appendChild(first);
    for (const r of rest) {
      out.push(line);
      line = node.cloneNode(false);
      line.appendChild(r);
    }
  }
  out.push(line);
  return out;
}

/** A cue its file placed, and its lines. */
type Placed = { spot: NonNullable<ReturnType<typeof cueSpot>>; lines: Node[][] };

// The player has no volume control (plans/player-bar.md D10: the system's covers it). A walk build plays muted
// (VITE_MQ_MUTE=1, the web twin of Apple's -MQMute).
const sound = { volume: 100, muted: import.meta.env.VITE_MQ_MUTE === "1" };

export default function Player() {
  const params = useParams();
  const [query] = useSearchParams();
  const location = useLocation();
  const chosen = () => {
    const key = (location.state as { key?: unknown } | null)?.key;
    return typeof key === "string" ? key : null;
  };
  // "Start over" on the title page: this play starts at the beginning.
  const startOver = () => (location.state as { startOver?: unknown } | null)?.startOver === true;
  // Opened on Versions that was opened on the title page.
  const viaTitle = () => (location.state as { viaTitle?: unknown } | null)?.viaTitle === true;
  // Opened by the app's own autoplay of the next episode: the loading deck shows that episode's card only.
  const autoNext = () => (location.state as { autoNext?: unknown } | null)?.autoNext === true;
  // Try again on a title that could not be opened: the page opens anew.
  const [attempt, setAttempt] = createSignal(0);
  // A zap's play (plans/zap.md 2.2): its start, its auto zaps so far and Discover's kind ride in the address.
  const zapAt = () => (typeof query.zap === "string" && /^\d+$/.test(query.zap) ? Number(query.zap) : null);
  return (
    <KeyedPage
      address={`${params.kind}/${params.id}/${params.videoId}/${chosen() ?? ""}/${attempt()}/${zapAt() ?? ""}`}
      read={() => ({
        kind: decoded(params.kind),
        id: decoded(params.id),
        videoId: decoded(params.videoId),
        chosen: chosen(),
        startOver: startOver(),
        viaTitle: viaTitle(),
        autoNext: autoNext(),
        binge: typeof query.binge === "string" ? query.binge : undefined,
        retry: () => setAttempt((n) => n + 1),
        zapAt: zapAt(),
        zapTries: Number(query.tries) || 0,
        zapKind: typeof query.kind === "string" ? query.kind : null,
      })}
      page={PlayerPage}
    />
  );
}

function PlayerPage(props: {
  kind: string;
  id: string;
  videoId: string;
  chosen: string | null;
  startOver: boolean;
  viaTitle: boolean;
  autoNext: boolean;
  binge?: string;
  retry: () => void;
  zapAt: number | null;
  zapTries: number;
  zapKind: string | null;
}) {
  const navigate = useNavigate();
  // Every play passes here: the hero's trailers are muted again, so Home after a film is never loud by surprise
  // (the lead, 2026-10-26). A tab or a page change on Home keeps the viewer's choice.
  setTrailerMuted(true);
  // Removed from Continue Watching a moment ago and played now: the removal waiting for Undo is dropped.
  played(props.id);
  // The page this play was opened from, read when needed: the router renders
  // a route before it writes its history entry. Leaving the play for that
  // same page (Versions, or the title for Episodes) goes back to it; any
  // other page replaces the play in history. Either way Back from the next
  // play never reopens this one.
  const leaveFor = (path: string) => (e: MouseEvent) => {
    if (entryFrom() !== path) return;
    e.preventDefault();
    goBack();
  };
  // This entry came from a Versions page of this title (this video's, or an
  // earlier episode's or version's before autoplay or a move on replaced it).
  const fromVersions = () => !!entryFrom()?.startsWith(`${titlePath(props.kind, props.id)}/versions/`);
  // Episodes: the title, once in history. A play opened on this title's
  // Versions, itself opened on the title, goes back past Versions.
  const toTitle = (e: MouseEvent) => {
    if (!fromVersions() || !props.viaTitle || historyDepth() - 2 < historyBase()) {
      leaveFor(titlePath(props.kind, props.id))(e);
      return;
    }
    e.preventDefault();
    markBack();
    history.go(-2);
  };
  // Versions over the player (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3): the Versions pill, the audio
  // strip's Choose a version, the failure card's and the loading screen's Choose another version all open the versions
  // panel with an entry of its own (`?versions`). The attempt keeps resolving under it; nothing plays or sounds; the
  // layer's order holds. Back closes it, and a choice on it replaces this play.
  const location = useLocation();
  const layer = () => new URLSearchParams(location.search).has("versions");
  const layerHref = () => {
    const q = new URLSearchParams(location.search);
    q.set("versions", "");
    return `${location.pathname}?${q}`;
  };
  // Opened over a stalled frame, the play pauses under it and plays again on Back.
  let resume = false;
  // The control that opened it (the bar's Versions on TV) has the focus back when it closes.
  let opener: string | undefined;
  const openLayer = (e: MouseEvent) => {
    e.preventDefault();
    opener = (e.currentTarget as HTMLElement | null)?.dataset.f;
    // The audio strip's way in closes the strip: its pill takes the focus back.
    if (opener === "audio:versions") {
      opener = "player:audio";
      setStrip(null);
    }
    // Paused whatever its state (a play that starts under the layer stays still); played again on Back if it was playing.
    resume = started() && !paused();
    engine.pause();
    // Marked as the app's own, so a remount (Try again) or a reload still closes it by going back.
    navigate(layerHref(), { state: { ...ownState(location.state), _layer: true } });
  };
  // ponytail: the browser's own Back (popstate) closes the layer; design-web's pushBack can take it over.
  // With no entry of ours under it, the layer gives way in place instead.
  const closeLayer = () => {
    // A row's sheet over the layer goes first; a link straight to the layer has no entry of the app's
    // under it, so it gives way in place.
    if (new URLSearchParams(location.search).has("info") || (history.state as { _layer?: boolean } | null)?._layer) return history.back();
    const q = new URLSearchParams(location.search);
    q.delete("versions");
    navigate(`${location.pathname}${q.size ? `?${q}` : ""}`, { replace: true, state: ownState(location.state) });
  };
  let picked: string | null = null;
  const pickInLayer = (key: string) => {
    picked = key;
    closeLayer();
  };
  // What a play that replaces this one keeps from it (autoplay, Up Next, a
  // move on to another version): that it was opened on Versions via the title.
  const carried = () => ({ viaTitle: props.viaTitle });
  const ctx = videoContext(props.kind, props.id, props.videoId, props.binge);
  // Back goes where the viewer came from: it names the title only when that
  // is the title page.
  const backWords = () => (entryFrom() === titlePath(props.kind, props.id) ? `Back to ${ctx.details()?.name ?? "the title"}` : "Back");
  // A zap hides what it is until the viewer asks (plans/zap.md 2.3): every place that draws the name reads `hidden`.
  const zapping = () => props.zapAt !== null;
  const [revealed, setRevealed] = createSignal(false);
  const hidden = () => zapping() && !revealed();
  createEffect(() => {
    const name = ctx.details()?.name;
    if (hidden() && !layer()) setTitle(`${zapWords.zap} · Momotus`);
    else if (name && !layer()) setTitle(`${name} · Momotus`);
  });
  const prefs = prefsView();
  const versions = () => ctx.versions()?.state.data ?? null;

  // The version to play: the one picked on Versions, else the pick once it
  // settles (every addon answered, or a short wait after the first pick).
  const [settled, setSettled] = createSignal(false);
  createEffect(() => {
    const v = versions();
    if (!v?.recommended || settled()) return;
    if (v.done || v.frozen) setSettled(true);
    else {
      const t = setTimeout(() => setSettled(true), 3000);
      onCleanup(() => clearTimeout(t));
    }
  });
  // After a reload the Versions view is new and has listed nothing yet (lib/loading.ts, pickedListed).
  const key = createMemo<string | null>(
    (prev) => prev ?? (props.chosen ? (pickedListed(versions(), props.chosen) ? props.chosen : null) : settled() ? (versions()?.recommended?.key ?? null) : null),
    null,
  );

  // Try again on a playback that could not open opens it once more.
  const [opens, setOpens] = createSignal(0);
  const playback = createMemo(() => {
    opens();
    // The stream server took another port while the app was away: the
    // loaded item's URLs point at the old one, so the playback opens anew.
    serverMoves();
    const view = ctx.versions();
    const sub = view?.sub();
    const k = key();
    if (!view || sub === null || sub === undefined || !k) return null;
    return untrack(() =>
      liveView<PlaybackSnapshot>("playback", {
        versionsSub: sub,
        key: k,
        kind: props.kind,
        itemId: props.id,
        videoId: props.videoId,
        name: ctx.details()?.name,
        poster: ctx.details()?.poster ?? undefined,
        season: ctx.ref?.season ?? undefined,
        episode: ctx.ref?.episode,
        zapAt: props.zapAt ?? undefined,
        // The loading deck's trims and reading times are the form's; an autoplayed episode shows its own card only.
        form: form(),
        autoNext: props.autoNext,
      }, false, "url"),
    );
  });
  const snap = () => playback()?.state.data ?? null;
  // The Trakt notice: once per play (the page is keyed per play), a few seconds, then never again.
  const [traktSince, setTraktSince] = createSignal<number | null>(null);
  const [traktNow, setTraktNow] = createSignal(Date.now());
  createEffect(() => {
    const was = untrack(traktSince);
    const since = noticeSince(was, snap()?.trakt, Date.now());
    if (since !== was) setTraktSince(since);
  });
  // Its end: tied to the start alone, so a later snapshot never cancels the timer.
  createEffect(
    on(traktSince, (since) => {
      if (since === null) return;
      setTraktNow(since);
      const t = setTimeout(() => setTraktNow(Date.now()), NOTICE_MS);
      onCleanup(() => clearTimeout(t));
    }),
  );
  const traktNotice = () => noticeShows(traktSince(), traktNow());
  const failed = () => snap()?.phase === "failed";
  // A failed play's reason in the shared table: unreachable (Try again), none plays
  // here (another version); notStarted keeps Try again and Choose another version. A hand pick with an
  // offer keeps the offer's card.
  const failedAs = () => (failed() && !snap()?.offer ? (snap()?.empty ?? null) : null);
  const openError = () => {
    const s = playback()?.state.status;
    return s?.state === "failed" ? (s as { reason: string }).reason : null;
  };
  // The title itself could not be opened (its meta addon failed): nothing to
  // choose from, so Try again (the page anew) and Back.
  const titleError = () => ctx.failure();
  // Try again as the core took it (`retries` rose): "Trying again" until the
  // play starts, and a moment at least (lib/failover.ts tryingAgain).
  const [retry, setRetry] = createSignal<Retry | null>(null);
  const [held, setHeld] = createSignal(0);
  createEffect(
    on(
      () => snap()?.retries ?? 0,
      (n, was) => {
        if (was === undefined || n <= was) return;
        setRetry({ retries: n, at: Date.now() });
        // The hold ends: read the rule again.
        const t = setTimeout(() => setHeld((h) => h + 1), TRYING_AGAIN_MS);
        onCleanup(() => clearTimeout(t));
      },
    ),
  );
  createEffect(() => {
    if (snap()?.phase === "ready") setRetry(null);
  });
  const again = () => {
    held();
    return tryingAgain(snap()?.phase, retry(), Date.now());
  };
  const url = () => (snap()?.phase === "ready" ? snap()?.url : null) ?? null;
  const hls = createMemo<boolean | undefined>((was) => hlsLease(snap(), was));
  // The version that plays: the core names it from `ready` on; before that, the one this play
  // opened (so the loading screen can say "Starting 1080p, 1.5 GB from Torrentio").
  const playing = () => [...(versions()?.recommended ? [versions()?.recommended] : []), ...(versions()?.rows ?? [])].find((r) => r?.key === (snap()?.key ?? key())) ?? null;

  const [osd, setOsd] = createSignal(true);
  // The full subtitle picker, behind the strip's All languages.
  const [panel, setPanel] = createSignal<"subs" | null>(null);
  // The strip over the bar (plans/player-bar.md 5): Subtitles' or Audio's, one at a time, and Style's row above it.
  const [strip, setStrip] = createSignal<"subs" | "audio" | null>(null);
  const [styleOpen, setStyleOpen] = createSignal(false);
  createEffect(on(strip, (s) => s !== "subs" && setStyleOpen(false)));
  // TV adjust mode on a shift, and a held shift: the controls never hide meanwhile (section 5).
  const [adjust, setAdjust] = createSignal<ShiftAt | null>(null);
  const [holding, setHolding] = createSignal(false);
  // The language whose options the subtitle picker shows (its second level off the TV).
  const [subLanguage, setSubLanguage] = createSignal<string | null>(null);
  createEffect(on(panel, (p) => p !== "subs" && setSubLanguage(null)));
  // The core's subtitle in use, if any.
  const [track, setTrack] = createSignal<{ url: string; lang: string } | null>(null);
  // The second subtitle line's core track (plans/dual-subtitles.md), and which line the picker sets.
  const [second, setSecond] = createSignal<{ url: string; lang: string } | null>(null);
  const [subLine, setSubLine] = createSignal<1 | 2>(1);
  const [subError, setSubError] = createSignal<string | null>(null);
  // Every track the start subtitle could turn on failed to read (the core's `startSubtitleFailed`):
  // said once, quietly, with no source; a pick clears it.
  const [subQuiet, setSubQuiet] = createSignal<string | null>(null);
  const [ended, setEnded] = createSignal(false);
  let hideTimer: ReturnType<typeof setTimeout> | undefined;
  // The source the engine plays, named in failOver so the core ignores a late error.
  const loaded = loadedSource(snap);

  // The next source plays, whatever the element says: Try again was pressed, or the film failed while it played.
  let playAsked = false;
  // Whatever decodes the picture (player/engine.ts); the screen only talks to it.
  const engine = createVideoEngine({
    onPlay: () => wake(),
    onPause: () => {
      setOsd(true);
      report();
    },
    onEnded: () => onEnded(),
    onError: (why) => {
      // The engine pauses a film it cannot play right: the next source still plays, for the viewer did not pause.
      playAsked ||= !paused();
      void playback()?.command(loaded.failOver(why));
    },
    // webOS: the element reads the CDN itself and the page cannot read its answer, so the core asks the source.
    sourceGet: isWebOS()
      ? probeGet(() => {
          const sub = playback()?.sub();
          return sub == null ? Promise.reject(new Error("no playback")) : probeSource(sub, loaded.attempt());
        })
      : undefined,
    onLoaded: () => {
      sendDuration();
      // Started over: from now on this entry resumes (a reload, Forward).
      if (props.startOver && (history.state as { startOver?: boolean } | null)?.startOver)
        history.replaceState({ ...(history.state as object), startOver: undefined }, "");
    },
    // A second line the core turned on fails quietly (the core hands it over, plans/dual-subtitles.md 3.2);
    // one the viewer picked says so, as the first line does.
    onSubtitleError: (lang, line) => (line === 1 || chose2) && setSubError(`Could not load ${languageName(lang)} subtitles from the core`),
  });
  const { time, duration, paused, buffered, started, waiting, rate } = engine;
  // Subtitle timing per track (the size is the profile's, synced): a core
  // track starts at the delay the core keeps for it (`delayMs`), and a change
  // goes back to the core once the stepper settles and when the play closes.
  // Only the offset is kept here: the ratio is always the snapshot's
  // (plans/2026-12-08-subtitle-auto-timing.md section 6), and a track not
  // pressed in this play follows the core's `delayMs` as it changes.
  const [delays, setDelays] = createSignal<Record<string, number>>({});
  const trackAt = (url: string | undefined) => (url ? snap()?.subtitles.find((t) => t.url === url) : undefined);
  const delayOf = (url: string | undefined) => {
    if (!url) return 0;
    return delays()[url] ?? (trackAt(url)?.delayMs ?? 0) / 1000;
  };
  const ratioOf = (url: string | undefined) => trackAt(url)?.ratio ?? 1;
  const subDelay = () => delayOf(track()?.url);
  const secondDelay = () => delayOf(second()?.url);
  createEffect(() => engine.setSubtitleDelay(subDelay(), 1, ratioOf(track()?.url)));
  createEffect(() => engine.setSubtitleDelay(secondDelay(), 2, ratioOf(second()?.url)));
  // The core's start audio, applied again only when it changes (the engine keeps a track the viewer picked).
  const audioLanguages = createMemo(() => snap()?.audioLanguages ?? [], [], { equals: (a, b) => a.join() === b.join() });
  createEffect(() => engine.setAudioLanguages(audioLanguages()));
  // A press keeps no ratio: it is read when the press is sent, so a `timing` that lands inside the settle is kept.
  let unsent: { url: string; ms: number; ratio?: number } | null = null;
  let settle: ReturnType<typeof setTimeout> | undefined;
  const sendDelay = () => {
    clearTimeout(settle);
    if (unsent) {
      const { url, ms, ratio } = unsent;
      void playback()?.command({ type: "subtitleDelay", url, ms, ratio: ratio ?? untrack(() => ratioOf(url)) });
    }
    unsent = null;
  };
  // A Reset sends the rest pair, which the core forgets: once a snapshot shows the track at its rest (0, or a
  // `timing` the page had not seen yet), the track follows the core again as one not pressed in this play.
  const resets = new Set<string>();
  const followResets = (tracks: SubtitleTrack[]) => {
    for (const url of resets) {
      const t = tracks.find((x) => x.url === url);
      if (!t || !atRest(t, t.delayMs / 1000, t.ratio)) continue;
      resets.delete(url);
      const { [url]: _, ...rest } = untrack(delays);
      setDelays(rest);
    }
  };
  createEffect(() => followResets(snap()?.subtitles ?? []));
  const resetDelay = (url: string | undefined) => {
    if (!url) return;
    const rest = restOf(untrack(() => trackAt(url)));
    // Replacing a press not sent yet leaves the core where it was: at its rest no snapshot will change, so follow now.
    // A press already sent is still shown by the snapshot held, so that one waits for the Reset's own.
    const replacing = unsent?.url === url;
    setDelayFor(url, rest.sec, rest.ratio);
    resets.add(url);
    if (replacing) followResets(untrack(snap)?.subtitles ?? []);
  };
  const setSubDelay = (sec: number) => setDelayFor(untrack(track)?.url, sec);
  const setSecondDelay = (sec: number) => setDelayFor(untrack(second)?.url, sec);
  /** A press waits for the stepper to settle and keeps the drawn ratio; a pair with its own `ratio` (Reset, Use
   * original timing) goes at once. */
  const setDelayFor = (url: string | undefined, sec: number, ratio?: number) => {
    if (!url) return;
    // Another track's change still waiting goes first.
    if (unsent && unsent.url !== url) sendDelay();
    resets.delete(url);
    setDelays({ ...untrack(delays), [url]: sec });
    unsent = { url, ms: Math.round(sec * 1000), ratio };
    clearTimeout(settle);
    if (ratio === undefined) settle = setTimeout(sendDelay, DELAY_SETTLE_MS);
    else sendDelay();
  };
  /** The stepper's props for one line's track: its value, where Reset returns (the automatic timing, else 0), and the
   * quiet line with Use original timing while the automatic timing is drawn. */
  const timingFor = (url: string | undefined, value: number, set: (sec: number) => void) => {
    if (!url) return null;
    const t = trackAt(url);
    const note = autoNote(t, value, ratioOf(url));
    return {
      value,
      set,
      track: url,
      atRest: atRest(t, value, ratioOf(url)),
      automatic: !!t?.timing,
      reset: () => resetDelay(url),
      note: note ? { text: note, original: () => setDelayFor(url, 0, 1) } : null,
    };
  };
  // The bar's quick shift (plans/player-bar.md 5) drives the same per-track delay: shown only while a core track is
  // on (D4); each press restarts the hide timer; once it settles, one polite line says the value (D12), never one
  // per tick of a hold.
  const canShift = () => shiftShown(track()?.url, snap()?.subtitles ?? []);
  const [said, setSaid] = createSignal("");
  let sayTimer: ReturnType<typeof setTimeout> | undefined;
  const say = () => {
    clearTimeout(sayTimer);
    sayTimer = setTimeout(() => {
      if (holding()) return;
      // Emptied first, so the same line twice (Later, reset, Later) is said again.
      setSaid("");
      queueMicrotask(() => setSaid(shiftSaid(subDelay())));
    }, DELAY_SETTLE_MS);
  };
  onCleanup(() => clearTimeout(sayTimer));
  const shiftTo = (sec: number) => {
    setSubDelay(sec);
    wake();
    say();
  };
  const onHold = (on: boolean) => {
    setHolding(on);
    wake();
    if (!on) say();
  };
  const shiftProps = () => {
    const url = track()?.url;
    return {
      value: subDelay(),
      set: shiftTo,
      track: url ?? "",
      atRest: atRest(trackAt(url), subDelay(), ratioOf(url)),
      reset: () => {
        resetDelay(url);
        wake();
        say();
      },
    };
  };
  // No volume control, not even keys (D10); full screen stays through the next episode or version and ends with the
  // play (app.tsx).
  engine.setVolume(sound.muted ? 0 : sound.volume);
  // The page draws the lines itself on every form, as Stremio does, so they
  // are placed exactly (lib/cues.ts): the browser's own cues end under the
  // title-safe line and never clear the controls.
  // The foot block's lines, and the cues the file placed itself (lib/cues.ts cueSpot), each line with its
  // own markup (<i>, <b>, <c.yellow>).
  const [lines, setLines] = createSignal<Node[][]>([]);
  // The second line's lines: every cue of its file joins them, its own placement dropped (plans/dual-subtitles.md 2.7).
  const [secondLines, setSecondLines] = createSignal<Node[][]>([]);
  const [placed, setPlaced] = createSignal<Placed[]>([]);
  const [shrink, setShrink] = createSignal(false);
  // Until placed, at the foot (never a frame at the top).
  const [cueAt, setCueAt] = createSignal<{ top?: number; bottom?: number }>({ bottom: 16 });
  // Split's second line, from the top (lib/cues.ts cueTop); hidden until placed (never a frame over the 5% line).
  const [topAt, setTopAt] = createSignal<number | null>(null);
  let cuesEl: HTMLDivElement | undefined;
  let topEl: HTMLDivElement | undefined;
  let titleEl: HTMLElement | undefined;
  // Where the loading head starts once a fact card shows (desktop, phone): right of the whole Back row, whose
  // Choose another version keeps its room through the wait.
  const [headAt, setHeadAt] = createSignal<number | undefined>(undefined);
  const backRow = (row: HTMLDivElement) => {
    const measure = () => titleEl && setHeadAt(titleEl.offsetLeft + row.offsetLeft + row.offsetWidth + (parseFloat(getComputedStyle(row).columnGap) || 0));
    const seen = new ResizeObserver(measure);
    seen.observe(row);
    onCleanup(() => {
      seen.disconnect();
      setHeadAt(undefined);
    });
  };
  // The profile's two-line settings (plans/dual-subtitles.md 4): how they draw, and the second only when paused.
  const layout = () => prefs.state.data?.subtitleLayout ?? "stacked";
  // The profile's subtitle look (lib/looks.ts): its type, box and line limit; its size is a share of the picture.
  const lookId = () => prefs.state.data?.subtitleLook ?? "standard";
  const look = () => lookOf(lookId());
  // The picture's own height in the page's px (placeCues), and the room the subtitle menu takes at the right.
  const [picture, setPicture] = createSignal(0);
  const [cueRight, setCueRight] = createSignal<number | null>(null);
  const onPause = () => !!prefs.state.data?.secondOnPause;
  // The file's own subtitle tracks the engine lists (mpv; the <video> engine has none).
  // A hidden zap drops the file's own track titles: they often carry the release name (plans/zap.md 2.3).
  const unnamed = <T extends { label: string }>(t: T): T => (hidden() ? { ...t, label: "" } : t);
  const fileSubs = () => engine.tracks().filter((t) => t.kind === "sub").map(unnamed);
  // The first line's language as drawn: the core's track's, else the file's own code.
  const firstLanguage = () => {
    const t = track();
    if (t) return snap()?.subtitles.find((x) => x.url === t.url)?.language ?? t.lang;
    return fileSubs().find((f) => f.selected)?.lang ?? null;
  };
  const firstOn = () => !!track() || fileSubs().some((f) => f.selected);
  const secondLanguage = () => {
    const t = second();
    return t ? (snap()?.subtitles.find((x) => x.url === t.url)?.language ?? t.lang) : null;
  };
  // Drawn only with a first line on, never in its language (a guard over the core's rule: a pick or a file line
  // the core does not know of), and with Only when paused, only while paused.
  const secondDrawn = createMemo(() => !!second() && firstOn() && !sameLanguage(firstLanguage(), secondLanguage()) && (!onPause() || paused()));
  const cuesShown = () => !(panel() && form() === "phone") && !ended() && !wait();
  const readCues = () => {
    const active = (line: 1 | 2) => Array.from(engine.cueTrack(line)?.activeCues ?? []) as VTTCue[];
    const foot: Node[][] = [];
    const at: Placed[] = [];
    for (const c of track() ? active(1) : []) {
      const spot = cueSpot(c);
      if (spot) at.push({ spot, lines: cueLines(c) });
      else foot.push(...cueLines(c, look().limit));
    }
    setLines(foot);
    setPlaced(at);
    const second = secondDrawn() ? active(2).flatMap((c) => cueLines(c, look().limit)) : [];
    setSecondLines(second);
    // Split's block placed afresh when it next shows (never a frame at a spot from before).
    if (!second.length) setTopAt(null);
  };
  // A pause shows or hides an Only when paused second line at once, not at its next cue; so does a change of
  // what is drawn.
  createEffect(on([paused, secondDrawn, layout, lookId], () => readCues(), { defer: true }));
  // Another first line, or none: the old file's lines never stay over a gap in the new one's dialogue.
  createEffect(on(track, () => (setLines([]), setPlaced([])), { defer: true }));
  const placeCues = () => {
    const video = engine.view as HTMLVideoElement;
    // The canvas is scaled on TV and desktop (.app, --k): rects in the page's own px, as the lines are placed.
    const screen = video.getBoundingClientRect();
    const k = video.offsetHeight ? screen.height / video.offsetHeight : 1;
    const local = (r: DOMRect) => ({ top: r.top / k, bottom: r.bottom / k, left: r.left / k, right: r.right / k, width: r.width / k, height: r.height / k });
    const rect = (sel: string) => {
      const r = document.querySelector<HTMLElement>(`.player-scr ${sel}`)?.getBoundingClientRect();
      return r && local(r);
    };
    // The subtitle menu or the versions panel covers the picture's right: the lines center in the part left in sight.
    // Its laid-out left, not its rect, so a panel still sliding in is measured where it lands.
    const box = local(screen);
    const cover = upright() ? null : document.querySelector<HTMLElement>(".player-scr .smenu, .vpanel");
    const coverLeft = cover?.offsetParent && local(cover.offsetParent.getBoundingClientRect()).left + cover.offsetLeft;
    setCueRight(coverLeft ? box.right - coverLeft + 12 : null);
    const scale = video.videoWidth && video.videoHeight ? Math.min(box.width / video.videoWidth, box.height / video.videoHeight) : 0;
    setPicture(scale ? video.videoHeight * scale : box.height);
    const bar = rect(".osd");
    const scrubber = rect(".scrub");
    const strip = rect(".bstrip");
    const up = osd() && !ended() && !!bar;
    // Split's second line: the top bar and the first line's signs in the top half, in the page's px.
    if (topEl?.isConnected) {
      const signs = Array.from(document.querySelectorAll<HTMLElement>(".player-scr .cue-at"), (el) => local(el.getBoundingClientRect()));
      setTopAt(
        cueTop({
          box: local(screen),
          video: { width: video.videoWidth, height: video.videoHeight },
          top: rect(".ptitle"),
          up,
          lines: topEl.getBoundingClientRect().height / k,
          signs,
        }),
      );
    }
    if (cuesEl?.isConnected) {
      const place = cuePlace({
        box: local(screen),
        video: { width: video.videoWidth, height: video.videoHeight },
        bar,
        scrubber,
        transport: rect(".transport"),
        strip,
        up,
        position: lookPosition(lookId(), prefs.state.data?.subtitlePosition ?? 8),
        band: look().band,
        // The lines' height at full size (drawn now at 85% when shrunk).
        lines: cuesEl.getBoundingClientRect().height / k / (shrink() ? 0.85 : 1),
      });
      setShrink(place.shrink);
      // Placed from the picture's element; they hang in the screen, which reaches below it over an upright phone's sheet.
      const under = surface ? local(surface.getBoundingClientRect()).bottom - box.bottom : 0;
      setCueAt(place.at.bottom === undefined ? place.at : { bottom: place.at.bottom + under });
    }
    // A cue the file placed keeps the foot block's floor: over the title-safe line, and 8 px over the scrubber
    // while the controls show; one placed low, or many lines down, comes up to it, and over the foot block's
    // lines (8 px clear) when it would meet them. The block's whole width counts: a narrow cue at one side also
    // clears lines it would not touch.
    const safe = local(screen).bottom - local(screen).height * SAFE_LINE;
    const floor = Math.min(safe, up && scrubber ? scrubber.top - 8 : safe, up && strip ? strip.top - 8 : safe);
    const block = cuesEl?.isConnected ? local(cuesEl.getBoundingClientRect()) : null;
    for (const el of document.querySelectorAll<HTMLElement>(".player-scr .cue-at")) {
      el.style.transform = "";
      const r = local(el.getBoundingClientRect());
      let foot = Math.min(r.bottom, floor);
      if (block && foot > block.top && foot - r.height < block.bottom) foot = block.top - 8;
      if (foot < r.bottom) el.style.transform = `translateY(${foot - r.bottom}px)`;
    }
  };
  createEffect(
    on([lines, secondLines, layout, placed, cuesShown, osd, ended, panel, layer, picture, lookId, () => prefs.state.data?.subtitleSize, () => prefs.state.data?.subtitlePosition], () =>
      requestAnimationFrame(placeCues),
    ),
  );
  onMount(() => {
    const video = engine.view as HTMLVideoElement;
    window.addEventListener("resize", placeCues);
    video.addEventListener("loadedmetadata", placeCues);
    video.addEventListener("resize", placeCues);
    // Non-bubbling, from the track element: caught on the way down.
    video.addEventListener("cuechange", readCues, true);
    // The title block grows with a pause's synopsis or a late label: Split's top line moves under it.
    const title = new ResizeObserver(() => placeCues());
    if (titleEl) title.observe(titleEl);
    onCleanup(() => {
      title.disconnect();
      window.removeEventListener("resize", placeCues);
      video.removeEventListener("loadedmetadata", placeCues);
      video.removeEventListener("resize", placeCues);
      video.removeEventListener("cuechange", readCues, true);
    });
  });
  const [full, setFull] = createSignal(!!document.fullscreenElement);
  onMount(() => {
    const changed = () => setFull(!!document.fullscreenElement);
    document.addEventListener("fullscreenchange", changed);
    onCleanup(() => document.removeEventListener("fullscreenchange", changed));
  });
  const toggleFull = () => void (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen()).catch(() => undefined);
  // Paused by the viewer (not before the first frame, not at the end card).
  const pausedNow = () => started() && paused() && !ended();

  const wake = () => {
    setOsd(true);
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => {
      if (!paused() && !panel() && !strip() && !holding() && !adjust()) setOsd(false);
    }, HIDE_MS);
  };

  // The strips (plans/player-bar.md 5, 6). The bar's control under them, and their own way in and out.
  let osdEl: HTMLElement | undefined;
  const toggleStrip = (s: "subs" | "audio") => {
    setStrip(strip() === s ? null : s);
    wake();
  };
  const closeStrip = () => setStrip(null);
  // Back: adjust mode, then Style's row (focus on Style), then the strip.
  const stepBack = () => {
    if (adjust()) return setAdjust(null);
    if (styleOpen()) {
      setStyleOpen(false);
      const style = document.querySelector<HTMLElement>('[data-f="strip:style"]');
      if (style) focusEl(style);
      return;
    }
    // The subtitle menu's open language closes first, the focus on its row (2.2.6).
    const open = strip() === "subs" ? menuOpen() : null;
    if (open) {
      setMenuOpen(null);
      const row = document.querySelector<HTMLElement>(`[data-f="menu:lang:${CSS.escape(open)}"]`);
      if (row) focusEl(row);
      return;
    }
    closeStrip();
  };
  const focusOn = (el: HTMLElement | null | undefined) => {
    if (!el) return false;
    focusEl(el);
    return true;
  };
  /** Up from the strip's opener, a bar control under it or the scrubber enters it on its checked chip; Up from its
   * row goes to Style's row while open; Down from its row goes back to the opener and leaves it open. */
  const stripKey = (key: string): boolean => {
    const at = document.activeElement as HTMLElement | null;
    const box = osdEl?.querySelector<HTMLElement>(".bstrip");
    if (!at || !box) return false;
    // Left and Right visit the row's controls in their order, wherever a wrapped row put them (R5-3): the spatial rule
    // keeps to one line and would skip the rest. Past the row's last or first control it falls through as before.
    const row = at.closest<HTMLElement>(".bstrip .bsrow");
    if (row && (key === "ArrowLeft" || key === "ArrowRight")) {
      const stops = [...row.querySelectorAll<HTMLElement>("[data-f]")].filter((el) => !(el as HTMLButtonElement).disabled && !el.closest("[inert]") && el.offsetWidth > 0);
      return focusOn(stops[stops.indexOf(at) + (key === "ArrowLeft" ? -1 : 1)]);
    }
    if (at.closest(".bstrip .s1")) {
      if (key === "ArrowDown") return focusOn(document.querySelector<HTMLElement>(`[data-f="player:${strip()}"]`));
      if (key === "ArrowUp" && styleOpen()) return focusOn(box.querySelector<HTMLElement>(".s2 [data-f]:not(:disabled)"));
      return false;
    }
    if (key !== "ArrowUp" || inStrip(at) || !at.closest(".osd")) return false;
    const s = box.getBoundingClientRect();
    const r = at.getBoundingClientRect();
    return (at.matches(".scrub") || (r.right > s.left && r.left < s.right)) && focusOn(stripEntry());
  };
  // Opened by keys or a remote, the focus goes to the checked chip (else the first); a pointer leaves it where it was.
  // Closed, it goes back to the opener when it was in the strip (gone with it now).
  createEffect(
    on(
      strip,
      (s, was) => {
        // The subtitle menu takes the focus by any input: the Subtitles button under it goes inert. It opens on the
        // language on, with the focus on its file (else Off).
        if (s === "subs") {
          setMenuOpen(untrack(chosenLanguage));
          // In a microtask, once it has rendered and before any next key: a press that came in a frame later went to the
          // Subtitles button gone inert, and the shared keys sent it anywhere. Never over a focus already inside it.
          return queueMicrotask(() => {
            const el = document.activeElement?.closest(".smenu") ? null : menuEntry();
            if (el) {
              focusEl(el);
              el.scrollIntoView({ block: "nearest" });
            }
          });
        }
        if (s) return autoFocusSoon(stripEntry);
        const at = document.activeElement;
        // The opener outside any inert region, found in script: Chromium 79 throws on `:not([inert] *)`.
        if (was && (!at || at === document.body || !at.isConnected)) focusOn([...document.querySelectorAll<HTMLElement>(`[data-f="player:${was}"]`)].find((el) => !el.parentElement?.closest("[inert]")));
      },
      { defer: true },
    ),
  );
  // Whether the press under way only closed a strip (D21): no play or pause, no seek, no full screen with it.
  let closedStrip = -Infinity;
  // Presses on the screen so far: the one that closed a strip is `closedStrip`.
  let presses = 0;

  // How the row fits (D16 desktop and TV, D17 phone): measured, at any width. Each candidate state is laid out in
  // turn within one task (nothing paints between) with the shift's and Next's room and the Subtitles value's longest
  // width always counted (`data-measure`), so the answer depends on the width and film or series alone.
  const fitBar = () => {
    const el = osdEl;
    const left = el?.querySelector<HTMLElement>(".bl");
    const right = el?.querySelector<HTMLElement>(".br");
    if (!el?.isConnected || !left || !right) return;
    let fit: Fit = { leftWords: false, rightWords: false, chevrons: false, rows: 1 };
    if (!upright()) {
      el.toggleAttribute("data-measure", true);
      el.dataset.rows = "1";
      const at = (words: boolean, chevrons: boolean) => {
        el.toggleAttribute("data-lw", words);
        el.toggleAttribute("data-rw", words);
        el.toggleAttribute("data-chev", chevrons);
        return { l: left.offsetWidth, r: right.offsetWidth };
      };
      const gap = parseFloat(getComputedStyle(el).columnGap) || 0;
      if (form() === "phone") {
        const [words, chevrons] = [at(false, false), at(false, true)];
        const tl = el.querySelector<HTMLElement>(".tl");
        const inner = tl ? parseFloat(getComputedStyle(tl).columnGap) || 0 : 0;
        const times = [...el.querySelectorAll<HTMLElement>(".tl .num")].reduce((sum, n) => sum + n.offsetWidth + inner, 2 * gap);
        fit = phoneFit(el.clientWidth, times, words.l, { words: words.r, chevrons: chevrons.r });
      } else {
        const [words, icons, chevrons] = [at(true, false), at(false, false), at(false, true)];
        const transport = el.querySelector<HTMLElement>(".transport")?.offsetWidth ?? 0;
        fit = desktopFit((el.clientWidth - transport - 2 * gap) / 2, { words: words.l, icons: icons.l }, { words: words.r, icons: icons.r, chevrons: chevrons.r });
      }
      el.removeAttribute("data-measure");
    }
    el.toggleAttribute("data-lw", fit.leftWords);
    el.toggleAttribute("data-rw", fit.rightWords);
    el.toggleAttribute("data-chev", fit.chevrons);
    el.dataset.rows = String(fit.rows);
  };
  // The bar's height and its top (the strip's, when one is open), from its foot: Skip, Up Next, the subtitle
  // picker and the bottom scrim follow them (section 5), never a fixed offset.
  const barVars = () => {
    const el = osdEl;
    if (!el?.isConnected || !surface) return;
    const open = el.querySelector<HTMLElement>(".bstrip");
    surface.style.setProperty("--osd-h", `${el.offsetHeight}px`);
    surface.style.setProperty("--chrome", `${el.offsetHeight - (open?.offsetTop ?? 0)}px`);
  };
  let barWidth = -1;
  const mountBar = (el: HTMLElement) => {
    osdEl = el;
    barWidth = -1;
    const sizes = new ResizeObserver(() => {
      // Only a new width can change the fit; the rows it chose change the height. On the next frame, so the height
      // it changes is never a size change inside the observer's own callback.
      requestAnimationFrame(() => {
        if (el.clientWidth !== barWidth) {
          barWidth = el.clientWidth;
          fitBar();
        }
        barVars();
        placeCues();
      });
    });
    sizes.observe(el);
    onCleanup(() => sizes.disconnect());
  };

  const report = () => {
    const p = playback();
    if (!p || duration() <= 0 || engine.unreached()) return;
    void p.command({ type: "progress", positionMs: Math.round(engine.position() * 1000), durationMs: Math.round(duration() * 1000), paused: paused(), rate: rate() });
  };

  // The subtitle timing listens to the sound being played while the core asks (audio/speech-tap.ts), and the core's
  // playhead follows a seek, a play and a speed change at once rather than at the next tick.
  onMount(() => {
    const video = engine.view as HTMLVideoElement;
    const speech = createSpeechTap(video, (c) => void playback()?.command(c));
    createEffect(() => {
      const u = url();
      const audio = engine.tracks().find((t) => t.kind === "audio" && t.selected)?.id ?? "default";
      speech.set({ listen: snap()?.listen === true, track: u ? `${u}#${audio}` : null });
    });
    // The core saves at most every few seconds. Nothing saves a paused film's last place later, and the page's core
    // dies with its tab, so the page reports once more when that time is over.
    let later: ReturnType<typeof setTimeout> | undefined;
    const now = () => {
      report();
      if (!coreInPage()) return;
      clearTimeout(later);
      later = setTimeout(report, SAVED_BY_MS);
    };
    const moves = ["seeked", "play", "ratechange", ...(coreInPage() ? ["pause"] : [])];
    for (const type of moves) video.addEventListener(type, now);
    onCleanup(() => {
      speech.stop();
      clearTimeout(later);
      for (const type of moves) video.removeEventListener(type, now);
    });
  });

  // The page says which engine draws the picture; with mpv under it, the
  // page turns transparent while the player is open (player.css).
  onMount(() => {
    document.documentElement.dataset.engine = engine.kind;
    onCleanup(() => delete document.documentElement.dataset.engine);
  });

  onMount(() => {
    wake();
    const timer = setInterval(() => !paused() && report(), PROGRESS_MS);
    // A tab closed or reloaded: closing the view saves the last report, if the Worker lives to read it. Firefox
    // stops it before it reads what `pagehide` sends, so `beforeunload` sends it; nothing in the player asks the
    // viewer to stay, so the page does go.
    const leaving = () => {
      report();
      void playback()?.close();
    };
    if (coreInPage()) window.addEventListener("beforeunload", leaving);
    onCleanup(() => window.removeEventListener("beforeunload", leaving));
    // While the controls are hidden, the first press only shows them.
    // A held Back already took a step in the player (see onKey).
    let backStepped = false;
    const onKey = (e: KeyboardEvent) => {
      // Versions over the player owns the keys; its Back closes it.
      if (layer()) {
        if (isBackKey(e)) {
          e.preventDefault();
          closeLayer();
        }
        return;
      }
      // Backspace in the subtitle search deletes a letter.
      const typing = e.target instanceof HTMLInputElement && e.target.type !== "range";
      const back = e.key === "Escape" || (e.key === "Backspace" && !typing) || e.key === "GoBack" || e.keyCode === 10009 || e.keyCode === 461;
      const webos = isWebOS();
      const media = mediaKey(e, webos);
      if (media === "MediaPlayPause" || media === "MediaPlay" || media === "MediaPause" || (webos && media === "MediaStop")) {
        e.preventDefault();
        // A card owns the screen: the film behind it stays as it is.
        if (ended() || document.querySelector(".endcard")) return;
        // The LG remote has its own Play, Pause and Stop: each does only that. Elsewhere they toggle, as before.
        if (!webos || media === "MediaPlayPause" || (media === "MediaPlay") === paused()) toggle();
        else wake();
        return;
      }
      if (media === "MediaFastForward" || media === "MediaRewind") {
        e.preventDefault();
        if (ended() || document.querySelector(".endcard")) return;
        seek(media === "MediaRewind" ? -10 : 10);
        return;
      }
      // Back in a language's options steps back to the languages (off the TV).
      if (back && panel() === "subs" && subLanguage() && form() !== "tv") {
        e.preventDefault();
        e.stopImmediatePropagation();
        const was = subLanguage();
        setSubLanguage(null);
        autoFocusSoon(() => document.querySelector<HTMLElement>(`[data-f="sublang:${was}"]`));
        return;
      }
      if (back && panel()) {
        e.preventDefault();
        e.stopImmediatePropagation();
        backStepped = true;
        setPanel(null);
        return;
      }
      // Back with a shift in adjust mode or a strip open (plans/player-bar.md 6): adjust mode first, then Style's row,
      // then the strip (focus back to its opener); then today's order. A held Back takes one step: its repeats after
      // that step are swallowed until the key is let go, so it never leaves the player in the same press.
      if (back && e.repeat && backStepped) {
        e.preventDefault();
        e.stopImmediatePropagation();
        return;
      }
      if (back && (adjust() || strip())) {
        e.preventDefault();
        e.stopImmediatePropagation();
        backStepped = true;
        stepBack();
        return;
      }
      // An end or no-version card owns the screen: keys work on it as usual.
      if (ended() || document.querySelector(".endcard")) return;
      if (!panel() && !(e.target as Element | null)?.closest?.("input, textarea, select")) {
        // G and H shift the subtitles earlier and later on a desktop (D11), with no modifier and only while the shift
        // shows; with the controls hidden the same press wakes them, so the new value is in sight.
        if ((e.key === "g" || e.key === "h") && form() === "desktop" && !e.altKey && !e.ctrlKey && !e.metaKey && canShift()) {
          e.preventDefault();
          e.stopImmediatePropagation();
          // One step a press: the keyboard's own repeat never sets the speed (section 6).
          if (!e.repeat) shiftTo(nudge(subDelay(), (e.key === "g" ? -1 : 1) * QUICK_STEP));
          return;
        }
        // Into and out of an open strip by arrows (section 6).
        if (osd() && strip() && !adjust() && stripKey(e.key)) {
          e.preventDefault();
          e.stopImmediatePropagation();
          wake();
          return;
        }
        // Space and K play or pause from anywhere; Space on a focused control
        // with the controls up stays that control's own press.
        // With Ctrl, Cmd or Alt a letter is the browser's own chord.
        const plain = !e.altKey && !e.ctrlKey && !e.metaKey;
        const onControl = (document.activeElement as Element | null)?.closest("button, a, [role=slider], input");
        if ((plain && (e.key === "k" || e.key === "K")) || (e.key === " " && (!osd() || !onControl))) {
          e.preventDefault();
          e.stopImmediatePropagation();
          toggle();
          return;
        }
        // F, as on YouTube and Netflix: full screen in and out (a desktop).
        if (plain && (e.key === "f" || e.key === "F") && form() === "desktop") {
          e.preventDefault();
          e.stopImmediatePropagation();
          toggleFull();
          return;
        }
        // A stalled frame offering Choose another version: the first arrow shows the controls with it focused.
        if (!osd() && wait() === "stall" && another() && e.key.startsWith("Arrow")) {
          e.preventDefault();
          e.stopImmediatePropagation();
          wake();
          document.querySelector<HTMLElement>(zapping() ? '[data-f="player:zap"]' : '[data-f="player:another"]')?.focus();
          return;
        }
        // Controls hidden: Left and Right skip 10 s and bring the controls up,
        // as a click on the Apple TV remote's edge does.
        if (!osd() && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
          e.preventDefault();
          e.stopImmediatePropagation();
          seek(e.key === "ArrowLeft" ? -10 : 10);
          return;
        }
      }
      // Skip and Up Next stay on screen with the controls hidden: Enter on
      // them acts at once instead of only waking the controls.
      const onScreen = (document.activeElement as HTMLElement | null)?.closest(".skip-wrap, .next");
      if (!osd() && !back && !(onScreen && e.key === "Enter")) {
        e.preventDefault();
        e.stopImmediatePropagation();
      }
      wake();
    };
    window.addEventListener("keydown", onKey, { capture: true });
    const backUp = (e: KeyboardEvent) => isBackKey(e) && (backStepped = false);
    window.addEventListener("keyup", backUp, { capture: true });
    onCleanup(() => window.removeEventListener("keyup", backUp, { capture: true }));
    onCleanup(() => {
      clearInterval(timer);
      clearTimeout(hideTimer);
      window.removeEventListener("keydown", onKey, { capture: true });
      // The last progress and delay go before the view closes; anything the
      // page sends after (the video's own pause as it leaves) is a no-op.
      report();
      sendDelay();
      // Once the core has the last report, what is new goes to the other devices.
      void playback()?.close().then(() => joined() && void syncNow());
      // Show them lasts while the player is open: the shared Versions view leaves larger files out again (2.4.5).
      void showLarger(false)?.catch(() => undefined);
      engine.stop();
    });
  });

  // A new source (first start or failover) keeps the position.
  const start = sourceStart();
  const place = () => engine.unreached() || engine.position();
  createEffect(
    on(url, (u, prev) => {
      if (!u) {
        if (prev) start.stop(place());
        return;
      }
      loaded.load();
      // Ready under Versions, or in place of a film the viewer paused: it loads held, so nothing plays or sounds
      // until the viewer plays it.
      const hold = untrack(() => layer() || (!playAsked && started() && paused()));
      playAsked = false;
      const from = untrack(snap);
      engine.load(u, prev ? place() : start.next(props.startOver ? 0 : (snap()?.resumeMs ?? 0) / 1000), hold, from ? { ...from, picture: props.kind === "movie" || props.kind === "series" } : undefined);
    }),
  );
  // The file is read after it loads: a sound track its name said nothing of (page build).
  const fileSound = createMemo(() => coreInPage() && !!snap()?.fileSound);
  createEffect(() => fileSound() && engine.expectSound?.());
  // The core takes the saved position away once this file's length shows another title (far off the
  // title's runtime, QA r2 Q5 row 10): the file goes to its start. Within one playback view only.
  createEffect(
    on(
      () => [playback(), snap()?.resumeMs] as const,
      ([view, now], before) => {
        if (before && before[0] === view && typeof before[1] === "number" && now === null) engine.seek(0);
      },
    ),
  );

  const toggle = () => {
    engine.toggle();
    wake();
  };
  // Whether the pointer press under way only woke the controls.
  let woke = false;
  // A click on a control or a card, not on the picture. Read on the event's path, not its target: a button's
  // click can swap its icon (Play to Pause, Mute to Unmute), and the old icon, the target, has left the page by
  // the time the click reaches the surface (QA r1 Q5 rows 8, 9).
  const onControls = (e: MouseEvent) =>
    e.composedPath().some((n) => n instanceof Element && n.matches("button, a, input, [role=slider], aside, .endcard, .skip-wrap, .next, .osd, .smenu"));
  const seek = (delta: number) => {
    if (!duration()) return;
    engine.seek(Math.min(Math.max(0, engine.position() + delta), duration() - 0.5));
    wake();
  };
  const seekAt = (e: PointerEvent & { currentTarget: HTMLElement }) => {
    const r = e.currentTarget.getBoundingClientRect();
    const at = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    engine.seek(Math.min(at * duration(), duration() - 0.5));
    wake();
  };
  const cycleSpeed = () => engine.setRate(SPEEDS[(SPEEDS.indexOf(rate()) + 1) % SPEEDS.length] ?? 1);

  // The core serves every subtitle as UTF-8 WebVTT on a loopback URL.
  const showSubtitle = (t: SubtitleTrack | null) => {
    setSubError(null);
    setSubQuiet(null);
    const sub = t ? { url: t.url, lang: t.lang } : null;
    // The element first: what the new track sets off reads the new file's cues.
    engine.setSubtitle(sub);
    setTrack(sub);
  };
  const pickSubtitle = (t: SubtitleTrack | null) => {
    setPanel(null);
    showSubtitle(t);
  };
  // The second line (plans/dual-subtitles.md 6.1): the core's track, or none.
  const showSecond = (t: SubtitleTrack | null) => {
    const sub = t ? { url: t.url, lang: t.lang } : null;
    setSecond(sub);
    engine.setSubtitle(sub, 2);
    // The old file's lines never stay over a gap in the new one's dialogue.
    setSecondLines([]);
    setTopAt(null);
  };
  // The viewer's own second line, or Off, wins over the core's for the rest of this play; the core keeps it as
  // the profile's (`spoken`: the Spoken language row, kept as the audio's language).
  let chose2 = false;
  // Whether the viewer's pick in this play is the Spoken language row (null before one): the row's check
  // follows the pick, not the profile, which a kids profile does not write.
  const [spokenPick, setSpokenPick] = createSignal<boolean | null>(null);
  const chooseSecond = (t: SubtitleTrack | null, spoken = false) => {
    chose2 = true;
    setSpokenPick(spoken);
    void playback()?.command({ type: "secondSubtitleChosen", url: t?.url ?? null, spoken });
    setPanel(null);
    showSecond(t);
  };
  // The Spoken language row with no track of it here: nothing shows now, and the profile keeps the choice
  // for the next titles.
  const keepSpoken = () => {
    // While the list is still out the core's own pick may yet bring the spoken track: keep following it.
    if (!snap()?.subtitlesPending) chose2 = true;
    setSpokenPick(true);
    void op("setPrefs", { patch: { secondSubtitle: "audio" } }).catch(() => undefined);
    setPanel(null);
    showSecond(null);
  };

  // The viewer's own pick, or Off, wins over the core's start pick for the
  // rest of this play, and the core remembers it for the title.
  let chose = false;
  const chooseSubtitle = (t: SubtitleTrack | null) => {
    chose = true;
    void playback()?.command({ type: "subtitleChosen", url: t?.url ?? null });
    pickSubtitle(t);
  };
  // Notes already said, for the playing source (they clear with it).
  let notesSeen = 0;
  // The core's start pick (`autoSubtitle`, plans/m13-subtitle-languages.md
  // 6): turned on once the list settles, unless the viewer chose already.
  // A new version (the core moved on) first drops the old one's subtitle,
  // which went with its source, so the new one's start pick applies; the
  // core keeps the viewer's own choice for the title and carries it over.
  // One effect, so the drop always comes before the pick.
  let version: string | null = null;
  createEffect(() => {
    const s = snap();
    const k = s?.key ?? null;
    if (k && version && k !== version) {
      chose = false;
      chose2 = false;
      setSpokenPick(null);
      notesSeen = 0;
      setSubError(null);
      setTrack(null);
      engine.setSubtitle(null);
      showSecond(null);
    }
    if (k) version = k;
    // The second line follows the core's as a level until the viewer picks one: a change of the first line may
    // move it, or turn it off (null).
    if (!chose2) {
      const want = s?.subtitles.find((t) => t.url === s?.autoSecondSubtitle) ?? null;
      if (untrack(second)?.url !== want?.url) showSecond(want);
    }
    const auto = s?.autoSubtitle;
    if (!auto || chose) return;
    // Once the file has opened, its own track in that language (not forced)
    // wins over the core's, even one already on (plans/player-polish.md 2.2).
    const files = engine.tracks().filter((t) => t.kind === "sub");
    const pick = startOption(pickerLanguages(s?.subtitles ?? [], files, languageName), auto);
    if (!pick) return;
    if ("file" in pick) {
      if (pick.file.selected) return;
      if (untrack(track)) showSubtitle(null);
      engine.selectTrack("sub", pick.file.id);
    } else if (untrack(track)?.url !== pick.track.url) showSubtitle(pick.track);
  });

  // The start subtitle the core could not read leaves the list and the core names the next best as
  // `autoSubtitle` (applied above while the viewer has not chosen): a track that left the list is
  // off at once, note or no note. With none left, the quiet line.
  createEffect(() => {
    // The list is read first, every run: the snapshot is a store, so an effect that skipped reading it
    // while nothing was on would never hear it change.
    const listed = new Set((snap()?.subtitles ?? []).map((t) => t.url));
    const shown = untrack(track);
    if (shown && !listed.has(shown.url)) {
      setTrack(null);
      engine.setSubtitle(null);
    }
    const two = untrack(second);
    if (two && !listed.has(two.url)) showSecond(null);
  });
  createEffect(
    on(
      () => !!snap()?.startSubtitleFailed,
      (failed) => {
        if (failed && !chose) setSubQuiet(choiceWords.player.subtitlesFailed);
      },
    ),
  );

  // A file the core could not serve plays as an empty track and comes back
  // as a note. Only the picked track is fetched, so a new note is about it:
  // say so, and turn it off when it left the list.
  createEffect(() => {
    const notes = snap()?.subtitleNotes ?? [];
    const fresh = notes.length > notesSeen ? notes[notes.length - 1] : undefined;
    notesSeen = notes.length;
    const picked = untrack(track);
    if (!fresh || !picked) return;
    setSubError(subtitleNote(fresh));
  });

  const remaining = () => Math.max(0, duration() - time());
  const endsAt = () => {
    // Nothing ends once every source failed.
    if (!duration() || snap()?.phase === "failed") return null;
    const at = new Date(Date.now() + (remaining() / rate()) * 1000);
    return at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  };
  // The core looks up skip segments once it knows the length of the version
  // that plays; a failover is a new version (new key), so it hears again.
  const durationSent = new Set<string>();
  const sendDuration = () => {
    const p = playback();
    const key = snap()?.key;
    if (!p || !key || durationSent.has(key) || duration() <= 0) return;
    durationSent.add(key);
    void p.command({ type: "duration", key, durationMs: Math.round(duration() * 1000) });
  };

  // The segment under the playhead, active on [startMs, endMs).
  const segment = (): Segment | null => {
    const t = time() * 1000;
    return snap()?.segments.find((s) => t >= s.startMs && t < s.endMs) ?? null;
  };
  // Credits that run to the end of the file lead into Up Next rather than a seek.
  const creditsToEnd = (s: Segment) => s.kind === "credits" && duration() > 0 && s.endMs >= duration() * 1000 - 1000;
  // Where Skip credits was pressed; seeking back before it hides Up Next again.
  const [skippedAt, setSkippedAt] = createSignal<number | null>(null);
  // Manual only: the viewer presses Skip; the player never jumps by itself.
  const skip = (s: Segment) => {
    if (creditsToEnd(s)) {
      if (next() && !stopped()) setSkippedAt(s.startMs);
      else engine.seek(Math.max(0, duration() - 0.05));
    } else {
      engine.seek(s.endMs / 1000);
    }
    wake();
  };

  const next = () => snap()?.next ?? null;
  // Cancel on Up Next: this play does not go on to the next episode by itself. It keeps playing, and its end card
  // shows at the end. The page is keyed per play, so the next play starts without it.
  const [stopped, setStopped] = createSignal(false);
  const stopAutoplay = () => {
    setStopped(true);
    autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="player:toggle"]'));
  };
  // Up Next: from the release-matched credits start when the core knows it,
  // else the last NEXT_AT seconds, or at once after Skip credits.
  const showNext = () => {
    // A panel open (Subtitles during the credits) or Versions over the play: Up Next waits, as Skip does.
    if (!next() || stopped() || duration() <= 60 || ended() || panel() || layer()) return false;
    const skipped = skippedAt();
    if (skipped !== null && time() * 1000 >= skipped) return true;
    const at = snap()?.nextAtMs;
    return at !== null && at !== undefined ? time() * 1000 >= at : remaining() <= NEXT_AT;
  };
  const showSkip = () => !!segment() && !showNext() && !panel() && !ended();
  // Skip takes focus when it appears, like Up Next; when it goes, focus goes
  // back to play and pause if it was on Skip.
  createEffect(
    on(
      () => (showSkip() ? `${segment()?.kind}:${segment()?.startMs}` : null),
      (now, was) => {
        if (now && now !== was) {
          autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="player:skip"]'));
        } else if (!now && was && document.activeElement !== surface && !document.activeElement?.closest(".player-scr [data-f]")) {
          // With the controls hidden the play button is not on screen: the focus rests on the picture until they return.
          if (idle()) {
            parked = "player:toggle";
            autoFocusSoon(() => surface);
          } else autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="player:toggle"]'));
        }
      },
    ),
  );
  const nextHref = () => {
    const n = next();
    if (!n) return null;
    const binge = snap()?.bingeGroup;
    return `${playPath(props.kind, props.id, n.videoId)}${binge ? `?binge=${encodeURIComponent(binge)}` : ""}`;
  };
  // The next episode's Versions open at the core's Ready and stay held while this one plays, so Next and autoplay
  // find its pick settled (plans/idle-prefetch.md 2.1). Its params are the ones nextHref's page asks for.
  const [sourceReady, setSourceReady] = createSignal(false);
  createEffect(() => {
    if (snap()?.phase === "ready") setSourceReady(true);
  });
  const nextHold = playerHold(releaseVersions);
  createEffect(() => {
    const n = next();
    const downloaded = ctx.title.state.episodes.find((e) => e.videoId === n?.videoId)?.download?.state === "done";
    const videoId = nextToHold(sourceReady(), n, downloaded);
    const p = videoId ? versionsParams(ctx.title, props.kind, props.id, videoId, snap()?.bingeGroup ?? undefined) : null;
    untrack(() => nextHold.want(p && versionsKey(p), () => holdVersions(p)));
  });
  // The play ends: the held view closes with it, unless the page it went to (Next's) keeps it.
  onCleanup(() => nextHold.leave());
  // Another version of this video (the failure card's offer): a new play at
  // its own address, on the same Versions view (same binge group).
  const playKey = (key: string) =>
    navigate(`${playPath(props.kind, props.id, props.videoId)}${props.binge ? `?binge=${encodeURIComponent(props.binge)}` : ""}`, { replace: true, state: { ...playState(key), ...carried() } });
  // The layer opens on its Play; closed, it hands its choice to the player, else the focus comes back here.
  createEffect(
    on(
      layer,
      (open) => {
        const choice = picked;
        picked = null;
        if (open) return restoreSoon(false);
        // The app's Back marked a Back for a new screen; the path did not change.
        takeBack();
        if (choice) return playKey(choice);
        if (resume) engine.play();
        resume = false;
        autoFocusSoon(
          () =>
            document.querySelector<HTMLElement>('[data-f="player:another"]:not([inert])') ??
            (opener ? document.querySelector<HTMLElement>(`[data-f="${opener}"]:not([inert])`) : null) ??
            document.querySelector<HTMLElement>('[data-f="player:toggle"]'),
        );
      },
      { defer: true },
    ),
  );
  // A start (a new source, the core moving on, a zap) or the end card takes the bar away: an open strip goes with it, so
  // the bar and the title never stay inert under a strip that is not drawn.
  createEffect(on(() => ended() || wait() === "start", (gone) => gone && closeStrip()));
  // D23: Skip or Up Next appearing closes an open strip; they take their usual place and focus.
  createEffect(on(() => showSkip() || showNext(), (shown) => shown && closeStrip()));
  // Up Next takes focus when it appears, like Skip buttons on other players.
  createEffect(
    on(showNext, (shown, was) => {
      if (shown && !was) {
        setOsd(true);
        autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="next:play"]'));
      }
    }),
  );
  // Opening a panel moves focus into it (the press asked for it); closing
  // returns to the button that opened it.
  // All subtitle options opens from the subtitle menu and closes back to it: on All subtitle options after Back, on the
  // playing file (its language open) or Off after a pick there.
  const onNow = () => track()?.url ?? fileSubs().find((t) => t.selected)?.id ?? null;
  let onAtAll: string | null = null;
  createEffect(
    on(panel, (p, was) => {
      if (p) onAtAll = untrack(onNow);
      if (!p && was && untrack(strip) === "subs") {
        const same = untrack(onNow) === onAtAll;
        if (!same) setMenuOpen(untrack(chosenLanguage));
        return autoFocusSoon(() => (same ? document.querySelector<HTMLElement>('[data-f="strip:all"]') : menuEntry()));
      }
      const target = p
        ? (document.querySelector<HTMLElement>(".panel .opt.on") ?? document.querySelector<HTMLElement>(".panel .opt"))
        : was
          ? document.querySelector<HTMLElement>(`[data-f="player:${was}"]`)
          : null;
      if (target) autoFocusSoon(() => target);
    }),
  );

  // The end of the file: an end card with the next step, never a dead end.
  const onEnded = () => {
    report();
    const href = nextHref();
    // Never from under Versions: the viewer is choosing what plays.
    if (href && prefs.state.data?.autoplayNext && !stopped() && !layer()) navigate(href, { replace: true, state: { ...carried(), autoNext: true } });
    else {
      setOsd(false);
      setEnded(true);
    }
  };
  createEffect(
    on(ended, (e) => {
      if (e) autoFocusSoon(() => document.querySelector<HTMLElement>(".endcard [data-autofocus]"));
    }),
  );
  const playAgain = () => {
    setStopped(false);
    setEnded(false);
    setSkippedAt(null);
    engine.seek(0);
    engine.play();
  };
  // The engine's own tracks (player/engine.ts): mpv lists the file's audio
  // and subtitle tracks; the <video> engine at most the audio ones.
  const audioTracks = () => engine.tracks().filter((t) => t.kind === "audio").map(unnamed);
  // Audio: the track the engine reports, else what the playing version says.
  const audioText = () => {
    const picked = audioTracks().find((t) => t.selected);
    if (picked && audioTracks().length > 1) return audioTrackName(picked, audioTracks().indexOf(picked), audioTracks().length);
    const lang = playing()?.languages[0];
    const channels = playing()?.features.find((f) => /^\d\.\d$|Atmos/.test(f));
    return [lang ? languageName(lang) : null, channels].filter(Boolean).join(" ") || "Default";
  };
  // A subtitle inside the file replaces the core's one, and the other way round.
  const pickFileSub = (id: string) => {
    // A track in the file is the viewer's choice too, and its language the profile's.
    chose = true;
    const choice = fileChoice(fileSubs().find((t) => t.id === id)?.lang ?? null);
    if (choice) void playback()?.command(choice);
    pickSubtitle(null);
    engine.selectTrack("sub", id);
  };

  // With no track on: the languages the picker shows so far, and whether the core still asks.
  const subsOff = () => offSummary(pickerLanguages(snap()?.subtitles ?? [], fileSubs(), languageName).length, !!snap()?.subtitlesPending);
  // The Subtitles button's value: the language on, else the count.
  const subsText = () => {
    const on = track() ? snap()?.subtitles.find((t) => t.url === track()?.url) : undefined;
    const file = fileSubs().find((t) => t.selected);
    const first = track() ? (on?.languageName ?? languageName(track()?.lang ?? "")) : file?.lang ? languageName(file.lang) : null;
    if (!first) return subsOff().text;
    // Two lines on: "Turkish + English".
    const two = second() && firstOn() && !sameLanguage(firstLanguage(), secondLanguage()) ? snap()?.subtitles.find((t) => t.url === second()?.url) : undefined;
    return two ? `${first} + ${two.languageName}` : first;
  };
  // The Layout stepper (plans/dual-subtitles.md 5.1): the profile's, in this order.
  const LAYOUTS = ["stacked", "split", "oneBox"] as const;
  const layoutTune = () => {
    const at = Math.max(0, LAYOUTS.indexOf(layout()));
    const set = (i: number) => void op("setPrefs", { patch: { subtitleLayout: LAYOUTS[i] } }).catch(() => undefined);
    return {
      text: choiceWords.player.layouts[layout()],
      less: at > 0 ? () => set(at - 1) : undefined,
      more: at < LAYOUTS.length - 1 ? () => set(at + 1) : undefined,
    };
  };
  // The profile's look, written on each press and synced (plans/player-bar.md 4): size, position and background,
  // set from the strip's Style row (size also from the full picker).
  const setPref = (patch: Record<string, unknown>) => void op("setPrefs", { patch }).catch(() => undefined);
  const sizeAt = () => Math.max(0, SIZES.findIndex((s) => s.size === (prefs.state.data?.subtitleSize ?? "medium")));
  const setSize = (i: number) => {
    const s = SIZES[i];
    if (s) setPref({ subtitleSize: s.size });
  };
  const sizeTune = () => ({
    text: SIZES[sizeAt()]?.text ?? "100%",
    less: sizeAt() > 0 ? () => setSize(sizeAt() - 1) : undefined,
    more: sizeAt() < SIZES.length - 1 ? () => setSize(sizeAt() + 1) : undefined,
  });
  const position = () => prefs.state.data?.subtitlePosition ?? 8;
  const positionTune = () => {
    const [lower, higher] = [positionStep(position(), -1), positionStep(position(), 1)];
    return {
      text: positionText(position()),
      less: lower === null ? undefined : () => setPref({ subtitlePosition: lower }),
      more: higher === null ? undefined : () => setPref({ subtitlePosition: higher }),
    };
  };
  // D15: an upright phone draws three rows, and its lines sit in the band under the picture (Position does nothing).
  const upright = () => form() === "phone" && viewport().h > viewport().w;
  // The strip's languages (D5): the picker's own list, the one on now first, then the profile's, then the core's.
  // A hidden zap drops the release texts: they carry the title (plans/zap.md 2.3).
  const subTracks = () => (hidden() ? (snap()?.subtitles ?? []).map((t) => ({ ...t, release: null })) : (snap()?.subtitles ?? []));
  const languages = createMemo(() => pickerLanguages(subTracks(), fileSubs(), languageName));
  const chosenLanguage = () =>
    languages().find((l) => l.tracks.some((t) => t.url === track()?.url) || l.file.some((f) => !track() && f.selected))?.language ?? null;
  // The menu's languages (2.2.2): the one on, the profile's, then the core's; kept in the order they had when it opened,
  // new ones after them, so a pick never moves the row under the focus.
  const ordered = () => menuLanguages(languages(), chosenLanguage(), prefs.state.data?.subtitleLanguages ?? []);
  const [menuOpen, setMenuOpen] = createSignal<string | null>(null);
  let menuOrder: string[] = [];
  const menuLangs = createMemo(() => {
    if (strip() !== "subs") {
      menuOrder = [];
      return [];
    }
    for (const l of ordered()) if (!menuOrder.includes(l.language)) menuOrder.push(l.language);
    const byTag = new Map(languages().map((l) => [l.language, l]));
    return menuOrder.map((t) => byTag.get(t)).filter((l): l is NonNullable<typeof l> => !!l);
  });
  // The quick swap (plans/subtitle-strip.md 2): Up or Down on the bar's Subtitles turns on the next or previous file of
  // the language on, at once, and a toast names it and its fit for 3 s. With one file or none the keys move as before;
  // a held key swaps once, and at either end nothing changes and nothing is said again (lib/subtitles.ts swapKey).
  const [swap, setSwap] = createSignal<{ place: string; name: string; parts: CardPart[] } | null>(null);
  let swapTimer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(swapTimer));
  createEffect(on(strip, (s) => s && setSwap(null)));
  const quickSwap = (by: 1 | -1, repeat: boolean): boolean => {
    const l = languages().find((x) => x.language === chosenLanguage());
    const files = l ? languageFiles(l) : [];
    const at = files.findIndex((f) => ("file" in f ? !track() && f.file.selected : f.track.url === track()?.url));
    const key = swapKey(files.length, at, by, repeat);
    const i = key.to;
    const next = i === null ? undefined : files[i];
    if (!l || i === null || !next) return key.take;
    if ("file" in next) pickFileSub(next.file.id);
    else chooseSubtitle(next.track);
    const place = barWords.swapPlace.replace("{language}", l.name).replace("{n}", String(i + 1)).replace("{total}", String(files.length));
    const view = fileView(next, l.name, 40);
    setSwap({ place, ...view });
    // The bar's one polite line, as the quick shift's (emptied first, so the same words twice are said again).
    clearTimeout(sayTimer);
    setSaid("");
    queueMicrotask(() => setSaid([place, view.name, ...view.parts.map((p) => p.text)].join(", ")));
    clearTimeout(swapTimer);
    swapTimer = setTimeout(() => setSwap(null), SWAP_MS);
    wake();
    return true;
  };
  const nextName = () => {
    const n = next();
    return n ? barWords.names.nextEpisode.replace("{episode}", `${episodeLabel(n.season, n.episode)} ${n.title}`.trim()) : barWords.next;
  };
  // The fit again when what the groups hold changes (a value, a series' Next, full screen, the form or the phone
  // turned); the bar's measures when a strip or Style's row opens or closes.
  const later = (f: () => void) => requestAnimationFrame(f);
  createEffect(
    // Not the Subtitles value: it is measured at its longest, so a subtitle turned on or off never moves the row.
    on([audioText, rate, () => playing()?.quality, () => !!ctx.ref, () => !!next(), full, form, upright, canShift], () =>
      later(() => {
        fitBar();
        barVars();
        placeCues();
      }),
    ),
  );
  createEffect(on([strip, styleOpen], () => later(() => (barVars(), placeCues()))));
  onMount(() => void document.fonts?.ready.then(() => (fitBar(), barVars())));
  const pct = (x: number) => `${duration() ? Math.min(100, (x / duration()) * 100) : 0}%`;
  // The failure card's way to Versions (the plan's shared Step 3 table): "Choose another version"
  // after a failure, "Choose a version" when none plays here; primary and focused when nothing else is.
  const lone = (e?: EmptyVersions) => !!e && !emptyWords(e).steps.length;
  // Back is the one way on: no action of the state's own, and no line of the page's with its button.
  const backFirst = (s: { empty?: EmptyVersions; app?: AppReason }) => !s.app && lone(s.empty);
  const chooseVersion = (first = !snap()?.offer && !failed()) => (
    <RouteA
      class="btn big"
      classList={{ primary: first }}
      href={versionsPath(props.kind, props.id, props.videoId)}
      replace
      on:click={openLayer}
      data-f="player:versions"
      data-autofocus={first ? "" : undefined}
    >
      <Layers aria-hidden />
      {failed() || openError() ? nextVersion.another : choiceWords.empty.nothingPlaysHere.action}
    </RouteA>
  );
  const status = (): { tone: string; text: string; detail?: string; raw?: string; note?: string; busy: boolean; empty?: EmptyVersions; app?: AppReason } | null => {
    const t = titleError();
    if (t) return { tone: "bad", text: nextVersion.titleNotOpened, detail: t, raw: rawOf(ctx.title.state.status), busy: false };
    const v = ctx.versions();
    if (v?.state.status.state === "failed") return { tone: "bad", text: nextVersion.listNotLoaded, detail: v.state.status.reason, raw: rawOf(v.state.status), busy: false };
    // The playback could not open (a version no longer listed): a card with
    // the error under it, as Apple's, never a spinner.
    const open = openError();
    if (open) return { tone: "bad", text: nextVersion.notOpened, detail: open, busy: false };
    const s = snap();
    if (s?.phase === "ready") return null;
    // A Try again that failed again at once keeps the card, with "Trying
    // again" under its headline for the hold, as Android and Apple do.
    // Why nothing played, in the shared words when the core names it ("This didn't start"); a hand pick
    // with an offer says so.
    if (s?.phase === "failed") return { tone: "bad", text: s.empty && !s.offer ? emptyWords({ kind: s.empty, action: "none" }).text : nextVersion.failed(!!s.offer), note: again() ? nextVersion.tryingAgain : undefined, busy: false };
    if (s?.phase === "resolving") {
      // Moving on (the recommendation failed for a reason of its own), or Try again.
      const restart = restartLine(s, again());
      if (restart) return { tone: "warn", text: restart, busy: true };
      return { tone: "warn", text: startLine(), busy: true };
    }
    // A version picked by hand that Versions has not listed yet.
    if (props.chosen && !key()) return { tone: "warn", text: nextVersion.finding, busy: true };
    const vs = versions();
    // Why nothing can play, with its actions (the shared Step 3 table). The page says the app's line instead.
    const e = coreInPage() ? pageEmpty(vs) : vs?.empty;
    if (e) {
      const out = !unreleased(ctx.ref?.season != null ? ctx.episode()?.released : ctx.details()?.released);
      const app = coreInPage() && out && !kidsSession(profiles()) && offersApp(e.kind) ? appReason(e) : undefined;
      return { tone: "bad", text: app ? appLine(appDevice(), props.kind, app) : emptyWords(e).text, busy: false, empty: e, app };
    }
    // Never an addon's name while it waits.
    return { tone: "warn", text: ctx.details() ? nextVersion.findingBest : "Opening", busy: true };
  };
  // The pick as it starts: "Starting 1080p, 1.5 GB" (no addon's name).
  const startLine = () => {
    const r = playing();
    return r ? `Starting ${qualityText(r.quality)}${r.sizeBytes ? `, ${bytes(r.sizeBytes)}` : ""}` : "Starting";
  };

  // The loading layer (plans/player-polish.md 1.2): while there is no
  // picture yet, and on a stall after the first frame (the element waits for
  // data while playing; a seek's short wait does not count).
  const [stalled, setStalled] = createSignal(false);
  createEffect(() => {
    if (!started() || !waiting() || paused() || ended()) return setStalled(false);
    const t = setTimeout(() => setStalled(true), STALL_MS);
    onCleanup(() => clearTimeout(t));
  });
  const wait = createMemo((): Wait | null => {
    if (ended()) return null;
    const s = status();
    if (s) return s.busy ? "start" : null;
    // The URL is in, the first frame is not, and nothing paused it (a
    // browser that refuses to play on its own shows the controls instead).
    if (url() && !started() && !paused()) return "start";
    return stalled() ? "stall" : null;
  });
  // The core's progress until the player has the URL (it keeps the last it
  // sent once `start` clears at `ready`), then the player's own buffer fills
  // the rest; a stall fills from the buffer alone.
  const [coreFill, setCoreFill] = createSignal(0);
  createEffect(() => {
    const p = snap()?.start?.progress;
    if (p != null) setCoreFill(p);
  });
  const fill = () => {
    if (!url()) return startFill(coreFill(), 0);
    if (wait() === "stall") return startFill(0, bufferShare(buffered(), engine.position(), STALL_AHEAD_S));
    return startFill(coreFill(), bufferShare(buffered(), engine.position()));
  };
  const waitLines = () => (wait() === "stall" ? [] : loadingLines(status()?.text ?? startLine(), snap()?.start?.caption));
  // The core's "Choose another version" (plans/play-every-version.md 2e): 20 s into the start, or over a
  // stalled frame it may not move on from; under the stage line, laid out from the start but hidden and
  // inert, so nothing moves and nothing can focus it; never focused by itself; said once when it appears.
  const another = () => !!snap()?.chooseAnother && (wait() === "start" || wait() === "stall");
  // The controls are faded out (not while the loading screen waits: Back, its one control, stays).
  const idle = () => !osd() && !!url() && wait() !== "start";
  // A control holding focus must stay visible (A11Y-04): when the controls fade the focus goes to the picture and
  // the control is remembered, and the controls coming back give it to it again. Skip and Up Next stay on screen
  // with the controls hidden and keep their focus; so does the Back row while another version is offered.
  let surface: HTMLDivElement | undefined;
  let parked: string | null = null;
  createEffect(
    on(
      idle,
      (now) => {
        const at = document.activeElement as HTMLElement | null;
        if (now) {
          if (at?.closest(".osd, .ptitle") && !(another() && at.closest(".pback-row"))) {
            parked = at.dataset.f ?? null;
            surface?.focus({ preventScroll: true });
          }
        } else if (parked) {
          const key = parked;
          parked = null;
          if (at === surface) document.querySelector<HTMLElement>(`[data-f="${key}"]`)?.focus({ preventScroll: true });
        }
      },
      { defer: true },
    ),
  );
  // A wait for data mid-play, told to the core as it starts and ends (the core judges seeks and pauses).
  const midStall = createMemo(() => started() && waiting() && !paused() && !ended());
  createEffect(
    on(midStall, (stalled) => void playback()?.command({ type: "stalled", stalled, positionMs: Math.round(engine.position() * 1000) }), { defer: true }),
  );

  // A zap never offers another version or Try again (plans/zap.md 2.3): anything that ends its start before the first
  // frame (a failure) zaps on in place of this play, up to ZAP_TRIES in a row, then "Nothing played." The core's 20 s offer
  // is no miss: a torrent's first frame often comes at 16 to 26 s (Pixel walk 2026-11-18), and the core moves between
  // versions itself until its start budget ends in a failure.
  // After the first frame nothing zaps by itself.
  const zapOn = () => navigate(zapPath(props.zapKind, props.zapTries + 1), { replace: true, state: ownState(location.state) });
  const zapAgain = () => navigate(zapPath(props.zapKind), { replace: true, state: ownState(location.state) });
  const nothingPlayed = () => zapping() && props.zapTries + 1 >= ZAP_TRIES && !started() && !!status() && !status()?.busy;
  // Once: a snapshot that lands while the next zap opens never sends a second.
  let zappedOn = false;
  // The page left (Back while a dial turn saves): nothing navigates from it after.
  let gone = false;
  onCleanup(() => (gone = true));
  createEffect(() => {
    if (!zapping() || started() || nothingPlayed() || zappedOn) return;
    if (status() && !status()?.busy) {
      zappedOn = true;
      zapOn();
    }
  });
  createEffect(
    on(nothingPlayed, (n) => {
      if (n) autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="end:zap"]'));
    }),
  );
  // Turning the dial keeps it for the profile and zaps from the new place at once.
  const dial = () => prefs.state.data?.zapDial ?? "near";
  const turn = (to: Dial) => {
    if (to === dial()) return;
    void op("setPrefs", { patch: { zapDial: to } })
      .then(() => !gone && zapAgain())
      .catch(() => undefined);
  };
  // Laid out from the start, hidden and inert until the offer, so nothing moves and nothing focuses it.
  const anotherButton = () =>
    zapping() ? undefined : (
      <RouteA class="btn ld-another" classList={{ shown: another() }} href={layerHref()} on:click={openLayer} data-f="player:another" inert={!another()}>
        <Layers aria-hidden />
        {nextVersion.another}
      </RouteA>
    );
  return (
    <>
    <div
      class="player-scr"
      ref={surface}
      tabindex="-1"
      inert={layer() || undefined}
      data-scheme="dark"
      data-sublook={lookId()}
      style={{ ...lookVars(lookId()), "--cue-size": `${cueSize(lookId(), form(), picture() || firstPicture(viewport().w, viewport().h, canvasScale()), prefs.state.data?.subtitleSize ?? "medium")}px` }}
      classList={{ idle: idle(), started: started(), paused: pausedNow(), loading: wait() === "start", stalling: wait() === "stall", offering: another(), subs: strip() === "subs", sheet: upright() && (strip() === "subs" || layer()) }}
      onPointerMove={wake}
      // A control taking focus (a Tab, a click) brings the controls up, so it is never focused out of sight.
      on:focusin={(e) => (e.target as Element).closest(".osd, .ptitle") && wake()}
      onPointerDown={(e) => {
        // While the controls are hidden, a click only brings them back. A touch's click would land on the control that
        // just came up under the finger; one on Skip or Up Next, which stay up, is theirs.
        woke = !osd();
        presses++;
        if (woke) {
          e.preventDefault();
          wake();
          if (!onControls(e)) touchChangedScreen();
        }
        // D21: with a strip open, the first press outside it and the bar only closes it.
        if (strip() && !e.composedPath().some((n) => n instanceof Element && n.matches(".osd, .skip-wrap, .next, .smenu, .panel"))) {
          closedStrip = presses;
          closeStrip();
          wake();
        }
      }}
      onClick={(e) => {
        // With the controls up, a click on the picture plays or pauses (a
        // mouse; a touch screen shows and hides the controls). The press that closed a strip does nothing more.
        if (woke || form() !== "desktop" || !started() || presses === closedStrip) return;
        if (onControls(e)) return;
        toggle();
      }}
      // A double click on the picture: full screen in and out (its two
      // clicks played and paused, so the play goes on as it was); not when one of its presses closed a strip.
      onDblClick={(e) => {
        if (form() !== "desktop" || onControls(e) || presses - closedStrip <= 1) return;
        toggleFull();
      }}
    >
      <Backdrop src={ctx.details()?.background} class="player-bd" dim />
      {engine.view}
      {/* Not under a phone's panel (its sheet covers the foot) nor a card, nor over the loading layer (a start, a
          re-buffer, a move to another version); a TV's or a desktop's side panel draws over them. */}
      {/* One foot block: Stacked and One box draw the second line over the first in it, at 85%; Split draws it
          from the top at full size (plans/dual-subtitles.md 4). */}
      <Show when={(lines().length > 0 || (layout() !== "split" && secondLines().length > 0)) && cuesShown()}>
        <div
          class="cues"
          classList={{ small: shrink() }}
          ref={cuesEl}
          aria-live="off"
          style={{
            top: cueAt().top !== undefined ? `${cueAt().top}px` : undefined,
            bottom: cueAt().bottom !== undefined ? `${cueAt().bottom}px` : undefined,
            right: cueRight() === null ? undefined : `${cueRight()}px`,
          }}
        >
          <Show
            when={layout() === "oneBox"}
            fallback={
              <>
                <div class="cue-blk">
                  <Show when={layout() !== "split"}>
                    <For each={secondLines()}>{(l) => <span class="cue cue2" dir="auto">{l}</span>}</For>
                  </Show>
                  <For each={lines()}>{(l) => <span class="cue" dir="auto">{l}</span>}</For>
                </div>
              </>
            }
          >
            <div class="cue-box">
              <For each={secondLines()}>{(l) => <span class="cue cue2" dir="auto">{l}</span>}</For>
              <For each={lines()}>{(l) => <span class="cue" dir="auto">{l}</span>}</For>
            </div>
          </Show>
        </div>
      </Show>
      {/* Large's soft floor (lib/looks.ts): over the picture's foot while a line shows. */}
      <Show when={look().floor && lines().length > 0 && cuesShown()}>
        <div class="cue-floor" aria-hidden="true" />
      </Show>
      <Show when={layout() === "split" && secondLines().length > 0 && cuesShown()}>
        <div class="cues cues-top" ref={topEl} aria-live="off" style={{ top: `${topAt() ?? 0}px`, visibility: topAt() === null ? "hidden" : undefined }}>
          <For each={secondLines()}>{(l) => <span class="cue" dir="auto">{l}</span>}</For>
        </div>
      </Show>
      <Show when={placed().length > 0 && cuesShown()}>
        <div class="cues-at" aria-live="off">
          <For each={placed()}>
            {(c) => (
              <div class="cue-at" style={{ top: c.spot.top, left: c.spot.left, width: c.spot.width, "align-items": c.spot.align }}>
                {/* A line counted from the top: that many of its own lines down (1.3, its line height). */}
                <For each={c.lines}>
                  {(l, i) => (
                    <span class="cue" style={{ "margin-top": i() === 0 && c.spot.down ? `${c.spot.down * 1.3}em` : undefined }}>
                      {l}
                    </span>
                  )}
                </For>
              </div>
            )}
          </For>
        </div>
      </Show>
      {/* Paused, the picture steps back and the title says what it is, as
          the Apple TV app, Netflix and Infuse do. */}
      <div class="pdim" aria-hidden="true" />
      <Loading
        wait={wait()}
        fill={fill()}
        logo={hidden() ? undefined : ctx.details()?.logo}
        name={hidden() ? zapWords.zap : ctx.details()?.name}
        background={hidden() ? undefined : ctx.details()?.background}
        lines={waitLines()}
        action={form() === "tv" ? anotherButton() : undefined}
        deck={zapping() ? null : snap()?.deck}
        headAt={form() === "tv" ? undefined : headAt()}
        keys={form() === "tv"}
      />
      <p class="sr" aria-live="polite">
        {another() && !zapping() ? nextVersion.anotherReady : ""}
      </p>
      {/* The quick shift's one line once it settles (D12). */}
      <p class="sr said" aria-live="polite">
        {said()}
      </p>
      <div class="osd-top" />
      <div class="osd-bot" />

      <header class="ptitle" ref={titleEl} inert={strip() === "subs" || undefined}>
        {/* A remote has Back; a desktop and a phone have it here, in every state. */}
        <Show when={form() !== "tv"}>
          {/* Choose another version sits beside Back here (under the stage line on TV): Tab reaches it after Back. */}
          <div class="pback-row" ref={backRow}>
            <button class="pback" data-f="player:leave" aria-label="Back" onClick={goBack}>
              <ArrowLeft aria-hidden />
            </button>
            {anotherButton()}
          </div>
        </Show>
        <Show
          when={hidden()}
          fallback={
            <>
              <h1>{ctx.details()?.name ?? ""}</h1>
              <Show when={ctx.label()}>{(l) => <p>{l()}</p>}</Show>
              <Show when={pausedNow() && (ctx.episode()?.overview ?? ctx.details()?.description)}>{(t) => <p class="psyn">{t()}</p>}</Show>
            </>
          }
        >
          <h1>{zapWords.zap}</h1>
          {/* Nothing to name once nothing played. */}
          <Show when={!nothingPlayed()}>
            <button
              class="pill zap-what"
              data-f="player:what"
              onClick={() => {
                setRevealed(true);
                // The button goes with the answer: the focus moves on to its first way on.
                autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="player:fromstart"]'));
              }}
            >
              <Info aria-hidden />
              <b class="w">{zapWords.what}</b>
            </button>
          </Show>
        </Show>
        {/* What is this? answered: the name stays where it always is, with the ways to keep watching it. */}
        <Show when={zapping() && revealed()}>
          <div class="zap-acts" role="group" aria-label={zapWords.what}>
            {/* A plain play of this video from 0, in place of the zap: its progress counts at once. A plain link, so
                the router never marks it as the page it is on. */}
            <a
              class="pill"
              href={playPath(props.kind, props.id, props.videoId)}
              data-f="player:fromstart"
              on:click={(e) => {
                e.preventDefault();
                navigate(playPath(props.kind, props.id, props.videoId), { replace: true, state: { ...ownState(location.state), startOver: true } });
              }}
            >
              <RotateCcw aria-hidden />
              <b class="w">{zapWords.fromStart}</b>
            </a>
            <RouteA class="pill" href={titlePath(props.kind, props.id)} replace data-f="player:opentitle">
              <b class="w">{zapWords.openTitle}</b>
            </RouteA>
          </div>
        </Show>
      </header>
      <Show when={endsAt()}>{(t) => <p class="clock num">Ends at {t()}</p>}</Show>

      {/* A zap's start that ended, the third in a row: a quiet card, no versions and no Try again (plans/zap.md 2.3). */}
      <Show when={nothingPlayed()}>
        <section class="endcard" role="alert">
          <div class="end-body">
            <p class="st bad">
              <CircleAlert aria-hidden />
              {zapWords.nothingPlayed}
            </p>
            <div class="acts">
              <button class="btn primary big" data-f="end:zap" data-autofocus onClick={zapAgain}>
                <Shuffle aria-hidden />
                {zapWords.again}
              </button>
              <button class="btn big" data-f="end:back" onClick={goBack}>
                <ArrowLeft aria-hidden />
                Back
              </button>
            </div>
          </div>
        </section>
      </Show>
      {/* Still on its way: the loading layer says so (above). A zap moves on instead. */}
      <Show when={(!zapping() || started()) && status()}>
        {(s) => (
          <Show when={!s().busy}>
            {/* Nothing plays: a centered card with the way on, never a
                black screen with a line of text. */}
            <section class="endcard" role="alert">
              <div class="end-body">
                <p class="st bad">
                  <CircleAlert aria-hidden />
                  {s().text}
                </p>
                <Show when={s().detail}>{(d) => <Why class="end-detail" reason={d()} raw={s().raw} />}</Show>
                <Show when={s().note}>
                  {(n) => (
                    <p class="end-detail end-note" role="status">
                      <LoaderCircle aria-hidden class="spin" />
                      {n()}
                    </p>
                  )}
                </Show>
                <Show when={snap()?.attempts.length}>
                  <ul class="attempts">
                    <For each={groupFailures(snap()?.attempts ?? [])}>{(words) => <li>{words}</li>}</For>
                  </ul>
                </Show>
                <div class="acts">
                  {/* A version picked by hand failed for a reason of its
                      own: the ranking's next one, first and focused. */}
                  {/* A zap that played, then failed: zap on, never another version (its names carry the title). */}
                  <Show when={zapping()}>
                    <button class="btn primary big" data-f="end:zap" data-autofocus onClick={zapAgain}>
                      <Shuffle aria-hidden />
                      {zapWords.again}
                    </button>
                  </Show>
                  <Show when={!zapping() && snap()?.offer}>
                    {(o) => (
                      <button
                        class="btn primary big"
                        data-f="player:offer"
                        data-autofocus
                        onClick={() => playKey(o().key)}
                      >
                        <Play aria-hidden />
                        {nextVersion.play(o().label)}
                      </button>
                    )}
                  </Show>
                  {/* A playback that could not open: mostly a version no
                      longer listed, which Try again cannot bring back, so
                      Choose a version comes first and has the focus. */}
                  <Show when={!zapping() && openError() && !titleError()}>{chooseVersion()}</Show>
                  <Show when={!zapping() && s().empty}>
                    {(e) => (
                      <Show when={s().app} fallback={<EmptyActs empty={e()} at="player" big retry={props.retry} play={playKey} choose={chooseVersion()} />}>
                        {(why) => (
                          <>
                            <AppLink at="player:app" why={why()} big />
                            {/* The dimmed rows of a format can still be tried. */}
                            <Show when={why() === "format"}>{chooseVersion(!linksApp(appDevice(), why()))}</Show>
                          </>
                        )}
                      </Show>
                    )}
                  </Show>
                  {/* This play again from its first pick (`retry`), or the
                      playback opened again: what failed may be the moment. */}
                  <Show when={(failed() || openError() || titleError()) && failedAs() !== "nothingPlaysHere"}>
                    <button
                      class="btn big"
                      classList={{ primary: !snap()?.offer && (!openError() || !!titleError()) }}
                      data-f="player:retry"
                      data-autofocus={snap()?.offer || (openError() && !titleError()) ? undefined : ""}
                      onClick={() => {
                        playAsked = true;
                        if (titleError()) props.retry();
                        else if (openError()) setOpens((n) => n + 1);
                        else void playback()?.command({ type: "retry" });
                      }}
                    >
                      <RefreshCw aria-hidden />
                      Try again
                    </button>
                  </Show>
                  <Show when={!zapping() && !openError() && !titleError() && !s().empty && failedAs() !== "unreachable"}>{chooseVersion()}</Show>
                  {/* The one way on when nothing plays and the state has no action of its own. */}
                  <button
                    class="btn big"
                    classList={{ primary: backFirst(s()) }}
                    data-f="player:back"
                    data-autofocus={backFirst(s()) ? "" : undefined}
                    onClick={goBack}
                  >
                    <ArrowLeft aria-hidden />
                    Back
                  </button>
                </div>
              </div>
            </section>
          </Show>
        )}
      </Show>

      <Show when={ended()}>
        <section class="endcard" aria-label="Finished">
          <div class="end-body">
            <Show
              when={next()}
              fallback={
                <Show
                  when={!zapping()}
                  fallback={
                    // A zap's end: zap on, or go back (plans/zap.md 2.3). The name shows once asked.
                    <>
                      <Show when={!hidden()}>
                        <h2>{ctx.details()?.name}</h2>
                      </Show>
                      <div class="acts">
                        <button class="btn primary big" data-f="end:zap" data-autofocus onClick={zapAgain}>
                          <Shuffle aria-hidden />
                          {zapWords.again}
                        </button>
                        <button class="btn big" data-f="end:back" onClick={goBack}>
                          <ArrowLeft aria-hidden />
                          {backWords()}
                        </button>
                      </div>
                    </>
                  }
                >
                <>
                  <h2>{ctx.details()?.name}</h2>
                  <div class="acts">
                    {/* Back goes where the viewer came from: it names the title
                        only when that is the title page. */}
                    <button class="btn primary big" data-f="end:back" data-autofocus onClick={goBack}>
                      <ArrowLeft aria-hidden />
                      {backWords()}
                    </button>
                    <button class="btn big" data-f="end:again" onClick={playAgain}>
                      <RotateCcw aria-hidden />
                      Play again
                    </button>
                  </div>
                </>
                </Show>
              }
            >
              {(n) => (
                <>
                  <h2>
                    {episodeLabel(n().season, n().episode)} {n().title}
                  </h2>
                  <div class="acts">
                    <RouteA class="btn primary big" href={nextHref() ?? "#"} replace state={carried()} data-f="end:next" data-autofocus>
                      <SkipForward aria-hidden />
                      Next episode
                    </RouteA>
                    <button class="btn big" data-f="end:again" onClick={playAgain}>
                      <RotateCcw aria-hidden />
                      Play again
                    </button>
                    <button class="btn big" data-f="end:back" onClick={goBack}>
                      <ArrowLeft aria-hidden />
                      {backWords()}
                    </button>
                  </div>
                </>
              )}
            </Show>
          </div>
        </section>
      </Show>

      {/* The shared notice slot (plans/player-bar.md 5.1): Trakt's `reconnect` line first, for its 4 s, text only; a
          subtitle notice waits behind it and shows once it ends. */}
      <Show when={traktNotice()}>
        <p class="toast quiet trakt-toast" role="status">
          {traktWords.playerReconnect}
        </p>
      </Show>
      <Show when={!traktNotice() && subError()}>
        <p class="toast bad" role="status">
          <CircleAlert aria-hidden />
          {subError()}
        </p>
      </Show>
      <Show when={!traktNotice() && !subError() && subQuiet()}>
        {(text) => (
          <p class="toast quiet" role="status">
            <CaptionsOff aria-hidden />
            {text()}
          </p>
        )}
      </Show>

      {/* Not before the first frame: the loading screen has nothing to act on
          but Back (and on TV no focus at all). */}
      <Show when={url() && !ended() && wait() !== "start"}>
        <section class="osd" ref={mountBar} classList={{ upright: upright() }} aria-label="Playback controls" inert={panel() !== null || strip() === "subs" || undefined}>
          <div class="tl">
            <span class="num">{clock(time())}</span>
            <div
              class="scrub"
              role="slider"
              tabindex="0"
              aria-label="Position"
              aria-valuemin={0}
              aria-valuemax={Math.round(duration())}
              aria-valuenow={Math.round(time())}
              aria-valuetext={`${clock(time())} of ${clock(duration())}`}
              data-f="player:scrub"
              onKeyDown={(e) => {
                if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
                  e.preventDefault();
                  seek(e.key === "ArrowLeft" ? -10 : 10);
                }
              }}
              // A press seeks there and a drag follows the pointer (mouse and touch).
              onPointerDown={(e) => {
                if (e.button !== 0 || !duration()) return;
                e.currentTarget.setPointerCapture(e.pointerId);
                seekAt(e);
              }}
              onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && seekAt(e)}
            >
              <For each={buffered()}>{([a, b]) => <i class="buf" style={{ left: pct(a), width: `calc(${pct(b)} - ${pct(a)})` }} />}</For>
              <i class="pos" style={{ width: pct(time()) }} />
              <b class="knob" style={{ left: pct(time()) }} />
            </div>
            <span class="num">-{clock(remaining())}</span>
          </div>
          {/* Left: Audio, Speed, Versions, each its icon and value (D1). */}
          <div class="bl">
            <button
              class="pill"
              data-f="player:audio"
              aria-label={`${barWords.names.audio}, ${audioText()}`}
              title={barWords.names.audio}
              aria-expanded={strip() === "audio"}
              onClick={() => toggleStrip("audio")}
            >
              <AudioLines aria-hidden />
              <small class="w">{audioText()}</small>
            </button>
            {/* webOS plays HLS itself at 1x only (plans/webos.md section 4): no speed there, and none until the core says
                the source is a file. */}
            <Show when={!isWebOS() || hls() === false}>
              <button class="pill spd" data-f="player:speed" aria-label={`${barWords.names.speed}, ${rate()}x`} title={barWords.names.speed} onClick={cycleSpeed}>
                <Gauge aria-hidden />
                {/* Never dropped with the other words: the speed is shown nowhere else (R5-19). */}
                <small class="num">{rate()}x</small>
              </button>
            </Show>
            {/* Leaving for Versions or Episodes replaces this play in history:
                Back from the next play goes to Versions, then the title, never to this one. */}
            {/* A zap: Zap again in Versions' place; release names carry the title (plans/zap.md 2.3). */}
            <Show
              when={!zapping()}
              fallback={
                <button class="pill" data-f="player:zap" aria-label={zapWords.again} title={zapWords.again} onClick={zapAgain}>
                  <Shuffle aria-hidden />
                  <b class="w">{zapWords.again}</b>
                </button>
              }
            >
              <RouteA
                class="pill"
                href={versionsPath(props.kind, props.id, props.videoId)}
                replace
                // TV: over the paused play, as "Choose another version" opens it; Back resumes (plans/tv-dpad.md W9).
                on:click={openLayer}
                data-f="player:versionsact"
                aria-label={[barWords.names.versions, playing() ? qualityCell(playing()?.quality ?? "") : ""].filter(Boolean).join(", ")}
                title={barWords.names.versions}
              >
                <Layers aria-hidden />
                <small class="w">{playing() ? qualityCell(playing()?.quality ?? "") : ""}</small>
              </RouteA>
            </Show>
          </div>
          <div class="transport">
              <button class="round" data-f="player:back10" aria-label="Back 10 seconds" onClick={() => seek(-10)}>
                <RotateCcw aria-hidden />
                <span class="round-n num" aria-hidden="true">
                  10
                </span>
              </button>
              <button class="round main" data-f="player:toggle" data-autofocus aria-label={paused() ? "Play" : "Pause"} onClick={toggle}>
                <Show when={paused()} fallback={<Pause aria-hidden class="fill" />}>
                  <Play aria-hidden class="fill" />
                </Show>
              </button>
              <button class="round" data-f="player:fwd10" aria-label="Forward 10 seconds" onClick={() => seek(10)}>
                <RotateCw aria-hidden />
                <span class="round-n num" aria-hidden="true">
                  10
                </span>
              </button>
            </div>
          {/* Right: Subtitles and the quick shift, Episodes, Next and Full screen. The shift and Next keep their room
              while hidden (`.rsv`), so the row's fit never flips when a subtitle turns on (D16). */}
          <div class="br">
            <div class="bsub">
              <button
                class="pill"
                data-f="player:subs"
                aria-label={`${barWords.names.subtitles}, ${subsText()}${!track() && subsOff().searching ? ", still searching" : ""}`}
                title={form() === "desktop" ? `${barWords.names.subtitles} (${barWords.swapKeys})` : barWords.names.subtitles}
                aria-expanded={strip() === "subs"}
                aria-keyshortcuts="ArrowUp ArrowDown"
                onClick={() => toggleStrip("subs")}
                onKeyDown={(e) => {
                  if ((e.key !== "ArrowUp" && e.key !== "ArrowDown") || e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
                  if (quickSwap(e.key === "ArrowUp" ? 1 : -1, e.repeat)) e.preventDefault();
                }}
              >
                <Captions aria-hidden />
                <b class="w">{barWords.names.subtitles}</b>
                <small class="w subv">{subsText()}</small>
                {/* The core still asks: a small spinner after the value, or on the icon's corner when the pill is
                    an icon (D16 a), so the state never hides. */}
                <Show when={!track() && subsOff().searching}>
                  <LoaderCircle class="spin mark" role="img" aria-label={barWords.stillSearching} />
                </Show>
              </button>
              <div class="bshift rsv" classList={{ off: !canShift() }} inert={!canShift() || undefined}>
                <QuickShift at="bar" {...shiftProps()} adjusting={adjust() === "bar"} setAdjusting={(on) => setAdjust(on ? "bar" : null)} onHold={onHold} />
              </div>
            </div>
            <div class="bnav">
              {/* A zap: the dial in Episodes' and Next's place. A press turns it, never a focus (TV sweeps). */}
              <Show when={zapping()}>
                <div class="zap-dial" role="group" aria-label={zapWords.dial}>
                  <For each={zapWords.dials}>
                    {(d) => (
                      <button
                        class="pill"
                        classList={{ on: dial() === d.value }}
                        data-f={`player:dial-${d.value}`}
                        aria-pressed={dial() === d.value}
                        aria-label={d.spoken}
                        onClick={() => turn(d.value)}
                      >
                        <b class="w">{d.label}</b>
                      </button>
                    )}
                  </For>
                </div>
              </Show>
              <Show when={ctx.ref && !zapping()}>
                <RouteA class="pill ico" href={titlePath(props.kind, props.id)} replace on:click={toTitle} data-f="player:episodes" aria-label={barWords.names.episodes} title={barWords.names.episodes}>
                  <ListVideo aria-hidden />
                </RouteA>
                {/* D14: Next plays the next episode at once, Up Next's own Play now; only when the core names one. */}
                <RouteA
                  class="pill rsv"
                  classList={{ off: !nextShown(next()) }}
                  inert={!nextShown(next()) || undefined}
                  href={nextHref() ?? "#"}
                  replace
                  state={carried()}
                  data-f="player:next"
                  aria-label={nextName()}
                  title={nextName()}
                >
                  <SkipForward aria-hidden />
                  <b class="w">{barWords.next}</b>
                </RouteA>
              </Show>
              <Show when={form() === "desktop"}>
                <button class="pill ico" data-f="player:fullscreen" aria-label={full() ? barWords.names.exitFullScreen : barWords.names.fullScreen} title={full() ? barWords.names.exitFullScreen : barWords.names.fullScreen} onClick={toggleFull}>
                  <Show when={full()} fallback={<Maximize aria-hidden />}>
                    <Minimize aria-hidden />
                  </Show>
                </button>
              </Show>
            </div>
          </div>
          {/* The open strip, last in the bar's Tab order (section 6). */}
          <Show when={strip() === "audio"}>
            <AudioStrip
              tracks={
                audioTracks().length > 1
                  ? audioTracks().map((t, i) => ({
                      id: t.id,
                      name: audioTrackName(t, i, audioTracks().length),
                      detail: t.lang && t.label && t.label !== t.lang ? t.label : undefined,
                      checked: t.selected,
                    }))
                  : [{ id: "current", name: audioText(), checked: true }]
              }
              pick={(id) => id !== "current" && engine.selectTrack("audio", id)}
              versions={
                <RouteA class="chip3 ghost" href={versionsPath(props.kind, props.id, props.videoId)} replace on:click={openLayer} data-f="audio:versions">
                  <span class="cl">{barWords.chooseVersion}</span>
                </RouteA>
              }
              note="Other languages come with other versions."
              close={closeStrip}
            />
          </Show>
        </section>
      </Show>
      {/* The subtitle menu over the Subtitles pill, the bar in sight under it (plans/2026-12-18-subtitle-menu-versions-panel.md
          2.2); All subtitle options shows the full picker in its place, and Back comes back to it. */}
      <Show when={url() && !ended() && wait() !== "start" && strip() === "subs" && !panel()}>
        <SubtitleMenu
          languages={menuLangs()}
          chosen={chosenLanguage()}
          on={track()?.url ?? null}
          onFile={track() ? null : (fileSubs().find((t) => t.selected)?.id ?? null)}
          pending={!!snap()?.subtitlesPending}
          notes={subtitleNoteLines(snap()?.subtitleNotes ?? [])}
          timing={timingFor(track()?.url, subDelay(), setSubDelay)}
          open={menuOpen()}
          setOpen={setMenuOpen}
          style={styleOpen()}
          toggleStyle={() => {
            const open = !styleOpen();
            setStyleOpen(open);
            if (open) autoFocusSoon(() => document.querySelector<HTMLElement>('[data-f="strip:smaller"]:not(:disabled), .smstyle [data-f]:not(:disabled)'));
          }}
          look={{ size: sizeTune(), position: positionTune(), positionNote: upright() ? barWords.sidewaysOnly : undefined }}
          second={second() && firstOn() && secondLanguage() ? languageName(secondLanguage() as string) : barWords.off}
          openSecond={() => {
            setSubLine(2);
            setPanel("subs");
          }}
          all={() => {
            setSubLine(1);
            setPanel("subs");
          }}
          pickOff={() => chooseSubtitle(null)}
          pick={chooseSubtitle}
          pickFile={pickFileSub}
          close={closeStrip}
        />
      </Show>
      {/* The quick swap's toast: what it turned on and how it fits, for 3 s; the bar's polite line (p.sr.said) says it once. */}
      <Show when={swap()}>
        {(s) => (
          <div class="qswap" aria-hidden="true">
            <span class="qsp">{s().place}</span>
            <b>{s().name}</b>
            <Show when={s().parts.length}>
              <PartsLine parts={s().parts} />
            </Show>
            <Show when={form() !== "phone"}>
              <span class="qsk">{barWords.swapKeys}</span>
            </Show>
          </div>
        )}
      </Show>

      <Show when={panel() === "subs"}>
        <SubtitlePicker
          tracks={subTracks()}
          fileSubs={fileSubs()}
          on={track()?.url ?? null}
          onFile={track() ? null : (fileSubs().find((t) => t.selected)?.id ?? null)}
          pending={!!snap()?.subtitlesPending}
          notes={subtitleNoteLines(snap()?.subtitleNotes ?? [])}
          open={subLanguage()}
          setOpen={setSubLanguage}
          timing={timingFor(track()?.url, subDelay(), setSubDelay)}
          line={firstOn() ? subLine() : 1}
          setLine={setSubLine}
          firstOn={firstOn()}
          firstLanguage={firstOn() ? firstLanguage() : null}
          second={{
            on: second()?.url ?? null,
            language: second() && firstOn() ? secondLanguage() : null,
            spoken: snap()?.spokenLanguage ?? null,
            spokenOn: spokenPick() ?? (!!second() && prefs.state.data?.secondSubtitle === "audio"),
            timing: timingFor(second()?.url, secondDelay(), setSecondDelay),
            layout: layoutTune(),
            onPause: { on: onPause(), set: (on: boolean) => void op("setPrefs", { patch: { secondOnPause: on } }).catch(() => undefined) },
            pick: chooseSecond,
            keepSpoken,
          }}
          size={sizeTune()}
          pick={chooseSubtitle}
          pickFile={pickFileSub}
          close={() => {
            setPanel(null);
            closeStrip();
          }}
        />
      </Show>

      <Show when={showSkip() && segment()} keyed>
        {(s) => (
          <div class="skip-wrap">
            <button class="btn skip-btn" data-f="player:skip" onClick={() => skip(s)}>
              <SkipForward aria-hidden />
              {SKIP[s.kind]}
            </button>
          </div>
        )}
      </Show>

      <Show when={showNext() && next()}>
        {(n) => (
          <aside class="next" aria-label="Up next">
            <Show when={n().thumbnail}>{(src) => <img src={src()} alt="" width={320} height={180} decoding="async" />}</Show>
            <div>
              <p class="kicker">Next episode</p>
              <h3>
                {episodeLabel(n().season, n().episode)} {n().title}
              </h3>
              <Switch>
                <Match when={prefs.state.data?.autoplayNext}>
                  <p class="num">{startsText(remaining())}</p>
                </Match>
              </Switch>
              <div class="next-acts">
                <RouteA class="btn primary" href={nextHref() ?? "#"} replace state={carried()} data-f="next:play">
                  <SkipForward aria-hidden />
                  Play now
                </RouteA>
                <Show when={prefs.state.data?.autoplayNext}>
                  <button class="btn" data-f="next:cancel" onClick={stopAutoplay}>
                    Cancel
                  </button>
                </Show>
              </div>
            </div>
          </aside>
        )}
      </Show>
    </div>
      <Show when={layer() && !zapping()}>
        {/* Nothing can play: the Versions page's own empty state and actions (sign in, addons, play from a device). */}
        <Show
          when={!versions()?.empty}
          fallback={
            <div class="vlayer">
              <VersionsPage kind={props.kind} id={props.id} videoId={props.videoId} binge={props.binge} retry={props.retry} onPlay={pickInLayer} onBack={closeLayer} hold />
            </div>
          }
        >
          <VersionsPanel snap={versions()} playing={snap()?.key ?? key()} name={ctx.label() ?? ctx.details()?.name ?? null} onPlay={pickInLayer} onClose={closeLayer} />
        </Show>
      </Show>
    </>
  );
}
