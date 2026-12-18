package app.marquee.player

import android.text.Layout
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.viewinterop.AndroidView
import androidx.media3.common.text.Cue
import androidx.media3.ui.SubtitleView
import app.marquee.core.model.SubtitleLook

/**
 * A look's preview for Settings' Subtitle look (2.6): [words] (the shared sample line) drawn by the player's own renderer (Media3's
 * SubtitleView, with the look's spans and wrap) over the bundled still, its letters larger than life so the look reads
 * in a tile. Unseen by a screen reader: the tile says the look's name.
 */
@Composable
fun LookPreview(
    of: SubtitleLook,
    words: String,
    modifier: Modifier = Modifier,
) {
    val look = look(of)
    val context = LocalContext.current
    val typeface = remember(look.font) { look.typeface(context) }
    val style = remember(look, typeface) { look.captionStyle(typeface) }
    // Its size as laid out, for the cues' fit; no subcomposition, so a grid may ask its height first.
    var size by remember { mutableStateOf(IntSize.Zero) }
    Box(modifier.fillMaxWidth().aspectRatio(STILL_RATIO).onSizeChanged { size = it }) {
        Image(
            painterResource(R.drawable.subtitle_look_still),
            contentDescription = null,
            modifier = Modifier.fillMaxSize(),
            contentScale = ContentScale.Crop,
        )
        if (look.floor) {
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .fillMaxHeight(FLOOR_SHARE)
                    .background(
                        Brush.verticalGradient(listOf(Color.Transparent, Color.Black.copy(alpha = FLOOR_ALPHA))),
                    ),
            )
        }
        val frame = CueFrame(bottom = PREVIEW_FOOT, text = look.tv * LARGER)
        val cue =
            Cue
                .Builder()
                .setText(words)
                .setLine(-1f, Cue.LINE_TYPE_NUMBER)
                .setPosition(0.5f)
                .setPositionAnchor(Cue.ANCHOR_TYPE_MIDDLE)
                .setSize(1f)
                .setTextAlignment(Layout.Alignment.ALIGN_CENTER)
                .build()
        AndroidView(
            factory = { SubtitleView(it) },
            update = {
                it.setStyle(style)
                it.setFractionalTextSize(frame.text)
                if (size.height > 0) {
                    it.setCues(
                        fitted(
                            listOf(wrapLines(cue, look.limit)),
                            frame,
                            style,
                            size.width.toFloat(),
                            size.height.toFloat(),
                            look,
                        ),
                    )
                }
            },
            modifier = Modifier.fillMaxSize(),
        )
    }
}

/** The still's width over its height (960 by 400). */
private const val STILL_RATIO = 2.4f

/** The preview's letters over the look's own size: larger than life, as the design's tiles (3.6 times), so a tile reads. */
private const val LARGER = 3.6f

/** The preview line's foot over the still's bottom, a share of its height. */
private const val PREVIEW_FOOT = 0.1f
