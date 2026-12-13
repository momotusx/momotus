package app.marquee.player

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
