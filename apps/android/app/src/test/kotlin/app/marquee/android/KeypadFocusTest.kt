package app.marquee.android

import android.app.Application
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import kotlinx.coroutines.CompletableDeferred
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import kotlin.test.assertEquals

/**
 * TV, a wrong PIN puts the remote back on the keypad (plans/tv-dpad.md A4). The keys take no focus while a try is out,
 * so the remote was left on nothing and the next try started with a press that only found the keypad again.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w960dp-h540dp")
class KeypadFocusTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `on a TV a wrong PIN leaves the remote on 5`() {
        val tries = mutableListOf<String>()
        val answer = CompletableDeferred<Tried>()
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                Keypad("Enter Mia's PIN", onSubmit = { pin ->
                    tries += pin
                    answer.await()
                }, onCancel = {})
            }
        }
        val five = compose.onNodeWithContentDescription("5")
        five.requestFocus()
        repeat(4) {
            compose.onNode(isFocused()).performKeyInput { pressKey(Key.DirectionCenter) }
            compose.waitForIdle()
        }
        // The try is out: the keys wait, then the core says it was wrong.
        assertEquals(listOf("5555"), tries)
        answer.complete(Tried.Wrong)
        compose.waitUntil(5_000) { compose.onAllNodesWithText("Wrong PIN").fetchSemanticsNodes().isNotEmpty() }
        compose.waitUntil(5_000) { runCatching { five.assertIsFocused() }.isSuccess }
    }
}
