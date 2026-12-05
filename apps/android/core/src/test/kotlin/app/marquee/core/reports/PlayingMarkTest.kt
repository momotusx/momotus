package app.marquee.core.reports

import android.content.Context
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/**
 * The mark that tells a launch its process ended while a video played, for a device with no exit records
 * (plans/player-reports-picker.md R8): a Fire TV stick on API 25 killed for memory leaves nothing else.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class PlayingMarkTest {
    private val context: Context = RuntimeEnvironment.getApplication()
    private val prefs = context.getSharedPreferences("reports", Context.MODE_PRIVATE)

    private fun marked() = prefs.contains("playingSince")

    @Test
    fun `below API 30 playing sets the mark and stopping clears it`() {
        prefs.edit().clear().commit()
        val reports = CrashReports(context, sdk = 25)
        reports.markPlaying(playing = true, incognito = false)
        assertTrue(marked())
        reports.markPlaying(playing = false, incognito = false)
        assertFalse(marked())
    }

    @Test
    fun `no mark on API 30 and up, in Incognito or with reports off`() {
        prefs.edit().clear().commit()
        CrashReports(context, sdk = 30).markPlaying(playing = true, incognito = false)
        assertFalse(marked(), "the system's exit records cover API 30 and up")
        CrashReports(context, sdk = 25).markPlaying(playing = true, incognito = true)
        assertFalse(marked(), "Incognito keeps no trace of a play")
        val off = CrashReports(context, sdk = 25)
        off.off = true
        off.markPlaying(playing = true, incognito = false)
        assertFalse(marked(), "reports off keeps nothing")
    }

    @Test
    fun `the report of an ended run is a playback report of the closed kind ended`() {
        val report = endedReport(1_700_000_000_000L).toString()
        assertTrue("\"kind\":\"playback\"" in report, report)
        assertTrue("\"failureKind\":\"ended\"" in report, report)
        assertEquals(1, Regex("failureKind").findAll(report).count())
    }
}
