import CoreGraphics
import Foundation
import SwiftUI
#if canImport(AppKit)
import AppKit
#elseif canImport(UIKit)
import UIKit
#endif

/// Where the phone player puts its parts, as Android settled after three
/// review rounds (plans/android-design-v2.md, slices 14 to 16). Heights are
/// the real window's, bars included, since the player hides them.
/// The failure card's actions (plans/play-every-version.md, the shared table): never an account step.
enum FailureAction: Hashable { case offer, playFromDevice, retry, choose, versions, settingsAddons, back, zapAgain }

/// What the player shows over the picture, first match.
enum PlayerStatus: Equatable {
    case failed
    /// Play opened the player while versions were found, and none can start.
    case noPick
    case cannotOpen
    case waiting(words: Bool)
    case none
}

enum PlayerLayout {
    /// The `progress` command (plans/core-protocol.md): the playhead, the length, the pause, and the playback speed the
    /// core's subtitle playhead runs at. Both engines send it.
    static func progress(positionSeconds: Double, durationSeconds: Double, paused: Bool, rate: Float) -> [String: any Sendable] {
        ["type": "progress", "positionMs": Int(positionSeconds * 1000), "durationMs": Int(durationSeconds * 1000), "paused": paused,
         "rate": Double(rate)]
    }

    /// What a snapshot's subtitle notes do to the picked file, as the web
    /// does: only the picked file is fetched, so a note new to this snapshot
    /// is about it and is said; when the file also left the list (it could
    /// not be read) subtitles go off, and nothing else changes. Nil without
    /// a picked file or a new note: a failover empties both lists without a
    /// note, and the file stays picked.
    static func subtitleTrouble(
        picked: SubtitleTrack?, old: [SubtitleNote], new: [SubtitleNote], tracks: [SubtitleTrack]
    ) -> SubtitleTrouble? {
        guard let picked, let note = SubtitleNote.added(from: old, to: new).last else { return nil }
        return SubtitleTrouble(say: note.words, off: !tracks.contains { $0.url == picked.url })
    }

    /// The picture never came while the sound runs: AVFoundation plays an HEVC
    /// file tagged hev1 (and any track it cannot show) as audio over a black
    /// layer, with no error. More than 4 s of playhead or of playing without a
    /// frame means this version's picture cannot be shown here. Only while
    /// a frame watch looks (the page's view, or the Picture in Picture
    /// window's layer): with none, a missing frame says nothing about the
    /// version (review apple-journey r3 P1-1).
    static func pictureMissing(shown: Bool, advanced: Double, playingFor: Double, watched: Bool = true) -> Bool {
        watched && !shown && (advanced > pictureWait || playingFor > pictureWait)
    }

    /// The failure kind a missing picture reports. On the page it is the
    /// version's own ("decode"), which the core keeps as did not play on this
    /// device; in the Picture in Picture window it only moves to the next
    /// version, as a window's frame says less about the device (review
    /// apple-journey r3 P1-1).
    static func pictureFailureKind(floating: Bool) -> String {
        floating ? "picture" : "decode"
    }

    static let pictureWait: Double = 4

    /// Whether a frame watch looks at the picture now: in the Picture in
    /// Picture window its own watch; on the page only while the app is on
    /// screen. In the background a layer never shows a frame, so a source that
    /// loaded there would fail as this version's own (the iPhone walk, round
    /// 3: another app in front while Pioneer One loaded).
    static func pictureWatched(floating: Bool, windowWatches: Bool, onScreen: Bool) -> Bool {
        floating ? windowWatches : onScreen
    }

    /// Time with no watch never counts toward a missing picture: the clocks
    /// start again from here, so a source needs 4 s in sight without a frame.
    static func pictureClocks(
        watched: Bool, position: Double, loadStart: Double, playingSince: ContinuousClock.Instant?, now: ContinuousClock.Instant
    ) -> (loadStart: Double, playingSince: ContinuousClock.Instant?) {
        watched ? (loadStart, playingSince) : (position, playingSince.map { _ in now })
    }

    /// The Subtitles button: the picked track, else the count as soon as one
    /// is in, else Searching while the core still lists, else None found. The
    /// mark says more may come: it shows while the core lists and some are in.
    /// The failure card's actions, the first the primary: the core's next
    /// version when it offers one, then Try again (the same versions from the
    /// first), then the way to another version, then Back.
    /// The failure card's headline: with a version offered, only this one
    /// failed, so "None of the sources" would contradict Play {label} below it.
    /// The overlay: the failure card, the card for a view that could not
    /// open, the spinner (with its words until a frame shows, and whenever the
    /// play starts over, a Try again after a frame), or nothing.
    static func status(phase: String?, cannotOpen: Bool, firstFrameShown: Bool, waiting: Bool, noPick: Bool = false) -> PlayerStatus {
        if phase == "failed" { return .failed }
        if noPick { return .noPick }
        if cannotOpen { return .cannotOpen }
        if phase == "resolving" || !firstFrameShown { return .waiting(words: true) }
        return waiting ? .waiting(words: false) : .none
    }

    static let cannotOpenHeadline = "This version could not be opened"

    /// AirPlay may take a stream only when another device can reach it: never
    /// the core's loopback server (review apple-journey P2-5).
    static func allowsExternalPlayback(_ url: URL) -> Bool {
        guard let host = url.host()?.lowercased() else { return false }
        return !(host == "localhost" || host == "::1" || host == "[::1]" || host.hasPrefix("127."))
    }

    /// The AirPlay button for a source: AVPlayer's rule above; never on the second engine, whose players refuse
    /// external playback (plans/apple-second-engine.md patch 2), so none is left from a source before a fallback.
    static func airPlayable(on backend: Backend, _ url: URL) -> Bool {
        backend == .avPlayer && allowsExternalPlayback(url)
    }

    /// The subtitle timing stepper, as Stremio's (stremio-web subtitleDelay.ts; the web's lib/delay.ts
    /// and Android's SubtitleTiming.kt): 0.1 s a press; held, the first repeat comes at 350 ms, then one
    /// every 100 ms moving 0.1 s times min(whole seconds held + 3, 6); within 60 s either way. Plus
    /// shows the words later. The core keeps the value per track once it rests for 700 ms.
    static let subtitleStep = 0.1
    static let maxSubtitleDelay = 60.0
    static let firstRepeatMs = 350
    static let repeatMs = 100
    static let delaySettleMs = 700

    /// What one repeat moves after `heldMs` of holding: 0.3 s a tick in the first second, 0.4 and 0.5
    /// in the next two, 0.6 from the third on.
    static func holdStep(heldMs: Int) -> Double { HoldRule.fine.step(heldMs: heldMs) }

    /// The bar's quick shift (plans/player-bar.md D2): 0.25 s a tap.
    static let quickStep = 0.25

    /// `value` moved by `by`, snapped to 0.05 s (the grid both steps land on, D3) and kept within 60 s either way.
    static func nudge(_ value: Double, by: Double) -> Double {
        let next = ((value + by) * 20).rounded() / 20
        let kept = min(maxSubtitleDelay, max(-maxSubtitleDelay, next))
        return kept == 0 ? 0 : kept
    }

    /// Where a track's timing starts: where the viewer left it earlier in this play (`kept`, by URL),
    /// else where the core remembers it from the last play (`delayMs`, one track at a time); on time
    /// for none.
    static func startDelay(_ track: SubtitleTrack?, kept: [String: Double] = [:]) -> Double {
        guard let track else { return 0 }
        return kept[track.url] ?? grid(ms: track.delayMs ?? 0)
    }

    /// A core value in ms on the 0.05 s grid the controls show (a 20 ms delay is 0.0 s, with nothing to reset).
    static func grid(ms: Int) -> Double { (Double(ms) / 50).rounded() / 20 }

    /// The ratio a track's times are drawn with: the snapshot's, 1 when it sends none or a number that is no ratio.
    static func ratio(_ track: SubtitleTrack?) -> Double {
        guard let ratio = track?.ratio, ratio.isFinite, ratio > 0 else { return 1 }
        return ratio
    }

    /// The core's `subtitleDelay` for a settled value: the track's URL, the value in ms and the ratio it is drawn with.
    static func delayCommand(url: String, seconds: Double, ratio: Double = 1) -> [String: any Sendable] {
        ["type": "subtitleDelay", "url": url, "ms": Int((seconds * 1000).rounded()), "ratio": ratio]
    }

    /// The frame rate a subtitle was made for, from its automatic ratio (the ratio's numerator, 23.976 meaning
    /// 24000/1001): nil for a ratio outside the known set.
    static func madeForFps(ratio: Double) -> String? {
        let film = 24000.0 / 1001
        let known: [(ratio: Double, fps: String)] = [
            (24 / film, "24"), (film / 24, "23.976"), (25 / film, "25"), (film / 25, "23.976"), (25.0 / 24, "25"), (24.0 / 25, "24"),
        ]
        return known.first { abs($0.ratio - ratio) < 1e-4 }?.fps
    }

    /// A key the stepper takes: one with Command, Option, Control or Shift belongs to someone else
    /// (Cmd-Left is no step).
    static func stepperKey(_ modifiers: EventModifiers) -> Bool {
        modifiers.isDisjoint(with: [.command, .option, .control, .shift])
    }

