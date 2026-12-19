package app.marquee.ui.tv

import android.os.SystemClock
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.focusTarget
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performKeyPress
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.unit.dp
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.client.saveShot
import app.marquee.core.model.EmptyKind
import app.marquee.core.model.NextEpisode
import app.marquee.core.model.Segment
import app.marquee.core.model.SegmentKind
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import app.marquee.design.MqText
import app.marquee.player.PanelOverPlayer
import app.marquee.player.PlaybackController
import app.marquee.player.SUBTITLE_MENU_TAG
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import android.view.KeyEvent as NativeKeyEvent

/**
 * The TV bar on a remote (plans/player-bar.md section 6): the focus row, the shift's adjust mode and held keys, Back's
 * order, and the way through the subtitle menu (2.2.6). A series, English on (a subtitle that can be timed), paused so the controls
 * stay.
 */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "w960dp-h540dp")
class TvPlayerBarKeysTest {
    @get:Rule
    val compose = createComposeRule()

    private var play = BarPlay()

    /** How often the player was left. */
    private var backs = 0

    /** The screen's versions panel over the player, a focusable stand-in. */
    private var panelOpen by mutableStateOf(false)
    private val panelFocus = FocusRequester()
    private var panelFocused = false
    private var inPip by mutableStateOf(false)
    private val controller get() = play.controller

    @After
    fun stop() = play.close()

