@testable import AetherEngine
import AVFoundation
import Foundation
import Testing

// The subtitle timing's audio (Marquee/Player/SpeechTap.swift): the resampler against the shared ffmpeg vector, the
// ring, and the protocol's gen, reset and unavailable rules.

private struct Vector: Decodable {
    let input: [Float]
    let output: [Int16]
}

private func vectors() throws -> [String: Vector] {
    let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
        .appending(path: "../../shared/fixtures/speech-resample.json")
    let all = try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any] ?? [:]
    var out: [String: Vector] = [:]
    for rate in ["48000", "44100"] {
        let data = try JSONSerialization.data(withJSONObject: all[rate] as Any)
        out[rate] = try JSONDecoder().decode(Vector.self, from: data)
    }
    return out
}

/// One resampler definition (plan 17): ffmpeg's output within a few LSB, fed in uneven pieces, with no delay.
@Test func theResamplerMatchesFfmpegsVector() throws {
    for (rate, vector) in try vectors() {
        var resampler = SpeechResampler(inRate: Int(rate)!)
        var out: [Int16] = []
        var at = 0
        for size in [1000, 333, 4096, 7].cycled(until: vector.input.count) {
            let end = min(at + size, vector.input.count)
            vector.input[at..<end].withUnsafeBufferPointer { resampler.push($0, into: &out) }
            at = end
        }
        // The last outputs wait for input past the end; everything up to there is out.
        #expect(out.count <= vector.output.count && out.count >= vector.output.count - 20, "\(rate): \(out.count)")
        let worst = (16..<out.count).map { abs(Int(out[$0]) - Int(vector.output[$0])) }.max() ?? 0
        #expect(worst <= 2, "\(rate): \(worst) LSB")
    }
}

private extension Array where Element == Int {
    /// The sizes over and over until they cover `total`.
    func cycled(until total: Int) -> [Int] {
        var out: [Int] = []
        var sum = 0
        while sum < total {
            for size in self where sum < total {
                out.append(size)
                sum += size
            }
        }
        return out
    }
}

/// Two non-interleaved channels, `frames` long, holding `left` and `right`.
private func stereo(frames: Int, left: Float, right: Float) -> UnsafeMutableAudioBufferListPointer {
    let list = AudioBufferList.allocate(maximumBuffers: 2)
    for (c, value) in [left, right].enumerated() {
        let data = UnsafeMutablePointer<Float>.allocate(capacity: frames)
        data.initialize(repeating: value, count: frames)
        list[c] = AudioBuffer(mNumberChannels: 1, mDataByteSize: UInt32(frames * 4), mData: data)
    }
    return list
}

private func free(_ list: UnsafeMutableAudioBufferListPointer) {
    for buffer in list { buffer.mData?.deallocate() }
    list.unsafeMutablePointer.deallocate()
}

/// The audio thread's copy: the channels' mean times the gain, split into stamped blocks; nothing while the core does
/// not listen; a full ring drops and counts.
@Test func theRingDownmixesStampsAndDropsWhenFull() {
    let ring = SpeechRing(capacity: 3)
    let list = stereo(frames: 5000, left: 0.5, right: 0)
    defer { free(list) }
    ring.write(list, frames: 5000, gain: 2, stamp: 10, rate: 48_000)
    var blocks: [(count: Int, first: Float, stamp: Double)] = []
    ring.drain { samples, stamp, _ in blocks.append((samples.count, samples[0], stamp)) }
    #expect(blocks.isEmpty, "off until the core listens")

    ring.enabled.store(true, ordering: .relaxed)
    let block = SpeechRing.blockFrames
    ring.write(list, frames: 2 * block + 100, gain: 2, stamp: 10, rate: 48_000)
    ring.drain { samples, stamp, rate in
        #expect(rate == 48_000)
        blocks.append((samples.count, samples[0], stamp))
    }
    #expect(blocks.map(\.count) == [block, block, 100])
    #expect(blocks.allSatisfy { $0.first == 0.5 })
    #expect(blocks.map(\.stamp) == [10, 10 + Double(block) / 48_000, 10 + Double(2 * block) / 48_000])

    // Three blocks fit; the fourth is dropped.
    ring.write(list, frames: 2 * block, gain: 1, stamp: 20, rate: 48_000)
    ring.write(list, frames: 2 * block, gain: 1, stamp: 30, rate: 48_000)
    #expect(ring.dropped.load(ordering: .relaxed) == 1)
    var stamps: [Double] = []
    ring.drain { _, stamp, _ in stamps.append(stamp) }
    #expect(stamps == [20, 20 + Double(block) / 48_000, 30])
}

/// `seconds` of a 300 Hz tone at 48 kHz.
private func tone(_ seconds: Double) -> [Float] {
    (0..<Int(seconds * 48_000)).map { Float(0.3 * sin(2 * .pi * 300 * Double($0) / 48_000)) }
}