    /// Whether a key press goes to the stepper: a modifier at the press makes it someone else's; at
    /// the release (Shift tapped mid-hold) the stepper's own hold must still end.
    static func stepperTakes(down: Bool, modifiers: EventModifiers) -> Bool {
        !down || stepperKey(modifiers)
    }

    /// The value as the controls show it (D3): "+0.25 s", "+0.5 s", "\u{2212}1.0 s" (a true minus), "0.0 s".
    static func delayText(_ delay: Double) -> String {
        let sign = delay > 0 ? "+" : delay < 0 ? "\u{2212}" : ""
        return sign + seconds(delay) + " s"
    }

    /// The amount without a sign: at least one decimal, at most two ("0.25", "0.5", "1.0").
    static func seconds(_ delay: Double) -> String {
        let two = String(format: "%.2f", abs(delay))
        return two.hasSuffix("0") ? String(two.dropLast()) : two
    }

    /// What a screen reader hears once a shift settles (D12): "Subtitles 0.25 seconds later".
    static func shiftSaid(_ delay: Double) -> String {
        let w = StreamChoice.words.player.bar
        if delay == 0 { return w.saidInSync }
        return (delay > 0 ? w.saidLater : w.saidEarlier).replacingOccurrences(of: "{n}", with: seconds(delay))
    }

    /// What is said once a value settles: the quick shift's words, or the full picker's signed value (the owner,
    /// 2026-10-22), by where the change came from.
    static func settledWords(_ delay: Double, quick: Bool) -> String { quick ? shiftSaid(delay) : delayWords(delay) }

    /// The shift's value as a screen reader names it (section 8): its visible text first, then which way, then
    /// what a press does ("+0.25 s, subtitles later, press to reset"); at its rest (`atRest`, 0 when not given) a
    /// press does nothing, so the name ends there. A remote's OK always enters adjust mode.
    static func shiftValueName(_ delay: Double, atRest: Bool? = nil, tv: Bool = false) -> String {
        let n = StreamChoice.words.player.bar.names
        let way = (delay > 0 ? n.valueLater : delay < 0 ? n.valueEarlier : n.valueInSync)
            .replacingOccurrences(of: "{value}", with: delayText(delay))
        if tv { return way + ", " + n.pressOkToAdjust }
        return (atRest ?? (delay == 0)) ? way : way + ", " + n.pressToReset
    }

    /// A line's applied timing: a cue at `t` shows at `t * ratio + delay`, so the cues are read at
    /// `(position - delay) / ratio`. A positive delay shows each line later.
    static func cueTime(position: Double, delay: Double, ratio: Double = 1) -> Double {
        (position - delay) / ratio
    }

    /// The times the drawn line changes: each cue's start and end at the line's timing (`t * ratio + delay`),
    /// from the film's start, each once and in order.
    static func cueEdges(_ cues: [WebVTT.Cue], delay: Double, ratio: Double = 1) -> [Double] {
        // A file track's last cue stays open (infinite end) until a delivery ends it.
        Array(Set(cues.flatMap { [$0.start * ratio + delay, $0.end * ratio + delay] }.filter { $0 >= 0 && $0.isFinite })).sorted()
    }

    /// A file's own track takes timing when the app can draw it: subtitles and text, not the captions
    /// carried in the video (CEA-608), whose layout the legible output cannot hand over, as on Android.
    static func fileTrackTimeable(mediaType: String) -> Bool {
        mediaType != "clcp"
    }

    /// The timing key of a file's own track: its place in the menu. In-file tracks have no core
    /// identity, so their value is kept for the play only, never sent.
    static func fileTrackKey(_ index: Int) -> String { fileTrackPrefix + "\(index)" }

    /// Where a file track's timing starts: where it was left this play, else none.
    static func startFileDelay(textTrack: Int?, kept: [String: Double]) -> Double {
        textTrack.flatMap { kept[fileTrackKey($0)] } ?? 0
    }

    /// The file's timing applies to a timeable file track with no addon track on: an addon track has its own, and a
    /// forced line the player shows beside it keeps its time.
    static func fileDelay(addonOn: Bool, timeable: Bool, delay: Double) -> Double {
        !addonOn && timeable ? delay : 0
    }

    /// The overlay's text: the file's line, then the addon track's, each already at its own timing.
    static func overlayText(file: String?, addon: String?) -> String? {
        let lines = [file, addon].compactMap { $0 }
        return lines.isEmpty ? nil : lines.joined(separator: "\n")
    }
    /// The second subtitle line's size, a share of the first's (plans/dual-subtitles.md decision 6).
    static let secondScale: CGFloat = 0.85

    /// Whether the second subtitle line is drawn (plans/dual-subtitles.md 2 and 4): only while a first line is on,
    /// never beside a picture first line (its bitmaps sit where the file put them), never in the first's language
    /// (an automatic change can bring that about), and with Only when paused only while the viewer has paused
    /// (`paused`, the model's own: a stall is not a pause).
    static func secondDrawn(second: Bool, firstOn: Bool, pictureFirst: Bool, sameLanguage: Bool, onPause: Bool, paused: Bool) -> Bool {
        second && firstOn && !pictureFirst && !sameLanguage && (!onPause || paused)
    }

    /// A file subtitle the second engine draws as pictures (PGS, DVD, DVB, XSUB): known from the track, before any
    /// bitmap arrives. The engine's own rule (`isBitmapSubtitleCodec`, internal to it): `TrackInfo.codec` is the
    /// decoder's name ("pgssub"), the descriptor's ("hdmv_pgs_subtitle") also read.
    static func pictureTrack(codec: String) -> Bool {
        let c = codec.lowercased()
        return ["pgs", "hdmv", "dvb_sub", "dvbsub", "dvd_sub", "dvdsub", "vobsub", "xsub"].contains { c.contains($0) }
    }

    /// Where a bitmap subtitle (PGS, DVD, DVB) sits in `view`: its `position` is [0, 1] against the video frame,
    /// which is fitted into the view; nothing before the video's size is known.
    static func imageCueRect(position: CGRect, video: CGSize, view: CGSize) -> CGRect {
        guard video.width > 0, video.height > 0 else { return .zero }
        let scale = min(view.width / video.width, view.height / video.height)
        let fitted = CGSize(width: video.width * scale, height: video.height * scale)
        let origin = CGPoint(x: (view.width - fitted.width) / 2, y: (view.height - fitted.height) / 2)
        return CGRect(x: origin.x + position.minX * fitted.width, y: origin.y + position.minY * fitted.height,
                      width: position.width * fitted.width, height: position.height * fitted.height)
    }

    static let fileTrackPrefix = "file:"

    /// "Plus 1.5 seconds", "Minus 0.3 seconds", "0.0 seconds": the signed value as VoiceOver says it,
    /// once it settles. Never "earlier" or "later" (the owner, 2026-10-22).

    static func delayWords(_ delay: Double) -> String {
        let amount = seconds(delay) + " seconds"
        guard abs(delay) >= 0.025 else { return "0.0 seconds" }
        return delay > 0 ? "Plus \(amount)" : "Minus \(amount)"
    }

    /// The phone player opens across on a play's first appear; back from
    /// Versions or from the window it turns the way it was when it left, so a
    /// viewer watching upright stays upright (review apple-journey r3 P3-6).
    static func opensAcross(lastAcross: Bool?) -> Bool {
        lastAcross ?? true
    }

    /// A film brought back from Picture in Picture while it played is playing
    /// again once the window has closed; one paused in the window stays paused.
    static func resumesAfterRestore(playingAtRestore: Bool, playingNow: Bool) -> Bool {
        playingAtRestore && !playingNow
    }

    /// Picture in Picture shows the picture only: an addon's subtitles are
    /// drawn over the page, which has left. Said once per film.
    static func pipSubtitleNote(addonSubtitle: Bool, fileSubtitle: Bool = false, told: Bool) -> String? {
        guard !told else { return nil }
        if addonSubtitle { return "Addon subtitles do not show in Picture in Picture" }
        // The file's own track is drawn by the app too (plans/apple-file-subtitle-timing.md, decision A).
        return fileSubtitle ? "Subtitles from the file do not show in Picture in Picture" : nil
    }

    /// The core took the saved position away within one view: the file's
    /// length shows another title, far off the title's runtime (QA r2 Q5
    /// row 10), and the player goes to its start.
    static func resumeWithdrawn(old: Int64?, new: Int64?) -> Bool {
        old != nil && new == nil
    }

    /// The core took a Try again: `retries` rose within one view. The first
    /// snapshot of a view counts nothing (review r2 P3-6).
    static func retryRose(old: Int?, new: Int?) -> Bool {
        guard let old, let new else { return false }
        return new > old
    }

    /// "Trying again" holds at least this long after `retries` rises, as on
    /// the web and Android, unless the play is ready first.
    static let tryingAgainHold: Duration = .milliseconds(1500)

    /// The line keeps showing until the hold ends or the play is ready.
    static func keepsTryingAgain(showing: Bool, phase: String?) -> Bool {
        showing && phase != "ready"
    }

