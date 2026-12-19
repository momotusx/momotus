package app.marquee.ui.phone

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import app.marquee.core.DeckSamples
import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.model.DeckCard
import app.marquee.core.model.Dial
import app.marquee.core.views.PlaybackView
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import app.marquee.player.BACK_CANCELS
import app.marquee.player.CHOOSE_ANOTHER
import app.marquee.player.CHOOSE_TAG
import app.marquee.player.DECK_TAG
import app.marquee.player.LOADING_TAG
import app.marquee.player.LoadingLayer
import app.marquee.player.PlaybackController
import app.marquee.player.TitleMark
import app.marquee.player.ZapControls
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
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The phone player's loading screen: "Choose another version" after 20 s, a tap before it does nothing. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class PhonePlayerLoadingTest {
    @get:Rule
    val compose = createComposeRule()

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
    private val controller =
        PlaybackController(PlayingPlayer(), scope, "Sintel", null, null, SystemClock.elapsedRealtime())

    private val executor = Executors.newSingleThreadExecutor { Thread(it, "test-core") }
    private val client = CoreClient(executor.asCoroutineDispatcher())

    @After
    fun stop() {
        controller.release()
        scope.cancel()
        client.close()
        executor.shutdownNow()
    }

    @Test
    fun `Choose another version shows when the core offers it, opens Versions, and a tap before does nothing`() {
        val events = mutableListOf<String>()
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhonePlayer(controller, false, false, { events += "versions" }, null, { _, _ -> }, {}, {})
            }
        }
        client.attach { text ->
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val result =
                if (msg["op"]?.jsonPrimitive?.content ==
                    "subscribe"
                ) {
                    """{"sub":7,"snapshot":$RESOLVING}"""
                } else {
                    "{}"
                }
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        val view = PlaybackView(client, scope, JsonObject(emptyMap()))
        compose.runOnIdle { controller.attach(view.also { it.open() }) }
        // The subscription is open before the core says more.
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            view.snapshot != null
        }
        compose.waitForIdle()
        val slot = compose.onNodeWithTag(CHOOSE_TAG, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        compose.onNodeWithTag(CHOOSE_TAG, useUnmergedTree = true).performClick()
        compose.waitForIdle()
        assertEquals(emptyList(), events)
        // No clock of the app's own: a minute changes nothing until the core offers it.
        compose.mainClock.advanceTimeBy(60_000)
        compose.onAllNodesWithText(CHOOSE_ANOTHER).assertCountEquals(0)
        client.onMessage("""{"sub":7,"updates":[${RESOLVING.dropLast(1)},"chooseAnother":true}]}""")
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            controller.chooseAnother
        }
        compose.waitForIdle()
        // Where its slot was, so nothing moved, and said once from there.
        assertEquals(slot, compose.onNodeWithTag(CHOOSE_TAG, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot)
        val said =
            compose
                .onNode(
                    hasTestTag(CHOOSE_TAG) and SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion),
                    true,
                ).fetchSemanticsNode()
        assertEquals(slot, said.boundsInRoot)
        compose.onNodeWithText(CHOOSE_ANOTHER).performClick()
        compose.waitForIdle()
        assertEquals(listOf("versions"), events)
    }

    /** The core's playback view, still resolving with [snapshot], as a scripted core answers its subscribe. */
    private fun resolving(snapshot: String) {
        client.attach { text ->
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val subscribe = msg["op"]?.jsonPrimitive?.content == "subscribe"
            val result = if (subscribe) """{"sub":7,"snapshot":$snapshot}""" else "{}"
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        val view = PlaybackView(client, scope, JsonObject(emptyMap()))
        compose.runOnIdle { controller.attach(view.also { it.open() }) }
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            view.snapshot != null
        }
        compose.waitForIdle()
    }

    @Test
    @Config(qualifiers = "w915dp-h412dp")
    fun `a fact card shows under the head, which sits right of Back, takes no focus, and Back leaves`() {
        val events = mutableListOf<String>()
        controller.showStatus("Starting 1080p, 1.5 GB")
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, { events += "back" })
            }
        }
        resolving(withDeck(DeckSamples.crew))
        compose.onNodeWithTag(DECK_TAG).assertExists()
        compose.onNodeWithText("Ridley Scott").assertExists()
        compose.onAllNodesWithText(BACK_CANCELS).assertCountEquals(0)
        val back = compose.onNodeWithContentDescription("Back").fetchSemanticsNode().boundsInRoot
        val status = compose.onNodeWithText("Starting 1080p, 1.5 GB").fetchSemanticsNode().boundsInRoot
        assertTrue(status.left >= back.right, "head at $status, Back at $back")
        val eyebrow = compose.onNodeWithText("Director").fetchSemanticsNode().boundsInRoot
        assertTrue(eyebrow.top >= status.bottom, "card at $eyebrow, under the head at $status")
        val live = SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)
        compose.onAllNodes(hasText("Ridley Scott") and hasAnyAncestor(live)).assertCountEquals(0)
        val focusable = SemanticsMatcher.keyIsDefined(SemanticsProperties.Focused)
        compose.onAllNodes(hasAnyAncestor(hasTestTag(DECK_TAG)) and focusable).assertCountEquals(0)
        compose.onNodeWithContentDescription("Back").performClick()
        compose.waitForIdle()
        assertEquals(listOf("back"), events)
    }

    @Test
    fun `a zap shows no fact card, as its words would name the hidden title`() {
        val zap = ZapControls("Sintel", null, Dial.Near, {}, {}, {}, {})
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                PhonePlayer(controller, false, false, {}, null, { _, _ -> }, {}, {}, zap = zap)
            }
        }
        resolving(withDeck(DeckSamples.crew))
        compose.onNodeWithTag(LOADING_TAG).assertExists()
        compose.onNodeWithTag(DECK_TAG).assertDoesNotExist()
    }

    @Test
    fun `a stall over the picture shows no fact card`() {
        val card = DeckSamples.view(DeckSamples.reception)
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                LoadingLayer("Sintel", TitleMark.Name, null, { 0.5f }, listOf("Waiting"), opening = false, deck = card)
            }
        }
        compose.waitForIdle()
        compose.onNodeWithTag(LOADING_TAG).assertExists()
        compose.onNodeWithTag(DECK_TAG).assertDoesNotExist()
    }
}

/** [RESOLVING] with the core's fact card on screen, as 8 s into a start. */
private fun withDeck(card: DeckCard) =
    RESOLVING.dropLast(1) + ""","deck":${DeckSamples.json(DeckSamples.view(card))}}"""

/** A start the core is still resolving. */
private const val RESOLVING =
    """{"phase":"resolving","attempt":1,"manifest":false,"subtitlesPending":true,"trakt":"off"}"""
