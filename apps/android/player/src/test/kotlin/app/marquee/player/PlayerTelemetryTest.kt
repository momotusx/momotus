package app.marquee.player

import androidx.media3.common.ColorInfo
import androidx.media3.common.Format
import androidx.media3.common.MimeTypes
import androidx.media3.common.Player
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import java.io.IOException
import java.net.SocketTimeoutException
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

class PlayerTelemetryTest {
    /** Every word the player says is one the core keeps (mq-reports `WORDS` and `EVENTS`). */
    private val words =
        setOf(
            "buffering",
            "ready",
            "ended",
            "idleState",
            "http",
            "timeout",
            "network",
            "parse",
            "other",
            "h264",
            "hevc",
            "av1",
            "vp9",
            "mpeg2",
            "aac",
            "ac3",
            "eac3",
            "dts",
            "truehd",
            "opus",
            "flac",
            "mp3",
            "under2s",
            "s2to5",
            "s5to15",
            "over15s",
            "moderate",
            "low",
            "critical",
            "background",
            "complete",
            "playing",
            "paused",
            "tenBit",
            "eightBit",
            "hardware",
            "software",
        )

    @Test
    fun only_listed_words_and_buckets() {
        val said =
            listOf(Player.STATE_IDLE, Player.STATE_BUFFERING, Player.STATE_READY, Player.STATE_ENDED).map(::stateWord) +
                listOf(IOException("x"), SocketTimeoutException()).map { loadErrorWord(it).first } +
                listOf(MimeTypes.VIDEO_H264, MimeTypes.AUDIO_E_AC3_JOC, "video/x-unknown", null).map(::codecWord) +
                listOf(0L, 3_000L, 9_000L, 60_000L).map(::startupWord) +
                listOf(5, 10, 15, 20, 40, 60, 80).mapNotNull(::trimWord)
        for (w in said) assertTrue(w in words, w)
        // Every height bucket keeps its own word (a number would be capped at 999).
        val heights = listOf(360, 800, 1080, 1600, 2160).map(::heightWord)
        assertEquals(listOf("sd", "h720", "h1080", "h1440", "h2160"), heights)
        assertNull(trimWord(null))
        // Media3's network and decoder errors stay apart.
        assertEquals("network" to 1, errorWord(2001))
        assertEquals("decode" to 3, errorWord(4003))
        for (code in listOf(1000, 2001, 3003, 4003, 5001, 6000)) {
            assertTrue(errorWord(code).first in words + "decode" + "audio")
        }
    }

    /** The decode evidence: a bit depth word only when the format says one, a decoder kind by its name. */
    @Test
    fun a_format_says_its_bit_depth_and_a_decoder_its_kind() {
        fun video(depth: Int?) =
            Format
                .Builder()
                .setSampleMimeType(MimeTypes.VIDEO_H264)
                .apply { if (depth != null) setColorInfo(ColorInfo.Builder().setLumaBitdepth(depth).build()) }
                .build()
        assertEquals("tenBit", bitDepthWord(video(10)))
        assertEquals("eightBit", bitDepthWord(video(8)))
        assertNull(bitDepthWord(video(null)), "no colour info: unknown")
        assertNull(bitDepthWord(video(12)), "a depth that is neither is not guessed")
        assertEquals("hardware", decoderWord("c2.qti.avc.decoder"))
        assertEquals("hardware", decoderWord("OMX.MTK.VIDEO.DECODER.AVC"))
        assertEquals("software", decoderWord("c2.android.avc.decoder"))
        assertEquals("software", decoderWord("OMX.google.h264.decoder"))
        assertEquals("software", decoderWord("OMX.ffmpeg.h264.decoder"))
        assertEquals("software", decoderWord("OMX.SEC.avc.sw.dec"))
        assertEquals("software", decoderWord("c2.sec.avc.sw.decoder"))
        assertEquals("software", decoderWord("c2.vendor.avc.sw"))
        assertEquals("hardware", decoderWord("OMX.SEC.avc.dec"), "no `.sw` in it")
        assertEquals("software", decoderWord("c2.vendor.avc.decoder", platform = "software"), "the platform wins")
        val said =
            listOf(10, 8).map { bitDepthWord(video(it)) } +
                listOf("c2.qti.avc.decoder", "c2.android.avc.decoder").map(::decoderWord)
        for (w in said) assertTrue(w in words, w)
    }

