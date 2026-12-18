package app.marquee.android

import android.app.Application
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.model.SubtitleLook
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import kotlin.test.assertEquals

/** Settings' Subtitle look (plans/2026-12-18-subtitle-menu-versions-panel.md 2.6). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w411dp-h891dp")
class LookChooserTest {
    @get:Rule
    val compose = createComposeRule()

    private fun tile(look: SubtitleLook) =
        compose.onNode(
            hasContentDescription(
                StreamChoiceCopy.Looks.ALL
                    .getValue(look)
                    .first + ", ",
                substring = true,
            ),
        )

    @Test
    fun `every look is a tile, the one on is selected, a press picks another`() {
        val picked = mutableListOf<SubtitleLook>()
        var on by mutableStateOf(SubtitleLook.Standard)
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    LookChooser(on) {
                        picked += it
                        on = it
                    }
                }
            }
        }
        for (look in StreamChoiceCopy.Looks.ALL.keys) tile(look).performScrollTo().assertExists()
        tile(SubtitleLook.Standard).assertIsSelected()
        tile(SubtitleLook.SoftBox).performScrollTo().assertIsNotSelected().performClick()
        compose.waitForIdle()
        assertEquals(listOf(SubtitleLook.SoftBox), picked)
        tile(SubtitleLook.SoftBox).assertIsSelected()
        tile(SubtitleLook.Standard).assertIsNotSelected()
        // A look from a newer core shows as the default, as the player draws it.
        on = SubtitleLook.Unknown
        compose.waitForIdle()
        tile(SubtitleLook.Standard).assertIsSelected()
    }
}
