import AVFoundation
import Foundation
import Synchronization

/// Subtitle timing from the audio already decoded for playback (plans/2026-12-11-subtitle-timing-v2.md decisions 11
/// and 15): the PCM the player hands its tap goes to the core as `speech` ops, 1 s of 16 kHz mono s16le each, while
/// the core's snapshot says `listen`. Nothing is decoded or fetched on the side.
///
/// The audio thread only downmixes into `SpeechRing` (preallocated, no locks, drops when full); `SpeechFeed` drains it
/// on its own queue, resamples (`SpeechResampler`) and numbers the epochs (`SpeechEpochs`).
enum SpeechTap {
    /// The rate the core's detector runs at.
    static let rate = 16_000
    /// Samples per chunk: 1 s.
    static let chunk = rate
    /// Where a buffer may start away from where the previous one ended, in seconds, and still continue the epoch.
    static let jump = 0.02

    /// Whether the played audio is tapped at all: the core's audio source is in shadow (`AUDIO_LIVE` is off, it
    /// applies nothing), and a tap changes what the viewer hears (a multichannel mix folded to stereo, the leveler
    /// rebuilt on each listen change, a route change mid-play) for no timing in return. Switch it on with the core's.
    static let live = false

    /// What the app does with the played audio at a moment (decision 15).
    enum Action: Equatable {
        /// Nothing: the core does not listen and no tap is installed.
        case leave
        /// The core listens and no tap is installed: it is told `no tap`.
        case noTap
        /// The tap code runs: it adds or removes the copy by the core's listening.
        case tap
    }

    static func action(listening: Bool, live: Bool = SpeechTap.live) -> Action {
        guard live else { return listening ? .noTap : .leave }
        return .tap
    }
}

// MARK: - The ring

/// Single producer (the audio thread, or the engine's tap stream), single consumer (`SpeechFeed`'s queue). Blocks of up
/// to `blockFrames` mono samples, each stamped with the media time of its first sample and its rate. Writing allocates
/// nothing and takes no lock; a full ring drops the block, and the stamps show the gap.
final class SpeechRing: @unchecked Sendable {
    static let blockFrames = 1024
    let capacity: Int
    /// The core asked for audio (`listen`): off, the audio thread copies nothing.
    let enabled = Atomic<Bool>(false)
    /// Blocks dropped because the ring was full.
    let dropped = Atomic<Int>(0)
    private let samples: UnsafeMutablePointer<Float>
    private let stamps: UnsafeMutablePointer<Double>
    private let rates: UnsafeMutablePointer<Double>
    private let counts: UnsafeMutablePointer<Int>
    private let written = Atomic<Int>(0)
    private let read = Atomic<Int>(0)

    /// Every callback takes at least one block, so the ring is sized for small ones: 256 blocks (1 MiB) hold 2.7 s of
    /// 512-frame callbacks at 48 kHz and 5.5 s of larger ones; the consumer drains four times a second.
    init(capacity: Int = 256) {
        self.capacity = capacity
        samples = .allocate(capacity: capacity * Self.blockFrames)
        samples.initialize(repeating: 0, count: capacity * Self.blockFrames)
        stamps = .allocate(capacity: capacity)
        stamps.initialize(repeating: 0, count: capacity)
        rates = .allocate(capacity: capacity)
        rates.initialize(repeating: 0, count: capacity)
        counts = .allocate(capacity: capacity)
        counts.initialize(repeating: 0, count: capacity)
    }

    deinit {
        samples.deallocate()
        stamps.deallocate()
        rates.deallocate()
        counts.deallocate()
    }

    /// The audio thread: the mean of every channel of Float32 `list` (interleaved or not), times `gain`.
    func write(_ list: UnsafeMutableAudioBufferListPointer, frames: Int, gain: Float, stamp: Double, rate: Double) {
        guard enabled.load(ordering: .relaxed), frames > 0, rate > 0 else { return }
        var channels = 0
        for buffer in list { channels += Int(buffer.mNumberChannels) }
        guard channels > 0 else { return }
        let scale = gain / Float(channels)
        var done = 0
        while done < frames {
            let n = min(Self.blockFrames, frames - done)
            guard let slot = claim() else { return }
            let out = samples + slot * Self.blockFrames
            for i in 0..<n { out[i] = 0 }
            for buffer in list {
                let width = Int(buffer.mNumberChannels)
                guard width > 0, let data = buffer.mData?.assumingMemoryBound(to: Float.self) else { continue }
                for i in 0..<n {
                    let frame = data + (done + i) * width
                    for c in 0..<width { out[i] += frame[c] }
                }
            }
            for i in 0..<n { out[i] *= scale }
            publish(slot, count: n, stamp: stamp + Double(done) / rate, rate: rate)
            done += n
        }
    }