    @Test
    fun an_event_too_old_to_place_is_not_sent() {
        var now = 0L
        val t = PlayerTelemetry { now }
        t.add(1, "appState", w = "ready")
        now += PlayerTelemetry.MAX_AGE_MS + 1
        t.add(1, "appState", w = "buffering")
        assertEquals(1, t.take(1, null)!!["events"]!!.jsonArray.size)
    }

    @Test
    fun only_the_attempts_events_go_with_their_age_and_the_ring_holds_24() {
        var now = 1_000_000L
        val t = PlayerTelemetry { now }
        t.add(1, "appState", w = "ready")
        t.add(null, "appState", w = "buffering")
        now += 5_000
        t.add(2, "appLoadError", n = 404, w = "http")
        now += 1_000
        val sent = t.take(2, null)!!
        assertEquals(2L, sent["attempt"]!!.jsonPrimitive.long)
        val events = sent["events"]!!.jsonArray
        assertEquals(1, events.size, "another attempt's events are not sent")
        assertEquals(1_000L, events[0].jsonObject["ageMs"]!!.jsonPrimitive.long)
        assertNull(t.take(2, null), "taken once")
        repeat(30) { t.add(3, "appFrames", n = 5_000) }
        val full = t.take(3, envOf(4_000, 300, 10, "wifi"))!!
        assertEquals(PlayerTelemetry.MAX_EVENTS, full["events"]!!.jsonArray.size)
        assertEquals(
            "999",
            full["events"]!!
                .jsonArray[0]
                .jsonObject["n"]!!
                .jsonPrimitive.content,
        )
        assertEquals("low", full["env"]!!.jsonObject["trim"]!!.jsonPrimitive.content)
    }

    @Test
    fun a_format_word_is_said_only_when_it_changes_and_a_kind_is_capped() {
        val t = PlayerTelemetry { 0L }
        // A callback that repeats its words says nothing the second time.
        repeat(5) {
            t.addFormat(1, "height", "h1080")
            t.addFormat(1, "videoCodec", "hevc")
        }
        // An adaptive stream flipping its height: the kind stops at its cap, the failure after it is kept.
        repeat(30) { t.addFormat(1, "height", if (it % 2 == 0) "h720" else "h1080") }
        t.add(1, "appError", n = 1, w = "decode")
        val events = t.take(1, null)!!["events"]!!.jsonArray
        val words = events.map { it.jsonObject["w"]!!.jsonPrimitive.content }
        assertEquals(1, words.count { it == "hevc" })
        assertEquals(PlayerTelemetry.MAX_FORMAT_WORDS, words.count { it.startsWith("h") && it != "hevc" })
        assertEquals("decode", words.last())
    }

    @Test
    fun a_new_attempt_says_its_format_again() {
        val t = PlayerTelemetry { 0L }
        t.addFormat(1, "height", "h1080")
        t.addFormat(1, "height", "h1080")
        t.addFormat(2, "height", "h1080")
        assertEquals(1, t.take(2, null)!!["events"]!!.jsonArray.size)
    }

    @Test
    fun a_first_frame_is_said_once_per_attempt() {
        val t = PlayerTelemetry { 0L }
        // Media3 renders a first frame again after each seek and stall: only the first is the startup.
        t.addFirstFrame(1, "under2s")
        t.add(1, "appState", w = "buffering")
        t.addFirstFrame(1, "over15s")
        t.addFirstFrame(1, "over15s")
        val words = t.take(1, null)!!["events"]!!.jsonArray.map { it.jsonObject["w"]!!.jsonPrimitive.content }
        assertEquals(listOf("under2s", "buffering"), words)
        // A seek after the ring was sent is still no first frame.
        t.addFirstFrame(1, "over15s")
        assertNull(t.take(1, null))
        t.addFirstFrame(2, "s2to5")
        assertEquals(1, t.take(2, null)!!["events"]!!.jsonArray.size)
    }

    @Test
    fun progress_carries_it_at_most_every_30_seconds() {
        var now = 0L
        val t = PlayerTelemetry { now }
        assertTrue(t.due())
        t.take(1, null)
        now += 29_000
        assertTrue(!t.due())
        now += 1_000
        assertTrue(t.due())
    }
}
