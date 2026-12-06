package app.marquee.player

import app.marquee.design.Leveling
import app.marquee.design.Speakers
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * Sound leveling, the Kotlin port of the reference kernel (apps/web/src/audio/leveler.ts, plans/audio-leveling.md 3 to
 * 5): a channel mix, a linked compressor and a look-ahead limiter. The same arithmetic in the same order, held to the
 * same vectors (apps/shared/audio-leveling-vectors.json) by `LevelerTest`. Channel order is Android's: 5.1 is FL FR FC LFE
 * BL BR, 7.1 adds SL SR (or the reverse): indexes 4 and 6 are the left surrounds, 5 and 7 the right.
 */
internal object LevelerSpec {
    private const val SQRT_HALF = 0.7071067811865476

    /** The compressor's curve; null in a mode that does not compress. */
    class Curve(
        val threshold: Double,
        val ratio: Double,
        val knee: Double,
        val makeup: Double,
        val attack: Double,
        val release: Double,
    )

    /** Matrix gains (front L/R, centre, surround; LFE is dropped) and the curve. */
    class Mode(
        val front: Double,
        val centre: Double,
        val surround: Double,
        val curve: Curve?,
    )

    fun mode(leveling: Leveling): Mode =
        when (leveling) {
            Leveling.Off -> Mode(1.0, SQRT_HALF, SQRT_HALF, null)
            Leveling.Balanced -> Mode(1.0, 1.0, 0.5, Curve(-28.0, 2.5, 8.0, 5.0, 0.01, 1.2))
            Leveling.Night -> Mode(0.85, 2 * SQRT_HALF, 0.5, Curve(-34.0, 4.0, 10.0, 10.0, 0.01, 1.2))
        }

    const val LOOKAHEAD = 0.005
    const val CEILING_DB = -3.0
    const val LIMIT_RELEASE = 0.15
    const val HIGHPASS_HZ = 120.0
    const val AVERAGE = 0.02
    const val QUICK_DEPTH = -3.0
    const val QUICK_SECONDS = 0.15
    const val FADE_FROM = -60.0
    const val FADE_TO = -50.0

    private val KNOWN = setOf(1, 2, 3, 4, 5, 6, 8)

    /** How many channels leave, from what arrives and what the viewer and the output ask for; 0 output is unknown. */
    fun outputChannels(
        source: Int,
        speakers: Speakers,
        outputMax: Int,
    ): Int =
        when {
            source !in KNOWN -> source
            speakers == Speakers.Surround -> source
            speakers == Speakers.Mono -> 1
            speakers == Speakers.Stereo -> min(source, 2)
            outputMax >= 1 -> min(source, outputMax)
            else -> source
        }

    /** A row per output channel, a column per input channel; null when this source and target need no mixing. */
    fun mixMatrix(
        inChannels: Int,
        outChannels: Int,
        leveling: Leveling,
    ): Array<DoubleArray>? {
        if (inChannels == outChannels || inChannels !in KNOWN) return null
        val (front, centre, surround) = mode(leveling).let { Triple(it.front, it.centre, it.surround) }
        val left = DoubleArray(inChannels)
        val right = DoubleArray(inChannels)

        fun set(
            row: DoubleArray,
            index: Int,
            gain: Double,
        ) {
            if (index < inChannels) row[index] = gain
        }
        when (inChannels) {
            1 -> {
                return if (outChannels == 1) null else arrayOf(doubleArrayOf(1.0), doubleArrayOf(1.0))
            }

            2 -> {
                return if (outChannels == 1) arrayOf(doubleArrayOf(0.5, 0.5)) else null
            }

            3 -> {
                set(left, 0, front)
                set(left, 2, centre)
                set(right, 1, front)
                set(right, 2, centre)
            }

            4 -> {
                set(left, 0, front)
                set(left, 2, surround)
                set(right, 1, front)
                set(right, 3, surround)
            }

            5 -> {
                set(left, 0, front)
                set(left, 2, centre)
                set(left, 3, surround)
                set(right, 1, front)
                set(right, 2, centre)
                set(right, 4, surround)
            }

            6 -> {
                set(left, 0, front)
                set(left, 2, centre)
                set(left, 4, surround)
                set(right, 1, front)
                set(right, 2, centre)
                set(right, 5, surround)
            }

            8 -> {
                set(left, 0, front)
                set(left, 2, centre)
                set(left, 4, surround)
                set(left, 6, surround * SQRT_HALF)
                set(right, 1, front)
                set(right, 2, centre)
                set(right, 5, surround)
                set(right, 7, surround * SQRT_HALF)
            }
        }
        if (outChannels == 1) return arrayOf(DoubleArray(inChannels) { 0.5 * (left[it] + right[it]) })
        return arrayOf(left, right)
    }

    /** Gain change in dB (zero or below) the soft-knee curve applies at a detector level, makeup not included. */
    fun curveReduction(
        level: Double,
        c: Curve,
    ): Double {
        val over = level - c.threshold
        if (2 * over < -c.knee) return 0.0
        if (2 * abs(over) <= c.knee) {
            val x = over + c.knee / 2
            return ((1 / c.ratio - 1) * x * x) / (2 * c.knee)
        }
        return over / c.ratio - over
    }
}

/**
 * One stream's processor, one frame at a time and without allocating: [frame] takes the input channels of one frame and
 * writes the output channels of one frame, [latency] frames late. [reset] on a seek or a new item.
 */