    private fun playing(
        focus: Boolean = true,
        /** The screen's panel covers the film while open, as the app's player screen has it. */
        covering: Boolean = false,
        /** Run before the file opens (its first frame). */
        before: () -> Unit = {},
        /** Set after the core's snapshot, which would replace it. */
        setup: () -> Unit = {},
    ) {
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                TvPlayer(controller, false, {}, {}, { _, _ -> }, { backs++ }, versionsOpen = panelOpen)
                if (panelOpen) {
                    Box(
                        Modifier
                            .size(40.dp)
                            .focusRequester(panelFocus)
                            .onFocusChanged { panelFocused = it.isFocused }
                            .focusTarget(),
                    )
                }
                if (covering) PanelOverPlayer(controller, panelOpen, inPip) { MqText("the panel") }
            }
        }
        play.attach { _, check -> compose.waitUntil(10_000) { check() } }
        before()
        compose.runOnIdle { play.player.open() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
        // After the core's snapshot, which names no next episode.
        compose.runOnIdle {
            setup()
            controller.next = NextEpisode("tt1:1:2", "The Second", 1, 2)
            play.english()
            controller.pause()
        }
        compose.waitUntil(10_000) { controller.quickShift != null }
        compose.waitForIdle()
        if (focus) focused().assert(hasContentDescription("Play"))
    }

    private fun focused(): SemanticsNodeInteraction = compose.onNode(isFocused())

    private fun SemanticsNodeInteraction.assert(matcher: androidx.compose.ui.test.SemanticsMatcher) =
        also { assertTrue(matcher.matches(fetchSemanticsNode()), "focus is on ${fetchSemanticsNode().config}") }

    private fun press(key: Key) = focused().performKeyInput { pressKey(key) }

    private val value =
        hasContentDescription("subtitles", substring = true) and
            hasContentDescription("press OK to adjust", substring = true)

    @Test
    fun `the focus row runs Audio, Speed, Versions, the transport, Subtitles, the shift's value, Episodes, Next`() {
        playing()
        // Audio shows once the file lists tracks; this fake lists none.
        press(Key.DirectionLeft)
        focused().assert(hasContentDescription("Back 10 seconds"))
        press(Key.DirectionLeft)
        focused().assert(hasContentDescription("Versions", substring = true))
        press(Key.DirectionLeft)
        focused().assert(hasContentDescription("Speed", substring = true))
        repeat(3) { press(Key.DirectionRight) }
        focused().assert(hasContentDescription("Play"))
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Forward 10 seconds"))
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Subtitles", substring = true))
        press(Key.DirectionRight)
        focused().assert(value)
        // Left and Right on the value move on, as from any control: never trapped without OK.
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Episodes"))
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Next episode, S1:E2 The Second"))
        press(Key.DirectionLeft)
        press(Key.DirectionLeft)
        focused().assert(value)
        press(Key.DirectionLeft)
        focused().assert(hasContentDescription("Subtitles", substring = true))
        // Up from the row goes to the position bar, Down from it to Play.
        press(Key.DirectionUp)
        focused().assert(hasContentDescription("Position"))
        press(Key.DirectionDown)
        focused().assert(hasContentDescription("Play"))
    }

    @Test
    @org.robolectric.annotation.GraphicsMode(org.robolectric.annotation.GraphicsMode.Mode.NATIVE)
    fun `the bar is one row, at most 140 points of the 1080 canvas, with no Trakt mark`() {
        playing(focus = false)
        val root =
            compose
                .onNode(
                    androidx.compose.ui.test
                        .isRoot(),
                ).fetchSemanticsNode()
                .boundsInRoot
        val bar =
            compose
                .onNode(
                    androidx.compose.ui.test
                        .hasTestTag(TV_BAR_TAG),
                ).fetchSemanticsNode()
                .boundsInRoot
        val scrub = compose.onNode(hasContentDescription("Position")).fetchSemanticsNode().boundsInRoot
        // The bar measured from the scrubber row's top to its foot, without the safe area under it.
        val play = compose.onNode(hasContentDescription("Play")).fetchSemanticsNode().boundsInRoot
        val points = (play.bottom - minOf(scrub.top, bar.top)) / root.height * 1080f
        assertTrue(points <= 140f, "the TV bar is $points points tall: $bar, $scrub, $play in $root")
        assertTrue(compose.onAllNodesWithText("Trakt", substring = true).fetchSemanticsNodes().isEmpty())
    }

    /** From Play to the shift's value. */
    private fun toValue() {
        repeat(3) { press(Key.DirectionRight) }
        focused().assert(value)
    }

    @Test
    fun `OK on the value adjusts, Left is earlier, Up leaves adjust mode and keeps the focus, Back leaves it first`() {
        playing()
        toValue()
        press(Key.DirectionCenter)
        press(Key.DirectionLeft)
        compose.onNodeWithText("−0.25 s").assertExists()
        focused().assert(value)
        press(Key.DirectionUp)
        focused().assert(value)
        // Out of adjust mode, Right moves the focus on.
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Episodes"))
        press(Key.DirectionLeft)
        press(Key.DirectionCenter)
        press(Key.DirectionRight)
        compose.onNodeWithText("0.0 s").assertExists()
        // Back leaves adjust mode only: the focus stays and the controls with it.
        press(Key.Back)
        focused().assert(value)
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Episodes"))
        compose.runOnIdle { assertEquals(0L, controller.subtitleDelayMs) }
        // OK leaves adjust mode too, and its release does not enter it again: Right then moves on.
        press(Key.DirectionLeft)
        press(Key.DirectionCenter)
        press(Key.DirectionCenter)
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("Episodes"))
        compose.runOnIdle { assertEquals(0L, controller.subtitleDelayMs) }
    }

    private fun menu() = compose.onAllNodes(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNodes().isNotEmpty()

    /** Opens the subtitle menu by remote from Play: OK on Subtitles. */
    private fun openMenu() {
        repeat(2) { press(Key.DirectionRight) }
        press(Key.DirectionCenter)
        compose.waitUntil(5_000) { menu() }
        compose.waitForIdle()
    }

    @Test
    fun `Reset in the menu's foot puts the timing to 0 and leaves the focus in the menu, never on nothing`() {
        playing()
        compose.runOnIdle { controller.setSubtitleDelay(500) }
        openMenu()
        var steps = 0
        while (!hasContentDescription("Reset, Resets to 0.0 seconds").matches(focused().fetchSemanticsNode()) &&
            steps++ < 10
        ) {
            press(Key.DirectionDown)
        }
        press(Key.DirectionCenter)
        compose.waitForIdle()
        compose.runOnIdle { assertEquals(0L, controller.subtitleDelayMs) }
        compose.onNodeWithContentDescription("Reset, Resets to 0.0 seconds").assertDoesNotExist()
        assertEquals(1, compose.onAllNodes(isFocused()).fetchSemanticsNodes().size, "the focus went nowhere")
        assertTrue(menu())
    }

    @Test
    fun `a held Back hides the controls and stops there, a press of its own leaves`() {
        playing()
        // Held for 1.5 s: before, the repeats went on past the hidden controls and left the player (A8).
        hold(1_500, NativeKeyEvent.KEYCODE_BACK)
        compose.runOnIdle { assertEquals(0, backs, "a held Back left the player") }
        compose.onRoot().performKeyInput { pressKey(Key.Back) }
        compose.waitForIdle()
        compose.runOnIdle { assertEquals(1, backs) }
    }

    @Test
    fun `Back closes the Style row first, the focus back on Style`() {
        playing()
        openMenu()
        compose.onNodeWithText("Style").performClick()
        compose.waitUntil(5_000) { compose.onAllNodesWithText("Size").fetchSemanticsNodes().isNotEmpty() }
        compose.waitForIdle()
        press(Key.Back)
        compose.waitForIdle()
        compose.onNodeWithText("Size").assertDoesNotExist()
        assertTrue(menu(), "Back closed the menu with the Style row")
        focused().assert(hasText("Style"))
    }

    @Test
    fun `a menu opened while Skip shows sits over it, never on it`() {
        playing(focus = false) {
            controller.segments = listOf(Segment(SegmentKind.Intro, 0, 120_000, "TheIntroDB"))
        }
        compose.onNodeWithText("Skip intro").assertExists()
        compose.onNode(hasContentDescription("Subtitles, ", substring = true)).performClick()
        compose.waitUntil(5_000) { menu() }
        compose.waitForIdle()
        val box = compose.onNode(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNode().boundsInRoot
        val skip = compose.onNodeWithText("Skip intro").fetchSemanticsNode().boundsInRoot
        assertTrue(!box.overlaps(skip), "the menu $box meets Skip $skip")
    }

    @Test
    fun `long values never squeeze a pill, Next keeps its round target`() {
        play.close()
        play = BarPlay(english = "English (United Kingdom), for the hard of hearing, with the songs")
        playing(focus = false) {
            controller.versionLabel = "2160p WEB-DL HDR10 Dolby Vision Atmos 7.1 REMUX from the long release name"
        }
        val bar = compose.onNode(hasTestTag(TV_BAR_TAG)).fetchSemanticsNode().boundsInRoot
        val next = compose.onNode(hasContentDescription("Next episode", substring = true)).fetchSemanticsNode()
        val box = next.boundsInRoot
        assertTrue(box.width >= box.height - 1f, "Next is squeezed: $box")
        assertTrue(box.right <= bar.right + 1f, "Next runs past the bar: $box, $bar")
        val targets = compose.onAllNodes(hasClickAction()).fetchSemanticsNodes().map { it.boundsInRoot }
        for (t in targets.filter { it.top >= bar.top - 1f && it.bottom <= bar.bottom + 1f }) {
            assertTrue(t.width >= t.height - 1f, "a squeezed pill: $t")
        }
    }

    /**
     * Right held in adjust mode: a keydown at 0 ms, the remote's repeats every 50 ms, the keyup at [upAt]. The repeats
     * are ignored and the hold keeps its own pace (section 6). [code] holds another key, sent to the window.
     */
    private fun hold(
        upAt: Long,
        code: Int = NativeKeyEvent.KEYCODE_DPAD_RIGHT,
    ) {
        compose.waitForIdle()
        val down = SystemClock.uptimeMillis()

        fun send(
            action: Int,
            at: Long,
            repeat: Int,
        ) = (if (code == NativeKeyEvent.KEYCODE_DPAD_RIGHT) focused() else compose.onRoot()).performKeyPress(
            KeyEvent(NativeKeyEvent(down, down + at, action, code, repeat)),
        )
        compose.mainClock.autoAdvance = false
        send(NativeKeyEvent.ACTION_DOWN, 0, 0)
        var at = 0L
        var repeat = 0
        // Exact steps: the clock's own steps round up to whole frames.
        while (at + 50 < upAt) {
            compose.mainClock.advanceTimeBy(50, ignoreFrameDuration = true)
            at += 50
            send(NativeKeyEvent.ACTION_DOWN, at, ++repeat)
        }
        compose.mainClock.advanceTimeBy(upAt - at, ignoreFrameDuration = true)
        send(NativeKeyEvent.ACTION_UP, upAt, 0)
        compose.mainClock.advanceTimeBy(1_000)
        compose.mainClock.autoAdvance = true
    }

    @Test
    fun `a held key moves exactly 1_0 s when let go at 990 ms, and 0_25 s at 300 ms`() {
        playing()
        toValue()
        press(Key.DirectionCenter)
        hold(990)
        compose.runOnIdle { assertEquals(1_000L, controller.subtitleDelayMs) }
        hold(300)
        compose.runOnIdle { assertEquals(1_250L, controller.subtitleDelayMs) }
    }

    /** The menu over a line on a 1920 by 1080 screen, saved for the eye (android-shots). */
    @Test
    @Config(qualifiers = "w960dp-h540dp-xhdpi")
    @org.robolectric.annotation.GraphicsMode(org.robolectric.annotation.GraphicsMode.Mode.NATIVE)
    fun `the menu sits at the right over the bar, the line left of it`() {
        // Drawn natively the first focus never lands on Play here: the pill is pressed instead of reached by remote.
        playing(focus = false)
        val pill =
            SemanticsMatcher("the Subtitles pill") { node ->
                node.config
                    .getOrNull(SemanticsProperties.ContentDescription)
                    ?.firstOrNull()
                    ?.startsWith("Subtitles, ") == true
            }
        compose.onAllNodes(pill and hasClickAction()).onFirst().performClick()
        compose.waitUntil(5_000) { menu() }
        compose.waitForIdle()
        val root = compose.onRoot().fetchSemanticsNode().boundsInRoot
        val box = compose.onNode(hasTestTag(SUBTITLE_MENU_TAG)).fetchSemanticsNode().boundsInRoot
        assertTrue(
            box.right <= root.right && box.center.x > root.center.x,
            "the menu $box is not at the right of $root",
        )
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "menu-tv-1920x1080")
    }

    @Test
    fun `OK on Subtitles opens the menu on the file on, OK opens a language, Back closes in steps`() {
        playing()
        openMenu()
        val file = hasContentDescription("CAKES, WEB 1080p", substring = true)
        val english = hasContentDescription("English, 1 file")
        val turkish = hasContentDescription("Turkish, Türkçe, 1 file")
        // On the file on, its language open (2.2.6).
        focused().assert(file)
        press(Key.DirectionUp)
        focused().assert(english)
        press(Key.DirectionUp)
        focused().assert(hasContentDescription("Off"))
        // Up from the first row: the search field; OK there would open the keyboard.
        press(Key.DirectionUp)
        focused().assert(hasContentDescription("Search 2 languages"))
        press(Key.DirectionDown)
        press(Key.DirectionDown)
        focused().assert(english)
        // OK on a language closes it, and opens it again.
        press(Key.DirectionCenter)
        compose.waitForIdle()
        compose.onNode(file).assertDoesNotExist()
        press(Key.DirectionCenter)
        compose.waitForIdle()
        compose.onNode(file).assertExists()
        // Opening Turkish closes English; OK on its file turns it on and the menu stays.
        press(Key.DirectionDown)
        press(Key.DirectionDown)
        focused().assert(turkish)
        press(Key.DirectionCenter)
        compose.waitForIdle()
        compose.onNode(file).assertDoesNotExist()
        press(Key.DirectionDown)
        focused().assert(hasContentDescription("Turkish 1", substring = true))
        press(Key.DirectionCenter)
        compose.waitUntil(5_000) { controller.text.any { it.selected && it.language == "tr" } }
        assertTrue(menu(), "a file closed the menu")
        // Down past the list reaches the foot, Left and Right across it.
        var steps = 0
        while (!hasText("All subtitle options").matches(focused().fetchSemanticsNode()) && steps++ < 12) {
            press(
                if (hasText("Style").matches(focused().fetchSemanticsNode())) Key.DirectionRight else Key.DirectionDown,
            )
        }
        focused().assert(hasText("All subtitle options"))
        // Back: the open language first, then the menu, the focus back on Subtitles.
        press(Key.Back)
        compose.waitForIdle()
        assertTrue(menu(), "Back closed the menu with a language open")
        compose.onNodeWithContentDescription("Turkish 1", substring = true).assertDoesNotExist()
        press(Key.Back)
        compose.waitForIdle()
        assertTrue(!menu(), "the menu stayed")
        focused().assert(hasContentDescription("Subtitles", substring = true))
    }

    @Test
    fun `Back on the file on closes its language with the focus on the language, never on nothing`() {
        playing()
        openMenu()
        focused().assert(hasContentDescription("CAKES, WEB 1080p", substring = true))
        press(Key.Back)
        compose.waitForIdle()
        assertTrue(menu(), "Back closed the menu")
        focused().assert(hasContentDescription("English, 1 file"))
        press(Key.DirectionDown)
        focused().assert(hasContentDescription("Turkish, Türkçe, 1 file"))
    }

    @Test
    fun `a start that fails under the open versions panel leaves its focus where it is`() {
        playing()
        compose.runOnIdle { panelOpen = true }
        compose.waitForIdle()
        compose.runOnIdle { panelFocus.requestFocus() }
        compose.waitForIdle()
        assertTrue(panelFocused, "the panel never took the focus")
        // The failure card's way on would take the focus from under the panel.
        compose.runOnIdle { controller.fail(StreamChoiceCopy.emptyLine(EmptyKind.NoSource), EmptyKind.NoSource) {} }
        compose.waitUntil(5_000) { controller.stage == PlaybackController.Stage.Failed }
        compose.waitForIdle()
        assertTrue(panelFocused, "the failure took the focus from the panel")
    }

    @Test
    fun `the open versions panel covers the film, nothing plays it from under there, and closing it lets it play`() {
        playing(covering = true)
        compose.runOnIdle { panelOpen = true }
        compose.waitForIdle()
        // The media session's Play, as a remote's Play key sends it.
        compose.runOnIdle { controller.play() }
        compose.waitForIdle()
        compose.runOnIdle { assertEquals(PlaybackController.Stage.Paused, controller.stage) }
        compose.runOnIdle { panelOpen = false }
        compose.waitForIdle()
        compose.runOnIdle { controller.play() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
    }

    @Test
    fun `the versions panel is never drawn inside picture in picture, and the film stays covered there`() {
        playing(covering = true)
        compose.runOnIdle { panelOpen = true }
        compose.onNodeWithText("the panel").assertExists()
        compose.runOnIdle { inPip = true }
        compose.waitForIdle()
        compose.onNodeWithText("the panel").assertDoesNotExist()
        compose.runOnIdle { assertTrue(controller.covered, "the film is not covered in picture in picture") }
    }

    @Test
    fun `the first frame bringing the controls up under the open versions panel leaves its focus where it is`() {
        playing(focus = false, before = {
            compose.runOnIdle { panelOpen = true }
            compose.waitForIdle()
            compose.runOnIdle { panelFocus.requestFocus() }
            compose.waitForIdle()
            assertTrue(panelFocused, "the panel never took the focus")
        })
        assertTrue(panelFocused, "the controls took the focus from the panel")
    }

    @Test
    fun `a long file name with no badges takes the row's width, never cut at its half`() {
        playing()
        openMenu()
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 file").performClick()
        compose.waitForIdle()
        val row = compose.onNode(hasContentDescription("Turkish 1 Sintel", substring = true)).fetchSemanticsNode()
        val name =
            compose
                .onNode(hasText("Turkish 1 Sintel", substring = true), useUnmergedTree = true)
                .fetchSemanticsNode()
        assertTrue(
            name.boundsInRoot.width > row.boundsInRoot.width * 0.6f,
            "the name is ${name.boundsInRoot} in ${row.boundsInRoot}",
        )
    }

    /**
     * The open versions panel takes the bar away (play, the pills, Earlier, the time), which drew through its glass
     * and met its foot (the Pixel re-walk); closing it brings the bar back. Saved for the eye (android-shots).
     */
    @Test
    @Config(qualifiers = "w960dp-h540dp-xhdpi")
    @org.robolectric.annotation.GraphicsMode(org.robolectric.annotation.GraphicsMode.Mode.NATIVE)
    fun `the open versions panel takes the bar away, and closing it brings the bar back`() {
        playing(focus = false)
        compose.onNode(hasTestTag(TV_BAR_TAG)).assertExists()
        compose.runOnIdle { panelOpen = true }
        compose.waitForIdle()
        compose.onNode(hasTestTag(TV_BAR_TAG)).assertDoesNotExist()
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "player-tv-panel-open")
        compose.runOnIdle { panelOpen = false }
        compose.waitForIdle()
        compose.onNode(hasTestTag(TV_BAR_TAG)).assertExists()
    }
}