    /// Mono samples as they are (the engine's tap stream).
    func write(mono: UnsafeBufferPointer<Float>, stamp: Double, rate: Double) {
        guard enabled.load(ordering: .relaxed), rate > 0 else { return }
        var done = 0
        while done < mono.count {
            let n = min(Self.blockFrames, mono.count - done)
            guard let slot = claim() else { return }
            (samples + slot * Self.blockFrames).update(from: mono.baseAddress! + done, count: n)
            publish(slot, count: n, stamp: stamp + Double(done) / rate, rate: rate)
            done += n
        }
    }

    /// The consumer: every block written since the last drain, oldest first.
    func drain(_ body: (UnsafeBufferPointer<Float>, _ stamp: Double, _ rate: Double) -> Void) {
        var r = read.load(ordering: .relaxed)
        let w = written.load(ordering: .acquiring)
        while r < w {
            let slot = r % capacity
            body(UnsafeBufferPointer(start: samples + slot * Self.blockFrames, count: counts[slot]), stamps[slot], rates[slot])
            r += 1
            read.store(r, ordering: .releasing)
        }
    }

    private func claim() -> Int? {
        let w = written.load(ordering: .relaxed)
        guard w - read.load(ordering: .acquiring) < capacity else {
            dropped.add(1, ordering: .relaxed)
            return nil
        }
        return w % capacity
    }

    private func publish(_ slot: Int, count: Int, stamp: Double, rate: Double) {
        counts[slot] = count
        stamps[slot] = stamp
        rates[slot] = rate
        written.add(1, ordering: .releasing)
    }
}

// MARK: - The resampler

/// Any rate to 16 kHz, the one resampler definition of the plan (17): ffmpeg's swresample defaults, a Kaiser windowed
/// sinc (beta 9, cutoff 0.97 of the new Nyquist, filter size 32), with no delay: output sample `k` is the
/// media time `k / 16000` after the first input sample. Inputs before the first count as zero. Checked against
/// `apps/shared/fixtures/speech-resample.json`, made with ffmpeg.
struct SpeechResampler {
    let inRate: Int
    /// Output `k` sits at input position `k * down / up`.
    private let up: Int
    private let down: Int
    /// Input samples each side of an output's position, and each phase's taps (`2 * half + 2` of them).
    private let half: Int
    private let taps: [Float]
    /// Input not yet used up, from absolute input index `base`.
    private var input: [Float] = []
    private var base = 0
    private var next = 0

    init(inRate: Int) {
        self.inRate = inRate
        let g = Self.gcd(inRate, SpeechTap.rate)
        (up, down) = (SpeechTap.rate / g, inRate / g)
        // As libswresample's build_filter: the cutoff as a share of the input's Nyquist, 32 filter sizes of taps (even),
        // a Kaiser window over all of them, and each phase summing to 1.
        let factor = min(1, 0.97 * Double(SpeechTap.rate) / Double(inRate))
        let size = Int((32 / factor).rounded(.up))
        let width = size + size % 2
        let (half, phases) = (width / 2 - 1, SpeechTap.rate / g)
        self.half = half
        var taps = [Float](repeating: 0, count: phases * width)
        for p in 0..<phases {
            let row = (0..<width).map { i in
                let d = Double(half - i) + Double(p) / Double(phases)
                let x = factor * d
                let sinc = x == 0 ? 1 : sin(.pi * x) / (.pi * x)
                return sinc * Self.kaiser(2 * d / Double(width))
            }
            let norm = row.reduce(0, +)
            for i in 0..<width { taps[p * width + i] = Float(row[i] / norm) }
        }
        self.taps = taps
    }