    /// Skip shows over the picture while a segment is under the playhead, never over a failure, the end card or an
    /// open track picker (it drew over the picker's rows).
    static func skipShows(segment: Bool, failed: Bool, endCard: Bool, pickerOpen: Bool) -> Bool {
        segment && !failed && !endCard && !pickerOpen
    }

    /// On a refail the card stays, with this line under its headline.
    static func failureNote(tryingAgain: Bool) -> String? {
        tryingAgain ? "Trying again" : nil
    }

    /// The action the card focuses as it shows: always the first, Play
    /// {offer} when there is one, as on the web and Android (review r4 P3-5).
    static func failureFocus(_ order: [FailureAction]) -> FailureAction? {
        order.first
    }

    /// The failure card's buttons, in the shared words.
    static func failureLabel(_ action: FailureAction, offer: String?) -> String {
        let empty = StreamChoice.words.empty
        return switch action {
        case .offer: "Play \(offer ?? "the next version") instead"
        case .playFromDevice: empty["unreachable"]?.playFromDevice ?? "Play from this device"
        case .retry: empty["notStarted"]?.action ?? "Try again"
        case .choose: StreamChoice.words.player.chooseAnother
        case .versions: empty["nothingPlaysHere"]?.action ?? "Choose a version"
        case .settingsAddons: empty["noSource"]?.action ?? "Settings"
        case .back: StreamChoice.words.page.back
        case .zapAgain: "Zap again"
        }
    }

    /// The core's line for why nothing played ("This didn't start"), else the plain words of an older core.
    static func failureHeadline(empty: String?, offer: Bool) -> String {
        if let line = empty.flatMap(VersionWords.emptyLine) { return line }
        return offer ? "This version could not be played" : "None of the sources could be played"
    }

    /// The card's actions as the shared table orders them, Back last. A version picked by hand that
    /// failed offers the ranking's next; the start's budget ran out (notStarted, or an older core):
    /// Try again; no source in reach: the source kept here, then Try again; none
    /// plays here: another version.
    static func failureActions(empty: String?, offer: Bool, kept: Bool = false, canChoose: Bool) -> [FailureAction] {
        let choose: [FailureAction] = canChoose ? [.choose] : []
        if offer { return [.offer] + choose + [.back] }
        return switch empty {
        case "unreachable": (kept ? [.playFromDevice] : []) + [.retry, .back]
        case "nothingPlaysHere": choose + [.back]
        default: [.retry] + choose + [.back]
        }
    }

    /// Play opened the player while versions were found and the core's view ended empty: the shared
    /// table's actions for its state, Back last (Choose a version for the rows that may still start).
    /// A kids profile gets no Settings: its sources are not its own (plans/m11-kids.md 5).
    static func noPickActions(_ empty: EmptyVersions?, canChoose: Bool, kids: Bool = false) -> [FailureAction] {
        let first: [FailureAction] = switch empty?.kind {
        case "noSource": kids ? [] : [.settingsAddons]
        case "unreachable": (empty?.key == nil ? [] : [.playFromDevice]) + [.retry]
        case "nothingPlaysHere": canChoose ? [.versions] : []
        default: []
        }
        return first + [.back]
    }

    /// Why no version could start: the view's empty state; with none, when the view failed (its open, a
    /// command or an op), the unreachable state with no source kept (its line and Try again). A real
    /// empty state wins over a later failure.
    static func noPickState(_ empty: EmptyVersions?, failed: Bool) -> EmptyVersions? {
        empty ?? (failed ? EmptyVersions(kind: "unreachable", count: 0, rows: [], key: nil) : nil)
    }

    /// The card's headline when the view ended empty: the core's line, else (no view to ask) "No
    /// source has this yet".
    static func noPickHeadline(_ empty: EmptyVersions?) -> String {
        VersionWords.emptyLine(empty?.kind ?? "noResults") ?? VersionWords.emptyLine("noResults") ?? ""
    }

    /// A view that could not open: mostly "that version is no longer listed",
    /// where Try again opens the same key again, so another version comes
    /// first; Try again stays for a lost subscription (review r4 P3-6).
    static func cannotOpenActions(canChoose: Bool) -> [FailureAction] {
        (canChoose ? [.choose] : []) + [.retry, .back]
    }

    /// The failure history in plain words, each reason once with its count: never an addon's name.
    static func failureLines(_ attempts: [Attempt]) -> [String] {
        var order: [(error: String, count: Int)] = []
        for attempt in attempts {
            if let i = order.firstIndex(where: { $0.error == attempt.error }) { order[i].count += 1 } else { order.append((attempt.error, 1)) }
        }
        return order.map { $0.count > 1 ? "\($0.error) \u{B7} \($0.count) sources" : $0.error }
    }

    /// The source kept on this device, which starts with no source in reach: the empty state's, else
    /// the row the core marks "On this device".
    static func kept(_ versions: VersionsSnapshot?) -> String? {
        guard let versions else { return nil }
        return versions.empty?.key ?? ([versions.recommended].compactMap { $0 } + versions.rows).first { $0.onDevice != nil }?.key
    }

    /// Every start subtitle the core tried could not be read (`startSubtitleFailed`): one neutral line,
    /// naming no source.
    static func startSubtitleFailedWords(_ playback: PlaybackSnapshot?) -> String? {
        playback?.startSubtitleFailed == true ? StreamChoice.words.player.subtitlesFailed : nil
    }

    /// "Choose another version" on the loading screen and over a stalled frame: only while the core
    /// says so (one clock, the core's), never on a failure or a played frame that plays on.
    static func offersAnother(_ playback: PlaybackSnapshot?, status: PlayerStatus) -> Bool {
        guard playback?.chooseAnother == true, case .waiting = status else { return false }
        return true
    }

    /// The Subtitles value. The core asks the subtitle addons once it has a
    /// stream (`ready`); before that it has not asked yet, so the value says
    /// Searching, never None found (the iPhone walk, round 3).
    static func subtitleValue(picked: String?, found: Int, pending: Bool, ready: Bool) -> (text: String, searching: Bool) {
        let asking = pending || !ready
        let searching = asking && found > 0
        if let picked { return (picked, searching) }
        if found == 0 { return (asking ? "Searching" : "None found", false) }
        return ("Off, \(found) found", searching)
    }

    /// Under the spinner: "Finding the best version" while Play waits for the pick, the version the
    /// core moves on to while it resolves, else the player's own word on a failed source, else the
    /// core's stage caption, else the plain wait. Never an addon's name, nor a release name while a zap hides the title.
    static func waitingWords(
        _ playback: PlaybackSnapshot?, notice: String?, tryingAgain: Bool = false, findingPick: Bool = false, nameShown: Bool = true
    ) -> String {
        if findingPick { return StreamChoice.words.player.finding }
        // A Try again that moves on at once names the version it moved to.
        if playback?.phase == "resolving", let label = playback?.trying?.label {
            return nameShown ? "Trying the next version: \(label)" : "Trying the next version"
        }
        if tryingAgain { return "Trying again" }
        return notice ?? playback?.start?.caption ?? "Getting the stream ready"
    }

    /// What `progress` tells Trakt when the player's state changes: a pause, or a
    /// play after one, from anywhere (the Lock Screen, a call); buffering is
    /// neither. Nil when there is nothing new to say.
    static func traktPaused(paused: Bool, buffering: Bool, was: Bool) -> Bool? {
        guard !buffering, paused != was else { return nil }
        return paused
    }

    /// Below this Up Next and the controls do not show together.
    static let upNextRoom: CGFloat = 420

    /// Up Next shows when it is due, unless a track menu is open, or the
    /// controls are up on a window too short for both: it waits until they
    /// hide, as they do on their timer while the episode plays.
    static func showsUpNext(due: Bool, controlsShown: Bool, menuOpen: Bool, windowHeight: CGFloat) -> Bool {
        due && !menuOpen && (!controlsShown || windowHeight >= upNextRoom)
    }

    /// The longest an open menu holds the controls up and Up Next back, from
    /// its opening or the last press in it. Long enough to read and choose: at
    /// 10 s an open menu went with the hiding controls (the iPhone walk, round
    /// 2). iOS never says when a menu closes, so one dismissed by a tap outside
    /// keeps the controls up this long, unless the player is touched first; a
    /// minute held them over the film too long (review apple-journey r3 P3-1).
    // ponytail: a fixed cap; a UIKit menu with willEnd would end the hold exactly.
    static let menuHoldLimit: Duration = .seconds(30)

    /// An OSD menu holds from when it opens until a pick or the next touch
    /// clears `openedAt`. iOS never says when a menu closes, so one dismissed
    /// by a tap outside lets go at the limit.
    static func menuHolds(openedAt: ContinuousClock.Instant?, now: ContinuousClock.Instant) -> Bool {
        guard let openedAt else { return false }
        return now - openedAt < menuHoldLimit
    }

    /// How far above the foot Skip and Up Next sit: just over the controls'
    /// measured height while they show, else near the foot.
    static func overlayBottom(controlsShown: Bool, controlsHeight: CGFloat) -> CGFloat {
        controlsShown ? controlsHeight + 8 : 24
    }

