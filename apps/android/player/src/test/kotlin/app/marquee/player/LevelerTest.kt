package app.marquee.player

import app.marquee.design.Leveling
import app.marquee.design.Speakers
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Test
import java.io.File
import kotlin.math.abs
import kotlin.math.sin
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The Kotlin kernel against the reference's golden vectors (apps/shared/audio-leveling-vectors.json). */
class LevelerTest {
    private val vectors: JsonObject =
        Json
            .parseToJsonElement(
                File("../../shared/audio-leveling-vectors.json").readText(),
            ).jsonObject
    private val rate = vectors["rate"]!!.jsonPrimitive.int
    private val frames = vectors["frames"]!!.jsonPrimitive.int
    private val step = vectors["step"]!!.jsonPrimitive.int

    /** The programme the vectors describe, channel c at frame n, rounded to float32 as the reference does. */
    private fun programme(channels: Int): Array<FloatArray> =
        Array(channels) { c ->
            val hz = 220.0 * (c + 1) + 7 * c
            FloatArray(frames) { n ->
                val level =
                    if (n < 3200) {
                        0.03
                    } else if (n < 4800) {
                        0.9
                    } else if (n < 5200) {
                        2.2
                    } else {
                        0.04
                    }
                (level * (0.4 + 0.1 * c) * sin(2 * Math.PI * hz * n / rate)).toFloat()
            }
        }

    private fun run(
        channels: Int,
        out: Int,
        leveling: Leveling,
    ): Array<DoubleArray> {
        val leveler = Leveler(rate, channels, out, leveling)
        val input = programme(channels)
        val result = Array(leveler.outChannels) { DoubleArray(frames) }
        val inFrame = DoubleArray(channels)
        val outFrame = DoubleArray(leveler.outChannels)
        for (n in 0 until frames) {
            for (c in 0 until channels) inFrame[c] = input[c][n].toDouble()
            leveler.frame(inFrame, outFrame)
            for (c in outFrame.indices) result[c][n] = outFrame[c]
        }
        return result
    }

    @Test
    fun `every case reproduces the reference within the tolerance`() {
        val tolerance = vectors["tolerance"]!!.jsonPrimitive.content.toDouble()
        for (case in vectors["cases"]!!.jsonArray) {
            val c = case.jsonObject
            val name = c["name"]!!.jsonPrimitive.content
            val inChannels = c["inChannels"]!!.jsonPrimitive.int
            val speakers = Speakers.of(c["speakers"]!!.jsonPrimitive.content)
            val outputMax = c["outputMax"]!!.jsonPrimitive.int
            val leveling = Leveling.of(c["leveling"]!!.jsonPrimitive.content)
            val out = LevelerSpec.outputChannels(inChannels, speakers, outputMax)
            val got = run(inChannels, out, leveling)
            val expected: JsonArray = c["out"]!!.jsonArray
            assertEquals(expected.size, got.size, "$name: channels")
            for ((ch, channel) in expected.withIndex()) {
                for ((j, v) in channel.jsonArray.withIndex()) {
                    val want = v.jsonPrimitive.content.toDouble()
                    val have = got[ch][j * step]
                    assertTrue(abs(want - have) < tolerance, "$name: channel $ch frame ${j * step}: $have, want $want")
                }
            }
        }
    }

    @Test
    fun `what leaves follows the output, the choice and unknown layouts`() {
        assertEquals(2, LevelerSpec.outputChannels(6, Speakers.Auto, 2))
        assertEquals(6, LevelerSpec.outputChannels(6, Speakers.Auto, 8))
        assertEquals(6, LevelerSpec.outputChannels(6, Speakers.Auto, 0))
        assertEquals(1, LevelerSpec.outputChannels(6, Speakers.Mono, 6))
        assertEquals(6, LevelerSpec.outputChannels(6, Speakers.Surround, 2))
        assertEquals(7, LevelerSpec.outputChannels(7, Speakers.Stereo, 2))
    }
}
