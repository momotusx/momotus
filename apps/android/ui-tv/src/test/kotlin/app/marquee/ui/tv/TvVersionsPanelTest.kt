package app.marquee.ui.tv

import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.pressKey
import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.client.StateThreadRule
import app.marquee.core.client.saveShot
import app.marquee.core.model.Group
import app.marquee.core.model.HiddenSummary
import app.marquee.core.model.LargerHidden
import app.marquee.core.model.Network
import app.marquee.core.model.Playability
import app.marquee.core.model.QualityCounts
import app.marquee.core.model.RankKey
import app.marquee.core.model.ReasonLine
import app.marquee.core.model.SectionQuality
import app.marquee.core.model.SourceClass
import app.marquee.core.model.Speed
import app.marquee.core.model.VersionRow
import app.marquee.core.model.VersionSection
import app.marquee.core.model.VersionStatus
import app.marquee.core.model.VersionsConditions
import app.marquee.core.model.VersionsSnapshot
import app.marquee.core.views.VersionsView
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import app.marquee.player.LargerUntilLeft
import app.marquee.player.VERSIONS_PANEL_TAG
import app.marquee.player.VersionsPanel
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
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
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.coroutines.CoroutineContext
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import android.graphics.Color as AndroidColor

/** The versions panel on a TV remote (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3.5). */
@OptIn(ExperimentalTestApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "w960dp-h540dp")
class TvVersionsPanelTest {
    @get:Rule
    val compose = createComposeRule()

    @get:Rule
    val stateThread = StateThreadRule()
    private val client = CoreClient(stateThread.dispatcher)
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
    private val sent = CopyOnWriteArrayList<String>()
    private val played = mutableListOf<String>()
    private var open by mutableStateOf(true)

    @After
    fun stop() {
        scope.cancel()
        client.close()
    }

    private val gib = 1L shl 30

    private fun row(
        key: String,
        quality: String,
        seeds: Int,
    ) = VersionRow(
        key = key,
        quality = quality,
        sizeBytes = 2 * gib,
        status = VersionStatus.Torrent(seeds),
        via = "Torrentio",
        releaseName = "$key.mkv",
        group = Group.Best,
        failoverCount = 0,
        line = ReasonLine.Quick(seeds, 2 * gib),
        sourceClass = SourceClass.Swarm,
        score = RankKey(true, true, true, true, true, true, 3, 0, Playability.Native, true, 2, false, 1080, 3, 0),
    )

    private val snapshot =
        VersionsSnapshot(
            conditions =
                VersionsConditions(
                    1080,
                    false,
                    Network.Wifi,
                    Speed(42f, 3),
                    Speed(10f, 0),
                    minSeeders = 50,
                    engine = true,
                    account = false,
                ),
            rows =
                listOf(
                    row("u1", "4K", 10),
                    row("f1", "1080p", 900),
                    row("f2", "1080p", 800),
                    row("f3", "1080p", 700),
                ),
            hidden = HiddenSummary(0),
            done = true,
            frozen = false,
            nobodySharing = false,
            sections =
                listOf(
                    VersionSection(SectionQuality.Uhd, listOf("u1")),
                    VersionSection(SectionQuality.Fhd, listOf("f1", "f2", "f3")),
                ),
            largerHidden = LargerHidden(2, 10 * gib, QualityCounts(2, 0, 0, 0), 0),
        )

    /** Out of touch mode, as a TV is, for a test drawn natively. */
    private var remote = false

    /** The player under the panel, whose leaving undoes Show them. */
    private var player by mutableStateOf(true)