    /// The waiting status sits centred, unless the shown controls reach the
    /// middle (a phone in landscape): then it sits just over them, in one
    /// line, and stays in sight, since the viewer tapped to see what is
    /// happening. Nil keeps it centred; else its bottom padding.
    static func statusOverControls(controlsShown: Bool, windowHeight: CGFloat, controlsHeight: CGFloat) -> CGFloat? {
        guard controlsShown, windowHeight > 0, controlsHeight > windowHeight / 2 - statusHalfHeight else { return nil }
        return overlayBottom(controlsShown: true, controlsHeight: controlsHeight)
    }

    /// Half the centred status: the large spinner, its gap and one line.
    static let statusHalfHeight: CGFloat = 48

    /// The iPhone, the controls up: the spinner turns in the Play circle, as
    /// the system player's does, and the words sit in one line 8 pt over the
    /// transport in the screen's middle (review apple-journey r3 P2-1). The
    /// words' bottom padding from the safe area's foot.
    static func statusOverTransport(windowHeight: CGFloat, safeBottom: CGFloat) -> CGFloat {
        windowHeight / 2 + PhoneFrame.transportHalfHeight + 8 - safeBottom
    }
}

/// Seeking on the TV's position bar: 10 s a press, growing while the same
/// direction is pressed again quickly, so twenty minutes is about fifteen
/// presses rather than 120.
enum SeekRamp {
    /// Seconds a press moves, by how many quick presses came before it in that direction.
    static let steps: [Double] = [10, 10, 20, 30, 60, 120]
    /// Presses closer than this continue a run.
    static let window: Duration = .seconds(1)

    static func step(_ run: Int) -> Double { steps[min(max(run, 0), steps.count - 1)] }

    /// The run a press starts or continues: the same direction within the window goes on, anything else starts over.
    static func run(after previous: Int, continuing: Bool) -> Int { continuing ? previous + 1 : 0 }
}

/// The iPhone player's frame, as the system player lays it out
/// (AVPlayerViewController on an iPhone 17 simulator, 2026-10-20): the bars at
/// least 10 pt from the screen's edge, at the safe area where it is wider; the
/// top bar 12 pt under the safe area's top; the scrubber and the actions at
/// the foot, 5 pt over the safe area's bottom; the transport in the screen's
/// middle, 36 pt between its buttons upright and 68 pt across.
enum PhoneFrame {
    static let edge: CGFloat = 10
    static let topGap: CGFloat = 12
    static let bottomGap: CGFloat = 5
    /// The scrubber's bar: the system's capsule height, its times 11 pt in.
    static let barHeight: CGFloat = 38
    static let barInset: CGFloat = 11

    /// Padding inside a safe area edge that keeps a bar `edge` from the screen.
    static func side(safe: CGFloat) -> CGFloat {
        max(edge - safe, 0)
    }

    static func transportGap(landscape: Bool) -> CGFloat {
        landscape ? 68 : 36
    }
}

extension PlayerLayout {
    /// Where a drawn subtitle's foot sits, from the screen's top: 8% of the
    /// picture's height over the picture's foot (`subtitleRise`), and over the
    /// controls' foot block (on the iPhone the scrubber and the actions) while
    /// they show, the safe area's foot counted: the lower part of the screen,
    /// never its top, never on a landscape screen's band.
    /// `position` is the profile's (plans/player-bar.md D7, percent of the picture): hidden controls hang the foot that
    /// far over the picture's foot, never under the title-safe line; shown, the lifted foot rises by what it asks
    /// over the default 8, so a change shows live.
    static func subtitleFoot(
        screenHeight: CGFloat, pictureHeight: CGFloat, safeBottom: CGFloat, controlsShown: Bool, controlsHeight: CGFloat,
        position: Int = defaultPosition
    ) -> CGFloat {
        let pictureBottom = (screenHeight + pictureHeight) / 2
        guard controlsShown else {
            return min(pictureBottom - pictureHeight * rise(position), screenHeight - subtitleClear(screenHeight: screenHeight, safeBottom: safeBottom))
        }
        let lifted = min(pictureBottom - pictureHeight * subtitleRise, screenHeight - (safeBottom + controlsHeight + 16))
        return lifted - extraLift(pictureHeight: pictureHeight, position: position)
    }

    /// The profile's position as a share of the picture's height.
    static func rise(_ position: Int) -> CGFloat { CGFloat(position) / 100 }

    /// With the controls up: how much higher than the default the profile asks (none at or under 8).
    static func extraLift(pictureHeight: CGFloat, position: Int) -> CGFloat {
        pictureHeight * CGFloat(max(0, position - defaultPosition)) / 100
    }

    /// The core's default and its steps (D7); 8 reads "Default".
    static let defaultPosition = 8
    static let positions = [5, 8, 12, 16, 20, 25]

    /// Split's second line, hung from the top (plans/dual-subtitles.md 4 B): its top edge, from the screen's top,
    /// the mirror of the foot: 8% of the picture's height under the picture's top, never over the 5% line or the
    /// safe area. Upright, a band over the picture that holds its box (`boxHeight`) and 8 pt takes it, just over the
    /// picture, as the first line takes the band under it. Under the top bar while the controls show
    /// (`topBarFoot`, its measured foot), 8 pt clear.
    // ponytail: no sign dodge. A first line the app draws as text has no placement, and a picture first line (the
    // only one with signs) turns the second line off; add the dodge when a placed text line comes.
    static func subtitleTop(
        screenHeight: CGFloat, pictureHeight: CGFloat, safeTop: CGFloat, controlsShown: Bool, topBarFoot: CGFloat,
        upright: Bool = false, boxHeight: CGFloat = 0
    ) -> CGFloat {
        let pictureTop = (screenHeight - pictureHeight) / 2
        let safe = max(screenHeight * 0.05, safeTop)
        let band = pictureTop - PhoneFrame.bandGap - boxHeight
        let start = upright && band >= safe ? band : max(pictureTop + pictureHeight * subtitleRise, safe)
        let underBar = controlsShown ? topBarFoot + PhoneFrame.subtitleGap : 0
        return max(start, underBar)
    }

    /// The least room under a subtitle's foot with the controls hidden: 24 pt
    /// over the safe area, 40 pt at least, and never under the title-safe line,
    /// 5% of the screen over its foot (EBU R 95; plans/subtitles-letterbox.md),
    /// which a tall Mac window whose picture fills it would pass.
    static func subtitleClear(screenHeight: CGFloat, safeBottom: CGFloat) -> CGFloat {
        max(40, safeBottom + 24, screenHeight * 0.05)
    }

    /// A subtitle's foot over the picture's foot, a share of the picture's
    /// height: Media3's own default on its content frame, between EBU R 95's
    /// 5% and CEA-608's 10%, on every platform (plans/dual-subtitles.md 11).
    static let subtitleRise: CGFloat = 0.08
}

extension PhoneFrame {
    /// Half the transport's height (the play circle), and the room a subtitle
    /// keeps from it.
    static let transportHalfHeight: CGFloat = 34
    static let subtitleClearance: CGFloat = 4
    /// A subtitle's foot over the scrubber's capsule.
    static let subtitleGap: CGFloat = 8
    /// The size a subtitle takes while it would meet the transport.
    static let subtitleShrink: CGFloat = 0.85
    /// The smallest it ever draws: past it a long subtitle meets the
    /// transport's gaps rather than turning unreadable (review apple-journey
    /// r3 P3-2: two Extra Large lines drew at 42% on a 13 mini).
    static let subtitleFloor: CGFloat = 0.75

    /// The gap between the picture's foot and a subtitle drawn in the black band under it.
    static let bandGap: CGFloat = 8

