package app.marquee.player

import app.marquee.core.model.SubtitleSize
import app.marquee.core.model.SubtitleTiming
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** The subtitle delay's steps and words, and the profile's subtitle size (journey reviews 2026-10-20). */
class SubtitleTimingTest {
    @Test
    fun `the Timing row says where the words are`() {
        assertEquals("0.0 seconds", timingWords(0))
        assertEquals("Plus 0.5 seconds", timingWords(500))
        assertEquals("Minus 1.5 seconds", timingWords(-1_500))
        assertEquals("0.0 s", delayText(0))
        assertEquals("+0.3 s", delayText(300))
        assertEquals("\u22121.2 s", delayText(-1_200))
        // At least one decimal, at most two, a true minus sign (D3).
        assertEquals("+0.25 s", delayText(250))
        assertEquals("+0.5 s", delayText(500))
        assertEquals("+1.0 s", delayText(1_000))
        assertEquals("\u22120.25 s", delayText(-250))
        assertEquals("+0.75 s", delayText(750))
        assertEquals("Plus 0.25 seconds", timingWords(250))
    }

    @Test
    fun `a quick shift tap moves 0_25 s, four make 1_0 s, within a minute, on the 0_05 s grid`() {
        assertEquals(250L, QUICK_STEP_MS)
        assertEquals(50L, DELAY_GRID_MS)
        val four = (1..4).fold(0L) { at, _ -> quickDelay(at, 1) }
        assertEquals("+1.0 s", delayText(four))
        assertEquals("\u22120.25 s", delayText(quickDelay(0, -1)))
        assertEquals(60_000L, quickDelay(59_900, 1))
        assertEquals(-60_000L, quickDelay(-59_900, -1, heldMs = 3_000))
        // One set at 0.1 s is on the grid already; one off it lands on it at the first tap, short of the full step.
        assertEquals(550L, quickDelay(300, 1))
        assertEquals(50L, quickDelay(300, -1))
        assertEquals(450L, quickDelay(237, 1))
        assertEquals(0L, quickDelay(237, -1))
    }

    @Test
    fun `held, the quick shift ticks from 400 ms every 150 ms, growing to four steps, so 2 s moves 4_5 s`() {
        assertEquals(400L, QUICK_START_MS)
        assertEquals(150L, QUICK_EVERY_MS)
        assertEquals(250L, quickDelay(0, 1, heldMs = 400))
        assertEquals(500L, quickDelay(0, 1, heldMs = 1_000))
        assertEquals(750L, quickDelay(0, 1, heldMs = 2_000))
        assertEquals(1_000L, quickDelay(0, 1, heldMs = 3_000))
        assertEquals(1_000L, quickDelay(0, 1, heldMs = 30_000))

        // The ticks a hold of [ms] gives, as DelayHold runs them, from 0.
        fun held(ms: Long) =
            generateSequence(QUICK_START_MS) { it + QUICK_EVERY_MS }
                .takeWhile { it < ms }
                .fold(0L) { at, tick -> quickDelay(at, 1, tick) }
        assertEquals(4_500L, held(2_000))
        // The remote's pinned case (section 6): let go at 990 ms, ticks at 400, 550, 700 and 850.
        assertEquals(1_000L, held(990))
    }

    @Test
    fun `the shift is said once settled, and its value is named with what a press does`() {
        assertEquals("Subtitles 0.25 seconds later", shiftSaid(250))
        assertEquals("Subtitles 1.0 seconds earlier", shiftSaid(-1_000))
        assertEquals("Subtitles in sync", shiftSaid(0))
        assertEquals("+0.25 s, subtitles later, press to reset", shiftName(LineTiming(250), tv = false))
        assertEquals("\u22120.5 s, subtitles earlier, press to reset", shiftName(LineTiming(-500), tv = false))
        // At 0 a press does nothing, so it is not offered; a remote's OK always adjusts.
        assertEquals("0.0 s, subtitles in sync", shiftName(LineTiming(0), tv = false))
        assertEquals("0.0 s, subtitles in sync, press OK to adjust", shiftName(LineTiming(0), tv = true))
        // With an automatic timing the rest is that timing: there a press does nothing, at 0 it resets.
        val auto = SubtitleTiming(ratio = 1f, offsetMs = 1_950)
        assertEquals("+1.95 s, subtitles later", shiftName(LineTiming(1_950, auto = auto), tv = false))
        assertEquals("0.0 s, subtitles in sync, press to reset", shiftName(LineTiming(0, auto = auto), tv = false))
    }

    /** The core's 25 fps conversion, as the shared fixture carries it (25 / 23.976, through a 32-bit float). */
    private val pal = SubtitleTiming(ratio = (25.0 * 1001 / 24000).toFloat(), offsetMs = 500)

    @Test
    fun `the rest pair is the automatic timing, else 0 at ratio 1, and Reset says which`() {
        val plain = LineTiming(0)
        assertTrue(plain.atRest)
        assertEquals("Resets to 0.0 seconds", resetHint(plain))
        assertFalse(LineTiming(100).atRest)
        val auto = LineTiming(500, pal.ratio, pal)
        assertTrue(auto.atRest)
        assertEquals(500L, auto.restMs)
        assertEquals(pal.ratio, auto.restRatio)
        assertEquals("Resets to the automatic timing", resetHint(auto))
        // Moved by a press, or at original timing (0 at ratio 1): away from the rest.
        assertFalse(LineTiming(600, pal.ratio, pal).atRest)
        assertFalse(LineTiming(500, 1f, pal).atRest)
        assertFalse(LineTiming(0, 1f, pal).atRest)
    }