    /// Feeds `samples`; appends each output sample now known.
    mutating func push(_ samples: UnsafeBufferPointer<Float>, into out: inout [Int16]) {
        input.append(contentsOf: samples)
        let width = 2 * half + 2
        let end = base + input.count
        while true {
            let position = next * down
            let centre = position / up
            guard centre + half + 1 < end else { break }
            let phase = position % up
            var sum: Float = 0
            let first = centre - half
            for i in 0..<width {
                let j = first + i - base
                if j >= 0 { sum += input[j] * taps[phase * width + i] }
            }
            out.append(Int16(max(-32768, min(32767, (sum * 32768).rounded()))))
            next += 1
        }
        // Keep what the next output still reads.
        let used = min((next * down) / up - half - base, input.count)
        if used > 0 {
            input.removeFirst(used)
            base += used
        }
    }

    static func kaiser(_ x: Double, beta: Double = 9) -> Double {
        guard abs(x) <= 1 else { return 0 }
        return bessel0(beta * (1 - x * x).squareRoot()) / bessel0(beta)
    }

    /// The modified Bessel function of order 0, by its series.
    static func bessel0(_ x: Double) -> Double {
        var (sum, term, k) = (1.0, 1.0, 1.0)
        while term > 1e-12 * sum {
            term *= (x / (2 * k)) * (x / (2 * k))
            sum += term
            k += 1
        }
        return sum
    }

    static func gcd(_ a: Int, _ b: Int) -> Int { b == 0 ? a : gcd(b, a % b) }
}

// MARK: - The epochs

/// The protocol's `gen`, `reset` and `unavailable` rules (decision 11), with no audio or threads in it: a new `gen` on
/// every change of track, listening, playing, waiting or rate, on a seek or a reload, and when the media time stops
/// following the samples (a gap, a drop, a seek inside the tap's stream). Its `reset` goes out at once; inside one
/// `gen`, `atMs` counts samples, so it is continuous by construction. Chunks go out only while playing at rate 1.
struct SpeechEpochs {
    enum Why: String { case passthrough, noTap = "no tap" }

    enum Op: Equatable, Sendable {
        case reset(gen: Int, track: String)
        case chunk(gen: Int, track: String, atMs: Int, pcm: [Int16])
        case unavailable(gen: Int, track: String, why: Why)

        /// The command the core reads.
        var fields: [String: any Sendable] {
            switch self {
            case let .reset(gen, track):
                ["type": "speech", "gen": gen, "track": track, "reset": true]
            case let .chunk(gen, track, atMs, pcm):
                ["type": "speech", "gen": gen, "track": track, "atMs": atMs, "channel": "downmix", "pcm": Self.base64(pcm)]
            case let .unavailable(gen, track, why):
                ["type": "speech", "gen": gen, "track": track, "unavailable": why.rawValue]
            }
        }

        /// A chunk's `atMs` on the timeline `shown` maps a media second to; any other op as it is.
        func onTimeline(_ shown: (Double) -> Double) -> Op {
            guard case let .chunk(gen, track, atMs, pcm) = self else { return self }
            return .chunk(gen: gen, track: track, atMs: Int((shown(Double(atMs) / 1000) * 1000).rounded()), pcm: pcm)
        }

        /// s16le in base64.
        static func base64(_ pcm: [Int16]) -> String {
            pcm.map(\.littleEndian).withUnsafeBytes { Data($0).base64EncodedString() }
        }
    }

    /// What decides whether chunks go out.
    struct State: Equatable {
        var track: String?
        var listening = false
        var playing = false
        var waiting = false
        var rate: Float = 1

        var sends: Bool { track != nil && listening && playing && !waiting && rate == 1 }
    }

    private(set) var gen = 1
    private(set) var state = State()
    private var open = false
    private var startMs = 0
    private var sent = 0
    private var pending: [Int16] = []
    /// The epoch's first stamp and the input frames fed since: the drift check counts from there, so small errors
    /// between blocks cannot add up.
    private var anchor: (stamp: Double, frames: Int)?
    private var resampler: SpeechResampler?
    private var unavailableFor: Set<String> = []

    /// A change of track, listening or play state: a new `gen` when anything changed.
    mutating func set(_ new: State) -> [Op] {
        guard new != state else { return [] }
        let ops = closeEpoch()
        state = new
        return ops + bumped()
    }

    /// A seek or a reload.
    mutating func bump() -> [Op] {
        closeEpoch() + bumped()
    }