    /// A drawn subtitle on the iPhone, where its box ends and how large it
    /// draws. A black band under the picture that holds the box at full size
    /// and 8 pt takes it, just under the picture, the controls up or not
    /// (upright). Else, with the controls up, the box's foot sits 8 pt over the
    /// scrubber's capsule or at the picture's foot when that is higher, at 85%
    /// while it would meet the transport and smaller still if 85% does not
    /// clear it, down to 75%; with them hidden it sits at the picture's foot.
    /// Skip or Up Next (`pillTop`, the pill's top) lifts the foot 8 pt over
    /// the pill (review apple-journey r3 P3-3); with the controls up only when
    /// the box at 75% still clears the transport there, else it stays on the
    /// capsule and the pill covers its end while they show (a phone across).
    /// `boxHeight` is the box at full size.
    /// `position` (D7) moves a line that hangs from the picture's foot; in the band it does nothing.
    /// `stripUnder` is the top bar's foot while a strip is open over the bar: when the lift leaves the box no room
    /// under the transport even at 75% (the Style row open, a phone across), the box goes over the transport, 8 pt
    /// clear, under the top bar, so it stays readable while the viewer tunes it (Pixel walk 2026-11-09 L23).
    static func subtitle(
        screenHeight: CGFloat, pictureHeight: CGFloat, safeBottom: CGFloat, controlsShown: Bool, scrubberTop: CGFloat, boxHeight: CGFloat,
        pillTop: CGFloat? = nil, position: Int = PlayerLayout.defaultPosition, stripUnder: CGFloat? = nil
    ) -> (foot: CGFloat, scale: CGFloat) {
        let pictureBottom = (screenHeight + pictureHeight) / 2
        let plain = controlsShown ? scrubberTop - subtitleGap : screenHeight - PlayerLayout.subtitleClear(screenHeight: screenHeight, safeBottom: safeBottom)
        let overPill = pillTop.map { $0 - subtitleGap } ?? .infinity
        if min(plain, overPill) - pictureBottom >= boxHeight + bandGap {
            return (pictureBottom + bandGap + boxHeight, 1)
        }
        guard controlsShown else {
            let pictureFoot = pictureBottom - max(16, pictureHeight * PlayerLayout.rise(position))
            return (min(min(pictureFoot, plain) - 10, overPill), 1)
        }
        let pictureFoot = pictureBottom - max(16, pictureHeight * PlayerLayout.subtitleRise)
        let clear = screenHeight / 2 + transportHalfHeight + subtitleClearance
        let low = min(pictureFoot, plain) - PlayerLayout.extraLift(pictureHeight: pictureHeight, position: position)
        let foot = overPill - boxHeight * subtitleFloor >= clear ? min(low, overPill) : low
        let room = foot - clear
        if let top = stripUnder, boxHeight * subtitleFloor > room {
            let over = screenHeight / 2 - transportHalfHeight - subtitleGap
            let roomOver = over - top - subtitleGap
            if roomOver > room { return (over, fit(boxHeight, in: roomOver)) }
        }
        return (foot, fit(boxHeight, in: room))
    }

    /// The size a box draws at in `room`: whole, else 85%, else smaller down to the floor.
    private static func fit(_ boxHeight: CGFloat, in room: CGFloat) -> CGFloat {
        guard boxHeight > room else { return 1 }
        if boxHeight * subtitleShrink <= room { return subtitleShrink }
        return max(room / boxHeight, subtitleFloor)
    }
}

/// The iPhone OSD's column (`PhoneFrame`): the top bar `topGap` under the
/// safe area's top, the scrubber block `bottomGap` over its foot.
struct PhoneOSD<Top: View, Bottom: View>: View {
    @ViewBuilder let top: Top
    @ViewBuilder let bottom: Bottom

    var body: some View {
        VStack(spacing: 0) {
            top
            Spacer(minLength: 0)
            bottom
        }
        .padding(.top, PhoneFrame.topGap)
        .padding(.bottom, PhoneFrame.bottomGap)
    }
}

/// Builds its content in its own body. What the content reads from an `@Observable` model (the playhead, four times a
/// second) then re-renders this view alone, never the view that holds it: the player's stage and its bar read the
/// playhead only through one of these (QA R5-23: the whole stage and its bar re-rendered on each tick, and a Mac playing
/// a film sat in SwiftUI layout passes on the main thread).
struct PlayheadView<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View { content() }
}

/// The clock a hold and the outbox run on: the time since a start and a sleep. Tests pass a virtual
/// one, so the rules hold on a loaded machine too.
struct StepperClock: Sendable {
    let now: @Sendable () -> Duration
    let sleep: @Sendable (Duration) async -> Void

    static let real: StepperClock = {
        let origin = ContinuousClock.now
        return StepperClock(now: { ContinuousClock.now - origin }, sleep: { try? await Task.sleep(for: $0) })
    }()
}

/// How a press and a hold move a timing: one `tap` a press; held, the first repeat at `firstMs`, then one every
/// `everyMs`, each `tap` times min(whole seconds held + `from`, `most`).
struct HoldRule: Sendable {
    let tap: Double
    let firstMs: Int
    let everyMs: Int
    let from: Int
    let most: Int

    func step(heldMs: Int) -> Double { tap * Double(min(heldMs / 1000 + from, most)) }

    /// The full picker's stepper (Stremio's): 0.1 s, 350 ms, 100 ms, 0.3 s a tick growing to 0.6.
    static let fine = HoldRule(
        tap: PlayerLayout.subtitleStep, firstMs: PlayerLayout.firstRepeatMs, everyMs: PlayerLayout.repeatMs, from: 3, most: 6)
    /// The bar's quick shift (plans/player-bar.md D2, the prototype's `hold`): 0.25 s, 400 ms, 150 ms, growing to 1.0 s
    /// a tick, so a 2.0 s hold moves exactly 4.5 s.
    static let quick = HoldRule(tap: PlayerLayout.quickStep, firstMs: 400, everyMs: 150, from: 1, most: 4)
}

/// A press or hold on a timing control by its `HoldRule`: `start` on the press, `stop(single: true)` on its
/// release (one tap when no repeat came yet), `stop(single: false)` when it is cut off (a cancelled touch, lost
/// focus, the app going inactive). `move` gets each step with its sign. A key's own repeats are never passed in,
/// so the speed is the rule's, not the keyboard's or the remote's.
@MainActor final class TimingHold {
    private let move: (Double) -> Void
    private let clock: StepperClock
    private let rule: HoldRule
    private var task: Task<Void, Never>?
    private(set) var direction = 0
    private var repeated = false

    init(rule: HoldRule = .fine, clock: StepperClock = .real, move: @escaping (Double) -> Void) {
        (self.rule, self.clock, self.move) = (rule, clock, move)
    }

    func start(_ direction: Int) {
        stop(single: false)
        (self.direction, repeated) = (direction, false)
        let (clock, since, rule) = (clock, clock.now(), rule)
        task = Task { [weak self] in
            await clock.sleep(.milliseconds(rule.firstMs))
            while !Task.isCancelled, let self {
                repeated = true
                let held = Int((clock.now() - since) / .milliseconds(1))
                move(Double(direction) * rule.step(heldMs: held))
                await clock.sleep(.milliseconds(rule.everyMs))
            }
        }
    }

    func stop(single: Bool) {
        task?.cancel()
        task = nil
        if direction != 0, single, !repeated { move(Double(direction) * rule.tap) }
        direction = 0
    }
}

/// G and H held on the Mac (D11): the quick shift's hold, by the shift's rule. A release always ends its own hold,
/// whatever else changed meanwhile; a press counts only while the shift shows (`allowed`), and the keyboard's own
/// repeats are swallowed. `cancel` ends a hold whose release will never come (the app or the window lost the keys,
/// the subtitle went). `holding` keeps the controls up while a hold runs, and restarts their timer after it.
@MainActor final class ShiftKeys {
    private let hold: TimingHold
    private let holding: (Bool) -> Void

    init(clock: StepperClock = .real, holding: @escaping (Bool) -> Void = { _ in }, move: @escaping (Double) -> Void) {
        hold = TimingHold(rule: .quick, clock: clock, move: move)
        self.holding = holding
    }

    /// G (-1) or H (1): `down` true for the press, false for the release, nil for a repeat. True when the key was
    /// the shift's.
    func key(_ direction: Int, down: Bool?, allowed: Bool) -> Bool {
        if down == false {
            guard hold.direction == direction else { return allowed }
            hold.stop(single: true)
            holding(false)
            return true
        }
        guard allowed else { return false }
        if down == true {
            hold.start(direction)
            holding(true)
        }
        return true
    }

    func cancel() {
        guard hold.direction != 0 else { return }
        hold.stop(single: false)
        holding(false)
    }
}

/// A subtitle line's timing as drawn (plans/2026-12-08-subtitle-auto-timing.md section 6): the snapshot's ratio
/// and the delay kept here. Its rest is the track's automatic timing, else (1, 0): Reset returns there and shows only
/// away from it, and the quiet line under the stepper shows while the line sits on an automatic timing.
struct LineTiming: Equatable {
    let ratio: Double
    let delay: Double
    let automatic: SubtitleTiming?

    /// `track` nil: a file's own track, always at ratio 1 with no automatic timing.
    init(track: SubtitleTrack?, delay: Double) {
        (ratio, self.delay, automatic) = (PlayerLayout.ratio(track), delay, track?.timing)
    }

    var restRatio: Double { automatic?.ratio ?? 1 }
    var restDelay: Double { automatic.map { PlayerLayout.grid(ms: $0.offsetMs) } ?? 0 }
    var atRest: Bool { abs(ratio - restRatio) < 1e-4 && abs(delay - restDelay) < 0.001 }

    /// Reset's spoken hint; nil at the rest, where there is nothing to reset and no Reset shows.
    var resetHint: String? {
        let n = StreamChoice.words.player.bar.names
        return atRest ? nil : automatic == nil ? n.resetsToZero : n.resetsToAutomatic
    }

    /// The quiet line: "Timing adjusted to this video", or "Converted from 25 fps" for a ratio, while the line is
    /// drawn at its automatic timing; nil without one or away from it.
    var note: String? {
        guard let automatic, atRest else { return nil }
        let w = StreamChoice.words.player.bar
        guard abs(automatic.ratio - 1) > 1e-6, let fps = PlayerLayout.madeForFps(ratio: automatic.ratio) else { return w.timingAdjusted }
        return w.convertedFrom.replacingOccurrences(of: "{fps}", with: fps)
    }
}

