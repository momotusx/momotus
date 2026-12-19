import Foundation
import SwiftUI
import Testing

// The subtitle timing stepper's hold and its way to the core (the web's lib/delay.ts, Android's
// SubtitleTiming.kt), on a virtual clock so a loaded machine changes nothing.

/// Time that moves only when a hold or the outbox sleeps; it starts well past zero, so a hold that
/// forgot when it started reads the wrong step.
private final class VirtualTime: @unchecked Sendable {
    private let lock = NSLock()
    private var ms = 5_000

    var now: Int { lock.withLock { ms } }

    var clock: StepperClock {
        StepperClock(now: { [self] in .milliseconds(now) }, sleep: { [self] duration in
            lock.withLock { ms += Int(duration / .milliseconds(1)) }
            await Task.yield()
        })
    }
}

/// Lets the hold's and the outbox's tasks run.
@MainActor private func settle(_ rounds: Int = 50) async {
    for _ in 0..<rounds { await Task.yield() }
}

private func track(_ url: String, delayMs: Int? = nil) -> SubtitleTrack {
    var t = SubtitleTrack(url: url, lang: "eng", label: nil, source: "Walk", forced: false, hearingImpaired: false)
    t.delayMs = delayMs
    return t
}

@MainActor @Test func aPressIsOneStepAndACutHoldNone() async {
    var moves: [Double] = []
    let hold = TimingHold(clock: VirtualTime().clock) { moves.append($0) }
    hold.start(1)
    hold.stop(single: true)
    #expect(moves == [0.1])
    // Cut off (a cancelled touch, focus gone): no step, and nothing keeps ticking.
    hold.start(-1)
    hold.stop(single: false)
    await settle()
    #expect(moves == [0.1])
}

@MainActor @Test func aHoldRepeatsFrom350MsAndSpeedsUpBySecondHeld() async {
    let time = VirtualTime()
    var moves: [Double] = []
    let hold = TimingHold(clock: time.clock) { moves.append($0) }
    let start = time.now
    hold.start(1)
    while time.now - start < 3_500 { await Task.yield() }
    hold.stop(single: true)
    await settle()
    let rounded = moves.map { ($0 * 10).rounded() / 10 }
    // Ticks at 350, 450 ... 950 ms: 0.3 each; then 0.4 through the second second, 0.5 through the
    // third, 0.6 from there; the release after repeats adds no step.
    let expected = Array(repeating: 0.3, count: 7) + Array(repeating: 0.4, count: 10) + Array(repeating: 0.5, count: 10)
    #expect(Array(rounded.prefix(27)) == expected, "\(rounded)")
    #expect(rounded.count >= 32 && rounded.dropFirst(27).allSatisfy { $0 == 0.6 }, "\(rounded)")
}

@MainActor @Test func aHoldOfThirtyTicksSendsOneCommandOnceItRests() async {
    var sent: [DelayOutbox.Command] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append($0); return true }
    for tick in 1...30 { outbox.set(url: "a", seconds: Double(tick) / 10) }
    #expect(sent.isEmpty, "nothing goes while the value moves")
    await settle()
    #expect(sent.count == 1)
    #expect(sent.first?["url"] as? String == "a" && sent.first?["ms"] as? Int == 3000)
}

@MainActor @Test func aFlushSendsAtOnceOnceAndBeforeWhatFollowsIt() async {
    // Close, another track, a failover, a server move: the value goes now, to the view still open,
    // ahead of anything sent after it (the unsubscribe), and only once.
    var log: [String] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { log.append("delay \($0["url"] as? String ?? "") \($0["ms"] as? Int ?? 0)"); return true }
    outbox.set(url: "a", seconds: 0.5)
    outbox.flush()
    log.append("unsubscribe")
    outbox.flush()
    await settle()
    #expect(log == ["delay a 500", "unsubscribe"])
}

@MainActor @Test func aTrackChangeSendsTheOldTracksValueFirst() async {
    var sent: [String] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append("\($0["url"] as? String ?? "") \($0["ms"] as? Int ?? 0)"); return true }
    outbox.set(url: "a", seconds: -1.2)
    outbox.flush()
    outbox.set(url: "b", seconds: 0.3)
    await settle()
    #expect(sent == ["a -1200", "b 300"])
}

