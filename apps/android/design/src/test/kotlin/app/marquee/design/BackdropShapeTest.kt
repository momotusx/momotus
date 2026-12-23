package app.marquee.design

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.Uri
import coil3.asImage
import coil3.decode.DataSource
import coil3.fetch.FetchResult
import coil3.fetch.Fetcher
import coil3.fetch.ImageFetchResult
import coil3.request.Options
import org.junit.After
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

/**
 * A title page shows its cover upright and its wide backdrop on its side. Each one fades in over the other, and is
 * cropped by its own shape: on 2026-12-23 a phone turned and turned back kept the cover zoomed in, its top cut off.
 */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], qualifiers = "mdpi")
class BackdropShapeTest {
    @get:Rule
    val compose = createComposeRule()

    private var url by mutableStateOf(COVER)
    private var box by mutableStateOf(UPRIGHT)

    @Before
    fun pictures() {
        val factory =
            Fetcher.Factory<Uri> { data, _: Options, _: ImageLoader ->
                Fetcher {
                    val cover = data.toString() == COVER
                    val picture = if (cover) framed(40, 60, Color.Green) else framed(160, 90, Color.Red)
                    val image = picture.asImage()
                    ImageFetchResult(image, isSampled = false, dataSource = DataSource.NETWORK) as FetchResult
                }
            }
        SingletonImageLoader.setUnsafe(
            ImageLoader
                .Builder(RuntimeEnvironment.getApplication())
                // A picture still in memory lands without a fade, and the fault was in the fade.
                .memoryCache(null)
                .components { add(factory) }
                .build(),
        )
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                Backdrop(url, Modifier.size(box).testTag("art"), alignment = Alignment.TopCenter)
            }
        }
    }

    @After
    fun reset() = SingletonImageLoader.reset()

    @Test
    fun `a phone turned and turned back shows each picture whole`() {
        showsWhole(Color.Green)
        turn(BACKDROP, SIDEWAYS)
        showsWhole(Color.Red)
        turn(COVER, UPRIGHT)
        showsWhole(Color.Green)
    }

    private fun turn(
        to: String,
        size: DpSize,
    ) = compose.runOnIdle {
        url = to
        box = size
    }

    /** The picture's frame, [color], sits at all four corners: nothing of it is cut off. */
    private fun showsWhole(color: Color) =
        compose.waitUntil("the whole picture in $color", 5_000) {
            val map = compose.onNodeWithTag("art").captureToImage().toPixelMap()
            val (right, bottom) = map.width - 2 to map.height - 2
            listOf(map[1, 1], map[right, 1], map[1, bottom], map[right, bottom]).all { it == color }
        }

    /** A blue picture in a 4 px frame of [color]. */
    private fun framed(
        width: Int,
        height: Int,
        color: Color,
    ): Bitmap =
        Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888).apply {
            eraseColor(color.toArgb())
            Canvas(this).drawRect(
                4f,
                4f,
                width - 4f,
                height - 4f,
                Paint().apply { this.color = Color.Blue.toArgb() },
            )
        }

    private companion object {
        const val COVER = "https://images.metahub.space/poster/big/tt0/img"
        const val BACKDROP = "https://images.metahub.space/background/medium/tt0/img"
        val UPRIGHT = DpSize(40.dp, 60.dp)
        val SIDEWAYS = DpSize(160.dp, 90.dp)
    }
}