/// The stepper's value on its way to the core (`subtitleDelay`): each track's value for the play, and
/// the one not sent yet, which goes once it rests 700 ms or at once on `flush` (another track, a
/// failover, a server move, close). `send` is synchronous (`commandNow`), so a flush reaches the core
/// before anything sent after it, an unsubscribe included.
@MainActor final class DelayOutbox {
    typealias Command = [String: any Sendable]
    private let clock: StepperClock
    /// True when the command went (a view was open to take it).
    private let send: (Command) -> Bool
    /// A press keeps no ratio (nil): it is read when the press is sent, so a `timing` that lands inside the settle is
    /// sent with its ratio. Reset and Use original timing carry their own.
    private var pending: (url: String, seconds: Double, ratio: Double?)?
    private var settle: Task<Void, Never>?
    /// Each track's value in this play, by URL: going back to a track finds it where it was.
    private(set) var kept: [String: Double] = [:]
    /// Told the value once it settled from a press or hold, for VoiceOver.
    var settled: (Double) -> Void = { _ in }
    /// The ratio a track is drawn with now (the snapshot's), read when a press is sent.
    var ratio: (String) -> Double = { _ in 1 }
    /// Tracks reset in this play whose snapshot has not shown them at their rest pair yet: drawn at the sent pair until
    /// it does, then they follow the core as tracks not pressed in this play (`follow`).
    private(set) var resets: Set<String> = []

    init(clock: StepperClock = .real, send: @escaping (Command) -> Bool) {
        (self.clock, self.send) = (clock, send)
    }

    /// `spoken`: the settled value is said (a press or hold); an adjustable action's value is read
    /// by VoiceOver as it changes, so it is not said again. `sent` false: kept for the play only (a
    /// file's own track, which the core does not know). A press ends a Reset's wait for its echo.
    func set(url: String, seconds: Double, spoken: Bool = true, sent: Bool = true) {
        // Another track's value still waiting goes first: two subtitle lines tuned one after the other keep both.
        if let pending, pending.url != url { flush() }
        kept[url] = seconds
        resets.remove(url)
        if sent { pending = (url, seconds, nil) } else { flush() }
        settle?.cancel()
        let clock = clock
        settle = Task { [weak self] in
            await clock.sleep(.milliseconds(PlayerLayout.delaySettleMs))
            guard !Task.isCancelled, let self else { return }
            flush()
            if spoken { settled(seconds) }
        }
    }

    /// The value not sent yet goes now, once; with no view open to take it (a server move between
    /// views) it stays for the next flush.
    func flush() {
        settle?.cancel()
        settle = nil
        guard let pending, send(PlayerLayout.delayCommand(url: pending.url, seconds: pending.seconds, ratio: pending.ratio ?? ratio(pending.url))) else { return }
        self.pending = nil
    }

    /// Reset: the line's rest pair (its automatic timing, else (0, 1)) goes at once and is drawn until a snapshot shows
    /// the track at its rest, which may already be so (a press not sent yet); from then the line follows the core, so
    /// an automatic timing that comes later is drawn.
    func reset(url: String, to line: LineTiming, tracks: [SubtitleTrack]) {
        // Replacing a press not sent yet leaves the core where it was, so the list held may show the rest now; a press
        // already sent is still in that list, so that one waits for the Reset's own snapshot.
        let replacing = pending?.url == url
        sendNow(url: url, seconds: line.restDelay, ratio: line.restRatio)
        resets.insert(url)
        if replacing { follow(tracks) }
    }

    /// "Use original timing": ms 0 at ratio 1, at once, kept for the play (the core remembers it).
    func useOriginal(url: String) { sendNow(url: url, seconds: 0, ratio: 1) }

    /// Reset tracks the snapshot shows at their rest pair let go of their value, and are returned: they are drawn from
    /// the core again.
    @discardableResult func follow(_ tracks: [SubtitleTrack]) -> Set<String> {
        let free = resets.filter { url in
            guard let track = tracks.first(where: { $0.url == url }) else { return false }
            return LineTiming(track: track, delay: PlayerLayout.grid(ms: track.delayMs ?? 0)).atRest
        }
        resets.subtract(free)
        for url in free { kept.removeValue(forKey: url) }
        return free
    }

    /// A pair that goes at once, in place of anything this track had waiting, and is said.
    private func sendNow(url: String, seconds: Double, ratio: Double) {
        if let pending, pending.url != url { flush() }
        kept[url] = seconds
        resets.remove(url)
        pending = (url, seconds, ratio)
        flush()
        settled(seconds)
    }

    /// Where `track` starts: its value earlier in this play, else the core's `delayMs`.
    func start(_ track: SubtitleTrack?) -> Double { PlayerLayout.startDelay(track, kept: kept) }

    /// Values kept under keys starting with `prefix` go: another version is another file, whose own tracks share
    /// only their places with the last one's (`file:<index>`).
    func forget(prefix: String) {
        kept = kept.filter { !$0.key.hasPrefix(prefix) }
        if pending?.url.hasPrefix(prefix) == true { pending = nil }
    }

    /// A server move gave the track a new URL: its value and anything unsent follow it.
    func moved(from old: String, to new: String) {
        if let value = kept.removeValue(forKey: old) { kept[new] = value }
        if resets.remove(old) != nil { resets.insert(new) }
        if pending?.url == old { pending?.url = new }
    }
}

/// The player's side of a mid-play stall (plans/play-every-version.md 2e, Step 3 item 7). It tells the
/// core when a wait for data starts after steady playing (not after the start, a seek or a pause) and
/// when that wait ends: playing again, a seek, a pause, a stop or another source.
struct StallWatch {
    /// Seconds of playing since the start, a seek or a pause before a wait counts as a stall.
    static let steadyAfter = 1.0
    /// Where playing began after the last interruption; nil while it does not play.
    private var from: Double?
    private var steady = false
    private(set) var stalled = false

    /// The player plays, waits for data, or neither (paused, stopped) at `position`: the `stalled`
    /// value to send, or nil.
    mutating func see(playing: Bool, waiting: Bool, position: Double) -> Bool? {
        if playing {
            if stalled {
                // Playing on after a stall: still mid-play, so the next wait is a stall too.
                (stalled, from) = (false, position)
                return false
            }
            let from = self.from ?? position
            self.from = from
            if position - from >= Self.steadyAfter { steady = true }
            return nil
        }
        if waiting {
            guard steady, !stalled else { return nil }
            (stalled, from) = (true, nil)
            return true
        }
        return interrupted()
    }

    /// A seek, a pause, a stop or another source: a stall ends, and the next wait counts only after
    /// steady playing again.
    mutating func interrupted() -> Bool? {
        (steady, from) = (false, nil)
        guard stalled else { return nil }
        stalled = false
        return false
    }

    /// The command for a change.
    static func command(_ stalled: Bool, position: Double) -> [String: any Sendable] {
        ["type": "stalled", "stalled": stalled, "positionMs": Int64((max(0, position) * 1000).rounded())]
    }
}

/// The swarm's rate over the start window, from the core's own counts: the bar's one swarm figure for every play on
/// either player (code r5). The start bytes the core had at its last start snapshot less those at its first one with
/// bytes, over the time between; a new source (fewer bytes than before) starts it over; n/a with fewer than two.
struct StartWindow {
    private var first: (at: ContinuousClock.Instant, bytes: Int64)?
    private var last: (at: ContinuousClock.Instant, bytes: Int64)?

    mutating func saw(_ bytes: Int64, at: ContinuousClock.Instant) {
        guard bytes > 0 else { return }
        if let last, bytes < last.bytes { first = nil }
        if first == nil { first = (at, bytes) }
        last = (at, bytes)
    }

    var kibPerS: String {
        // No bytes gained in the window (the start was whole by the first snapshot) measures nothing: n/a, never 0.
        guard let first, let last, last.at > first.at, last.bytes > first.bytes else { return "n/a" }
        return "\(Int(Double(last.bytes - first.bytes) / 1024 / ((last.at - first.at) / .seconds(1))))"
    }

    /// The ready or failed line's part, `start_kib_s` and its raw ends, and the window starts over: the next start (a
    /// failover, a version move) measures only itself. The core sends no key during a start (it sets it at ready), so the
    /// line, not a key, is where one start ends (code r9).
    mutating func line(from tap: ContinuousClock.Instant) -> String {
        defer { self = StartWindow() }
        return "start_kib_s=\(kibPerS) \(ends(from: tap))"
    }

    /// The figure's raw ends, milliseconds from `tap` (code r6), so a bench row carries its inputs, not only the quotient.
    func ends(from tap: ContinuousClock.Instant) -> String {
        let ms = { (at: ContinuousClock.Instant) in Int((at - tap) / .milliseconds(1)) }
        guard let first, let last else { return "start_bytes_first=n/a start_ms_first=n/a start_bytes_last=n/a start_ms_last=n/a" }
        return "start_bytes_first=\(first.bytes) start_ms_first=\(ms(first.at)) start_bytes_last=\(last.bytes) start_ms_last=\(ms(last.at))"
    }
}

