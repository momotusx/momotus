package app.marquee.player

import androidx.media3.common.C
import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.math.sqrt

/** The rate of the audio the core hears for subtitle timing (plans/2026-12-11-subtitle-timing-v2.md decision 11). */
internal const val SPEECH_RATE = 16_000

/** Bytes per sample of a PCM [encoding] the tap reads (little-endian 8, 16, 24 and 32-bit, float), else 0. */
internal fun bytesPerSample(encoding: Int): Int =
    when (encoding) {
        C.ENCODING_PCM_8BIT -> 1
        C.ENCODING_PCM_16BIT -> 2
        C.ENCODING_PCM_24BIT -> 3
        C.ENCODING_PCM_32BIT, C.ENCODING_PCM_FLOAT -> 4
        else -> 0
    }

/** The sample at [at] in [data], of a PCM [encoding] [bytesPerSample] reads, from -1 to 1. */
internal fun sampleAt(
    data: ByteArray,
    at: Int,
    encoding: Int,
): Float {
    fun byte(i: Int) = data[at + i].toInt() and 0xff
    return when (encoding) {
        C.ENCODING_PCM_8BIT -> {
            (byte(0) - 128) / 128f
        }

        C.ENCODING_PCM_16BIT -> {
            (byte(0) or (data[at + 1].toInt() shl 8)) / 32_768f
        }

        C.ENCODING_PCM_24BIT -> {
            (byte(0) or (byte(1) shl 8) or (data[at + 2].toInt() shl 16)) / 8_388_608f
        }

        C.ENCODING_PCM_32BIT -> {
            (byte(0) or (byte(1) shl 8) or (byte(2) shl 16) or (data[at + 3].toInt() shl 24)) /
                2_147_483_648f
        }

        C.ENCODING_PCM_FLOAT -> {
            Float.fromBits(byte(0) or (byte(1) shl 8) or (byte(2) shl 16) or (byte(3) shl 24))
        }

        else -> {
            0f
        }
    }
}

/**
 * Each channel's share of the mono downmix, in Android's channel order, as ffmpeg mixes to mono for 16-bit output (the
 * bench's decode, decision 17): front left and right 0.7071, centre 1, LFE 0, back and side 0.5, scaled to sum to 1.
 * Other counts mix evenly.
 */
internal fun downmixWeights(channels: Int): FloatArray {
    val h = 0.70710677f
    val raw =
        when (channels) {
            1 -> floatArrayOf(1f)
            2 -> floatArrayOf(h, h)
            3 -> floatArrayOf(h, h, 1f)
            4 -> floatArrayOf(h, h, 0.5f, 0.5f)
            5 -> floatArrayOf(h, h, 1f, 0.5f, 0.5f)
            6 -> floatArrayOf(h, h, 1f, 0f, 0.5f, 0.5f)
            7 -> floatArrayOf(h, h, 1f, 0f, 0.5f, 0.5f, 0.5f)
            8 -> floatArrayOf(h, h, 1f, 0f, 0.5f, 0.5f, 0.5f, 0.5f)
            else -> FloatArray(channels.coerceAtLeast(1)) { 1f }
        }
    val sum = raw.sum()
    return FloatArray(raw.size) { raw[it] / sum }
}

/** A sample from -1 to 1 as 16-bit, rounded and clipped as ffmpeg writes s16. */
internal fun toS16(x: Float): Short = (x * 32_768f).roundToInt().coerceIn(-32_768, 32_767).toShort()

/**
 * A streaming windowed-sinc resampler from [inRate] to [outRate], ffmpeg's default (filter size 32, cutoff 0.97, Kaiser
 * beta 9, one phase per step of an exact ratio), so the core hears what the bench decoded; checked against ffmpeg's
 * output in apps/shared/fixtures/speech-resample.json. The first output sample is the first input sample's moment;
 * before it the input is silence (ffmpeg mirrors it, which differs over the first millisecond only).
 */
internal class Resampler(
    inRate: Int,
    outRate: Int = SPEECH_RATE,
) {
    private val up: Int
    private val down: Int
    private val phases: Int
    private val taps: Int

    /** Taps before the sample an output falls at or after. */
    private val center: Int
    private val table: FloatArray

    init {
        val g = gcd(inRate, outRate)
        up = outRate / g
        down = inRate / g
        phases = min(up, MAX_PHASES)
        // As libswresample's build_filter: the cutoff as a share of the input's Nyquist, the taps that many filter
        // sizes long (even), and a Kaiser window over them.
        val factor = min(1.0, CUTOFF * outRate / inRate)
        taps = ceil(FILTER_SIZE / factor).toInt().let { it + it % 2 }
        center = (taps - 1) / 2
        table = FloatArray(phases * taps)
        for (p in 0 until phases) {
            val d = p.toDouble() / phases
            var sum = 0.0
            val row =
                DoubleArray(taps) { j ->
                    val u = j - center - d
                    val x = PI * u * factor
                    val w = 2 * u / taps
                    ((if (x == 0.0) 1.0 else sin(x) / x) * bessel0(BETA * sqrt(max(1 - w * w, 0.0)))).also { sum += it }
                }
            for (j in 0 until taps) table[p * taps + j] = (row[j] / sum).toFloat()
        }
    }

    /** Input held from index [base] on: the window of the next output sample, and what came after it. */
    private var held = FloatArray(4_096)
    private var count = 0
    private var base = 0L
    private var produced = 0L

    /** Takes [n] samples of [input] and writes every output sample now known to [out] from 0; returns how many. */
    fun push(
        input: FloatArray,
        n: Int,
        out: FloatArray,
    ): Int {
        if (count + n > held.size) held = held.copyOf(maxOf(held.size * 2, count + n))
        input.copyInto(held, count, 0, n)
        count += n
        var written = 0
        while (written < out.size) {
            val at = produced * down
            val i = at / up
            if (i + taps - 1 - center >= base + count) break
            val frac = at % up
            val phase = if (up <= MAX_PHASES) frac.toInt() else (frac * MAX_PHASES / up).toInt()
            var acc = 0f
            val row = phase * taps
            for (j in 0 until taps) {
                val k = i + j - center
                if (k >= 0) acc += held[(k - base).toInt()] * table[row + j]
            }
            out[written++] = acc
            produced++
        }
        // Keep the next window's start.
        val keep = (produced * down / up - center).coerceAtLeast(base)
        val drop = (keep - base).toInt()
        if (drop > 0) {
            held.copyInto(held, 0, drop, count)
            count -= drop
            base = keep
        }
        return written
    }

    /** At most how many output samples [n] more input samples give. */
    fun most(n: Int): Int = (n.toLong() * up / down).toInt() + 2

    private companion object {
        const val FILTER_SIZE = 32.0
        const val CUTOFF = 0.97
        const val BETA = 9.0

        /** Rates that share no small common step (47 999 Hz) use this many phases, the nearest for each sample. */
        const val MAX_PHASES = 1_024

        tailrec fun gcd(
            a: Int,
            b: Int,
        ): Int = if (b == 0) a else gcd(b, a % b)

        fun bessel0(x: Double): Double {
            var sum = 1.0
            var term = 1.0
            var k = 1
            while (term > 1e-12 * sum) {
                val t = x / 2 / k
                term *= t * t
                sum += term
                k++
            }
            return sum
        }
    }
}