internal class Leveler(
    private val sampleRate: Int,
    private val inChannels: Int,
    wanted: Int,
    leveling: Leveling,
) {
    private val matrix = LevelerSpec.mixMatrix(inChannels, wanted, leveling)
    val outChannels: Int = matrix?.size ?: inChannels
    private val curve = LevelerSpec.mode(leveling).curve
    private val bypass = matrix == null && curve == null

    /** Frames the output lags the input by (the limiter's look-ahead). */
    val latency: Int = if (bypass) 0 else look()
    private val look = look()

    private val b0: Double
    private val b1: Double
    private val b2: Double
    private val a1: Double
    private val a2: Double
    private val hpState = DoubleArray(outChannels * 4)
    private val avgCoef = timeToCoef(LevelerSpec.AVERAGE)
    private val attackCoef = curve?.let { timeToCoef(it.attack) } ?: 0.0
    private val releaseCoef = curve?.let { timeToCoef(it.release) } ?: 0.0
    private val quickCoef = timeToCoef(LevelerSpec.QUICK_SECONDS)
    private val ceiling = 10.0.pow(LevelerSpec.CEILING_DB / 20)
    private val limitRelease = timeToCoef(LevelerSpec.LIMIT_RELEASE)
    private val delay = Array(this.outChannels) { DoubleArray(look) }
    private val need = DoubleArray(look + 1)
    private val floor = DoubleArray(look)
    private val mixed = DoubleArray(this.outChannels)
    private var power = 0.0
    private var reduction = 0.0
    private var pos = 0
    private var held = 1.0

    init {
        val w = 2 * Math.PI * LevelerSpec.HIGHPASS_HZ / sampleRate
        val alpha = sin(w) / (2 * 0.7071067811865476)
        val cos = kotlin.math.cos(w)
        val a0 = 1 + alpha
        b0 = (1 + cos) / 2 / a0
        b1 = -(1 + cos) / a0
        b2 = (1 + cos) / 2 / a0
        a1 = (-2 * cos) / a0
        a2 = (1 - alpha) / a0
        reset()
    }

    private fun look(): Int = max(1, (LevelerSpec.LOOKAHEAD * sampleRate).roundToInt())

    private fun timeToCoef(seconds: Double): Double = exp(-1 / (seconds * sampleRate))

    fun reset() {
        hpState.fill(0.0)
        // Not silence: silence would lift the first frame after a seek by the full makeup.
        power = if (curve != null) (10.0.pow(curve.threshold / 20)).pow(2) else 0.0
        reduction = 0.0
        pos = 0
        held = 1.0
        for (ring in delay) ring.fill(0.0)
        need.fill(1.0)
        floor.fill(1.0)
    }

    /** One frame: [input] holds [inChannels] values, [output] receives [outChannels]. */
    fun frame(
        input: DoubleArray,
        output: DoubleArray,
    ) {
        if (bypass) {
            for (c in 0 until outChannels) output[c] = input[c]
            return
        }
        mix(input)
        val gain = if (curve != null) compress() else 1.0
        limit(gain, output)
    }

    private fun mix(input: DoubleArray) {
        val m = matrix
        for (o in 0 until outChannels) {
            if (m == null) {
                mixed[o] = input[o]
                continue
            }
            val row = m[o]
            var sum = 0.0
            for (i in 0 until inChannels) sum += row[i] * input[i]
            mixed[o] = sum
        }
    }

    /** The linear gain this frame gets from the compressor: detector, curve, smoothing, makeup. */
    private fun compress(): Double {
        val c = curve!!
        var sum = 0.0
        for (ch in 0 until outChannels) {
            val s = ch * 4
            val x = mixed[ch]
            val y = b0 * x + b1 * hpState[s] + b2 * hpState[s + 1] - a1 * hpState[s + 2] - a2 * hpState[s + 3]
            hpState[s + 1] = hpState[s]
            hpState[s] = x
            hpState[s + 3] = hpState[s + 2]
            hpState[s + 2] = y
            sum += y * y
        }
        power = avgCoef * power + (1 - avgCoef) * (sum / outChannels)
        if (power < 1e-18) power = 0.0 // no denormals in long silence
        val level = 10 * log10(power + 1e-12)
        val target = LevelerSpec.curveReduction(level, c)
        val coef =
            when {
                target < reduction -> attackCoef
                reduction < LevelerSpec.QUICK_DEPTH -> quickCoef
                else -> releaseCoef
            }
        reduction = coef * reduction + (1 - coef) * target
        val fade = min(1.0, max(0.0, (level - LevelerSpec.FADE_FROM) / (LevelerSpec.FADE_TO - LevelerSpec.FADE_FROM)))
        return 10.0.pow((reduction + c.makeup * fade) / 20)
    }

    /** Apply [gain], then the look-ahead limiter: delay the signal, lower it ahead of any frame over the ceiling. */
    private fun limit(
        gain: Double,
        output: DoubleArray,
    ) {
        var peak = 0.0
        for (ch in 0 until outChannels) {
            val v = mixed[ch] * gain
            mixed[ch] = v
            peak = max(peak, abs(v))
        }
        need[pos % (look + 1)] = if (peak > ceiling) ceiling / peak else 1.0
        var low = 1.0
        for (k in 0..look) low = min(low, need[k])
        held = if (low < held) low else low + (held - low) * limitRelease
        floor[pos % look] = held
        var smooth = 0.0
        for (k in 0 until look) smooth += floor[k]
        smooth /= look
        val at = pos % look
        for (ch in 0 until outChannels) {
            val ring = delay[ch]
            output[ch] = ring[at] * smooth
            ring[at] = mixed[ch]
        }
        pos++
    }
}
