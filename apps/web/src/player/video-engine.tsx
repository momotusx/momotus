/** The browser's engine: one `<video>` element. The core serves every source
 * and subtitle on loopback URLs any origin may read, and the element is
 * crossorigin, so both load directly. An HLS source in a browser without HLS
 * of its own plays through hls.js (./hls.ts).
 *
 * On LG webOS with the wasm core the element gets the CDN's own URL (no
 * `crossorigin`: a CDN sends no CORS headers); with the native core it gets the
 * loopback URLs, as in a browser. The TV plays HLS itself; that build leaves
 * hls.js out. The page build gets the source's own URL like LG. */

import type Hls from "hls.js";
import { createSignal, onCleanup, onMount, Show } from "solid-js";
import { attachSound } from "../audio/web-audio";
import { hostedFile } from "../core/page-transport";
import { earlyFailure, hlsFailure, mediaFailure, pendingStart } from "../lib/failover";
import { coreInPage, noReferrer, silent, videoCrossOrigin } from "../lib/page";
import { isWebOS } from "../lib/webos";
import { startAudio } from "../lib/words";
import type { Engine, EngineEvents, Track } from "./engine";
import { isHls, mediaSource, nativeHls, needsHlsJs } from "./hls";

export function createVideoEngine(events: EngineEvents): Engine {
  const webos = isWebOS();
  if (coreInPage()) onCleanup(noReferrer());
  // The loaded source says it has sound, and the element has not shown yet that it decodes it (page build).
  let soundDue = false;
  let soundListed = false;
  let pictureDue = false;
  let video!: HTMLVideoElement;
  // The loaded source plays through hls.js: its errors are hls.js's to
  // report, never the element's (a `blob:` source says nothing true).
  let hls: Hls | null = null;
  let viaHls = false;
  let loads = 0;
  const dropHls = () => {
    hls?.destroy();
    hls = null;
  };
  onCleanup(dropHls);
  // The viewer's Sound choices (Settings > Playback): a graph only when they ask for one (audio/web-audio.ts).
  onMount(() => void attachSound(video));
  const [time, setTime] = createSignal(0);
  const [duration, setDuration] = createSignal(0);
  const [paused, setPaused] = createSignal(true);
  const [buffered, setBuffered] = createSignal<[number, number][]>([]);
  const [started, setStarted] = createSignal(false);
  const [waiting, setWaiting] = createSignal(false);
  const [rate, setRate] = createSignal(1);
  // The two subtitle lines' files (plans/dual-subtitles.md), each its own <track>, read by its element.
  const [subtitle, setSubtitle] = createSignal<{ url: string; lang: string } | null>(null);
  const [second, setSecond] = createSignal<{ url: string; lang: string } | null>(null);
  const lines: Record<1 | 2, HTMLTrackElement | undefined> = { 1: undefined, 2: undefined };
  // The page build loads a line from a `blob:` address of its own: dropped with its line, and with the player.
  const blobs: Record<1 | 2, string | null> = { 1: null, 2: null };
  const askedFor: Record<1 | 2, number> = { 1: 0, 2: 0 };
  const dropBlob = (line: 1 | 2) => {
    const url = blobs[line];
    blobs[line] = null;
    if (url) URL.revokeObjectURL(url);
  };
  onCleanup(() => {
    for (const line of [1, 2] as const) (askedFor[line]++, dropBlob(line));
  });
  // Audio tracks where the browser lists them (Safari; Chromium only behind a
  // flag); subtitles are the core's WebVTT list, kept by the player.
  const [tracks, setTracks] = createSignal<Track[]>([]);
  type AudioTrackLike = { id: string; language: string; label: string; enabled: boolean };
  const audioList = (): ArrayLike<AudioTrackLike> | undefined => {
    const h = hls;
    if (!h) return (video as unknown as { audioTracks?: ArrayLike<AudioTrackLike> }).audioTracks;
    // hls.js's renditions, as the element's list reads: one enabled at a time.
    return h.audioTracks.map((t, i) => ({
      id: String(i),
      language: t.lang ?? "",
      label: t.name,
      get enabled() {
        return h.audioTrack === i;
      },
      set enabled(on: boolean) {
        if (on) h.audioTrack = i;
      },
    }));
  };
  const readTracks = () => {
    const list = audioList();
    setTracks(
      list
        ? Array.from(list, (t) => ({ id: t.id, kind: "audio" as const, lang: t.language || null, label: t.label, selected: t.enabled }))
        : [],
    );
  };

  // The core's start audio (`audioLanguages`): the first of them the file lists turns on as it opens.
  let wantedAudio: string[] = [];
  // The viewer picked a track in this file: a later start audio never goes over it.
  let picked = false;
  const applyStartAudio = () => {
    if (picked) return;
    const list = audioList();
    const all = list ? Array.from(list) : [];
    const id = startAudio(all, wantedAudio);
    if (id) for (const t of all) t.enabled = t.id === id;
  };

  // Each line's timing moves its cues from the time their file gave them: `t * ratio + delay`.
  const delays: Record<1 | 2, number> = { 1: 0, 2: 0 };
  const ratios: Record<1 | 2, number> = { 1: 1, 2: 1 };
  const given = new WeakMap<TextTrackCue, [number, number]>();
  const shiftCues = (line: 1 | 2) => {
    const cues = lines[line]?.track.cues;
    if (!cues) return;
    for (const cue of Array.from(cues)) {
      let at = given.get(cue);
      if (!at) {
        at = [cue.startTime, cue.endTime];
        given.set(cue, at);
      }
      cue.startTime = Math.max(0, at[0] * ratios[line] + delays[line]);
      cue.endTime = Math.max(0, at[1] * ratios[line] + delays[line]);
    }
  };
  // The page draws the lines itself (player.tsx): each track runs hidden (a disabled one loads no cues).
  const hide = (line: 1 | 2) => queueMicrotask(() => lines[line] && (lines[line].track.mode = "hidden"));
  const trackEl = (line: 1 | 2, t: { url: string; lang: string }) => (
    <track
      ref={(el) => (lines[line] = el)}
      kind="subtitles"
      data-line={line}
      src={t.url}
      srclang={t.lang}
      onLoad={() => shiftCues(line)}
      onError={() => events.onSubtitleError(t.lang, line)}
    />
  );

  const start = pendingStart();
  // The page plays the host's own link, and a host without ranges cannot be seeked: a saved place it does not
  // reach stays the saved place until the film gets there.
  let unreached = 0;
  // The listener that applies the loading source's start; a source that
  // fails before its metadata must not leave it to seek the next one.
  let onMetadata: (() => void) | null = null;

  const known = () => Number.isFinite(video?.duration) && video.duration > 0;
  const seek = (sec: number) => {
    if (video && !start.retarget(sec)) video.currentTime = Math.max(0, sec);
  };
  // Not paused from the press on (the play event comes a task later), and
  // paused again when the browser refuses (it sends no event then).
  // An AbortError is no refusal: a new load took the play's place (the element then says paused), and a pause
  // says so by its own event.
  const play = () => {
    if (!video) return;
    setPaused(false);
    void video.play().catch((e: unknown) => (e as Error).name !== "AbortError" && setPaused(video.paused));
  };

  const view = (
    <video
      ref={video}
      class="video"
      classList={{ on: started() }}
      playsinline
      preload="auto"
      crossorigin={videoCrossOrigin()}
      onPlay={() => {
        setPaused(false);
        events.onPlay();
      }}
      onPlaying={() => {
        setStarted(true);
        setWaiting(false);
      }}
      onWaiting={() => setWaiting(true)}
      onEmptied={() => setWaiting(false)}
      onPause={() => {
        setPaused(true);
        events.onPause();
      }}
      onTimeUpdate={() => {
        setTime(video.currentTime);
        if (video.currentTime >= unreached) unreached = 0;
        // A second in, sound that decodes has been counted.
        const { played } = video;
        if (!(soundDue || pictureDue) || !Array.from({ length: played.length }, (_, i) => played.end(i) - played.start(i)).some((s) => s >= 1)) return;
        // A format with sound the browser knows and a picture it does not plays on with no picture at all.
        const missing = pictureDue && !video.videoWidth ? "picture" : soundDue && silent(video) ? "sound" : null;
        soundDue = pictureDue = false;
        if (!missing) return;
        // Reported before the pause, whose progress report would read as a source that had played.
        events.onError({ kind: "decode", error: `no ${missing} decoded` });
        video.pause();
      }}
      onDurationChange={() => {
        setDuration(known() ? video.duration : 0);
        if (known()) events.onLoaded();
      }}
      onProgress={() => {
        const out: [number, number][] = [];
        for (let i = 0; i < video.buffered.length; i++) out.push([video.buffered.start(i), video.buffered.end(i)]);
        setBuffered(out);
      }}
      onEnded={() => events.onEnded()}
      onError={() => {
        if (viaHls) return;
        const error = video.error;
        // Before the metadata, the element cannot tell a failed fetch from a file it cannot read.
        if (video.readyState >= HTMLMediaElement.HAVE_METADATA || !video.currentSrc) events.onError(mediaFailure(error));
        else void earlyFailure(video.currentSrc, error, events.sourceGet).then(events.onError);
      }}
    >
      <Show when={subtitle()} keyed>
        {(t) => trackEl(1, t)}
      </Show>
      <Show when={second()} keyed>
        {(t) => trackEl(2, t)}
      </Show>
    </video>
  ) as HTMLVideoElement;
  // webOS lists a file's audio tracks as they arrive, some after the metadata: each one read again as it comes.
  if (webos) (video as unknown as { audioTracks?: EventTarget }).audioTracks?.addEventListener?.("addtrack", () => {
    applyStartAudio();
    readTracks();
  });

  return {
    kind: "video",
    view,
    time,
    position: () => start.position(video?.currentTime ?? 0),
    duration,
    paused,
    buffered,
    started,
    waiting,
    rate,
    tracks,
    load(url, startSec, hold = false, from) {
      if (onMetadata) video.removeEventListener("loadedmetadata", onMetadata);
      picked = false;
      soundListed = coreInPage() && (!!from?.audio.length || !!from?.fileSound);
      soundDue = soundListed;
      pictureDue = coreInPage() && !!from?.picture && !/\.(mp3|m4a|m4b|aac|ogg|opus|flac|wav)$/i.test(new URL(url, location.href).pathname);
      unreached = 0;
      start.set(startSec);
      const load = ++loads;
      dropHls();
      // The webOS build has no hls.js at all: its engine plays HLS itself (`import.meta.env.MODE` is fixed at build).
      // The page build gets the source's own address, which need not end in `.m3u8`, so the core's word counts too.
      // hls.js reads it first: Chromium's own HLS plays only some of another origin's playlists, and is tried when
      // hls.js may not read one. Safari's (the one with AirPlay) plays them without hls.js.
      const playlist = coreInPage() && (from?.container === "m3u8" || isHls(url));
      viaHls = import.meta.env.MODE !== "webos" && (playlist ? mediaSource() && !("webkitShowPlaybackTargetPicker" in video) : needsHlsJs(url));
      // hls.js reports a codec it cannot play itself.
      if (viaHls) soundDue = pictureDue = false;
      if (import.meta.env.MODE !== "webos" && viaHls) {
        video.removeAttribute("src");
        void import("hls.js").then(({ default: Hls }) => {
          if (load !== loads) return;
          const h = new Hls();
          hls = h;
          h.on(Hls.Events.ERROR, (_, data) => {
            if (!data.fatal || hls !== h) return;
            const go = !paused();
            dropHls();
            // hls.js needs the host's permission to read; a browser's own HLS can play a playlist without it. An
            // answer or a silence is the host's own.
            const refused = data.type === Hls.ErrorTypes.NETWORK_ERROR && !data.response?.code && !/timeout/i.test(data.details);
            if (coreInPage() && refused && !video.readyState && nativeHls()) {
              viaHls = false;
              soundDue = soundListed;
              pictureDue = !!from?.picture;
              video.src = url;
              if (go) play();
              return;
            }
            events.onError(hlsFailure(data));
          });
          h.on(Hls.Events.AUDIO_TRACKS_UPDATED, () => {
            applyStartAudio();
            readTracks();
          });
          h.on(Hls.Events.MANIFEST_PARSED, () => {
            if (!hold) play();
          });
          h.loadSource(url);
          h.attachMedia(video);
        });
      } else video.src = url;
      const applyStart = () => {
        onMetadata = null;
        const at = start.take();
        if (at != null && at > 0) {
          const s = video.seekable;
          if (coreInPage() && at < video.duration && !(s.length && s.end(s.length - 1) >= at)) unreached = at;
          video.currentTime = at;
        }
        applyStartAudio();
        readTracks();
        events.onLoaded();
      };
      onMetadata = applyStart;
      video.addEventListener("loadedmetadata", applyStart, { once: true });
      if (hold) setPaused(true);
      else play();
    },
    play,
    pause: () => video?.pause(),
    toggle() {
      if (!video) return;
      if (video.paused) play();
      else video.pause();
    },
    seek,
    setRate(r) {
      // A new source takes the element's default rate: both, so the choice goes on with it.
      video.defaultPlaybackRate = r;
      video.playbackRate = r;
      setRate(r);
    },
    setVolume(percent) {
      video.volume = Math.min(1, Math.max(0, percent / 100));
    },
    setSubtitle(sub, line = 1) {
      const asked = ++askedFor[line];
      const put = (t: { url: string; lang: string } | null) => {
        if (line === 1) setSubtitle(t);
        else setSecond(t);
        if (!t) lines[line] = undefined;
        else hide(line);
      };
      const hosted = sub && hostedFile(sub.url);
      // A `<track>` with no address is an error: the old line goes, the new one comes with its file.
      put(hosted ? null : sub);
      dropBlob(line);
      if (!sub || !hosted) return;
      void hosted.then((url) => {
        if (asked !== askedFor[line]) return void (url && URL.revokeObjectURL(url));
        if (!url) return events.onSubtitleError(sub.lang, line);
        blobs[line] = url;
        put({ url, lang: sub.lang });
      });
    },
    setSubtitleDelay(sec, line = 1, ratio = 1) {
      delays[line] = sec;
      ratios[line] = ratio;
      shiftCues(line);
    },
    cueTrack: (line) => lines[line]?.track ?? null,
    setAudioLanguages(languages) {
      wantedAudio = languages;
      applyStartAudio();
      readTracks();
    },
    selectTrack(kind, id) {
      const list = audioList();
      if (kind !== "audio" || !list) return;
      picked = true;
      for (const t of Array.from(list)) t.enabled = t.id === id;
      readTracks();
    },
    unreached: () => unreached,
    expectSound() {
      soundListed = coreInPage();
      if (soundListed && !viaHls) soundDue = true;
    },
    stop() {
      // The element leaves with the page and takes its source along; pausing
      // here would report to a view that is already closing. In the page the
      // source is the host's own, read until the element is collected: let go now.
      if (!coreInPage()) return;
      // hls.js still on its way finds its load over.
      loads++;
      dropHls();
      video.removeAttribute("src");
      video.load();
    },
  };
}