    @Test
    fun `a cue at t shows at t times the ratio plus the delay`() {
        assertEquals(2_000_000L, LineTiming(0).cueTimeUs(2_000))
        assertEquals(1_000_000L, LineTiming(1_000).cueTimeUs(2_000))
        // 25 fps text on a 23.976 fps video: its 60 s line shows at 62.56 s, 500 ms later still.
        val pal = LineTiming(500, this.pal.ratio, this.pal)
        val shownAt = 60_000 * 25.0 * 1001 / 24000 + 500
        assertEquals(60_000_000.0, pal.cueTimeUs(shownAt.toLong()).toDouble(), 1_000.0)
    }

    @Test
    fun `the quiet line names the conversion by the subtitle's own frame rate`() {
        assertEquals("25", convertedFrom(pal.ratio))
        assertEquals("23.976", convertedFrom((24000.0 / 1001 / 25).toFloat()))
        assertEquals("24", convertedFrom((24.0 * 1001 / 24000).toFloat()))
        assertEquals("23.976", convertedFrom((24000.0 / 1001 / 24).toFloat()))
        assertEquals("25", convertedFrom(25f / 24f))
        assertEquals("24", convertedFrom(24f / 25f))
        assertNull(convertedFrom(1f))
        assertNull(convertedFrom(1.2f))
        assertEquals("Converted from 25 fps", timingNote(LineTiming(500, pal.ratio, pal)))
        assertEquals(
            "Timing adjusted to this video",
            timingNote(LineTiming(1_950, auto = SubtitleTiming(ratio = 1f, offsetMs = 1_950))),
        )
    }

    @Test
    fun `the quiet line shows only while the track is drawn at its automatic timing`() {
        // No automatic timing (it fits, or was not checked): never.
        assertNull(timingNote(LineTiming(0)))
        assertNull(timingNote(LineTiming(1_950)))
        // At the automatic pair: yes; moved by a press, or at original timing: no.
        assertEquals("Converted from 25 fps", timingNote(LineTiming(500, pal.ratio, pal)))
        assertNull(timingNote(LineTiming(550, pal.ratio, pal)))
        assertNull(timingNote(LineTiming(0, 1f, pal)))
        // A remembered pair at the automatic offset but another ratio is not the automatic timing.
        assertNull(timingNote(LineTiming(500, 1f, pal)))
    }

    @Test
    fun `a press steps a tenth of a second and snaps to one, a hold steps 0_3 s rising to 0_6 s, within a minute`() {
        assertEquals(100L, SUBTITLE_STEP_MS)
        assertEquals(100L, steppedDelay(0, 1))
        assertEquals(-100L, steppedDelay(0, -1))
        // Every delay sits on the 0.05 s grid, so the quick shift's 0.25 s and these 0.1 s steps meet (D3); a delay off
        // it lands on it at the first press, short of the full step.
        assertEquals(350L, steppedDelay(250, 1))
        assertEquals(150L, steppedDelay(250, -1))
        assertEquals(-350L, steppedDelay(-250, -1))
        assertEquals(300L, steppedDelay(237, 1))
        assertEquals(150L, steppedDelay(237, -1))
        // Held: the interval starts after 250 ms, so the first repeat is at 350, then every 100 ms; 0.3 s a tick in
        // the first second, then 0.4, 0.5, 0.6.
        assertEquals(250L, HOLD_START_MS)
        assertEquals(100L, HOLD_EVERY_MS)
        assertEquals(300L, steppedDelay(0, 1, heldMs = 250))
        assertEquals(300L, steppedDelay(0, 1, heldMs = 950))
        assertEquals(400L, steppedDelay(0, 1, heldMs = 1_050))
        assertEquals(500L, steppedDelay(0, 1, heldMs = 2_050))
        assertEquals(-600L, steppedDelay(0, -1, heldMs = 3_050))
        assertEquals(600L, steppedDelay(0, 1, heldMs = 60_000))
        // Plus or minus a minute at most.
        assertEquals(60_000L, SUBTITLE_MAX_MS)
        assertEquals(60_000L, steppedDelay(59_900, 1, heldMs = 5_000))
        assertEquals(-60_000L, steppedDelay(-60_000, -1))
        // Held from 0, a minute is 109 ticks away: 11 s of holding.
        val ticks =
            generateSequence(HOLD_START_MS + HOLD_EVERY_MS) { it + HOLD_EVERY_MS }
                .runningFold(0L) { at, held -> steppedDelay(at, 1, held) }
                .indexOfFirst { it == SUBTITLE_MAX_MS }
        assertEquals(109, ticks)
        assertTrue(generateSequence(1L) { it + 37 }.take(200).all { steppedDelay(it, 1) % DELAY_GRID_MS == 0L })
    }

    @Test
    fun `the profile's size scales the look's size by 0_8, 1, 1_25 and 1_5`() {
        assertEquals(1f, subtitleScale(SubtitleSize.Medium))
        assertEquals(0.8f, subtitleScale(SubtitleSize.Small))
        assertEquals(1.25f, subtitleScale(SubtitleSize.Large))
        assertEquals(1.5f, subtitleScale(SubtitleSize.ExtraLarge))
        assertEquals(1f, subtitleScale(SubtitleSize.Unknown))
    }
}
