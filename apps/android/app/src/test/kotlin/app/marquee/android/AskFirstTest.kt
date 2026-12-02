package app.marquee.android

import android.app.Application
import androidx.activity.ComponentActivity
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.input.InputModeManager
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.assertIsFocused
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
import kotlin.test.assertTrue

/**
 * Actions that cannot be taken back ask first on a TV, Cancel focused (plans/tv-dpad.md A3): Debrid's Disconnect and
 * Stop syncing used to act on one press of OK.
 */
@OptIn(ExperimentalTestApi::class)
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

    @Test
    fun `on a TV OK opens the question with Cancel focused, and Cancel gives the focus back`() {
        var done = 0
        compose.setContent {
            modes = LocalInputModeManager.current
            MarqueeTheme(Form.Tv) {
                AskFirstButton("Stop syncing", "Stop syncing on this device?", listOf("Sure?"), "Cancel", { done++ })
            }
        }
        remote()
        val button = compose.onNodeWithText("Stop syncing")
        button.requestFocus()
        button.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.waitForIdle()
        compose.onNodeWithText("Stop syncing on this device?").assertExists()
        compose.onNodeWithText("Cancel").assertIsFocused()
        assertEquals(0, done, "one press acted")
        armed()
        compose.onNodeWithText("Cancel").performKeyInput { pressKey(Key.Enter) }
        compose.waitForIdle()
        compose.onNodeWithText("Stop syncing on this device?").assertDoesNotExist()
        compose.onNodeWithText("Stop syncing").assertIsFocused()
        assertEquals(0, done, "Cancel acted")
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
    fun `on a TV Disconnect asks first and sends nothing`() {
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
        val disconnect = compose.onNodeWithContentDescription("Disconnect Real-Debrid")
        disconnect.requestFocus()
        disconnect.performKeyInput { pressKey(Key.DirectionCenter) }
        compose.waitForIdle()
        val realDebrid = DebridCopy.services.first { it.id == "realdebrid" }
        compose.onNodeWithText(DebridCopy.disconnectAsk(realDebrid)).assertExists()
        compose.onNodeWithText(DebridCopy.CANCEL).assertIsFocused()
        compose.waitForIdle()
        assertTrue(sent.none { "disconnect" in it.lowercase() && "subscribe" !in it }, "it disconnected: $sent")
    }
}