@MainActor @Test func eachTrackKeepsItsValueForThePlayThenTheCoresDelayMs() {
    let outbox = DelayOutbox(clock: VirtualTime().clock) { _ in true }
    #expect(outbox.start(track("a", delayMs: 300)) == 0.3)
    outbox.set(url: "a", seconds: 1.5)
    outbox.set(url: "b", seconds: -0.4)
    // The core keeps one track's delay; the play keeps each track's.
    #expect(outbox.start(track("a", delayMs: 0)) == 1.5)
    #expect(outbox.start(track("b", delayMs: 0)) == -0.4)
    #expect(outbox.start(track("c", delayMs: 700)) == 0.7)
    #expect(outbox.start(nil) == 0)
}

@MainActor @Test func aServerMoveCarriesTheValueToTheTracksNewURL() async {
    var sent: [String] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append($0["url"] as? String ?? ""); return true }
    outbox.set(url: "http://old/1.vtt", seconds: 0.7)
    outbox.moved(from: "http://old/1.vtt", to: "http://new/1.vtt")
    outbox.flush()
    #expect(sent == ["http://new/1.vtt"])
    #expect(outbox.start(track("http://new/1.vtt")) == 0.7)
}

@MainActor @Test func theSettledValueIsSaidOnceAndNotForVoiceOversOwnAdjust() async {
    var said: [Double] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { _ in true }
    outbox.settled = { said.append($0) }
    outbox.set(url: "a", seconds: 0.1)
    outbox.set(url: "a", seconds: 0.2)
    await settle()
    // VoiceOver reads an adjusted value itself: saying it again would be twice.
    outbox.set(url: "a", seconds: 0.3, spoken: false)
    await settle()
    #expect(said == [0.2])
}

@MainActor @Test func aValueWithNoViewToTakeItWaitsForTheNext() async {
    // Between a server move's old view and its new one: the value is kept, not dropped.
    var open = false
    var sent: [Int] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { command in
        guard open else { return false }
        sent.append(command["ms"] as? Int ?? 0)
        return true
    }
    outbox.set(url: "a", seconds: 0.4)
    outbox.flush()
    #expect(sent.isEmpty)
    open = true
    outbox.flush()
    #expect(sent == [400])
}

@Test func aModifierAtTheReleaseStillEndsTheHold() {
    // Shift tapped while Right is held: the release is still the stepper's, or the hold runs on.
    #expect(PlayerLayout.stepperTakes(down: false, modifiers: .shift))
    #expect(PlayerLayout.stepperTakes(down: false, modifiers: .option))
    #expect(!PlayerLayout.stepperTakes(down: true, modifiers: .command))
    #expect(PlayerLayout.stepperTakes(down: true, modifiers: []))
}

@Test func aKeyWithAModifierIsNoStep() {
    #expect(PlayerLayout.stepperKey([]))
    #expect(!PlayerLayout.stepperKey(.command))
    #expect(!PlayerLayout.stepperKey(.option))
    #expect(!PlayerLayout.stepperKey([.shift]))
    #expect(!PlayerLayout.stepperKey(.control))
}

