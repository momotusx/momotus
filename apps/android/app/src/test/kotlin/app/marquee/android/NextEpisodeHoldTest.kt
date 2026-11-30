package app.marquee.android

import android.app.Application
import android.os.Looper
import app.marquee.core.client.DeviceCapsParams
import app.marquee.core.model.Network
import app.marquee.core.model.NextEpisode
import app.marquee.core.route.Route
import app.marquee.core.session.CoreSessions
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

/** The next episode's Versions open at Ready and are the view Next plays from (plans/idle-prefetch.md 2.1). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class NextEpisodeHoldTest {
    @get:Rule
    val sessions = CoreSessions()

    private val session = sessions.open(RuntimeEnvironment.getApplication())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val holder = VersionsHolder(session, { DeviceCapsParams(1080, emptyList(), network = Network.Wifi) }, scope)

    private val playing = Route.Player("series", "tt1", "tt1:1:3", "Show", binge = "line|1080p")
    private val next = NextEpisode("tt1:1:4", "Four", 1, 4)

    @After
    fun stop() {
        scope.cancel()
        session.scope.cancel()
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    @Test
    fun `nothing is held before Ready, and from Ready on it is the view Next plays from`() {
        assertNull(nextToHold(playing, ready = false, next, "line|1080p", downloaded = false))
        val held = nextToHold(playing, ready = true, next, "line|1080p", downloaded = false)
        assertEquals(playKey(nextRoute(playing, next, "line|1080p")), held)
        assertEquals("line|1080p", held?.bingeGroup)
    }

    @Test
    fun `no next episode, or one downloaded here, holds nothing`() {
        assertNull(nextToHold(playing, ready = true, next = null, "line|1080p", downloaded = false))
        assertNull(nextToHold(playing, ready = true, next, "line|1080p", downloaded = true))
    }

    private val title = keyFor("series", "tt1", "tt1:1:1", "Show")
    private val play = playKey(playing)
    private val held = playKey(nextRoute(playing, next, "line|1080p"))

    private fun open(vararg keys: VersionsKey) = keys.map { holder.view(it) != null }

    @Test
    fun `a held view never closes the playing one or the title page's, and no screen's view closes it`() {
        holder.use(title)
        holder.use(play)
        holder.hold(held)
        idle()
        assertEquals(listOf(true, true, true), open(title, play, held))
        // Versions over the player: the two-view limit closes the oldest screen view, the title page's, never these.
        val over = keyFor("series", "tt1", "tt1:1:3", "Show")
        holder.use(over)
        idle()
        assertEquals(listOf(false, true, true, true), open(title, play, held, over))
        // Still a hold: letting go of it closes it.
        holder.release(held)
        assertNull(holder.view(held))
    }

    @Test
    fun `Next takes the held view over, and the title page's goes as before`() {
        holder.use(title)
        holder.use(play)
        holder.hold(held)
        idle()
        // The old player hands it over; the new one adopts it and plays from it.
        holder.handOver(held)
        assertEquals(held, holder.adopt())
        holder.use(held)
        idle()
        // Next's view is the third screen view: the least recent, the title page's, closes (it opens again when shown).
        assertEquals(listOf(false, true, true), open(title, play, held))
        // Taken over: the old hold's release no longer closes it.
        holder.release(held)
        assertNotNull(holder.view(held))
    }

    @Test
    fun `a hand-over no player adopts closes`() {
        holder.hold(held)
        idle()
        holder.handOver(held)
        // No player left on the stack.
        holder.handOver(null)
        assertNull(holder.view(held))
        assertNull(holder.adopt())
    }

    @Test
    fun `a held view no screen took is closed when the play ends`() {
        val held = playKey(nextRoute(playing, next, null))
        holder.hold(held)
        idle()
        assertNotNull(holder.view(held))
        holder.release(held)
        assertNull(holder.view(held))
    }
}
