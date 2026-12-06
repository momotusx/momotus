import Foundation

/// Sound leveling, the Swift port of the reference kernel (apps/web/src/audio/leveler.ts, plans/audio-leveling.md 3 to 5):
/// a channel mix, a linked compressor and a look-ahead limiter. The same arithmetic in the same order, held to the
/// same vectors (apps/shared/audio-leveling-vectors.json) by `LevelerTests`. Channel order is CoreAudio's MPEG layouts:
/// 5.1 is L R C LFE Ls Rs; in 7.1 indexes 4 and 6 are the left surrounds, 5 and 7 the right.
enum Leveling: String, CaseIterable, Sendable {
    case off, balanced, night
}

enum Speakers: String, CaseIterable, Sendable {
    case auto, stereo, mono, surround
}

enum LevelerSpec {
    private static let sqrtHalf = 0.7071067811865476

    struct Curve {
        let threshold, ratio, knee, makeup, attack, release: Double
    }

    struct Mode {
        let front, centre, surround: Double
        let curve: Curve?
    }

    static func mode(_ leveling: Leveling) -> Mode {
        switch leveling {
        case .off: Mode(front: 1, centre: sqrtHalf, surround: sqrtHalf, curve: nil)
        case .balanced:
            Mode(front: 1, centre: 1, surround: 0.5,
                 curve: Curve(threshold: -28, ratio: 2.5, knee: 8, makeup: 5, attack: 0.01, release: 1.2))
        case .night:
            Mode(front: 0.85, centre: 2 * sqrtHalf, surround: 0.5,
                 curve: Curve(threshold: -34, ratio: 4, knee: 10, makeup: 10, attack: 0.01, release: 1.2))
        }
    }

    static let lookahead = 0.005
    static let ceilingDB = -3.0
    static let limitRelease = 0.15
    static let highpassHz = 120.0
    static let average = 0.02
    static let quickDepth = -3.0
    static let quickSeconds = 0.15
    static let fadeFrom = -60.0
    static let fadeTo = -50.0

    private static let known: Set<Int> = [1, 2, 3, 4, 5, 6, 8]

    /// How many channels leave, from what arrives and what the viewer and the output ask for; 0 output is unknown.
    static func outputChannels(source: Int, speakers: Speakers, outputMax: Int) -> Int {
        guard known.contains(source) else { return source }
        switch speakers {
        case .surround: return source
        case .mono: return 1
        case .stereo: return min(source, 2)
        case .auto: return outputMax >= 1 ? min(source, outputMax) : source
        }
    }

    /// A row per output channel, a column per input channel; nil when this source and target need no mixing.
    static func mixMatrix(inChannels: Int, outChannels: Int, leveling: Leveling) -> [[Double]]? {
        guard inChannels != outChannels, known.contains(inChannels) else { return nil }
        let m = mode(leveling)
        var left = [Double](repeating: 0, count: inChannels)
        var right = left
        func set(_ row: inout [Double], _ index: Int, _ gain: Double) {
            if index < inChannels { row[index] = gain }
        }
        switch inChannels {
        case 1: return outChannels == 1 ? nil : [[1], [1]]
        case 2: return outChannels == 1 ? [[0.5, 0.5]] : nil
        case 3:
            set(&left, 0, m.front); set(&left, 2, m.centre); set(&right, 1, m.front); set(&right, 2, m.centre)
        case 4:
            set(&left, 0, m.front); set(&left, 2, m.surround); set(&right, 1, m.front); set(&right, 3, m.surround)
        case 5:
            set(&left, 0, m.front); set(&left, 2, m.centre); set(&left, 3, m.surround)
            set(&right, 1, m.front); set(&right, 2, m.centre); set(&right, 4, m.surround)
        case 6:
            set(&left, 0, m.front); set(&left, 2, m.centre); set(&left, 4, m.surround)
            set(&right, 1, m.front); set(&right, 2, m.centre); set(&right, 5, m.surround)
        default:
            set(&left, 0, m.front); set(&left, 2, m.centre); set(&left, 4, m.surround); set(&left, 6, m.surround * sqrtHalf)
            set(&right, 1, m.front); set(&right, 2, m.centre); set(&right, 5, m.surround); set(&right, 7, m.surround * sqrtHalf)
        }
        if outChannels == 1 { return [(0..<inChannels).map { 0.5 * (left[$0] + right[$0]) }] }
        return [left, right]
    }

    /// Gain change in dB (zero or below) the soft-knee curve applies at a detector level, makeup not included.
    static func curveReduction(_ level: Double, _ c: Curve) -> Double {
        let over = level - c.threshold
        if 2 * over < -c.knee { return 0 }
        if 2 * abs(over) <= c.knee {
            let x = over + c.knee / 2
            return ((1 / c.ratio - 1) * x * x) / (2 * c.knee)
        }
        return over / c.ratio - over
    }
}

/// One stream's processor, one frame at a time and without allocating: `frame` takes the input channels of one frame
/// and writes the output channels of one frame, `latency` frames late. `reset()` on a seek or a new item.
final class Leveler {
    let outChannels: Int
    /// Frames the output lags the input by (the limiter's look-ahead).
    let latency: Int

