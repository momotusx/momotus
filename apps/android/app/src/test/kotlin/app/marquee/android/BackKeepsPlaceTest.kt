package app.marquee.android

import android.app.Application
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.printToString
import androidx.compose.ui.test.requestFocus
import app.marquee.core.client.CoreJson
import app.marquee.core.session.CoreSessions
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/**
 * TV, Back from a title opened on Search, Library or Calendar lands on the tile that opened it (plans/tv-dpad.md A1),
 * as Discover does: the screens keep their focus memory in the app's state, which a profile switch clears. Before,
 * focus came back to nothing and the viewer walked down from the top again.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w960dp-h540dp")
class BackKeepsPlaceTest {
    @get:Rule
    val sessions = CoreSessions()

    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val session = sessions.open(RuntimeEnvironment.getApplication())

    /** The app's own state, whose memories the screens are given in the app; no Versions view opens here. */
    private val app = AppState(session, { error("no Versions view opens here") }, shutsBefore = 0)

    /** False takes the page away, as opening a title does; true brings it back, as Back does. */
    private var visible by mutableStateOf(true)

    private fun tiles(n: Int) =
        (0 until n).joinToString(",") { """{"id":"tt$it","kind":"movie","name":"Title $it","posterShape":"poster"}""" }

    private fun library(n: Int) =
        """{"sort":"recent","kinds":[{"kind":"movie","label":"Movies","count":$n}],"items":[${tiles(n)}]}"""

    /** Every subscribe gets [snapshot]; anything else an empty answer. */
    private fun answer(snapshot: String) =
        session.client.attach { text ->
            val id =
                CoreJson
                    .parseToJsonElement(text)
                    .jsonObject["id"]
                    ?.jsonPrimitive
                    ?.longOrNull ?: return@attach
            val result = if ("\"subscribe\"" in text) """{"sub":4,"snapshot":$snapshot}""" else "{}"
            session.client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }

    private fun waitFor(label: String) {
        val deadline = System.currentTimeMillis() + 60_000
        while (compose.onAllNodesWithContentDescription(label).fetchSemanticsNodes().isEmpty()) {
            check(System.currentTimeMillis() < deadline) {
                "$label never drew; on screen: ${runCatching {
                    compose.onRoot(useUnmergedTree = true).printToString()
                }.getOrElse { "$it" }.take(1500)}"
            }
            Snapshot.sendApplyNotifications()
            compose.waitForIdle()
            Thread.sleep(10)
        }
        compose.waitForIdle()
    }

    /** Focus on [label], then a title on top: the page leaves, and [meanwhile] happens while it is away. */
    private fun open(
        label: String,
        meanwhile: () -> Unit = {},
    ) {
        waitFor(label)
        compose.onNodeWithContentDescription(label).requestFocus().assertIsFocused()
        visible = false
        compose.waitForIdle()
        meanwhile()
        visible = true
    }

    /** Focus on [label], a title on top and Back: focus is on [label] again. */
    private fun openAndBack(label: String) {
        open(label)
        waitFor(label)
        compose.waitUntil(5_000) {
            runCatching { compose.onNodeWithContentDescription(label).assertIsFocused() }.isSuccess
        }
    }

    /** No focus comes back for a while: the page leaves it to the viewer. */
    private fun staysUnfocused(label: String) {
        waitFor(label)
        repeat(30) {
            compose.mainClock.advanceTimeByFrame()
            compose.waitForIdle()
        }
        compose.onNodeWithContentDescription(label).assertIsNotFocused()
    }

    private fun showLibrary() =
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                if (visible) LibraryScreen(session, onOpen = {}, focus = app.libraryFocus)
            }
        }

    @Test
    fun `Back to Search lands on the shelf tile that opened the title`() {
        val shelf =
            """{"rowId":"cinemeta:movie:top","title":"Popular Movies","source":"Cinemeta",""" +
                """"state":{"state":"ready"},"tiles":[${tiles(8)}]}"""
        answer("""{"query":"","rows":[],"recent":[],"searchable":2,"start":$shelf}""")
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                if (visible) SearchScreen(session, onOpen = {}, onAddons = {}, focus = app.searchFocus)
            }
        }
        openAndBack("Title 5")
    }

    @Test
    fun `Back to Library lands on the grid tile that opened the title`() {
        answer(library(12))
        showLibrary()
        openAndBack("Title 7")
    }

    @Test
    fun `a profile switch meanwhile forgets the tile, Back lands on nothing of the other profile`() {
        answer(library(12))
        showLibrary()
        open("Title 7") { app.resetProfile(1, home = false) }
        staysUnfocused("Title 7")
    }

    @Test
    fun `a tile gone from the library meanwhile gives the focus to the page`() {
        answer(library(12))
        showLibrary()
        // Title 7 leaves the library while the title page is on top.
        open("Title 7") {
            val seven = """{"id":"tt7","kind":"movie","name":"Title 7","posterShape":"poster"},"""
            val left = library(12).replace(seven, "")
            session.client.onMessage("""{"sub":4,"updates":[$left]}""")
            Snapshot.sendApplyNotifications()
        }
        waitFor("Title 8")
        compose.onNodeWithContentDescription("Title 7").assertDoesNotExist()
        compose.waitUntil(5_000) { compose.onAllNodes(isFocused()).fetchSemanticsNodes().isNotEmpty() }
    }

    @Test
    fun `Back to Calendar lands on the episode that opened the title`() {
        val items =
            (1..4).joinToString(",") {
                """{"itemId":"tt$it","kind":"series","videoId":"tt$it:1:1","name":"Series $it",""" +
                    """"season":1,"episode":1,"title":"Pilot","date":"2026-11-02","watched":false}"""
            }
        answer(
            """{"today":"2026-10-31","days":[{"date":"2026-11-02","items":[$items]}],"pending":0,"failed":[],""" +
                """"noSchedule":[],"series":4}""",
        )
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                if (visible) CalendarScreen(session, onOpen = {}, onDiscover = {}, focus = app.calendarFocus)
            }
        }
        openAndBack("Series 3")
    }
}