    private fun show(
        playing: String?,
        snapshot: VersionsSnapshot = this.snapshot,
    ) {
        client.attach { text ->
            sent += text
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val result =
                if (msg["op"]?.jsonPrimitive?.content == "subscribe") {
                    """{"sub":7,"snapshot":${CoreJson.encodeToString(VersionsSnapshot.serializer(), snapshot)}}"""
                } else {
                    "{}"
                }
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        val view = VersionsView(client, scope, JsonObject(emptyMap()))
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                // Native graphics start the window in touch mode, where nothing takes focus; a TV has no touch mode.
                if (remote) {
                    val window = LocalView.current
                    LaunchedEffect(window) { window.rootView.requestFocusFromTouch() }
                }
                if (open) VersionsPanel("Sintel", view, playing, onPlay = { played += it }, onClose = { open = false })
                if (player) LargerUntilLeft(view)
            }
        }
        compose.waitForIdle()
        view.open()
        val deadline = System.currentTimeMillis() + 60_000
        while (view.snapshot == null ||
            (snapshot.rows.isNotEmpty() && compose.onAllNodes(shared("")).fetchSemanticsNodes().isEmpty())
        ) {
            check(System.currentTimeMillis() < deadline) { "the panel never drew the snapshot" }
            Snapshot.sendApplyNotifications()
            compose.waitForIdle()
            Thread.sleep(10)
        }
        compose.waitForIdle()
    }

    /** A row by its Shared by, as a screen reader says it. */
    private fun shared(people: String) = hasContentDescription("Shared by $people", substring = true)

    private fun focused(): SemanticsNodeInteraction = compose.onNode(isFocused())

    private fun press(key: Key) = focused().performKeyInput { pressKey(key) }

    private fun SemanticsNodeInteraction.assert(matcher: androidx.compose.ui.test.SemanticsMatcher) =
        also { assertTrue(matcher.matches(fetchSemanticsNode()), "focus is on ${fetchSemanticsNode().config}") }

    @Test
    fun `it opens on the playing quality and row, Up reaches the filters, OK plays a row and closes`() {
        show(playing = "f2")
        // 1080p chosen, its rows only, the playing one focused and said as playing.
        compose.onNode(shared("900,")).assertExists()
        assertTrue(compose.onAllNodes(shared("10,")).fetchSemanticsNodes().isEmpty(), "4K's row is listed")
        focused().assert(hasContentDescription("Playing", substring = true))
        focused().assert(shared("800,"))
        press(Key.DirectionUp)
        press(Key.DirectionUp)
        // Up from the first row: a filter.
        focused().assert(hasContentDescription("versions", substring = true))
        // Left along the filters to 4K, OK switches to it: its row, and the foot for the two left out.
        var steps = 0
        while (!hasContentDescription("4K, ", substring = true).matches(focused().fetchSemanticsNode()) &&
            steps++ < 4
        ) {
            press(Key.DirectionLeft)
        }
        press(Key.DirectionCenter)
        compose.waitForIdle()
        compose.onNodeWithText("2 versions over 10 GB are not listed").assertExists()
        press(Key.DirectionDown)
        if (!shared("10,").matches(focused().fetchSemanticsNode())) press(Key.DirectionDown)
        focused().assert(shared("10,"))
        press(Key.DirectionDown)
        focused().assert(hasText("Show them"))
        press(Key.DirectionCenter)
        compose.waitUntil(5_000) { sent.any { "\"showLarger\"" in it } }
        press(Key.DirectionUp)
        press(Key.DirectionCenter)
        compose.waitForIdle()
        assertEquals(listOf("u1"), played)
        assertTrue(!open, "the panel stayed after a play")
    }

    /** The panel on a 1920 by 1080 screen, saved for the eye (android-shots): 1260 of its 1920 px at the right. */
    @Test
    @Config(qualifiers = "w960dp-h540dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `the panel takes the right 1260 of 1920, the film in sight beside it`() {
        show(playing = "f2")
        val root = compose.onRoot().fetchSemanticsNode().boundsInRoot
        val panel = compose.onNode(hasTestTag(VERSIONS_PANEL_TAG)).fetchSemanticsNode().boundsInRoot
        assertEquals(root.right, panel.right, 1f)
        assertEquals(root.width * 1260 / 1920, panel.width, 2f)
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "panel-tv-1920x1080")
    }

    @Test
    fun `Back in the panel closes it, and nothing plays`() {
        show(playing = "f1")
        compose.onNode(hasTestTag(VERSIONS_PANEL_TAG)).assertExists()
        press(Key.Back)
        compose.waitForIdle()
        assertTrue(!open)
        assertEquals(emptyList(), played)
    }

    @Test
    fun `with no version to land on, a remote lands on the chosen filter, never on the pill under the panel`() {
        show(playing = null, snapshot.copy(rows = emptyList(), sections = emptyList(), largerHidden = null))
        compose.waitForIdle()
        focused().assert(hasContentDescription("All, ", substring = true))
    }

    @Test
    fun `a quality with no version is dimmed and passed over, the four qualities always shown`() {
        show(playing = "f2")

        // A chip is a radio button; a row says its quality too.
        fun chip(word: String) =
            hasContentDescription("$word, ", substring = true) and
                SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.RadioButton)
        for (word in listOf("4K", "1080p", "720p and below", "Other")) compose.onNode(chip(word)).assertExists()
        compose.onNode(chip("720p and below")).assertIsNotEnabled()
        // Up to the filters, Left to 4K, then Right past 1080p: the two dimmed ones are passed over.
        val chip = hasContentDescription("versions", substring = true)
        var steps = 0
        while (!chip.matches(focused().fetchSemanticsNode()) && steps++ < 4) press(Key.DirectionUp)
        steps = 0
        while (!hasContentDescription("4K, ", substring = true).matches(focused().fetchSemanticsNode()) &&
            steps++ < 4
        ) {
            press(Key.DirectionLeft)
        }
        press(Key.DirectionRight)
        focused().assert(hasContentDescription("1080p, ", substring = true))
        press(Key.DirectionRight)
        assertTrue(
            !hasContentDescription("720p and below, ", substring = true).matches(focused().fetchSemanticsNode()) &&
                !hasContentDescription("Other, ", substring = true).matches(focused().fetchSemanticsNode()),
            "a dimmed chip took the focus",
        )
    }

    @Test
    fun `Show them is undone as the player leaves`() {
        show(playing = "f2")
        compose.runOnIdle { player = false }
        compose.waitForIdle()
        val hidden = { sent.any { "showLarger" in it && Regex("\"show\"\\s*:\\s*false").containsMatchIn(it) } }
        val deadline = System.currentTimeMillis() + 5_000
        while (!hidden() && System.currentTimeMillis() < deadline) {
            Thread.sleep(10)
            compose.waitForIdle()
        }
        assertTrue(hidden(), "no showLarger false in ${sent.takeLast(4)}")
    }

    /**
     * The focused row turns white, and every word on it goes dark with it: its Starts line and its icon, as its badges,
     * never white on white (the Pixel walk). Saved for the eye (android-shots).
     */
    @Test
    @Config(qualifiers = "w960dp-h540dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `the focused row's words and badges draw dark on its white fill`() {
        remote = true
        show(playing = "f2")
        // Drawn natively the panel's own landing can come after the test looks: the row takes the focus here.
        compose.onNode(shared("800,")).performSemanticsAction(SemanticsActions.RequestFocus)
        compose.waitUntil(
            5_000,
        ) { compose.onAllNodes(isFocused() and shared("800,")).fetchSemanticsNodes().isNotEmpty() }
        compose.waitForIdle()
        val row = compose.onNode(isFocused()).captureToImage().asAndroidBitmap()
        val dp = compose.density.density
        // The Starts column: left of the size (90 dp), the Playing column (120 dp), their gaps and the row's inset.
        val end = (row.width - (12 + 120 + 14 + 90 + 14) * dp).toInt()
        val start = (end - 250 * dp).toInt().coerceAtLeast(0)
        var dark = 0
        for (x in start until end) {
            for (y in 0 until row.height) if (AndroidColor.luminance(row.getPixel(x, y)) < 0.35f) dark++
        }
        assertTrue(dark > 100, "the Starts line on the focused row has $dark dark pixels")
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "panel-tv-focus-1920x1080")
    }
}
