package app.marquee.android

import android.app.Application
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asAndroidBitmap
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.client.saveShot
import app.marquee.core.model.SubtitleLook
import app.marquee.design.Form
import app.marquee.design.Marquee
import app.marquee.design.MarqueeTheme
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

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
    fun `a pick writes the profile's subtitleLook by its wire name, the look already on writes nothing`() {
        assertEquals("subtitleLook" to JsonPrimitive("yellow"), lookPatch(SubtitleLook.Standard, SubtitleLook.Yellow))
        assertNull(lookPatch(SubtitleLook.Yellow, SubtitleLook.Yellow))
    }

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
        // A tile says its name and its one line; the name alone is drawn under the picture.
        compose.onNode(hasContentDescription("Soft box, Both lines in one rounded box")).assertExists()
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

    /** The grid as drawn, saved for the eye (android-shots): two looks a row on a phone. */
    @Test
    @Config(qualifiers = "w411dp-h900dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `on a phone the grid is two looks a row, each the sample line over the still`() {
        grid(Form.Phone, "looks-phone")
    }

    /** Four looks a row on a TV. */
    @Test
    @Config(qualifiers = "w960dp-h540dp-xhdpi")
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `on a TV the grid is four looks a row`() {
        grid(Form.Tv, "looks-tv")
    }

    private fun grid(
        form: Form,
        name: String,
    ) {
        compose.setContent {
            MarqueeTheme(form) {
                Column(Modifier.background(Marquee.colors.bg).padding(16.dp)) { LookChooser(SubtitleLook.Standard) {} }
            }
        }
        compose.waitForIdle()
        val first = tile(SubtitleLook.Standard).fetchSemanticsNode().boundsInRoot
        val second = tile(SubtitleLook.Classic).fetchSemanticsNode().boundsInRoot
        val perRow = if (form == Form.Tv) 4 else 2
        val row =
            StreamChoiceCopy.Looks.ALL.keys
                .elementAt(perRow)
        assertEquals(first.top, second.top, 1f)
        assertTrue(tile(row).fetchSemanticsNode().boundsInRoot.top > first.bottom, "look $perRow is on the first row")
        saveShot(compose.onRoot().captureToImage().asAndroidBitmap(), name)
    }
}
