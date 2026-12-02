package app.marquee.android

import android.app.Application
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import app.marquee.core.FirstRunCopy
import app.marquee.core.session.CoreSessions
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/**
 * TV, Add profile opens on the name, the one thing a new profile needs (plans/tv-dpad.md A7): it opened on Continue,
 * which only says the name is missing, and the remote went Up and OK before typing.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w960dp-h540dp")
class NewProfileFocusTest {
    @get:Rule
    val sessions = CoreSessions()

    @get:Rule
    val compose = createComposeRule()

    @Test
    fun `on a TV a new profile's form starts on its name`() {
        val session = sessions.open(RuntimeEnvironment.getApplication())
        compose.setContent {
            MarqueeTheme(Form.Tv) { AddProfileSheet(session, avatars = emptyList(), onDone = {}, onCancel = {}) }
        }
        compose.waitUntil(5_000) {
            runCatching { compose.onNodeWithContentDescription(FirstRunCopy.NAME_LABEL).assertIsFocused() }.isSuccess
        }
    }
}
