package app.marquee.ui.phone

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.doubleClick
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.model.SubtitleLayout
import app.marquee.core.model.SubtitleSize
import app.marquee.core.model.SubtitleTiming
import app.marquee.core.views.PlaybackView
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import app.marquee.player.LOADING_TAG
import app.marquee.player.LineTiming
import app.marquee.player.PhoneSubtitleSheet
import app.marquee.player.PlaybackController
import app.marquee.player.SEARCH_LANGUAGES
import app.marquee.player.SUBTITLE_SHEET_TAG
import app.marquee.player.SecondLine
import app.marquee.player.TrackChoice
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.Executors
import kotlin.coroutines.CoroutineContext
import kotlin.math.abs
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * The phone's subtitle sheet and loading screen (plans/player-polish.md 1.2 and 2.4): languages first, a level per
 * language, a full-height sheet over the landscape player; the loading screen alone with Back until the picture.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "w844dp-h390dp")
class PhoneSubtitleSheetTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val main =
        object : CoroutineDispatcher() {
            private val handler = Handler(Looper.getMainLooper())

            override fun dispatch(
                context: CoroutineContext,
                block: Runnable,
            ) {
                handler.post(block)
            }
        }
    private val scope = CoroutineScope(SupervisorJob() + main)
    private val player = PlayingPlayer()
    private val controller = PlaybackController(player, scope, "Sintel", null, null, SystemClock.elapsedRealtime())

    private val executor = Executors.newSingleThreadExecutor { Thread(it, "test-core") }
    private val client = CoreClient(executor.asCoroutineDispatcher())

    /** The core's playback view, ready with a stream, as a scripted core answers its subscribe; [again] after the first. */
    private fun readyView(
        snapshot: String = READY,
        again: String = snapshot,
    ): PlaybackView {
        var subscribes = 0
        client.attach { text ->
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val result =
                if (msg["op"]?.jsonPrimitive?.content ==
                    "subscribe"
                ) {
                    """{"sub":${7 + subscribes},"snapshot":${if (subscribes++ == 0) snapshot else again}}"""
                } else {
                    "{}"
                }
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        return PlaybackView(client, scope, JsonObject(emptyMap())).also { it.open() }
    }

    @After
    fun stop() {
        controller.release()
        scope.cancel()
        client.close()
        executor.shutdownNow()
    }

    private val rows =
        listOf(
            TrackChoice("off", "Off"),
            TrackChoice("late:en1", "CAKES, WEB 1080p", null, section = "English", language = "en"),
            TrackChoice(
                "late:en2",
                "FLUX, WEB-DL 1080p",
                null,
                section = "English",
                language = "en",
                fits = true,
            ),
            TrackChoice(
                "late:tr",
                "Turkish 1",
                section = "Turkish",
                language = "tr",
                nativeName = "Türkçe",
                selected = true,
            ),
            TrackChoice("0:0", "English", "In the file", section = "English", language = "en", inFile = true),
        )

    @Test
    fun `a language turns its best option on, its chevron opens its options, Languages comes back`() {
        val picks = mutableListOf<String>()
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                var opened by remember { mutableStateOf<String?>(null) }
                PhoneSubtitleSheet(
                    rows,
                    opened,
                    { opened = it },
                    onPick = { picks += it },
                    onDone = {},
                    modifier = Modifier.width(420.dp).fillMaxHeight(),
                )
            }
        }
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 option").assertIsSelected()
        compose.onNodeWithContentDescription("English, 3 options").performClick()
        compose.runOnIdle { assertEquals(listOf("0:0"), picks, "the file's own English: it always fits the file") }
        compose.onNodeWithContentDescription("English options").performClick()
        // The options level: the file's track first, then the core's, the match named.
        compose.onNodeWithContentDescription("English, In the file").assertExists()
        compose.onNodeWithContentDescription("FLUX, WEB-DL 1080p, Same release group").performClick()
        compose.runOnIdle { assertEquals(listOf("0:0", "late:en2"), picks) }
        compose.onNodeWithContentDescription("Back to languages").performClick()
        compose.onNodeWithContentDescription("Off").assertExists()
        compose.onNodeWithContentDescription(SEARCH_LANGUAGES).performTextInput("tür")
        compose.waitForIdle()
        assertEquals(
            0,
            compose.onAllNodesWithContentDescription("English", substring = true).fetchSemanticsNodes().size,
        )
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 option").assertExists()
        // Into Turkish and back: the search is as it was.
        compose.onNodeWithContentDescription("Turkish options").performClick()
        compose.onNodeWithContentDescription("Back to languages").performClick()
        compose.onNode(hasContentDescription(SEARCH_LANGUAGES) and hasText("tür")).assertExists()
        assertEquals(
            0,
            compose.onAllNodesWithContentDescription("English", substring = true).fetchSemanticsNodes().size,
        )
    }

    @Test
    fun `the system Back steps out of a language's options first, then closes the sheet, then leaves`() {
        var left = 0
        compose.setContent {
            MarqueeTheme(Form.Phone) { PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, { left++ }) }
        }
        compose.runOnIdle { controller.attach(readyView(WITH_SUBTITLES)) }
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            controller.stage == PlaybackController.Stage.Buffering
        }
        compose.runOnIdle { player.open() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
        compose.onNodeWithContentDescription("Subtitles, Off, 2 languages").performClick()
        compose.onNodeWithText("All subtitle options").performClick()
        compose.onNodeWithContentDescription("Turkish options").performClick()
        compose.onNodeWithContentDescription("Back to languages").assertExists()
        compose.onNodeWithContentDescription("Turkish 1").assertExists()
        val back = { compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() } }
        back()
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Back to languages").assertDoesNotExist()
        compose.onNodeWithContentDescription("Turkish, Türkçe, 1 option").assertExists()
        assertEquals(0, left)
        back()
        compose.waitForIdle()
        compose.onNodeWithTag(SUBTITLE_SHEET_TAG).assertDoesNotExist()
        assertEquals(0, left)
        back()
        compose.runOnIdle { assertEquals(1, left, "then the player is left") }
    }

    @Test
    fun `the delay steps a tenth of a second a press, 0_3 s a tick while held, and Reset or the delay puts it to 0`() {
        val delays = mutableListOf<Long>()
        var delay by mutableStateOf(300L)
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhoneSubtitleSheet(
                    rows,
                    "en",
                    {},
                    onPick = {},
                    onDone = {},
                    modifier = Modifier.width(420.dp).fillMaxHeight(),
                    timing = LineTiming(delay),
                    onDelay = {
                        delays += it
                        delay = it
                    },
                    onReset = { delay = 0L },
                )
            }
        }
        compose.onNodeWithText("+0.3 s").assertExists()
        compose.onNodeWithContentDescription("Plus 0.1 seconds").performClick()
        compose.onNodeWithText("+0.4 s").assertExists()
        compose.runOnIdle { assertEquals(listOf(400L), delays) }
        // Held for a second: no step at the press, then 0.3 s a tick every 100 ms from 350 ms, none at the release.
        compose.mainClock.autoAdvance = false
        compose.onNodeWithContentDescription("Minus 0.1 seconds").performTouchInput { down(center) }
        compose.mainClock.advanceTimeBy(1_000)
        compose.onNodeWithContentDescription("Minus 0.1 seconds").performTouchInput { up() }
        compose.mainClock.advanceTimeBy(1_000)
        compose.mainClock.autoAdvance = true
        val held = delays.drop(1)
        assertEquals(7, held.size, "repeats while held: $held")
        assertEquals((1..held.size).map { 400L - 300L * it }, held)
        // Reset shows while the delay is not 0, and puts it back.
        compose.onNodeWithContentDescription("Reset, Resets to 0.0 seconds").performClick()
        compose.onNodeWithText("0.0 s").assertExists()
        compose.onNodeWithContentDescription("Reset, Resets to 0.0 seconds").assertDoesNotExist()
        // The delay itself resets it too.
        compose.onNodeWithContentDescription("Plus 0.1 seconds").performClick()
        compose.onNodeWithText("+0.1 s").assertExists()
        compose.onNodeWithContentDescription("Timing").performClick()
        compose.onNodeWithText("0.0 s").assertExists()
    }

    @Test
    fun `at its automatic timing the delay has a quiet line with Use original timing, and Reset goes back to it`() {
        val auto = SubtitleTiming(ratio = 1f, offsetMs = 1_950)
        var line by mutableStateOf(LineTiming(1_950, 1f, auto))
        var originals = 0
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhoneSubtitleSheet(
                    rows,
                    "en",
                    {},
                    onPick = {},
                    onDone = {},
                    modifier = Modifier.width(420.dp).fillMaxHeight(),
                    timing = line,
                    onDelay = { line = line.copy(delayMs = it) },
                    onReset = { line = LineTiming(1_950, 1f, auto) },
                    onOriginal = {
                        originals++
                        line = LineTiming(0, 1f, auto)
                    },
                )
            }
        }
        compose.onNodeWithText("+1.95 s").assertExists()
        compose.onNodeWithText("Timing adjusted to this video").assertExists()
        compose.onNodeWithContentDescription("Reset, Resets to the automatic timing").assertDoesNotExist()
        // At the rest a press on the delay does nothing.
        compose.onNodeWithContentDescription("Timing").performClick()
        compose.onNodeWithText("+1.95 s").assertExists()
        // On a landscape phone it sits below the fold; the tuning foot scrolls, so all of its 48 dp come into view.
        val original = compose.onNodeWithText("Use original timing").performScrollTo()
        val shown = original.fetchSemanticsNode().boundsInRoot
        assertTrue(shown.height >= 48 * compose.activity.resources.displayMetrics.density - 1f, "clipped: $shown")
        original.performClick()
        compose.runOnIdle { assertEquals(1, originals) }
        compose.onNodeWithText("0.0 s").assertExists()
        compose.onNodeWithText("Timing adjusted to this video").assertDoesNotExist()
        // Away from the rest, a press moves it off and Reset brings back the automatic timing and its line.
        compose.onNodeWithContentDescription("Reset, Resets to the automatic timing").performClick()
        compose.onNodeWithText("+1.95 s").assertExists()
        compose.onNodeWithText("Timing adjusted to this video").assertExists()
    }

    @Test
    fun `a language's options end with the profile's subtitle size, stepped by Smaller and Larger`() {
        val sizes = mutableListOf<SubtitleSize>()
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhoneSubtitleSheet(
                    rows,
                    "en",
                    {},
                    onPick = {},
                    onDone = {},
                    modifier = Modifier.width(420.dp).fillMaxHeight(),
                    textSize = SubtitleSize.Large,
                    onSize = { sizes += it },
                )
            }
        }
        compose.onNodeWithText("Size").assertExists()
        compose.onNodeWithText("125%").assertExists()
        compose.onNodeWithText("Larger").performClick()
        compose.onNodeWithText("Smaller").performClick()
        compose.runOnIdle { assertEquals(listOf(SubtitleSize.ExtraLarge, SubtitleSize.Medium), sizes) }
    }

    @Test
    fun `All subtitle options opens a full-height sheet at the right of the player, Back closes it`() {
        compose.setContent {
            MarqueeTheme(
                Form.Phone,
            ) { PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, {}) }
        }
        compose.runOnIdle { player.open() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
        // Subtitles opens its menu; All subtitle options there opens the full picker (2.2.4).
        compose.onNodeWithContentDescription("Subtitles", substring = true).performClick()
        compose.onNodeWithText("All subtitle options").performClick()
        val root = compose.onRoot().fetchSemanticsNode().boundsInRoot
        val sheet = compose.onNodeWithTag(SUBTITLE_SHEET_TAG).fetchSemanticsNode().boundsInRoot
        val density = compose.activity.resources.displayMetrics.density
        assertTrue(
            abs(sheet.height - (root.height - 24 * density)) < 2f,
            "full height but the 12 dp margins: $sheet in $root",
        )
        assertTrue(
            sheet.right > root.width * 0.9f && sheet.width <= 420 * density + 1f,
            "at the right, 420 dp at most: $sheet",
        )
        compose.activity.onBackPressedDispatcher.onBackPressed()
        compose.waitForIdle()
        compose.onNodeWithTag(SUBTITLE_SHEET_TAG).assertDoesNotExist()
    }

    @Test
    fun `while the first source buffers the loading screen stays alone, with no controls over it`() {
        compose.setContent {
            MarqueeTheme(
                Form.Phone,
            ) { PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, {}) }
        }
        compose.runOnIdle { controller.attach(readyView()) }
        // The core answers on its own thread and the controller follows on the main looper: both are let run here.
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            controller.stage == PlaybackController.Stage.Buffering
        }
        compose.waitForIdle()
        compose.onNodeWithTag(LOADING_TAG).assertExists()
        assertEquals(0, compose.onAllNodesWithContentDescription("Back 10 seconds").fetchSemanticsNodes().size)
        compose.onNodeWithContentDescription("Back").assertExists()
        // A tap never hides Back, a double tap never seeks the start point.
        compose.onRoot().performTouchInput { click(center) }
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Back").assertExists()
        compose.onRoot().performTouchInput { doubleClick(centerLeft + Offset(40f, 0f)) }
        compose.runOnIdle { assertEquals(60_000L, player.currentPosition) }
        compose.onNodeWithContentDescription("Back").assertExists()
    }

    @Test
    fun `a source that starts again after the controls hid shows its loading screen with Back`() {
        compose.setContent {
            MarqueeTheme(Form.Phone) { PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, {}) }
        }
        compose.runOnIdle { controller.attach(readyView(again = READY.replace("7780", "7790"))) }
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            controller.stage == PlaybackController.Stage.Buffering
        }
        compose.runOnIdle { player.open() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
        // The controls hide after four seconds of play, Back with them.
        compose.waitUntil(10_000) { compose.onAllNodesWithContentDescription("Back").fetchSemanticsNodes().isEmpty() }
        // The stream server moved: the play opens again at its new address, from the loading screen.
        compose.runOnIdle { controller.serverMoved() }
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            controller.starting && controller.stage == PlaybackController.Stage.Buffering
        }
        compose.waitForIdle()
        compose.onNodeWithTag(LOADING_TAG).assertExists()
        compose.onNodeWithContentDescription("Back").assertExists()
    }

    @Test
    fun `until the first frame the loading screen shows with Back alone, then the picture takes over`() {
        controller.showStatus("Starting 1080p, 1.5 GB from Torrentio")
        compose.setContent {
            MarqueeTheme(
                Form.Phone,
            ) { PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, {}) }
        }
        compose.onNodeWithTag(LOADING_TAG).assertExists()
        compose.onNodeWithContentDescription("Back").assertExists()
        compose.onNodeWithContentDescription("Loading Sintel").assertExists()
        compose.onNodeWithText("Starting 1080p, 1.5 GB from Torrentio").assertExists()
        // No title bar words, no transport, no options: nothing to scrub before there is a picture.
        assertEquals(0, compose.onAllNodesWithContentDescription("Back 10 seconds").fetchSemanticsNodes().size)
        compose.onNodeWithText("Sintel").assertDoesNotExist()
        compose.runOnIdle { player.open() }
        compose.waitUntil(10_000) { controller.stage == PlaybackController.Stage.Playing }
        compose.waitForIdle()
        compose.onNodeWithTag(LOADING_TAG).assertDoesNotExist()
        compose.onNodeWithText("Sintel").assertExists()
    }

    // The second line (plans/dual-subtitles.md 5.1, 5.2).

    @Test
    fun `the First line and Second line switch, the Spoken language row and the other line's language taken`() {
        val picks = mutableListOf<String>()
        val second = mutableListOf<String>()
        var spoken = 0
        val pauses = mutableListOf<Boolean>()
        val line =
            SecondLine(
                rows =
                    listOf(
                        TrackChoice("off", "Off"),
                        TrackChoice(
                            "late:en1",
                            "CAKES, WEB 1080p",
                            null,
                            selected = true,
                            section = "English",
                            language = "en",
                        ),
                        TrackChoice(
                            "late:tr",
                            "Turkish 1",
                            section = "Turkish",
                            language = "tr",
                            nativeName = "Türkçe",
                        ),
                    ),
                firstKey = "tr",
                secondKey = "en",
                spoken = "fr",
                spokenOn = false,
                pending = false,
                timing = LineTiming(0L),
                layout = SubtitleLayout.Stacked,
                onPause = false,
                onPick = { second += it },
                onSpoken = { spoken++ },
                onDelay = {},
                onLayout = {},
                onPauseChange = { pauses += it },
            )
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                var opened by remember { mutableStateOf<String?>(null) }
                var tab by remember { mutableStateOf(false) }
                PhoneSubtitleSheet(
                    rows,
                    opened,
                    { opened = it },
                    onPick = { picks += it },
                    onDone = {},
                    modifier = Modifier.width(420.dp).fillMaxHeight(),
                    second = line,
                    secondTab = tab,
                    onTab = { tab = it },
                )
            }
        }
        // First line: English is the second line's, shown and not picked.
        compose.onNodeWithText("First line").assertIsSelected()
        compose
            .onNodeWithContentDescription(
                "English, On the second line, 3 options",
            ).assertIsNotEnabled()
            .performClick()
        compose.onNodeWithContentDescription("English options").assertDoesNotExist()
        compose.runOnIdle { assertEquals(emptyList(), picks) }
        // Second line: the Spoken language row with the audio's language, the first line's Turkish taken.
        compose.onNodeWithText("Second line").performClick()
        compose.onNodeWithText("Second line").assertIsSelected()
        compose.onNodeWithContentDescription("Spoken language, French").performClick()
        compose.onNodeWithContentDescription("Turkish, On the first line, 1 option").assertIsNotEnabled()
        compose.onNodeWithContentDescription("English, 1 option").assertIsSelected()
        compose.onNodeWithContentDescription("Off").performClick()
        // Its options end with Timing, Size, Layout and Only when paused.
        compose.onNodeWithContentDescription("English options").performClick()
        compose.onNodeWithContentDescription("CAKES, WEB 1080p").performClick()
        compose.onNodeWithText("Layout").performScrollTo().assertExists()
        compose.onNodeWithText("Stacked").assertExists()
        compose.onNodeWithText("Only when paused").performScrollTo().performClick()
        compose.runOnIdle {
            assertEquals(1, spoken)
            assertEquals(listOf("off", "late:en1"), second)
            assertEquals(listOf(true), pauses)
            assertEquals(emptyList(), picks, "a Second line pick went to the first line")
        }
    }

    @Test
    fun `no switch while no second line can be on`() {
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhoneSubtitleSheet(
                    rows,
                    null,
                    {},
                    onPick = {},
                    onDone = {},
                    modifier = Modifier.width(420.dp).fillMaxHeight(),
                )
            }
        }
        compose.onNodeWithText("First line").assertDoesNotExist()
        compose.onNodeWithContentDescription("English, 3 options").assertIsEnabled()
    }
}

/** A playback snapshot with its stream, for [readyView]. */
private const val READY =
    """{"phase":"ready","url":"http://127.0.0.1:7780/video.mp4","key":"k1","attempt":1,"manifest":false,""" +
        """"subtitlesPending":false,"trakt":"off","subtitles":[]}"""

/** A stream with an English track from OpenSubtitles and a Turkish one from SubSense, as the core lists them. */
private const val WITH_SUBTITLES =
    """{"phase":"ready","url":"http://127.0.0.1:7780/video.mp4","key":"k1","attempt":1,"manifest":false,""" +
        """"subtitlesPending":false,"trakt":"off","subtitles":[""" +
        """{"url":"http://127.0.0.1:7781/en.srt","lang":"eng","language":"en","languageName":"English",""" +
        """"nativeName":"English","name":"CAKES, WEB 1080p","source":"OpenSubtitles v3","forced":false,""" +
        """"hearingImpaired":false},""" +
        """{"url":"http://127.0.0.1:7781/tr.srt","lang":"tur","language":"tr","languageName":"Turkish",""" +
        """"nativeName":"Türkçe","name":"Turkish 1","source":"SubSense","forced":false,"hearingImpaired":false}]}"""