    /// The app cannot tap: said once per track while the core listens.
    mutating func unavailable(_ why: Why) -> [Op] {
        guard let track = state.track, state.listening, unavailableFor.insert(track).inserted else { return [] }
        return [.unavailable(gen: gen, track: track, why: why)]
    }

    /// Mono samples at `rate` whose first sits at `stamp` seconds of media time.
    mutating func feed(_ samples: UnsafeBufferPointer<Float>, stamp: Double, rate: Double) -> [Op] {
        guard state.sends, let track = state.track, samples.count > 0, rate > 0 else { return [] }
        var ops: [Op] = []
        if open, let anchor, abs(stamp - anchor.stamp - Double(anchor.frames) / rate) > SpeechTap.jump
            || Int(rate) != resampler?.inRate {
            ops += bump()
        }
        if !open {
            (open, startMs, sent, pending) = (true, Int((stamp * 1000).rounded()), 0, [])
            (anchor, resampler) = ((stamp, 0), SpeechResampler(inRate: Int(rate)))
        }
        resampler?.push(samples, into: &pending)
        anchor?.frames += samples.count
        while pending.count >= SpeechTap.chunk {
            ops.append(.chunk(gen: gen, track: track, atMs: atMs, pcm: Array(pending.prefix(SpeechTap.chunk))))
            pending.removeFirst(SpeechTap.chunk)
            sent += SpeechTap.chunk
        }
        return ops
    }

    private var atMs: Int { startMs + sent * 1000 / SpeechTap.rate }

    /// The epoch's last partial chunk goes out under its own `gen` and track.
    private mutating func closeEpoch() -> [Op] {
        defer { (open, pending, anchor, resampler) = (false, [], nil, nil) }
        guard open, !pending.isEmpty, let track = state.track else { return [] }
        return [.chunk(gen: gen, track: track, atMs: atMs, pcm: pending)]
    }

    private mutating func bumped() -> [Op] {
        gen += 1
        guard let track = state.track, state.listening else { return [] }
        return [.reset(gen: gen, track: track)]
    }
}

// MARK: - The feed

/// Drains the current ring four times a second on its own queue, and hands the ops to the main actor in order. Every
/// call from the main actor is queued behind the drains before it, so a `gen` change lands between the right blocks.
final class SpeechFeed: @unchecked Sendable {
    private let queue = DispatchQueue(label: "app.momotus.speech", qos: .utility)
    private let send: @MainActor @Sendable (SpeechEpochs.Op) -> Void
    private var timer: DispatchSourceTimer?
    // Confined to `queue`.
    private var epochs = SpeechEpochs()
    private var ring: SpeechRing?
    private var listening = false

    init(send: @escaping @MainActor @Sendable (SpeechEpochs.Op) -> Void) {
        self.send = send
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now() + .milliseconds(250), repeating: .milliseconds(250))
        timer.setEventHandler { [weak self] in self?.drain() }
        timer.resume()
        self.timer = timer
    }

    deinit { timer?.cancel() }

    /// The ring a new item or engine session writes to; the old one is drained first. A new source is a reload.
    func attach(_ ring: SpeechRing?) {
        queue.async { [self] in
            drain()
            self.ring = ring
            ring?.enabled.store(listening, ordering: .relaxed)
            emit(epochs.bump())
        }
    }

    func set(_ state: SpeechEpochs.State) {
        queue.async { [self] in
            drain()
            listening = state.listening
            ring?.enabled.store(state.listening, ordering: .relaxed)
            emit(epochs.set(state))
        }
    }

    func bump() {
        queue.async { [self] in
            drain()
            emit(epochs.bump())
        }
    }

    func unavailable(_ why: SpeechEpochs.Why) {
        queue.async { [self] in emit(epochs.unavailable(why)) }
    }

    func stop() {
        timer?.cancel()
        queue.async { [self] in ring?.enabled.store(false, ordering: .relaxed) }
    }

    private func drain() {
        var ops: [SpeechEpochs.Op] = []
        ring?.drain { samples, stamp, rate in ops += epochs.feed(samples, stamp: stamp, rate: rate) }
        emit(ops)
    }

    private func emit(_ ops: [SpeechEpochs.Op]) {
        guard !ops.isEmpty else { return }
        let send = send
        DispatchQueue.main.async { MainActor.assumeIsolated { for op in ops { send(op) } } }
    }
}