/// The walk's read-backs (code r8 asks, plans/iphone-mkv.md phase 4), as the lines a walk build logs; pure, so tested.
enum WalkReadBack {
    /// Where a seek may land and still count (code r8): up to 6 s before its target (a seek snaps back to a keyframe;
    /// 4 s segments on the engine) and 2 s after it (the read comes 1 s into playback). Further on means the player
    /// skipped past the target. ponytail: fixed bounds; read the engine's keyframe spacing if rows need it.
    static let landsFrom = -6.0
    static let landsTo = 2.0

    static func seek(target: Double, position: Double) -> String {
        let off = position - target
        return "seek_landed target_s=\(String(format: "%.1f", target)) position_s=\(String(format: "%.1f", position)) off_s=\(String(format: "%.1f", off)) landed=\(off >= landsFrom && off <= landsTo ? "yes" : "no")"
    }

    /// A seek while playing has played on from its target: both reads inside the landing window, the second further on.
    static func playsOn(target: Double, before: Double, after: Double) -> Bool {
        let inside = { (p: Double) in p - target >= landsFrom && p - target <= landsTo + 1 }
        return inside(before) && inside(after) && after > before
    }

    /// Track names joined by " | " (a name can hold a comma), and the playing index or none.
    static func tracks(text: [String], activeText: Int?, audio: [String], activeAudio: Int?) -> String {
        let index = { (i: Int?) in i.map(String.init) ?? "none" }
        return "tracks text=[\(text.joined(separator: " | "))] text_on=\(index(activeText)) audio=[\(audio.joined(separator: " | "))] audio_on=\(index(activeAudio))"
    }
}

// MARK: the player bar (plans/player-bar.md)

/// A strip opened over the bar: Subtitles' over its right end, Audio's over its left (section 5).
enum BarStrip: Hashable { case subtitles, audio }

/// What Episodes does from the player (section 5, Apple Episodes): the title page the player sits on, for the same
/// title, pops back to itself and shows the episode; any other place pushes the title.
enum EpisodesStep: Equatable { case selectInPlace, push }

/// The bar's rules, pure so the tests see them.
enum BarRules {
    /// Episodes for a series; Next only when the core names a next episode (D14), so it agrees with Up Next.
    static func shows(season: Int?, next: NextEpisode?) -> (episodes: Bool, next: Bool) {
        (season != nil, season != nil && next != nil)
    }

    /// The quick shift shows while the subtitle on can be timed (D4): the picker's own Timing condition
    /// (`PlayerModel.timingKey`: an addon track, or a file track the app draws).
    static func shiftShown(timingKey: String?) -> Bool { timingKey != nil }

    /// Next's spoken name: "Next episode, S1:E3 Name".
    static func nextName(_ next: NextEpisode) -> String {
        StreamChoice.words.player.bar.names.nextEpisode
            .replacingOccurrences(of: "{episode}", with: "S\(next.season):E\(next.episode) \(next.title)")
    }

    /// The language chips (D5): the language on now, then the profile's languages that have tracks, then the core's
    /// order, `cap` at most (Off and More languages are not counted). The other line's language is never a chip.
    static func chips(_ languages: [TrackPicker.Language], on: String?, preferred: [String], cap: Int) -> [TrackPicker.Language] {
        let open = languages.filter { !$0.disabled }
        var out: [TrackPicker.Language] = []
        func add(_ l: TrackPicker.Language?) { if let l, !out.contains(l), out.count < cap { out.append(l) } }
        add(open.first { $0.language == on })
        for tag in preferred { add(open.first { TrackPicker.sameLanguage($0.language, tag) }) }
        open.forEach(add)
        return out
    }

    /// A tap or click on the picture (D21): with a strip open it only closes the strip; else the controls toggle.
    static func pictureTapClosesStrip(_ strip: BarStrip?) -> Bool { strip != nil }

    /// Skip or Up Next appearing closes an open strip (D23): they carry a time-bound action.
    static func strip(_ strip: BarStrip?, skipOrUpNext: Bool) -> BarStrip? { skipOrUpNext ? nil : strip }

    /// Escape or Back (section 6): Versions over the player first (a strip under it is out of sight), then the Style
    /// row, then the strip, then the player's own. The TV's remote has one more step (`hidesControls`, the controls
    /// shown): they hide before the player leaves, never while a menu is open, which would come back with them.
    enum Back: Equatable { case closeVersions, closeStyle, closeStrip, hideControls, player }
    static func back(strip: BarStrip?, style: Bool, versions: Bool = false, hidesControls: Bool = false) -> Back {
        if versions { return .closeVersions }
        guard strip != nil else { return hidesControls ? .hideControls : .player }
        return style ? .closeStyle : .closeStrip
    }

    /// What Episodes does, from the title the player plays and the place it sits on.
    static func episodes(playing: String, page: String?) -> EpisodesStep {
        page == playing ? .selectInPlace : .push
    }

    /// The Size steps and their shown value (D6): the platform's real factor.
    static func sizeText(_ size: SubtitleSize) -> String { percent(Int((CaptionStyle.factor(size) * 100).rounded())) }

    private static func percent(_ n: Int) -> String {
        StreamChoice.words.player.bar.percent.replacingOccurrences(of: "{n}", with: "\(n)")
    }

    static func sizeStep(_ size: SubtitleSize, by: Int) -> SubtitleSize? {
        let all = SubtitleSize.allCases
        guard let at = all.firstIndex(of: size), all.indices.contains(at + by) else { return nil }
        return all[at + by]
    }

    /// The Position steps (D7): the next one up or down, nil past the ends; a value off the steps goes to the nearest.
    static func positionStep(_ position: Int, by: Int) -> Int? {
        let all = PlayerLayout.positions
        let at = all.firstIndex(of: position) ?? all.enumerated().min { abs($0.element - position) < abs($1.element - position) }!.offset
        return all.indices.contains(at + by) ? all[at + by] : nil
    }

    static func positionText(_ position: Int) -> String {
        position == PlayerLayout.defaultPosition ? StreamChoice.words.player.bar.default : percent(position)
    }
}

/// Whether the bar fits, from measured widths alone (D15 to D17): the window's width, film or series, and each
/// pill's words and longest value. The shift's room is always counted, so a subtitle turning on or off never
/// changes the layout; no group's box ever meets the transport's, and no target shrinks.
enum BarFit {
    /// Between pills in a group, and between a group and the transport.
    static let gap: CGFloat = 10
    static let columnGap: CGFloat = 16
    /// An icon-only pill, and a word pill's inner parts.
    static let pill: CGFloat = 44
    static let lead: CGFloat = 14
    static let trail: CGFloat = 16
    static let icon: CGFloat = 18
    static let inner: CGFloat = 8
    /// A long value truncates here (section 7: Apple's 220 pt cap).
    static let valueCap: CGFloat = 220
    /// The shift: its value's least width and the room inside a word button.
    static let shiftValue: CGFloat = 76
    static let shiftPad: CGFloat = 12
    /// Mac and iPad: skips 48, Play 56, 14 apart.
    static let skip: CGFloat = 48
    static let play: CGFloat = 56
    static let transportGap: CGFloat = 14
    static var transport: CGFloat { 2 * skip + play + 2 * transportGap }
    /// The phone's least scrubber (D17) and its gaps.
    static let phoneGap: CGFloat = 6
    static let phoneRowGap: CGFloat = 8
    static let minScrubber: CGFloat = 120

    /// One bar pill: its word (nil: an icon alone, as Full screen) and value. `reserve` holds the other values it may
    /// show (Subtitles off, or on in any listed language), whose room is kept too.
    struct Pill: Sendable {
        let word: String?
        var value: String?
        var reserve: [String] = []
        /// Room for the searching mark (Subtitles), kept whether or not it shows.
        var mark = false
    }

    /// The searching mark's size.
    static let markSize: CGFloat = 12

    /// Every value the Subtitles pill may show in this list: off, each language on (by the viewer or Auto), each of
    /// the file's own tracks by its name, and with a second line set, each first line beside it ("A + B").
    static func subtitleReserve(off: String, languages: [String], fileTracks: [String] = [], second: String? = nil) -> [String] {
        let firsts = languages + fileTracks
        let paired = second.map { s in firsts.map { "\($0) + \(s)" } } ?? []
        return [off] + languages.map { "\($0), Auto" } + firsts + paired
    }

    /// The text sizes the bar draws at before Dynamic Type: the Mac's and iPad's callout; on the iPhone the shift's
    /// words at 14 and the times at the caption's 12.
    struct TextSizes: Sendable {
        let word: CGFloat
        let value: CGFloat
        static let wide = TextSizes(word: 15, value: 15)
        static let phone = TextSizes(word: 14, value: 12)
    }

    /// A text's width in the system font, as the bar draws it; kept, since the bar redraws with the playhead.
    static func textWidth(_ text: String, size: CGFloat, bold: Bool) -> CGFloat {
        let key = "\(size)|\(bold)|\(text)" as NSString
        if let kept = widths.object(forKey: key) { return CGFloat(kept.doubleValue) }
        #if canImport(AppKit)
        let font = NSFont.systemFont(ofSize: size, weight: bold ? .semibold : .regular)
        #else
        let font = UIFont.systemFont(ofSize: size, weight: bold ? .semibold : .regular)
        #endif
        let width = ceil((text as NSString).size(withAttributes: [.font: font]).width)
        widths.setObject(NSNumber(value: Double(width)), forKey: key)
        return width
    }

