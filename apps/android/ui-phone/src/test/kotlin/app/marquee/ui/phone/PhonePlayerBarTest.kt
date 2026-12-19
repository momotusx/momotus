package app.marquee.ui.phone

import android.view.View
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.media3.common.text.Cue
import androidx.media3.ui.SubtitleView
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.client.saveShot
import app.marquee.core.model.EmptyKind
import app.marquee.core.model.NextEpisode
import app.marquee.core.model.Segment
import app.marquee.core.model.SegmentKind
import app.marquee.core.model.SubtitleSize
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import app.marquee.player.PlaybackController
import app.marquee.player.SHIFT_TAG
import app.marquee.player.SUBTITLE_MENU_TAG
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * The phone's bar (plans/player-bar.md, L2): what left it, the quick shift, the subtitle menu (2.2), Next. Landscape at the
 * Pixel's 891 by 411 dp.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "w891dp-h411dp")
class PhonePlayerBarTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var play = BarPlay()
    private val controller get() = play.controller
    private val sizes = mutableListOf<SubtitleSize>()
    private val positions = mutableListOf<Int>()
    private val nexts = mutableListOf<String>()

    /** The app's versions panel open over the player. */
    private var versionsOpen by mutableStateOf(false)

    @After
    fun stop() = play.close()

    /** Playing a series at one minute in, its controls up. */
    private fun playing(
        trakt: String = "off",
        /** Set after the core's snapshot, which would replace it. */
        setup: () -> Unit = {},
    ) {
        play.close()
        play = BarPlay(trakt)
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhonePlayer(
                    controller,
                    false,
                    false,
                    {},
                    {},
                    { next, _ -> nexts += next.videoId },
                    {},
                    {},
                    onSubtitleSize = { sizes += it },
                    onSubtitlePosition = { positions += it },
                    versionsOpen = versionsOpen,
                )
            }
        }
        play.attach { _, check -> compose.waitUntil(10_000) { check() } }
        compose.runOnIdle { play.player.open() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
        // Paused, so the controls stay up through the test.
        compose.runOnIdle {
            setup()
            controller.pause()
        }
        compose.waitForIdle()
    }

    private fun shows(description: String) =
        compose.onAllNodesWithContentDescription(description, substring = true).fetchSemanticsNodes().isNotEmpty()

    private fun back() = compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }

    private fun shift() = compose.onAllNodes(hasTestTag(SHIFT_TAG)).fetchSemanticsNodes().size

    @Test
    fun `sideways the open versions panel takes the bar away, so nothing of it meets the panel's foot`() {
        playing()
        compose.onNode(hasTestTag(BAR_TAG)).assertExists()
        compose.runOnIdle { versionsOpen = true }
        compose.waitForIdle()
        compose.onNode(hasTestTag(BAR_TAG)).assertDoesNotExist()
        compose.runOnIdle { versionsOpen = false }
        compose.waitForIdle()
        compose.onNode(hasTestTag(BAR_TAG)).assertExists()
    }

    @Test
    fun `no Trakt mark or pill, no volume and no More stay in the player`() {
        playing(trakt = "on")
        for (gone in listOf("Trakt", "Mute", "Volume")) assertTrue(!shows(gone), "$gone is still in the player")
        assertEquals(0, compose.onAllNodesWithText("Trakt", substring = true).fetchSemanticsNodes().size)
        assertTrue(!shows("More"), "a More button is on the bar")
    }

    @Test
    fun `the shift shows only while a subtitle that can be timed is on, steps 0_25 s, held faster, and resets`() {
        playing()
        assertEquals(0, shift(), "the shift showed with subtitles off")
        compose.runOnIdle { play.english() }
        compose.waitUntil(10_000) { shift() == 1 }
        compose.onNodeWithContentDescription("Subtitles later").performClick()
        compose.onNodeWithText("+0.25 s").assertExists()
        compose.onNodeWithContentDescription("Subtitles earlier").performClick()
        compose.onNodeWithContentDescription("Subtitles earlier").performClick()
        compose.onNodeWithText("−0.25 s").assertExists()
        // Held 2 s: ticks from 400 ms every 150 ms, growing each second, 4.5 s in all (D2).
        compose.mainClock.autoAdvance = false
        compose.onNodeWithContentDescription("Subtitles later").performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(2_000)
        compose.onNodeWithContentDescription("Subtitles later").performTouchInput { up() }
        compose.mainClock.advanceTimeBy(500)
        compose.mainClock.autoAdvance = true
        compose.onNodeWithText("+4.25 s").assertExists()
        compose.runOnIdle { assertEquals(4_250L, controller.subtitleDelayMs) }
        // A press on the value puts it back.
        compose
            .onNode(hasContentDescription("+4.25 s, subtitles later, press to reset"))
            .performClick()
        compose.onNodeWithText("0.0 s").assertExists()
        // Off: the shift goes.
        compose.runOnIdle { controller.selectText("off") }
        compose.waitUntil(5_000) { shift() == 0 }
    }

    private fun menu() = compose.onAllNodes(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNodes().isNotEmpty()

    private fun openMenu() {
        compose.onNodeWithContentDescription("Subtitles, Off, 2 languages").performClick()
        compose.waitForIdle()
        assertTrue(menu(), "the menu did not open")
    }

    @Test
    fun `Subtitles opens the menu, Back closes Style, then the open language, then the menu`() {
        playing()
        openMenu()
        // Search, Off, then every language; nothing on, so none is open.
        compose.onNodeWithContentDescription("Search 2 languages").assertExists()
        compose.onNodeWithContentDescription("Off").assertExists()
        compose.onNodeWithContentDescription("English, 1 file").assertExists()
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 file").assertExists()
        compose.onNodeWithText("All subtitle options").assertExists()
        compose.onNodeWithText("Style").performClick()
        compose.onNodeWithText("Size").assertExists()
        compose.onNodeWithContentDescription("Larger").performClick()
        compose.onNodeWithContentDescription("Higher").performClick()
        // The look is Settings' now: the Style row has no Background (2.1.5).
        compose.onNodeWithText("Outline").assertDoesNotExist()
        compose.runOnIdle {
            assertEquals(listOf(SubtitleSize.Large), sizes)
            assertEquals(listOf(12), positions)
        }
        // A short menu scrolls as one, Style's rows in sight: the list is scrolled back to.
        compose.onNodeWithContentDescription("English, 1 file").performScrollTo().performClick()
        compose.onNodeWithContentDescription("CAKES, WEB 1080p", substring = true).assertExists()
        back()
        compose.waitForIdle()
        compose.onNodeWithText("Size").assertDoesNotExist()
        compose.onNodeWithContentDescription("CAKES, WEB 1080p", substring = true).assertExists()
        back()
        compose.waitForIdle()
        compose.onNodeWithContentDescription("CAKES, WEB 1080p", substring = true).assertDoesNotExist()
        assertTrue(menu(), "Back closed the menu with a language open")
        back()
        compose.waitForIdle()
        assertTrue(!menu(), "the menu stayed")
        compose.onNodeWithContentDescription("Back 10 seconds").assertExists()
    }

    /** A small phone across (640 dp): the menu stays whole on screen, its list scrolling inside it. */
    @Test
    @Config(qualifiers = "w640dp-h360dp")
    fun `the menu stays on screen on a small phone, the full height at the right, the bar's left half in sight`() {
        playing()
        openMenu()
        compose.onNodeWithContentDescription("English, 1 file").performClick()
        compose.waitForIdle()
        val root = compose.onRoot().fetchSemanticsNode().boundsInRoot
        val box = compose.onNode(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNode().boundsInRoot
        val speed = compose.onNodeWithContentDescription("Speed", substring = true).fetchSemanticsNode().boundsInRoot
        assertTrue(
            box.left >= root.left && box.right <= root.right && box.top >= root.top && box.bottom <= root.bottom,
            "$box in $root",
        )
        // It grows from the screen's foot, over the bar, as tall as its rows need up to the full height.
        assertTrue(root.bottom - box.bottom <= root.height * 0.1f, "the menu $box does not sit at the foot of $root")
        assertTrue(speed.right <= box.left, "the menu covers the bar's left half: $box, $speed")
        compose.onNodeWithText("All subtitle options").assertExists()
    }

    private fun findSubtitles(): SubtitleView {
        fun find(view: View): SubtitleView? =
            view as? SubtitleView ?: (view as? ViewGroup)?.let { group ->
                (0 until group.childCount).firstNotNullOfOrNull { find(group.getChildAt(it)) }
            }
        return requireNotNull(find(compose.activity.window.decorView)) { "no subtitle view" }
    }

    /** The cues the subtitle view draws now. */
    @Suppress("UNCHECKED_CAST")
    private fun drawn(): List<Cue> =
        SubtitleView::class.java
            .getDeclaredField("cues")
            .apply { isAccessible = true }
            .get(findSubtitles()) as List<Cue>

    /** Where the subtitle view sits in the window: its lines are drawn inside it. */
    private fun subtitleView(): Rect {
        val view = findSubtitles()
        val at = IntArray(2).also(view::getLocationInWindow)
        return Rect(at[0].toFloat(), at[1].toFloat(), (at[0] + view.width).toFloat(), (at[1] + view.height).toFloat())
    }

    /** English's file on, its language open, Style open, and a line on screen. */
    private fun menuWithStyle() {
        openMenu()
        compose.onNodeWithContentDescription("English, 1 file").performClick()
        compose.onNodeWithContentDescription("CAKES, WEB 1080p", substring = true).performClick()
        compose.waitUntil(5_000) { controller.subtitleOn }
        compose.onNodeWithText("Style").performClick()
        compose.runOnIdle { play.player.say("You're a fool for traveling alone\nso completely unprepared") }
        compose.waitForIdle()
        compose.onNodeWithText("Size").assertExists()
        assertTrue(drawn().isNotEmpty(), "no line on screen")
    }

    /** Sideways (844 by 390), saved for the eye (android-shots): the menu at the right over the bar. */
    @Test
    @Config(qualifiers = "w844dp-h390dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `sideways the menu keeps to the right, the picture behind it at full size`() {
        playing()
        menuWithStyle()
        val root = compose.onRoot().fetchSemanticsNode().boundsInWindow
        val menu = compose.onNode(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNode().boundsInWindow
        assertTrue(menu.center.x > root.center.x, "the menu $menu is not at the right of $root")
        // To the screen's edge: none of the bar's pills under it shows below it.
        assertEquals(root.bottom, menu.bottom, 1f)
        // Picture in picture gives way, as it would sit over the menu's search.
        assertTrue(
            compose.onAllNodesWithContentDescription("Picture in picture").fetchSemanticsNodes().isEmpty(),
            "Picture in picture shows over the menu",
        )
        assertEquals(root.height, subtitleView().height, 1f)
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "menu-phone-844x390")
    }

    /**
     * Upright (2.2): the menu is a sheet across the foot, at most half the screen, and the picture moves above it, so
     * the line stays in sight while Style is open. Saved for the eye (android-shots).
     */
    @Test
    @Config(qualifiers = "w390dp-h844dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `upright the menu is a sheet over the lower half at most, the picture and its line above it`() {
        playing()
        menuWithStyle()
        val root = compose.onRoot().fetchSemanticsNode().boundsInWindow
        val menu = compose.onNode(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNode().boundsInWindow
        val density = compose.activity.resources.displayMetrics.density
        assertTrue(menu.height <= root.height / 2, "the sheet $menu is over half of $root")
        assertTrue(menu.width >= root.width - 24 * density, "the sheet $menu does not span $root")
        assertTrue(menu.bottom >= root.bottom - 24 * density, "the sheet $menu is not at the foot of $root")
        val picture = subtitleView()
        assertTrue(picture.bottom <= menu.top + 1, "the picture $picture reaches under the sheet $menu")
        assertTrue(picture.top <= root.top + 1, "the picture $picture is not at the top")
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "menu-phone-390x844")
        // A tap on the picture closes the sheet, and the picture fills the screen again.
        compose.onRoot().performTouchInput { click(Offset(centerX, height * 0.2f)) }
        // Past the double tap's wait, when a single tap counts.
        compose.mainClock.advanceTimeBy(600)
        compose.waitForIdle()
        assertTrue(!menu(), "the sheet stayed")
        assertEquals(root.height, subtitleView().height, 1f)
    }

    @Test
    fun `a file turns its language on and the menu stays, the search finds one language and opens it`() {
        playing()
        openMenu()
        compose.onNodeWithContentDescription("English, 1 file").performClick()
        compose.onNodeWithContentDescription("CAKES, WEB 1080p", substring = true).performClick()
        compose.waitUntil(5_000) { controller.subtitleOn }
        compose.waitForIdle()
        assertTrue(menu(), "picking a file closed the menu")
        // Its file shows the check, and the timing stepper is in the foot now.
        compose.onNode(hasContentDescription("CAKES, WEB 1080p", substring = true) and isSelected()).assertExists()
        assertTrue(compose.onAllNodesWithText("Timing").fetchSemanticsNodes().isNotEmpty(), "no timing in the foot")
        // A search with one result opens it; one with none says so.
        compose.onNodeWithContentDescription("English, 1 file").performClick()
        compose.onNodeWithContentDescription("Search 2 languages").performTextInput("türk")
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 file").assertExists()
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertExists()
        compose.onNodeWithContentDescription("English, 1 file").assertDoesNotExist()
        compose.onNodeWithContentDescription("Search 2 languages").performTextClearance()
        compose.onNodeWithContentDescription("Search 2 languages").performTextInput("xyz")
        compose.onNodeWithText("No language matches").assertExists()
    }

    @Test
    fun `a search's one result opens once, a tap closes it and it stays closed until the search changes`() {
        playing()
        openMenu()
        compose.onNodeWithContentDescription("Search 2 languages").performTextInput("tür")
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertExists()
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 file").performClick()
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertDoesNotExist()
        // A changed search opens its one result again.
        compose.onNodeWithContentDescription("Search 2 languages").performTextInput("k")
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertExists()
    }

    @Test
    fun `Back clears the search first, so the one language it opened closes, then Back closes the menu`() {
        playing()
        openMenu()
        compose.onNodeWithContentDescription("Search 2 languages").performTextInput("türk")
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertExists()
        back()
        compose.waitForIdle()
        assertTrue(menu(), "Back closed the menu with a search typed")
        compose.onNodeWithContentDescription("English, 1 file").assertExists()
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertDoesNotExist()
        back()
        compose.waitForIdle()
        assertTrue(!menu(), "the menu stayed")
    }

    @Test
    fun `the menu's rows are 48 dp at least, the least a finger is given`() {
        playing()
        openMenu()
        val density = compose.activity.resources.displayMetrics.density
        for (row in listOf("Off", "English, 1 file", "Turkish, Türkçe, 1 file")) {
            val height =
                compose
                    .onNodeWithContentDescription(row)
                    .fetchSemanticsNode()
                    .boundsInRoot.height
            assertTrue(height >= 48 * density - 1, "$row is ${height / density} dp tall")
        }
    }

    @Test
    @Config(qualifiers = "w390dp-h844dp")
    fun `upright, a start that fails under the menu gives the picture its full height again`() {
        playing()
        openMenu()
        assertTrue(
            subtitleView().height < compose
                .onRoot()
                .fetchSemanticsNode()
                .boundsInWindow.height / 2 + 2,
        )
        // The controls go with the failure, and the menu with them: no sheet is left to make room for.
        compose.runOnIdle { controller.fail(StreamChoiceCopy.emptyLine(EmptyKind.NoSource), EmptyKind.NoSource) {} }
        compose.waitUntil(5_000) { controller.stage == PlaybackController.Stage.Failed }
        compose.waitForIdle()
        assertEquals(
            compose
                .onRoot()
                .fetchSemanticsNode()
                .boundsInWindow.height,
            subtitleView().height,
            1f,
        )
    }

    @Test
    fun `All subtitle options opens the full picker and closes the menu`() {
        playing()
        openMenu()
        compose.onNodeWithText("All subtitle options").performClick()
        compose.waitForIdle()
        assertTrue(!menu(), "the menu stayed under the picker")
        compose.onNodeWithContentDescription(app.marquee.player.SEARCH_LANGUAGES).assertExists()
    }

    @Test
    fun `a tap outside an open menu only closes it, the controls stay and nothing seeks`() {
        playing()
        openMenu()
        compose.onRoot().performTouchInput { click(Offset(width * 0.25f, height * 0.3f)) }
        // Past the double tap's wait, when a single tap counts.
        compose.mainClock.advanceTimeBy(600)
        compose.waitForIdle()
        assertTrue(!menu(), "the menu stayed")
        compose.onNodeWithContentDescription("Back 10 seconds").assertExists()
        compose.runOnIdle { assertEquals(60_000L, play.player.currentPosition) }
        // The transport in the middle gives way to the menu, which would meet it, and comes back with it closed.
        openMenu()
        for (gone in listOf("Play", "Back 10 seconds", "Forward 10 seconds")) {
            assertTrue(compose.onAllNodesWithContentDescription(gone).fetchSemanticsNodes().isEmpty(), "$gone shows")
        }
        back()
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Play").assertExists()
    }

    @Test
    fun `a menu opened while Skip shows sits over it, never on it`() {
        playing { controller.segments = listOf(Segment(SegmentKind.Intro, 0, 120_000, "TheIntroDB")) }
        compose.onNodeWithText("Skip intro").assertExists()
        openMenu()
        val strip = compose.onNode(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNode().boundsInRoot
        val skip = compose.onNodeWithText("Skip intro").fetchSemanticsNode().boundsInRoot
        assertTrue(!strip.overlaps(skip), "the menu $strip meets Skip $skip")
    }

    @Test
    fun `Next shows only with a next episode, plays it, and Up Next coming closes an open menu`() {
        playing()
        assertTrue(!shows("Next episode"))
        compose.runOnIdle {
            controller.next = NextEpisode("tt1:1:2", "The Second", 1, 2)
            controller.durationMs = 600_000
        }
        compose.onNodeWithContentDescription("Next episode, S1:E2 The Second").performClick()
        compose.runOnIdle { assertEquals(listOf("tt1:1:2"), nexts) }
        openMenu()
        compose.runOnIdle { controller.seekTo(590_000) }
        compose.waitUntil(5_000) { !menu() }
    }
}
