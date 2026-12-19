package app.marquee.ui.phone

import android.os.Handler
import android.os.Looper
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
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
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import kotlin.coroutines.CoroutineContext
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import android.graphics.Color as AndroidColor

/**
 * The versions panel on a phone (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3): sideways at the right, its X
 * and a tap on the film beside it close it; upright a sheet over the lower half, a tap on the film above it closes it.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "w844dp-h390dp")
class PhoneVersionsPanelTest {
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
        line: ReasonLine = ReasonLine.Quick(seeds, 2 * gib),
    ) = VersionRow(
        key = key,
        quality = quality,
        sizeBytes = 2 * gib,
        status = VersionStatus.Torrent(seeds),
        via = "Torrentio",
        releaseName = "$key.mkv",
        group = Group.Best,
        failoverCount = 0,
        line = line,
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
                    // The longest line a row says, whole sideways (the Pixel walk's "Plays without storing the wh...").
                    row("f3", "1080p", 700, ReasonLine.Buffer(700, 2 * gib, 5, gib)),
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

    /** A red screen under the panel, for its opacity. */
    private var under = false

    private fun show() {
        client.attach { text ->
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
            MarqueeTheme(Form.Phone) {
                // The player's bar and lines under the panel, in a colour no part of the panel draws.
                if (under) Box(Modifier.fillMaxSize().background(Color.Red))
                if (open) VersionsPanel("Sintel", view, "f2", onPlay = { played += it }, onClose = { open = false })
            }
        }
        compose.waitForIdle()
        view.open()
        val deadline = System.currentTimeMillis() + 60_000
        while (view.snapshot == null ||
            compose.onAllNodes(hasContentDescription("Shared by", substring = true)).fetchSemanticsNodes().isEmpty()
        ) {
            check(System.currentTimeMillis() < deadline) { "the panel never drew the snapshot" }
            Snapshot.sendApplyNotifications()
            compose.waitForIdle()
            Thread.sleep(10)
        }
        compose.waitForIdle()
    }

    private fun panel() = compose.onNode(hasTestTag(VERSIONS_PANEL_TAG)).fetchSemanticsNode().boundsInRoot

    private fun root() = compose.onRoot().fetchSemanticsNode().boundsInRoot

    @Test
    fun `sideways its X closes it, and nothing plays`() {
        show()
        compose.onNodeWithContentDescription("Done").performClick()
        compose.waitForIdle()
        assertTrue(!open, "the X left the panel open")
        assertEquals(emptyList(), played)
    }

    @Test
    fun `its rows are 48 dp at least, the least a finger is given`() {
        show()
        val density =
            RuntimeEnvironment
                .getApplication()
                .resources.displayMetrics.density
        val rows = compose.onAllNodes(hasContentDescription("Shared by", substring = true)).fetchSemanticsNodes()
        assertTrue(rows.isNotEmpty())
        // Its own height, not the part the scrolling list shows.
        for (row in rows) assertTrue(row.size.height >= 48 * density - 1, "a row is ${row.size}")
    }

    @Test
    fun `sideways it takes 640 of 844 at the right, and a tap on the film beside it closes it`() {
        show()
        assertEquals(root().right, panel().right, 1f)
        assertEquals(root().width * 640 / 844, panel().width, 2f)
        compose.onRoot().performTouchInput { click(Offset(width * 0.1f, centerY)) }
        compose.waitForIdle()
        assertTrue(!open, "a tap beside the panel left it open")
        assertEquals(emptyList(), played)
    }

    /** Saved for the eye (android-shots). */
    @Test
    @Config(qualifiers = "w390dp-h844dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `upright it is a sheet over the lower half, and a tap on the film above it closes it`() {
        show()
        val sheet = panel()
        assertEquals(root().bottom, sheet.bottom, 1f)
        assertEquals(root().width, sheet.width, 1f)
        assertEquals(root().height / 2, sheet.height, 2f)
        // The foot is pinned to the sheet's bottom, only the rows scroll: Show them is in sight at once.
        val show = compose.onNodeWithText("Show them").fetchSemanticsNode().boundsInRoot
        assertTrue(show.top >= sheet.top && show.bottom <= sheet.bottom + 1, "Show them $show is out of $sheet")
        // The filters wrap: the last chip whole inside the sheet, with no scrolling.
        val direct = compose.onNodeWithContentDescription("Direct links", substring = true).fetchSemanticsNode()
        assertTrue(direct.boundsInRoot.right <= sheet.right, "Direct links ${direct.boundsInRoot} is cut at $sheet")
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "panel-phone-390x844")
        compose.onRoot().performTouchInput { click(Offset(centerX, height * 0.2f)) }
        compose.waitForIdle()
        assertTrue(!open, "a tap above the sheet left it open")
        assertEquals(emptyList(), played)
    }

    /**
     * Sideways the panel is opaque: nothing under it (the bar, the time, a line) shows through or meets its foot.
     * Saved for the eye (android-shots).
     */
    @Test
    @Config(qualifiers = "w844dp-h390dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `sideways nothing under the panel shows through it`() {
        under = true
        show()
        val shot = compose.onNode(hasTestTag(VERSIONS_PANEL_TAG)).captureToImage().asAndroidBitmap()
        var red = 0
        for (x in 0 until shot.width step 3) {
            for (y in 0 until shot.height step 3) {
                val p = shot.getPixel(x, y)
                if (AndroidColor.red(p) - AndroidColor.green(p) > 12) red++
            }
        }
        assertEquals(0, red, "the red under the panel shows through it")
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), "panel-phone-844x390")
    }
}