private extension SpeechEpochs {
    mutating func feed(_ samples: [Float], at stamp: Double) -> [Op] {
        samples.withUnsafeBufferPointer { feed($0, stamp: stamp, rate: 48_000) }
    }
}

private func listening(_ track: String = "k#0", rate: Float = 1, playing: Bool = true) -> SpeechEpochs.State {
    SpeechEpochs.State(track: track, listening: true, playing: playing, waiting: false, rate: rate)
}

/// Chunks of 1 s only while the core listens to a playing track at rate 1; `atMs` counts samples from the epoch's
/// first stamp; the reset of each new gen goes out at once, before its first chunk.
@Test func chunksFollowTheResetOfTheirGen() {
    var e = SpeechEpochs()
    #expect(e.feed(tone(2), at: 0).isEmpty, "not listening")
    #expect(e.set(listening()) == [.reset(gen: 2, track: "k#0")])
    let ops = e.feed(tone(1.5), at: 10)
    guard case let .chunk(gen, track, atMs, pcm) = ops.first, ops.count == 1 else {
        Issue.record("one chunk: \(ops.count)")
        return
    }
    #expect((gen, track, atMs, pcm.count) == (2, "k#0", 10_000, 16_000))
    let next = e.feed(tone(1), at: 11.5)
    guard case let .chunk(_, _, nextAt, _) = next.first else {
        Issue.record("a second chunk")
        return
    }
    #expect(nextAt == 11_000, "continuous by sample count")
}