    private let inChannels: Int
    private let matrix: [[Double]]?
    private let curve: LevelerSpec.Curve?
    private let bypass: Bool
    private let look: Int
    private let b0, b1, b2, a1, a2: Double
    private var hp: [Double]
    private let avgCoef, attackCoef, releaseCoef, quickCoef, ceiling, limitRelease: Double
    private var delay: [[Double]]
    private var need: [Double]
    private var floor: [Double]
    private var mixed: [Double]
    private var power = 0.0
    private var reduction = 0.0
    private var pos = 0
    private var held = 1.0

    init(sampleRate: Int, inChannels: Int, wanted: Int, leveling: Leveling) {
        self.inChannels = inChannels
        matrix = LevelerSpec.mixMatrix(inChannels: inChannels, outChannels: wanted, leveling: leveling)
        outChannels = matrix?.count ?? inChannels
        curve = LevelerSpec.mode(leveling).curve
        bypass = matrix == nil && curve == nil
        let rate = Double(sampleRate)
        look = max(1, Int((LevelerSpec.lookahead * rate).rounded()))
        latency = bypass ? 0 : look
        let w = 2 * Double.pi * LevelerSpec.highpassHz / rate
        let alpha = sin(w) / (2 * 0.7071067811865476)
        let c = cos(w)
        let a0 = 1 + alpha
        b0 = (1 + c) / 2 / a0
        b1 = -(1 + c) / a0
        b2 = (1 + c) / 2 / a0
        a1 = (-2 * c) / a0
        a2 = (1 - alpha) / a0
        func coef(_ seconds: Double) -> Double { exp(-1 / (seconds * rate)) }
        avgCoef = coef(LevelerSpec.average)
        attackCoef = curve.map { coef($0.attack) } ?? 0
        releaseCoef = curve.map { coef($0.release) } ?? 0
        quickCoef = coef(LevelerSpec.quickSeconds)
        ceiling = pow(10, LevelerSpec.ceilingDB / 20)
        limitRelease = coef(LevelerSpec.limitRelease)
        hp = [Double](repeating: 0, count: outChannels * 4)
        delay = [[Double]](repeating: [Double](repeating: 0, count: look), count: outChannels)
        need = [Double](repeating: 1, count: look + 1)
        floor = [Double](repeating: 1, count: look)
        mixed = [Double](repeating: 0, count: outChannels)
        reset()
    }

    func reset() {
        for i in hp.indices { hp[i] = 0 }
        // Not silence: silence would lift the first frame after a seek by the full makeup.
        power = curve.map { pow(pow(10, $0.threshold / 20), 2) } ?? 0
        reduction = 0
        pos = 0
        held = 1
        for c in delay.indices { for i in delay[c].indices { delay[c][i] = 0 } }
        for i in need.indices { need[i] = 1 }
        for i in floor.indices { floor[i] = 1 }
    }

    /// One frame: `input` holds the input channels, `output` receives the output channels.
    func frame(_ input: [Double], _ output: inout [Double]) {
        if bypass {
            for c in 0..<outChannels { output[c] = input[c] }
            return
        }
        mix(input)
        let gain = curve != nil ? compress() : 1
        limit(gain, &output)
    }

    private func mix(_ input: [Double]) {
        for o in 0..<outChannels {
            guard let matrix else { mixed[o] = input[o]; continue }
            var sum = 0.0
            let row = matrix[o]
            for i in 0..<inChannels { sum += row[i] * input[i] }
            mixed[o] = sum
        }
    }

    private func compress() -> Double {
        guard let c = curve else { return 1 }
        var sum = 0.0
        for ch in 0..<outChannels {
            let s = ch * 4
            let x = mixed[ch]
            let y = b0 * x + b1 * hp[s] + b2 * hp[s + 1] - a1 * hp[s + 2] - a2 * hp[s + 3]
            hp[s + 1] = hp[s]
            hp[s] = x
            hp[s + 3] = hp[s + 2]
            hp[s + 2] = y
            sum += y * y
        }
        power = avgCoef * power + (1 - avgCoef) * (sum / Double(outChannels))
        if power < 1e-18 { power = 0 } // no denormals in long silence
        let level = 10 * log10(power + 1e-12)
        let target = LevelerSpec.curveReduction(level, c)
        let k = target < reduction ? attackCoef : (reduction < LevelerSpec.quickDepth ? quickCoef : releaseCoef)
        reduction = k * reduction + (1 - k) * target
        let fade = min(1, max(0, (level - LevelerSpec.fadeFrom) / (LevelerSpec.fadeTo - LevelerSpec.fadeFrom)))
        return pow(10, (reduction + c.makeup * fade) / 20)
    }

    private func limit(_ gain: Double, _ output: inout [Double]) {
        var peak = 0.0
        for ch in 0..<outChannels {
            let v = mixed[ch] * gain
            mixed[ch] = v
            peak = max(peak, abs(v))
        }
        need[pos % (look + 1)] = peak > ceiling ? ceiling / peak : 1
        var low = 1.0
        for k in 0...look { low = min(low, need[k]) }
        held = low < held ? low : low + (held - low) * limitRelease
        floor[pos % look] = held
        var smooth = 0.0
        for k in 0..<look { smooth += floor[k] }
        smooth /= Double(look)
        let at = pos % look
        for ch in 0..<outChannels {
            output[ch] = delay[ch][at] * smooth
            delay[ch][at] = mixed[ch]
        }
        pos += 1
    }
}
