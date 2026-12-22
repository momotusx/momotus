package app.marquee.player

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Timeline
import androidx.media3.exoplayer.LoadControl
import androidx.media3.exoplayer.analytics.PlayerId
import androidx.media3.exoplayer.source.MediaSource
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import java.time.Duration
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Media3's load control with the stall's fill, asked as the player asks it. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class RefillTest {
    private val refill = Refill()
    private var source = "one"
    private val control = RefillLoadControl(refill).apply { onPrepared(PlayerId.UNSET) }

    /** Whether play goes on with [aheadMs] of media, in the stall that began at [beganMs] (none: a start or a seek). */
    private fun goesOn(
        aheadMs: Long,
        beganMs: Long?,
        positionMs: Long = 0L,
    ) = control.shouldStartPlayback(
        LoadControl.Parameters(
            PlayerId.UNSET,
            OnePeriod(source),
            MediaSource.MediaPeriodId(source),
            positionMs * 1_000,
            aheadMs * 1_000,
            1f,
            true,
            beganMs != null,
            C.TIME_UNSET,
            beganMs ?: C.TIME_UNSET,
        ),
    )

    private fun now() = android.os.SystemClock.elapsedRealtime()

    @Test
    fun `a start takes one second and a lone stall three`() {
        assertFalse(goesOn(999, null))
        assertTrue(goesOn(1_000, null))
        val began = now()
        assertFalse(goesOn(2_999, began))
        assertTrue(goesOn(3_000, began))
    }

    @Test
    fun `each stall within a minute of play fills three seconds more, to nine`() {
        for ((stall, fill) in listOf(3_000L, 6_000L, 9_000L, 9_000L).withIndex()) {
            val began = now()
            val at = stall * 5_000L
            assertFalse(goesOn(fill - 1, began, at), "stall $stall")
            assertFalse(goesOn(fill - 1, began, at), "asked again, the same stall")
            assertEquals(fill.toInt(), refill.targetMs)
            assertTrue(goesOn(fill, began, at), "stall $stall")
            ShadowSystemClock.advanceBy(Duration.ofSeconds(5))
        }
        val later = now()
        assertTrue(goesOn(3_000, later, 80_000), "a minute of play without one starts over")
    }

    @Test
    fun `a stall never waits past fifteen seconds for more than three`() {
        val first = now()
        goesOn(0, first, 0)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(8))
        val second = now()
        assertFalse(goesOn(3_000, second, 4_000))
        ShadowSystemClock.advanceBy(Duration.ofSeconds(15))
        assertTrue(goesOn(3_000, second, 4_000))
        assertFalse(goesOn(2_999, second, 4_000))
    }

    @Test
    fun `another source starts from three seconds, and a seek back forgets the stalls ahead`() {
        goesOn(0, now(), 50_000)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        assertTrue(goesOn(3_000, now(), 10_000), "sought back")
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        assertFalse(goesOn(3_000, now(), 12_000), "the second stall here")
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        source = "two"
        assertTrue(goesOn(3_000, now(), 12_000), "another source")
    }
}

/** The timeline of one network source, whose only period is [uid]. */
private class OnePeriod(
    private val uid: Any,
) : Timeline() {
    override fun getWindowCount() = 1

    override fun getWindow(
        windowIndex: Int,
        window: Window,
        defaultPositionProjectionUs: Long,
    ): Window = window.apply { mediaItem = MediaItem.fromUri("http://127.0.0.1/a.mkv") }

    override fun getPeriodCount() = 1

    override fun getPeriod(
        periodIndex: Int,
        period: Period,
        setIds: Boolean,
    ): Period = period.set(uid, uid, 0, C.TIME_UNSET, 0)

    override fun getIndexOfPeriod(uid: Any) = if (uid == this.uid) 0 else C.INDEX_UNSET

    override fun getUidOfPeriod(periodIndex: Int) = uid
}