    // NSCache is thread safe; Swift 6 cannot see that.
    nonisolated(unsafe) private static let widths = NSCache<NSString, NSNumber>()

    static func pillWidth(_ p: Pill, words: Bool, type: TextSizes = .wide) -> CGFloat {
        guard words, let word = p.word else { return pill }
        let values = ([p.value].compactMap { $0 } + p.reserve).map { min(textWidth($0, size: type.value, bold: false), valueCap) }
        let value = values.max().map { inner + $0 } ?? 0
        let mark = p.mark ? inner + markSize : 0
        return max(pill, lead + icon + inner + textWidth(word, size: type.word, bold: true) + value + mark + trail)
    }

    /// The shift, Earlier and Later in words or as chevrons; each part at least a target wide.
    static func shiftWidth(words: Bool, type: TextSizes = .wide) -> CGFloat {
        guard words else { return 2 * pill + shiftValue }
        let w = StreamChoice.words.player.bar
        let side = { (s: String) in max(pill, textWidth(s, size: type.word, bold: true) + 2 * shiftPad) }
        return side(w.earlier) + shiftValue + side(w.later)
    }

    /// The width a plan is made for: the bar's last measured width while the window is the one it was measured in,
    /// else (a first show, or the window turned or resized while the controls were hidden) the window's less the
    /// bar's insets, so the first frame of a show already has its final layout.
    static func width(measured: CGFloat, measuredIn: CGFloat, window: CGFloat, inset: CGFloat) -> CGFloat {
        measured > 0 && measuredIn == window ? measured : max(window - inset, 0)
    }

    static func groupWidth(_ widths: [CGFloat], gap: CGFloat = gap) -> CGFloat {
        widths.reduce(0, +) + gap * CGFloat(max(widths.count - 1, 0))
    }

    /// Where the groups go when they do not fit beside the transport (D16 c): Right on its own row under it, or
    /// both groups under it.
    enum Under: Equatable { case none, right, both }

    /// The Mac's and iPad's bar at a width (D16).
    struct Desktop: Equatable {
        var leftWords = true
        var rightWords = true
        var chevrons = false
        var under = Under.none
    }

    /// Mac and iPad (D16): each side's column is (width minus transport) / 2. A side that overflows drops its words
    /// and values; then the shift's words become chevrons; then the bar takes a second row: Right under the
    /// transport, or both groups when Left does not fit its column either. On a second row the groups take back
    /// what fits its full width.
    static func desktop(width: CGFloat, left: [Pill], right: [Pill], type: TextSizes = .wide) -> Desktop {
        let l = { (words: Bool) in groupWidth(left.map { pillWidth($0, words: words, type: type) }) }
        let r = { (words: Bool, shiftWords: Bool) in
            groupWidth(right.map { pillWidth($0, words: words, type: type) } + [shiftWidth(words: shiftWords, type: type)])
        }
        let column = (width - transport - 2 * columnGap) / 2
        var plan = Desktop()
        plan.leftWords = l(true) <= column
        plan.rightWords = r(true, true) <= column
        plan.chevrons = !plan.rightWords && r(false, true) > column
        let lw = l(plan.leftWords)
        let rw = r(plan.rightWords, !plan.chevrons)
        if lw <= column && rw <= column { return plan }
        // A row of its own for Right; Left too when even its icons overflow the column.
        let leftBeside = l(false) <= column
        plan.under = leftBeside ? .right : .both
        let room = leftBeside ? width : width - columnGap - l(false)
        plan.rightWords = r(true, true) <= room
        plan.chevrons = !plan.rightWords && r(false, true) > room
        if leftBeside {
            plan.leftWords = l(true) <= column
        } else {
            plan.leftWords = l(true) + columnGap + r(plan.rightWords, !plan.chevrons) <= width
        }
        return plan
    }

    /// The groups' widths for a plan, and each side's room, to check a plan never meets the transport.
    static func fits(_ plan: Desktop, width: CGFloat, left: [Pill], right: [Pill], type: TextSizes = .wide) -> Bool {
        let lw = groupWidth(left.map { pillWidth($0, words: plan.leftWords, type: type) })
        let rw = groupWidth(right.map { pillWidth($0, words: plan.rightWords, type: type) } + [shiftWidth(words: !plan.chevrons, type: type)])
        let column = (width - transport - 2 * columnGap) / 2
        switch plan.under {
        case .none: return lw <= column && rw <= column
        case .right: return lw <= column && rw <= width
        case .both: return lw + columnGap + rw <= width
        }
    }

    /// The iPhone across (D17): one row of the Left icons, elapsed, the scrubber, remaining and the Right icons with
    /// the shift; the shift's words become chevrons when the scrubber would get under 120 pt, and the bar takes two
    /// rows (the scrubber's, then the controls') when even that leaves it short.
    struct Phone: Equatable {
        var chevrons = false
        var twoRows = false
    }

    /// `left` and `right` count the icon pills (the shift is added); `times` is elapsed's and remaining's room.
    static func phone(width: CGFloat, left: Int, right: Int, times: CGFloat, type: TextSizes = .phone) -> Phone {
        let icons = { (n: Int) in groupWidth(Array(repeating: pill, count: n), gap: phoneGap) }
        let rightWidth = { (words: Bool) in icons(right) + phoneGap + shiftWidth(words: words, type: type) }
        let scrubber = { (words: Bool) in width - icons(left) - rightWidth(words) - times - 4 * phoneRowGap }
        if scrubber(true) >= minScrubber { return Phone() }
        if scrubber(false) >= minScrubber { return Phone(chevrons: true) }
        return Phone(chevrons: icons(left) + phoneRowGap + rightWidth(true) > width, twoRows: true)
    }

    /// The scrubber's width in the phone's one row.
    static func phoneScrubber(width: CGFloat, left: Int, right: Int, times: CGFloat, chevrons: Bool, type: TextSizes = .phone) -> CGFloat {
        let icons = { (n: Int) in groupWidth(Array(repeating: pill, count: n), gap: phoneGap) }
        return width - icons(left) - icons(right) - phoneGap - shiftWidth(words: !chevrons, type: type) - times - 4 * phoneRowGap
    }

    /// The iPhone upright (D15): three rows, the scrubber's, then Audio, Speed and Versions left with Episodes and
    /// Next right, then Subtitles and the shift right-aligned; the shift's words become chevrons when that row is short.
    static func uprightChevrons(width: CGFloat, type: TextSizes = .phone) -> Bool {
        pill + phoneGap + shiftWidth(words: true, type: type) > width
    }

    /// Elapsed and remaining at their longest ("-0:00:00"), in the phone's numbers.
    static func phoneTimes(type: TextSizes = .phone) -> CGFloat { 2 * textWidth("-0:00:00", size: type.value, bold: false) }
}

/// The player's one notice line (plans/player-bar.md 5.1): subtitle notes, a move or a heat pause, and Trakt's
/// `reconnect`. A line with priority holds the slot for its full time; a line that comes meanwhile waits and then
/// shows for its own full time; a line already up when a priority line comes gives way and shows again after it.
/// At most one line waits, the newest. A line with no time (`seconds` nil) stays until `clear`.
@MainActor final class NoticeSlot {
    private(set) var line: String?
    private var priority = false
    private var waiting: (words: String, seconds: Double?)?
    private var shown = 0
    private let sleep: @Sendable (Duration) async -> Void
    private let changed: (String?) -> Void

    init(sleep: @escaping @Sendable (Duration) async -> Void = { try? await Task.sleep(for: $0) }, changed: @escaping (String?) -> Void) {
        (self.sleep, self.changed) = (sleep, changed)
    }

    func show(_ words: String, seconds: Double? = 5, priority: Bool = false) {
        if self.priority, !priority {
            waiting = (words, seconds)
            return
        }
        if priority, !self.priority, let line { waiting = (line, lineSeconds) }
        put(words, seconds: seconds, priority: priority)
    }

    /// A line with no time goes (the viewer played again after a heat pause), shown or waiting.
    func clear(_ words: String) {
        if waiting?.words == words { waiting = nil }
        guard line == words else { return }
        next()
    }

    /// The time the line in sight was given, so a line that gives way returns with its full time.
    private var lineSeconds: Double?

    private func put(_ words: String, seconds: Double?, priority: Bool) {
        shown += 1
        (line, self.priority, lineSeconds) = (words, priority, seconds)
        changed(words)
        guard let seconds else { return }
        let id = shown
        Task { [weak self, sleep] in
            await sleep(.milliseconds(Int(seconds * 1000)))
            guard let self, self.shown == id else { return }
            self.next()
        }
    }

    private func next() {
        if let waiting {
            self.waiting = nil
            put(waiting.words, seconds: waiting.seconds, priority: false)
        } else {
            (line, priority, lineSeconds) = (nil, false, nil)
            shown += 1
            changed(nil)
        }
    }
}

