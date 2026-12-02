package app.marquee.android

import android.app.Application
import android.os.SystemClock
import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.remember
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performKeyPress
import androidx.compose.ui.test.requestFocus
import app.marquee.core.model.AddonInfo
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import kotlin.test.assertEquals
import android.view.KeyEvent as NativeKeyEvent

/**
 * A held OK acts once, on its release (plans/tv-dpad.md A9). On the web a held Enter repeated its click, armed an
 * addon's Remove, confirmed it, then did the same to the next row's. Android's buttons click on the key's release
 * and pass over its repeats, so a hold arms Remove and stops there; this keeps it so.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w960dp-h540dp")
class HeldSelectTest {
    @get:Rule
    val compose = createComposeRule()

    private fun addon(name: String) =
        AddonInfo(
            url = "https://$name.example/manifest.json",
            host = "$name.example",
            name = name,
            version = "1.0.0",
            enabled = true,
            configurable = false,
        )

    /**
     * OK held for a second on the focused control: a keydown, the remote's repeats every 50 ms, the release. The clock
     * moves by hand, so the armed Remove's own 4 s does not run out while the test looks.
     */
    private fun holdOk() {
        compose.mainClock.autoAdvance = false
        val down = SystemClock.uptimeMillis()

        fun send(
            action: Int,
            at: Long,
            repeat: Int,
        ) = compose.onNode(isFocused()).performKeyPress(
            KeyEvent(NativeKeyEvent(down, down + at, action, NativeKeyEvent.KEYCODE_DPAD_CENTER, repeat)),
        )
        send(NativeKeyEvent.ACTION_DOWN, 0, 0)
        for (repeat in 1..20) send(NativeKeyEvent.ACTION_DOWN, repeat * 50L, repeat)
        send(NativeKeyEvent.ACTION_UP, 1_050, 0)
        compose.mainClock.advanceTimeBy(200)
    }

    @Test
    fun `a held OK arms an addon's Remove once, confirms nothing and leaves the next row alone`() {
        val removed = mutableListOf<String>()
        compose.setContent {
            MarqueeTheme(Form.Tv) {
                Column {
                    for ((i, name) in listOf("Alpha", "Beta").withIndex()) {
                        val requester = remember { FocusRequester() }
                        AddonRow(addon(name), i == 0, i == 1, false, requester, {}, {}) { removed += name }
                    }
                }
            }
        }
        compose.onNodeWithContentDescription("Remove Alpha").requestFocus()
        holdOk()
        // Held for a second: its release arms Remove once, the repeats confirm nothing; the next row is untouched.
        compose.onNodeWithContentDescription("Press again to remove Alpha").assertIsFocused()
        compose.onNodeWithContentDescription("Remove Beta").assertExists()
        assertEquals(emptyList(), removed, "one held OK removed")
    }
}
