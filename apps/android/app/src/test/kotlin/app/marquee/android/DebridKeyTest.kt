package app.marquee.android

import android.app.Application
import androidx.activity.ComponentActivity
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.AnnotatedString
import app.marquee.core.DebridCopy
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
 * A debrid key typed on a remote can be checked before it is saved (plans/tv-dpad.md A5): the field shows dots, and
 * Show the key shows what was typed.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w960dp-h540dp")
class DebridKeyTest {
    @get:Rule
    val sessions = CoreSessions()

    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val session = sessions.open(RuntimeEnvironment.getApplication())

    private fun until(label: String) {
        val deadline = System.currentTimeMillis() + 60_000
        while (compose.onAllNodesWithContentDescription(label).fetchSemanticsNodes().isEmpty()) {
            check(System.currentTimeMillis() < deadline) { "$label never drew" }
            Snapshot.sendApplyNotifications()
            compose.waitForIdle()
            Thread.sleep(10)
        }
        compose.waitForIdle()
    }

    @Test
    fun `on a TV Show the key shows the typed key, and a second press hides it again`() {
        session.client.attach { text ->
            val id =
                CoreJson
                    .parseToJsonElement(text)
                    .jsonObject["id"]
                    ?.jsonPrimitive
                    ?.longOrNull ?: return@attach
            val result = if ("\"subscribe\"" in text) """{"sub":4,"snapshot":{"accounts":[],"pending":[]}}""" else "{}"
            session.client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        compose.setContent { MarqueeTheme(Form.Tv) { DebridScreen(session) } }
        until("Use a key for Real-Debrid instead")
        compose.onNodeWithContentDescription("Use a key for Real-Debrid instead").performClick()
        until("Real-Debrid API key")
        val field = compose.onNodeWithContentDescription("Real-Debrid API key")
        field.performSemanticsAction(SemanticsActions.SetText) { it(AnnotatedString("abc123")) }
        compose.waitForIdle()
        val plain = SemanticsMatcher.expectValue(SemanticsProperties.EditableText, AnnotatedString("abc123"))
        field.assert(!plain)
        // One name on and off, its state said with it.
        val toggle = compose.onNodeWithText(DebridCopy.SHOW_KEY)
        toggle.assertIsNotSelected()
        toggle.performClick()
        compose.waitForIdle()
        field.assert(plain)
        toggle.assertIsSelected()
        toggle.performClick()
        compose.waitForIdle()
        field.assert(!plain)
    }
}