/// A function's body in a Swift source, by brace count from its signature.
/// Whether `text` holds `code`, whitespace aside: a reformatted line still matches, a changed value does not.
func wired(_ text: String, _ code: String) -> Bool {
    let squeeze = { (s: String) in s.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
    return squeeze(text).contains(squeeze(code))
}

func body(of signature: String, in text: String) throws -> String {
    let start = try #require(text.range(of: signature), "\(signature) not found")
    let open = try #require(text[start.upperBound...].firstIndex(of: "{"))
    var depth = 0
    var index = open
    while index < text.endIndex {
        if text[index] == "{" { depth += 1 }
        if text[index] == "}" { depth -= 1; if depth == 0 { break } }
        index = text.index(after: index)
    }
    return String(text[open...index])
}

func playerModel() throws -> String {
    let file = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player/PlayerModel.swift")
    return try String(contentsOf: file, encoding: .utf8)
}

@Test func everyWayOutOfATrackOrAViewSendsTheValueFirst() throws {
    // The model's wiring of the outbox (read from the source: the model needs a live player).
    let text = try playerModel()
    func before(_ first: String, _ then: String, in name: String) throws {
        let b = try body(of: name, in: text)
        let one = try #require(b.range(of: first), "\(name) has no \(first)")
        let two = try #require(b.range(of: then), "\(name) has no \(then)")
        #expect(one.lowerBound < two.lowerBound, "\(name): \(first) after \(then)")
    }
    try before("flushDelay()", "outbox.start(track)", in: "func selectSubtitle(")
    try before("flushDelay()", "failOverCommand(", in: "private func fail(")
    try before("flushDelay()", "report()", in: "func close()")
    try before("flushDelay()", "sub = nil", in: "private func stop()")
    try before("flushDelay()", "reopen()", in: "func serverMoved()")
    #expect(try body(of: "func chooseSubtitle(", in: text).contains("selectSubtitle(track)"))
    #expect(try body(of: "func setSubtitleDelay(", in: text).contains("outbox.set(url: url, seconds: seconds, spoken: spoken)"))
    // A press keeps no ratio: the outbox reads the drawn one when it sends, and the list lets a reset track go.
    #expect(text.contains("outbox.ratio = { [weak self] url in self?.drawnRatio(url) ?? 1 }"))
    #expect(try body(of: "private func apply(", in: text).contains("let freed = outbox.follow(snapshot.subtitles)"))
    // Synchronous, so it beats the unsubscribe; a Task could lose to it.
    let send = try body(of: "outbox = DelayOutbox ", in: text)
    #expect(send.contains("core.commandNow(sub, command)") && !send.contains("Task {") && !send.contains("await"), "\(send)")
    // The key handlers ask with the press's phase, so a release always ends a hold.
    let controls = try String(contentsOf: URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player/PlayerControls.swift"), encoding: .utf8)
    #expect(controls.components(separatedBy: "PlayerLayout.stepperTakes(down: press.phase == .down, modifiers: press.modifiers)").count == 3)
    #expect(!controls.contains("guard PlayerLayout.stepperKey(press.modifiers)"))
    // After a server move the track's URL changes: the outbox follows it.
    #expect(try body(of: "private func apply(", in: text).contains("outbox.moved(from: shown.url, to: now.url)"))
}

@Test func aSubtitlePickOrATimingStepNeverSetsThePictureAgain() throws {
    // The picture stays up while tracks change (the web's and Android's rule): a pick, the file's own
    // tracks and the timing change cues or a media selection, never the player's item.
    let text = try playerModel()
    for name in ["func chooseSubtitle(", "func selectSubtitle(", "func selectText(", "func setSubtitleDelay(", "private func flushDelay(",
                 "private func legibleDelivered(", "private func linesChanged("] {
        let b = try body(of: name, in: text)
        #expect(!b.contains("replaceCurrentItem") && !b.contains("AVPlayerItem(") && !b.contains("seek("), "\(name)")
    }
}

@Test func theFullPickersTimingIsASignedValue() throws {
    // The full picker's stepper keeps the signed value (the owner, 2026-10-22). The bar's quick shift says Earlier
    // and Later (the owner's pick, 2026-11-09) and lives in PlayerStrip.swift, outside this check. The tvOS items
    // and the stepper's labels, as drawn and as VoiceOver reads them; comments may say which way a sign moves the words.
    let player = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player")
    let code = try ["PlayerControls.swift", "SubtitlePicker.swift", "SubtitleMenuPanel.swift"].map { try String(contentsOf: player.appending(path: $0), encoding: .utf8) }
        .joined(separator: "\n").split(separator: "\n")
        .filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") }.joined(separator: "\n")
    #expect(code.range(of: #"earlier|later"#, options: [.regularExpression, .caseInsensitive]) == nil)
    // The stepper's labels, and tvOS's three buttons in the picker's options.
    for label in [#"Label("\u{2212}0.1 s", glyph: "minus")"#, #"Label("+0.1 s", glyph: "plus")"#,
                  #"label: "Minus 0.1 seconds""#, #"label: "Plus 0.1 seconds""#] {
        #expect(code.contains(label), "\(label)")
    }
}

@Test func theFileSubtitleRulesAreAppliedWhereTheyBelong() throws {
    // Each rule lives in a pure function with its own test; these pin the calls that apply them, in the model's functions
    // (read from the source: the model needs a live player).
    let text = try playerModel()
    func calls(_ name: String, _ needles: [String]) throws {
        let b = try body(of: name, in: text)
        for needle in needles { #expect(b.contains(needle), "\(name) has no \(needle)") }
    }
    try calls("func switchVersion(", ["outbox.forget(prefix: PlayerLayout.fileTrackPrefix)"])
    try calls("func selectText(", ["resetLegible()", "subtitleDelay = PlayerLayout.startFileDelay(textTrack: index, kept: outbox.kept)"])
    try calls("func selectSubtitle(", ["resetLegible()"])
    try calls("func seek(to", ["legibleLog.seek()"])
    try calls("private func loadTracks(", ["subtitleDelay = PlayerLayout.startFileDelay(textTrack: textTrack, kept: outbox.kept)"])
    try calls("private func legibleDelivered(", ["guard legibleOpen else { return }"])
    try calls("private func resetLegible(", ["legibleLog.reset()", "legibleOpen = false", "self?.legibleOpen = true"])
    // The item's muting output: made in load() and nowhere else (an output added later gets no delivery, bench AFS3).
    let load = try body(of: "private func load(", in: text)
    #expect(load.contains("AVPlayerItemLegibleOutput()") && load.contains("legible.suppressesPlayerRendering = true"))
    #expect(load.contains("item.add(legible)"))
    #expect(text.components(separatedBy: "AVPlayerItemLegibleOutput()").count == 2, "one output, made once")
}

@Test func theTimingStepperSitsInTheLanguagesOptions() throws {
    // The picker's second level ends with the timing row while a track that takes one is on (plans/player-polish.md 2.4).
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player/SubtitlePicker.swift")
    let picker = try String(contentsOf: url, encoding: .utf8)
    let options = try body(of: "private func options(", in: picker)
    #expect(options.contains("} else if let key = model.timingKey, chosen == l.language {\n                        timing({ model.subtitleDelay }, track: key, second: false)"))
    // Each line's row reads its own value at each step, so a hold moves on from the last step.
    #expect(options.contains("timing({ model.secondDelay }, track: url, second: true) { model.setSecondDelay($0, spoken: $1) }"))
    #expect(try body(of: "@ViewBuilder private func timing(", in: picker).contains("SubtitleTimingStepper(value: value(), track: track, takesFocus: false, focusValue: valueFocus, resetHint: line.resetHint)"))
}

// MARK: automatic timing (plans/2026-12-08-subtitle-auto-timing.md section 6)

/// The core's two timed tracks (apps/shared/fixtures/playback-subtitle-timing.json, kept true by the core's own test):
/// one 1.95 s early (drawn 1.95 s later, at ratio 1), one made for 25 fps.
private func timedTracks() throws -> [SubtitleTrack] {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../shared/fixtures/playback-subtitle-timing.json")
    return try JSONDecoder().decode([SubtitleTrack].self, from: Data(contentsOf: url))
}

private func timed(_ url: String, ratio: Double, offsetMs: Int) -> SubtitleTrack {
    var t = track(url, delayMs: offsetMs)
    t.ratio = ratio
    t.timing = SubtitleTiming(ratio: ratio, offsetMs: offsetMs)
    return t
}

@Test func theSharedTimingFixtureDecodes() throws {
    let tracks = try timedTracks()
    #expect(tracks.count == 2)
    #expect(tracks[0].timing == SubtitleTiming(ratio: 1, offsetMs: 1950) && tracks[0].delayMs == 1950 && tracks[0].ratio == 1)
    #expect(abs((tracks[1].ratio ?? 0) - 25 / (24000.0 / 1001)) < 1e-9 && tracks[1].timing?.offsetMs == 500)
    // An older core sends neither: ratio 1, no automatic timing.
    let old = try JSONDecoder().decode(SubtitleTrack.self, from: Data(#"{"url": "u", "lang": "eng", "label": null, "source": "Walk", "forced": false, "hearingImpaired": false, "delayMs": 300}"#.utf8))
    #expect(old.timing == nil && PlayerLayout.ratio(old) == 1 && LineTiming(track: old, delay: 0.3).restDelay == 0)
}

@Test func aCueIsDrawnAtItsTimeTimesTheRatioPlusTheDelay() {
    let ratio = 25 / (24000.0 / 1001)
    let cues = [WebVTT.Cue(start: 10, end: 12, text: "Hello")]
    // Shown from 10 * ratio + 0.5 to 12 * ratio + 0.5, on both the read and the edge timers.
    #expect(PlayerLayout.cueEdges(cues, delay: 0.5, ratio: ratio) == [10 * ratio + 0.5, 12 * ratio + 0.5])
    #expect(WebVTT.text(at: PlayerLayout.cueTime(position: 10 * ratio + 0.6, delay: 0.5, ratio: ratio), in: cues) == "Hello")
    #expect(WebVTT.text(at: PlayerLayout.cueTime(position: 10.6, delay: 0.5, ratio: ratio), in: cues) == nil)
    // A number that is no ratio reads as 1.
    var bad = track("a")
    bad.ratio = 0
    #expect(PlayerLayout.ratio(bad) == 1 && PlayerLayout.ratio(nil) == 1)
}

@MainActor @Test func resetSendsTheRestPairAtOnceAndTheLineFollowsTheCoreAgain() async throws {
    var sent: [DelayOutbox.Command] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append($0); return true }
    let pal = try timedTracks()[1]
    outbox.ratio = { _ in PlayerLayout.ratio(pal) }
    // Pressed away from the automatic timing, not sent yet; Reset sends the automatic pair now, never the press.
    outbox.set(url: pal.url, seconds: 1.2)
    let line = LineTiming(track: pal, delay: 1.2)
    #expect(!line.atRest)
    outbox.reset(url: pal.url, to: line, tracks: [pal])
    await settle()
    #expect(sent.count == 1)
    #expect(sent.first?["ms"] as? Int == 500 && sent.first?["ratio"] as? Double == pal.timing?.ratio)
    // The core never had the press, so the list already shows the rest: the line follows the core at once.
    #expect(outbox.start(pal) == 0.5 && outbox.resets.isEmpty)
    // With no automatic timing the rest is (1, 0).
    let plain = LineTiming(track: track("b", delayMs: 800), delay: 0.8)
    #expect(plain.restRatio == 1 && plain.restDelay == 0 && !plain.atRest)
    // "Use original timing": ms 0 at ratio 1, kept for the play.
    outbox.useOriginal(url: pal.url)
    #expect(sent.last?["ms"] as? Int == 0 && sent.last?["ratio"] as? Double == 1)
    #expect(outbox.start(pal) == 0)
}

@MainActor @Test func aLateTimingIsTakenOnAnUntouchedLineAndNotOnAPressedOne() {
    let outbox = DelayOutbox(clock: VirtualTime().clock) { _ in true }
    // Before the core's report the line is on time; the report brings its delay to a line never pressed.
    #expect(outbox.start(track("a")) == 0)
    #expect(outbox.start(timed("a", ratio: 1, offsetMs: 1950)) == 1.95)
    // A line pressed in this play keeps the viewer's value.
    outbox.set(url: "b", seconds: 0.3)
    #expect(outbox.start(timed("b", ratio: 1, offsetMs: 1950)) == 0.3)
}

/// r7: a Reset before the automatic timing came must not pin the line. It draws the sent pair until the list shows
/// the track at its rest pair, then follows the core as a line not pressed in this play.
@MainActor @Test func aResetBeforeTheTimingLetsGoOnceTheListShowsTheRest() {
    var sent: [DelayOutbox.Command] = []
    let pressed = track("x", delayMs: 300)
    func resetAfterAPress() -> DelayOutbox {
        let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append($0); return true }
        outbox.set(url: "x", seconds: 0.3)
        outbox.flush()
        // The list shows the press; Reset sends (0, 1) and the line draws it while the list still says 0.3.
        outbox.reset(url: "x", to: LineTiming(track: pressed, delay: 0.3), tracks: [pressed])
        #expect(sent.last?["ms"] as? Int == 0 && sent.last?["ratio"] as? Double == 1)
        #expect(outbox.start(pressed) == 0 && outbox.resets == ["x"])
        return outbox
    }
    // The list comes back at the timing the core found meanwhile: drawn there, with the quiet line and no Reset.
    let first = resetAfterAPress()
    let timedNow = timed("x", ratio: 1, offsetMs: -1950)
    #expect(first.follow([timedNow]) == ["x"])
    let drawn = LineTiming(track: timedNow, delay: first.start(timedNow))
    #expect(drawn.delay == -1.95 && drawn.note == "Timing adjusted to this video" && drawn.resetHint == nil)
    // The list comes back at (0, 1) and the timing comes later: taken, as on a line never pressed.
    let second = resetAfterAPress()
    #expect(second.follow([track("x", delayMs: 0)]) == ["x"])
    #expect(second.start(timed("x", ratio: 1, offsetMs: -1950)) == -1.95)
    // A press after Reset ends the wait: the viewer's value stays.
    let third = resetAfterAPress()
    third.set(url: "x", seconds: 0.1)
    #expect(third.follow([track("x", delayMs: 0)]).isEmpty && third.start(timedNow) == 0.1)
    // Use original timing keeps its value whatever the list says.
    let fourth = resetAfterAPress()
    fourth.useOriginal(url: "x")
    #expect(fourth.follow([track("x", delayMs: 0)]).isEmpty && fourth.start(timedNow) == 0)
    // A server move takes the wait along to the new address.
    let fifth = resetAfterAPress()
    fifth.moved(from: "x", to: "y")
    #expect(fifth.follow([track("y", delayMs: 0)]) == ["y"])
}

/// r7: a press keeps no ratio; the one the line is drawn with when the press is sent goes with it.
@MainActor @Test func aPressGoesWithTheRatioDrawnWhenItIsSent() async {
    var sent: [DelayOutbox.Command] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append($0); return true }
    let pal = 25 / (24000.0 / 1001)
    var drawn = pal
    outbox.ratio = { url in url == "a" ? drawn : 1 }
    // A press on a converted line.
    outbox.set(url: "a", seconds: 0.6)
    await settle()
    #expect(sent.last?["ms"] as? Int == 600 && sent.last?["ratio"] as? Double == pal)
    // A press at ratio 1 and a timing that lands inside its settle: sent at the new ratio.
    drawn = 1
    outbox.set(url: "a", seconds: 0.7)
    drawn = pal
    await settle()
    #expect(sent.count == 2 && sent.last?["ms"] as? Int == 700 && sent.last?["ratio"] as? Double == pal)
}

/// r7: each line's Reset and Use original timing send that line's own pair.
@MainActor @Test func theSecondLinesResetAndOriginalSendItsOwnPairs() throws {
    var sent: [DelayOutbox.Command] = []
    let outbox = DelayOutbox(clock: VirtualTime().clock) { sent.append($0); return true }
    let first = timed("a", ratio: 1, offsetMs: -1950)
    let second = try timedTracks()[1]
    outbox.set(url: first.url, seconds: -1.0)
    outbox.reset(url: second.url, to: LineTiming(track: second, delay: 0.8), tracks: [first, second])
    // The first line's press went first, then the second line's automatic pair.
    #expect(sent.count == 2 && sent[0]["url"] as? String == "a" && sent[0]["ms"] as? Int == -1000)
    #expect(sent[1]["url"] as? String == second.url && sent[1]["ms"] as? Int == 500 && sent[1]["ratio"] as? Double == second.timing?.ratio)
    outbox.useOriginal(url: second.url)
    #expect(sent.last?["url"] as? String == second.url && sent.last?["ms"] as? Int == 0 && sent.last?["ratio"] as? Double == 1)
    #expect(outbox.start(first) == -1.0)
    // The model hands each line its own track and timing (read from the source: it needs a live player).
    let text = try playerModel()
    let reset = try body(of: "func resetTiming(", in: text)
    #expect(reset.contains("let line = second ? secondLine : subtitleLine"))
    #expect(reset.contains("if let url = (second ? secondSubtitle : subtitle)?.url {"))
    #expect(reset.contains("outbox.reset(url: url, to: line, tracks: playback?.subtitles ?? [])\n            redraw(second: second)"))
    let original = try body(of: "func useOriginalTiming(", in: text)
    #expect(original.contains("guard let url = (second ? secondSubtitle : subtitle)?.url else { return }"))
    #expect(original.contains("outbox.useOriginal(url: url)\n        redraw(second: second)"))
    #expect(try body(of: "private func redraw(", in: text)
        .contains("if second { secondDelay = outbox.start(secondSubtitle) } else { subtitleDelay = outbox.start(subtitle) }"))
}

@Test func aTimingReportDuringACueLoadKeepsTheTrack() throws {
    // The core reports a track's timing while its cues load: the new value differs, the track does not.
    let shown = track("http://127.0.0.1:1/sub/t/0/eng.vtt")
    let reported = timed(shown.url, ratio: 1, offsetMs: 1950)
    #expect(shown != reported)
    #expect(SubtitleMenu.current(shown, in: [track("other"), reported]) == reported)
    // A server move still finds the same track on its new address.
    let moved = SubtitleTrack(url: "http://127.0.0.1:2/sub/u/0/eng.vtt", lang: "eng", label: nil, source: "Walk", forced: false, hearingImpaired: false)
    #expect(SubtitleMenu.current(shown, in: [moved]) == moved)
    // The model matches the line on and a finished load by URL, and takes the reported delay for an untouched line
    // (read from the source: the model needs a live player).
    let text = try playerModel()
    #expect(try body(of: "func selectSubtitle(", in: text).contains("guard let parsed = await Self.cues(url), subtitle?.url == track.url else { return }"))
    #expect(try body(of: "func selectSecondSubtitle(", in: text).contains("guard let parsed = await Self.cues(url), secondSubtitle?.url == track.url else { return }"))
    let apply = try body(of: "private func apply(", in: text)
    #expect(apply.contains("if let shown = subtitle, let now = SubtitleMenu.current(shown, in: snapshot.subtitles), now != shown || freed.contains(now.url) {"))
    #expect(apply.contains("subtitle = now\n            subtitleDelay = outbox.start(now)"))
    #expect(apply.contains("secondSubtitle = now\n            secondDelay = outbox.start(now)"))
    #expect(!apply.contains("snapshot.subtitles.contains(shown)"))
}

@Test func theQuietLineNamesWhatTheAutomaticTimingDid() throws {
    let tracks = try timedTracks()
    #expect(LineTiming(track: tracks[0], delay: 1.95).note == "Timing adjusted to this video")
    #expect(LineTiming(track: tracks[1], delay: 0.5).note == "Converted from 25 fps")
    let film = 24000.0 / 1001
    let fps = [24 / film, film / 24, 25 / film, film / 25, 25.0 / 24, 24.0 / 25].map { PlayerLayout.madeForFps(ratio: $0) }
    #expect(fps == ["24", "23.976", "25", "23.976", "25", "24"])
    #expect(PlayerLayout.madeForFps(ratio: 1.1) == nil)
    // A 32-bit float's rounding still finds it.
    #expect(PlayerLayout.madeForFps(ratio: Double(Float(25 / film))) == "25")
    #expect(LineTiming(track: timed("a", ratio: film / 25, offsetMs: 0), delay: 0).note == "Converted from 23.976 fps")
}

@Test func theQuietLineShowsOnlyAtTheAutomaticTiming() throws {
    let pal = try timedTracks()[1]
    // At the automatic pair: the line, and no Reset.
    let at = LineTiming(track: pal, delay: 0.5)
    #expect(at.note != nil && at.atRest && at.resetHint == nil)
    // Pressed away: no line, Reset back to the automatic timing.
    let away = LineTiming(track: pal, delay: 0.6)
    #expect(away.note == nil && away.resetHint == "Resets to the automatic timing")
    // Original timing (ratio 1, 0 s): no line, Reset shows though the offset alone may match.
    var original = pal
    (original.ratio, original.delayMs) = (1, 0)
    #expect(LineTiming(track: original, delay: 0).note == nil && LineTiming(track: original, delay: 0).resetHint != nil)
    var zeroOffset = timed("z", ratio: pal.timing!.ratio, offsetMs: 0)
    zeroOffset.ratio = 1
    #expect(!LineTiming(track: zeroOffset, delay: 0).atRest)
    // Not checked, or it fits: no line; Reset back to 0 only away from it.
    #expect(LineTiming(track: track("p"), delay: 0).note == nil && LineTiming(track: track("p"), delay: 0).resetHint == nil)
    #expect(LineTiming(track: track("p"), delay: 0.5).resetHint == "Resets to 0.0 seconds")
    #expect(LineTiming(track: nil, delay: 0).note == nil)
    // The quick shift's name offers a reset only away from the rest.
    #expect(PlayerLayout.shiftValueName(0.5, atRest: true) == "+0.5 s, subtitles later")
    #expect(PlayerLayout.shiftValueName(0, atRest: false) == "0.0 s, subtitles in sync, press to reset")
}

@Test func everyResetPathGoesToTheRestPair() throws {
    // Read from the source: the views need a live model.
    let text = try playerModel()
    let reset = try body(of: "func resetTiming(", in: text)
    #expect(reset.contains("guard !line.atRest else { return }"))
    #expect(reset.contains("outbox.reset(url: url, to: line, tracks: playback?.subtitles ?? [])"))
    #expect(try body(of: "func useOriginalTiming(", in: text).contains("outbox.useOriginal(url: url)"))
    let player = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../Marquee/Player")
    let read = { (name: String) in try String(contentsOf: player.appending(path: name), encoding: .utf8) }
    let picker = try body(of: "@ViewBuilder private func timing(", in: try read("SubtitlePicker.swift"))
    #expect(picker.components(separatedBy: "model.resetTiming(second: second)").count == 3, "tvOS and the stepper")
    #expect(picker.contains("automaticNote(note) { leave(.original) { model.useOriginalTiming(second: second) } }"))
    // Reset and Use original timing leave under the focus: it lands on the value (tvOS: the step beside it).
    #expect(picker.contains("Button { leave(.reset) { model.resetTiming(second: second) } }"))
    let leave = try body(of: "private func leave(", in: try read("SubtitlePicker.swift"))
    #expect(leave.contains("let held = timingFocus == part\n        act()\n        guard held else { return }"))
    #expect(leave.contains("timingFocus = .minus") && leave.contains("valueFocus += 1"))
    let stepper = try read("PlayerControls.swift")
    #expect(stepper.contains("let held = focus == .reset\n                        reset()\n                        if held { focus = .value }"))
    #expect(stepper.contains(".onChange(of: focusValue) { focus = .value }"))
    #expect(!picker.contains("set(0, true)"))
    // The bar's quick shift, beside the Subtitles pill.
    #expect(try read("PlayerControls.swift").contains("model.resetTiming(quick: true)"))
    // The subtitle menu's timing rests at the automatic timing too, and Use original timing leaves it there (2.2.4).
    let menu = try body(of: "@ViewBuilder private func timing(", in: try read("SubtitleMenuPanel.swift"))
    #expect(menu.components(separatedBy: "model.resetTiming(second: false)").count == 3, "tvOS and the stepper")
    #expect(menu.contains("model.useOriginalTiming(second: false)"))
    #expect(!(try read("PlayerStrip.swift")).contains("move(-value, true)"))
}