/// A seek, a stamp that jumps, a rate change, a pause and a new track each start a new gen: the partial chunk goes out
/// under its own gen first, then the reset; nothing goes out at another rate or while paused.
@Test func everyChangeStartsAGen() {
    var e = SpeechEpochs()
    _ = e.set(listening())
    _ = e.feed(tone(0.5), at: 10)
    let seek = e.bump()
    #expect(seek.count == 2)
    if case let .chunk(gen, _, atMs, pcm) = seek.first {
        #expect(gen == 2 && atMs == 10_000 && !pcm.isEmpty && pcm.count < 16_000)
    } else {
        Issue.record("the partial chunk first")
    }
    #expect(seek.last == .reset(gen: 3, track: "k#0"))
    #expect(e.feed(tone(0.3), at: 100).isEmpty)

    // The tap's stamps jump half a second: a new gen.
    let jump = e.feed(tone(0.3), at: 100.8)
    #expect(jump.count == 2)
    #expect(jump.last == .reset(gen: 4, track: "k#0"))

    #expect(e.set(listening(rate: 2)).last == .reset(gen: 5, track: "k#0"))
    #expect(e.feed(tone(2), at: 200).isEmpty, "rate 2")
    #expect(e.set(listening(rate: 2)).isEmpty, "nothing changed")
    _ = e.set(listening())
    #expect(e.set(listening(playing: false)).last == .reset(gen: 7, track: "k#0"))
    #expect(e.feed(tone(2), at: 300).isEmpty, "paused")

    _ = e.set(listening())
    _ = e.feed(tone(0.5), at: 400)
    let track = e.set(listening("k#1"))
    #expect(track.count == 2)
    if case let .chunk(_, old, _, _) = track.first { #expect(old == "k#0") } else { Issue.record("the old track's chunk") }
    #expect(track.last == .reset(gen: 9, track: "k#1"))

    // Not listening: gens still move, but nothing is said.
    var quiet = SpeechEpochs()
    _ = quiet.set(SpeechEpochs.State(track: "k#0", listening: false, playing: true))
    #expect(quiet.bump().isEmpty && quiet.gen == 3)
}

/// `unavailable` once per track, and only while the core listens.
@Test func unavailableIsSaidOncePerTrack() {
    var e = SpeechEpochs()
    _ = e.set(SpeechEpochs.State(track: "k#0", listening: false))
    #expect(e.unavailable(.noTap).isEmpty)
    _ = e.set(SpeechEpochs.State(track: "k#0", listening: true))
    #expect(e.unavailable(.noTap) == [.unavailable(gen: 3, track: "k#0", why: .noTap)])
    #expect(e.unavailable(.noTap).isEmpty)
    _ = e.set(SpeechEpochs.State(track: "k#1", listening: true))
    #expect(e.unavailable(.passthrough).count == 1)
}

/// Code review r3 (apps 1, 2, 4, 5, 6, 8): while the core's audio is in shadow the app installs no tap, so the
/// viewer's sound is left as it is, and says `no tap` once the core listens; the tap code runs again when it is live.
@Test func theTapStaysOffWhileAudioIsShadow() {
    #expect(SpeechTap.live == false, "flip it together with the core's AUDIO_LIVE")
    #expect(SpeechTap.action(listening: true, live: SpeechTap.live) == .noTap)
    #expect(SpeechTap.action(listening: false, live: SpeechTap.live) == .leave)
    #expect(SpeechTap.action(listening: true, live: true) == .tap)
    #expect(SpeechTap.action(listening: false, live: true) == .tap)
}

/// The commands as the core's `speech_op` reads them (crates/mq-bridge `speech_ops_parse`).
@Test func speechCommandsCarryTheProtocolFields() {
    let chunk = SpeechEpochs.Op.chunk(gen: 3, track: "a1", atMs: 61_000, pcm: [1, -1]).fields
    #expect(chunk["type"] as? String == "speech")
    #expect(chunk["gen"] as? Int == 3 && chunk["atMs"] as? Int == 61_000)
    #expect(chunk["channel"] as? String == "downmix" && chunk["pcm"] as? String == "AQD//w==")
    let reset = SpeechEpochs.Op.reset(gen: 4, track: "a1").fields
    #expect(reset["reset"] as? Bool == true && reset["track"] as? String == "a1")
    let none = SpeechEpochs.Op.unavailable(gen: 4, track: "a1", why: .noTap).fields
    #expect(none["unavailable"] as? String == "no tap")
}

/// Code review r2: the second engine's native path stamps chunks on its item's axis, and its subtitles follow the
/// display axis. A source whose presentation starts at 5 s shows from 0, so a chunk heard 12 s into the item goes out at
/// 7 s, where the subtitles drawn over it are; resets and stops carry no time.
@Test func aChunkGoesOutOnTheTimelineTheSubtitlesAreDrawnOn() {
    let fromFive = { (itemSeconds: Double) in itemSeconds - 5 }
    let chunk = SpeechEpochs.Op.chunk(gen: 1, track: "k#0", atMs: 12_000, pcm: [7])
    #expect(chunk.onTimeline(fromFive) == .chunk(gen: 1, track: "k#0", atMs: 7_000, pcm: [7]))
    #expect(chunk.onTimeline { $0 } == chunk)
    let reset = SpeechEpochs.Op.reset(gen: 2, track: "k#0")
    #expect(reset.onTimeline(fromFive) == reset)
}

/// App review r2: the subtitle timing taps an item only while the core listens, and never a passthrough or
/// multichannel output (the tap would turn it into the system's PCM mix). With leveling off and Auto speakers an item
/// that is not listened to gets no mix at all, as before the subtitle timing.
@Test func onlyAListenedItemOnAStereoOutputIsTapped() {
    let plain = (speakers: Speakers.auto, leveling: Leveling.off)
    let quiet = LevelingTap.state(plain, listening: false, multichannel: false)
    #expect(quiet.speech == nil)
    #expect(LevelingTap.mix(quiet) == nil)
    let receiver = LevelingTap.state(plain, listening: true, multichannel: true)
    #expect(receiver.speech == nil)
    #expect(LevelingTap.mix(receiver) == nil)
    let listened = LevelingTap.state(plain, listening: true, multichannel: false)
    #expect((listened.speech != nil) == LevelingTap.supported)
    #expect((LevelingTap.mix(listened) != nil) == LevelingTap.supported)
    let surround = LevelingTap.state((.surround, .off), listening: true, multichannel: false)
    #expect(LevelingTap.mix(surround) == nil)
}

/// App review r2: the drift check counts from the epoch's first stamp, so blocks that each run 10 ms late (under the
/// 20 ms allowance between two blocks) start a new gen once together they are more than 20 ms off.
@Test func driftIsCountedFromTheEpochsStart() {
    var e = SpeechEpochs()
    _ = e.set(listening())
    let block = tone(0.01)
    var resets = 0
    for k in 0..<4 {
        resets += e.feed(block, at: 5 + Double(k) * 0.02).filter { if case .reset = $0 { true } else { false } }.count
    }
    #expect(resets == 1, "\(resets) resets")
}

/// App review r2: a chunk from the second engine's native item is stamped on the item's own clock, which the published
/// playhead shifts by the playlist shift and the source's presentation origin. The tap's mapping is the clock's own.
@MainActor @Test func aNativeItemSecondLandsWhereThePlayheadDoes() throws {
    let engine = try AetherEngine()
    engine.playlistShiftSeconds = 30
    engine.sourcePresentationOrigin = 5
    engine.applyNativeHostClockTick(10)
    #expect(engine.clock.currentTime == 35)
    #expect(engine.playheadSeconds(forItemSeconds: 10) == engine.clock.currentTime)
}

/// App review r2: the ring is sized in frames, not callbacks. AVPlayer's taps often get 512 frames at a time, and the
/// feed drains every 250 ms on a utility queue: 2 s of such callbacks at 48 kHz fit with nothing dropped.
@Test func theRingHoldsTwoSecondsOfSmallCallbacks() {
    let ring = SpeechRing()
    ring.enabled.store(true, ordering: .relaxed)
    let list = stereo(frames: 512, left: 0.5, right: 0.5)
    defer { free(list) }
    for k in 0..<(2 * 48_000 / 512) {
        ring.write(list, frames: 512, gain: 1, stamp: Double(k * 512) / 48_000, rate: 48_000)
    }
    #expect(ring.dropped.load(ordering: .relaxed) == 0)
}
