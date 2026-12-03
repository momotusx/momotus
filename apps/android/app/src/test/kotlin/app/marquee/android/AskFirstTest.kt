package app.marquee.android

import android.app.Application
import androidx.activity.ComponentActivity
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.test.platform.app.InstrumentationRegistry
import app.marquee.core.DebridCopy
import app.marquee.core.client.CoreJson
import app.marquee.core.session.CoreSessions
import app.marquee.design.ARM_MS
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
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.assertEquals

/**
 * Actions that cannot be taken back ask first (plans/tv-dpad.md A3): Debrid's Disconnect and, on a TV, Stop syncing
 * used to act on one press of OK. Confirm acts exactly once, Cancel never, on a TV and on a phone.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w960dp-h540dp")
class AskFirstTest {
    @get:Rule
    val sessions = CoreSessions()

    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var modes: InputModeManager? = null

    /** A TV display is never in touch mode, so the sheet's new window starts out of it too. */
    private fun remote() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        compose.runOnIdle { modes!!.requestInputMode(InputMode.Keyboard) }
    }

    private fun armed() {
        compose.mainClock.advanceTimeBy(ARM_MS + 100)
        compose.waitForIdle()
    }

    /** A control of the sheet titled [title], not of the page under it. */
    private fun inSheet(
        title: String,
        label: String,
    ) = compose.onNode(hasText(label) and hasAnyAncestor(SemanticsMatcher.expectValue(PANE, title)))

    private fun button(
        form: Form,
        onConfirm: () -> Unit,
    ) = compose.setContent {
        modes = LocalInputModeManager.current
        MarqueeTheme(form) { AskFirstButton("Stop syncing", TITLE, listOf("Sure?"), "Cancel", onConfirm) }
    }

    @Test
    fun `on a TV OK opens the question with Cancel focused, Cancel never acts, Confirm acts once`() {
        var done = 0
        button(Form.Tv) { done++ }
        remote()
        val page = compose.onNode(hasText("Stop syncing") and !hasAnyAncestor(SemanticsMatcher.keyIsDefined(PANE)))
        page.requestFocus()
        page.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.waitForIdle()
        inSheet(TITLE, "Cancel").assertIsFocused()
        assertEquals(0, done, "one press acted")
        armed()
        inSheet(TITLE, "Cancel").performKeyInput { pressKey(Key.Enter) }
        compose.waitForIdle()
        compose.onNodeWithText(TITLE).assertDoesNotExist()
        page.assertIsFocused()
        assertEquals(0, done, "Cancel acted")
        // Again, and this time the remote goes on to the action.
        page.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.waitForIdle()
        armed()
        val confirm = inSheet(TITLE, "Stop syncing")
        confirm.requestFocus()
        confirm.performKeyInput { pressKey(Key.Enter) }
        compose.waitForIdle()
        compose.onNodeWithText(TITLE).assertDoesNotExist()
        assertEquals(1, done)
    }

    @Test
    fun `on a phone the sheet asks too, Cancel never acts, Confirm acts once`() {
        var done = 0
        button(Form.Phone) { done++ }
        val page = compose.onNode(hasText("Stop syncing") and !hasAnyAncestor(SemanticsMatcher.keyIsDefined(PANE)))
        page.performClick()
        compose.waitForIdle()
        armed()
        inSheet(TITLE, "Cancel").performClick()
        compose.waitForIdle()
        compose.onNodeWithText(TITLE).assertDoesNotExist()
        assertEquals(0, done, "Cancel acted")
        page.performClick()
        compose.waitForIdle()
        armed()
        inSheet(TITLE, "Stop syncing").performClick()
        compose.waitForIdle()
        compose.onNodeWithText(TITLE).assertDoesNotExist()
        assertEquals(1, done)
    }

    @Test
    fun `without the question the button acts at once`() {
        var done = 0
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                AskFirstButton("Stop syncing", "Stop?", emptyList(), "Cancel", { done++ }, ask = false)
            }
        }
        compose.onNodeWithText("Stop syncing").performClick()
        compose.waitForIdle()
        assertEquals(1, done)
        compose.onNodeWithText("Stop?").assertDoesNotExist()
    }

    @Test
    fun `on a TV Disconnect sends the core's disconnect once on Confirm and never on Cancel`() {
        // The tombstone is stored before the core hears of it: Robolectric has no keystore of its own.
        TestKeystore.install()
        val session = sessions.open(RuntimeEnvironment.getApplication())
        val sent = CopyOnWriteArrayList<String>()
        val accounts = """{"accounts":[{"service":"realdebrid","generation":"g1","state":"ok"}],"pending":[]}"""
        session.client.attach { text ->
            sent += text
            val id =
                CoreJson
                    .parseToJsonElement(text)
                    .jsonObject["id"]
                    ?.jsonPrimitive
                    ?.longOrNull ?: return@attach
            val result = if ("\"subscribe\"" in text) """{"sub":4,"snapshot":$accounts}""" else "{}"
            session.client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }

        fun disconnects() = sent.count { "\"disconnectDebrid\"" in it }
        compose.setContent {
            modes = LocalInputModeManager.current
            MarqueeTheme(Form.Tv) { DebridScreen(session) }
        }
        val deadline = System.currentTimeMillis() + 60_000
        while (compose.onAllNodesWithContentDescription("Disconnect Real-Debrid").fetchSemanticsNodes().isEmpty()) {
            check(System.currentTimeMillis() < deadline) { "Disconnect never drew; sent $sent" }
            Snapshot.sendApplyNotifications()
            compose.waitForIdle()
            Thread.sleep(10)
        }
        remote()
        val realDebrid = DebridCopy.services.first { it.id == "realdebrid" }
        val title = DebridCopy.disconnectAsk(realDebrid)
        val disconnect = compose.onNodeWithContentDescription("Disconnect Real-Debrid")
        disconnect.requestFocus()
        disconnect.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.waitForIdle()
        compose.onNodeWithText(DebridCopy.DISCONNECT_TEXT).assertExists()
        inSheet(title, DebridCopy.CANCEL).assertIsFocused()
        armed()
        inSheet(title, DebridCopy.CANCEL).performKeyInput { pressKey(Key.Enter) }
        compose.waitForIdle()
        Thread.sleep(200)
        compose.waitForIdle()
        assertEquals(0, disconnects(), "Cancel disconnected: $sent")
        // Confirm: the core is asked once.
        disconnect.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.waitForIdle()
        armed()
        val confirm = inSheet(title, DebridCopy.DISCONNECT)
        confirm.requestFocus()
        confirm.performKeyInput { pressKey(Key.Enter) }
        val sentBy = System.currentTimeMillis() + 10_000
        while (disconnects() == 0 && System.currentTimeMillis() < sentBy) {
            compose.waitForIdle()
            Thread.sleep(10)
        }
        Thread.sleep(200)
        compose.waitForIdle()
        assertEquals(1, disconnects(), "sent $sent")
    }

    private companion object {
        const val TITLE = "Stop syncing on this device?"
        val PANE = SemanticsProperties.PaneTitle
    }
}
