package app.marquee.player

import android.graphics.Bitmap
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.model.DeckView
import app.marquee.design.Form
import app.marquee.design.Icons
import app.marquee.design.LocalReducedMotion
import app.marquee.design.Marquee
import app.marquee.design.MarqueeFonts
import app.marquee.design.MqText
import app.marquee.design.SecondaryButton
import app.marquee.design.TextRole
import app.marquee.design.Tokens
import coil3.SingletonImageLoader
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import coil3.request.allowHardware
import coil3.toBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.roundToInt

/**
 * The loading screen (plans/player-polish.md 1.2, design/DECISION.md "Loading"): until the first frame the title's
 * [backdrop] at 30 percent with a light blur over black; on a later stall no backdrop, so the paused frame shows.
 * The title's [mark] (its logo trimmed, [rememberTitleMark], or its name in display type when it has no logo; nothing
 * while the logo loads) fills from a faint copy to solid as [fill] goes from 0 to 1; under it the core's [lines],
 * small and quiet, and under them [choose] ("Choose another version") in a slot reserved from the first frame, shown
 * once [chooseShown] (the core's chooseAnother: 20 s into the start, 30 s into a stall) and said once. A gentle pulse,
 * none under reduced motion. Nothing here takes focus by itself: on a TV the first D-pad key after the button shows
 * moves to [chooseFocus], and the remote's Back cancels. [fill] is read here only, and its easing only where the mark
 * is drawn, so the fill redraws and recomposes nothing around it.
 *
 * From 8 s into a start the core may send a fact card ([deck], plans/loading-deck-build.md): the head (mark, words and
 * Choose another) moves to the top left in the panel time with the house ease, a shade comes over the backdrop, and
 * the card shows under the head ([LoadingDeck]); on TV the remote's Back hint at the foot. Never over a stall.
 */
@Composable
fun LoadingLayer(
    title: String,
    mark: TitleMark,
    backdrop: String?,
    fill: () -> Float,
    lines: List<String>,
    modifier: Modifier = Modifier,
    /** Until the first frame: the black stage under the backdrop. False over a paused frame. */
    opening: Boolean = true,
    /** Choose another version: stops this start and opens Versions; null where it is not offered. */
    choose: (() -> Unit)? = null,
    chooseShown: Boolean = false,
    chooseFocus: FocusRequester? = null,
    chooseFocusChange: ((Boolean) -> Unit)? = null,
    /** The core's fact card on screen (`PlaybackSnapshot.deck`); drawn over a start only. */
    deck: DeckView? = null,
    /** Where the head goes with a card, past the display cutout: the TV safe area when null; past Back on a phone. */
    headAt: DpOffset? = null,
) {
    val tv = Marquee.form == Form.Tv
    val reduced = LocalReducedMotion.current
    val target = fill().coerceIn(0f, 1f)
    val shown = animateFloatAsState(target, tween(if (reduced) 0 else FILL_EASE_MS), label = "fill")
    val card = deck.takeIf { opening }
    val decked = card != null
    // 0 centered, 1 at the top left: read where the head is placed and the deck drawn, so the move only relays them.
    val move = animateFloatAsState(if (decked) 1f else 0f, tween(Marquee.panelMs, easing = Tokens.ease), label = "head")
    val safe = Marquee.safe
    val at = headAt ?: DpOffset(safe.side, safe.top)
    val density = LocalDensity.current
    val cutout = WindowInsets.displayCutout
    val direction = LocalLayoutDirection.current
    val headX = with(density) { at.x.roundToPx() } + cutout.getLeft(density, direction)
    val headY = with(density) { at.y.roundToPx() } + cutout.getTop(density)
    // The head's own height once it moved: the card starts under it.
    var headHeight by remember { mutableIntStateOf(0) }
    Box(
        modifier
            .fillMaxSize()
            .then(if (opening) Modifier.background(Color.Black) else Modifier)
            .testTag(LOADING_TAG)
            .semantics {
                contentDescription = "Loading $title"
                progressBarRangeInfo = ProgressBarRangeInfo(target, 0f..1f)
            },
        contentAlignment = Alignment.Center,
    ) {
        if (opening && backdrop != null) {
            AsyncImage(
                model = backdrop,
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier =
                    Modifier
                        .fillMaxSize()
                        .graphicsLayer {
                            alpha = BACKDROP_ALPHA
                            // The blur's soft edge stays off screen.
                            scaleX = 1.06f
                            scaleY = 1.06f
                        }.blur(if (tv) 12.dp else 8.dp),
            )
        }
        if (opening) {
            // Keeps the card's words at contrast over a bright backdrop; only with a card.
            val shade =
                animateFloatAsState(if (decked) 1f else 0f, tween(if (reduced) 0 else SHADE_MS), label = "shade")
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer { alpha = shade.value }
                    .background(Brush.verticalGradient(listOf(SHADE_TOP, SHADE_FOOT))),
            )
        }
        BoxWithConstraints(Modifier.fillMaxSize()) {
            // About 40 percent of the width on TV and 70 on the phone, held by its height when stacked (the frames);
            // beside a card a small mark (the mock's 360 by 140 on TV, 150 by 48 on the phone).
            val wide =
                when {
                    decked -> if (tv) 360.dp else 150.dp
                    else -> maxWidth * (if (tv) 0.4f else 0.7f)
                }
            val tall =
                when {
                    decked -> if (tv) 140.dp else 48.dp
                    else -> maxHeight * (if (tv) 0.45f else 0.6f)
                }
            HeadLayout(
                decked,
                Modifier
                    .layout { measurable, constraints ->
                        val head = measurable.measure(constraints.copy(minWidth = 0, minHeight = 0))
                        layout(constraints.maxWidth, constraints.maxHeight) {
                            val t = move.value
                            val x = mix((constraints.maxWidth - head.width) / 2f, headX.toFloat(), t)
                            val y = mix((constraints.maxHeight - head.height) / 2f, headY.toFloat(), t)
                            head.place(x.roundToInt(), y.roundToInt())
                        }
                    }.onSizeChanged { headHeight = it.height },
            ) {
                Pulse(enabled = !reduced) {
                    Filled({ shown.value }) {
                        if (mark is TitleMark.Logo) {
                            val logo = mark.image
                            val k = minOf(wide.value / logo.width, tall.value / logo.height)
                            Image(
                                logo,
                                contentDescription = null,
                                modifier = Modifier.size((logo.width * k).dp, (logo.height * k).dp),
                            )
                        } else if (mark is TitleMark.Name) {
                            BasicText(
                                title,
                                Modifier.widthIn(max = if (decked) (if (tv) 640.dp else 240.dp) else wide),
                                style =
                                    TextStyle(
                                        color = Color.White,
                                        fontSize = nameSize(tv, decked),
                                        lineHeight = 1.1.em,
                                        fontFamily = MarqueeFonts.display,
                                        fontWeight = FontWeight.Bold,
                                        letterSpacing = (-0.02).em,
                                        textAlign = if (decked) TextAlign.Start else TextAlign.Center,
                                    ),
                                maxLines = 3,
                            )
                        }
                    }
                }
                Column(
                    horizontalAlignment = if (decked) Alignment.Start else Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(wordsGap(tv, decked)),
                ) {
                    Column(
                        Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                        horizontalAlignment = if (decked) Alignment.Start else Alignment.CenterHorizontally,
                    ) {
                        lines.forEach {
                            MqText(
                                it,
                                role = TextRole.Caption,
                                color = Marquee.colors.muted,
                                textAlign = if (decked) TextAlign.Start else TextAlign.Center,
                            )
                        }
                    }
                    if (choose != null) ChooseAnother(choose, chooseShown, chooseFocus, chooseFocusChange)
                }
            }
        }
        // Outside the live region above: a new card is never announced. Never focusable, takes no key.
        if (card != null) {
            val gap = if (tv) 40.dp else 10.dp
            val top = with(density) { (at.y.roundToPx() + headHeight).toDp() } + gap
            LoadingDeck(
                card,
                PaddingValues(
                    start = safe.side,
                    end = safe.side,
                    top = top,
                    bottom = if (tv) safe.bottom + 70.dp else 26.dp,
                ),
                Modifier
                    .windowInsetsPadding(WindowInsets.displayCutout)
                    .graphicsLayer { alpha = move.value },
            )
            if (tv) BackHint()
        }
    }
}

/**
 * The head's two parts, the mark and its words: stacked and centered on the plain loading screen, side by side and
 * centered on one line beside a card. One layout for both, so the words (and a focused Choose another) stay the same
 * nodes when a card comes.
 */
@Composable
private fun HeadLayout(
    decked: Boolean,
    modifier: Modifier,
    content: @Composable () -> Unit,
) {
    val tv = Marquee.form == Form.Tv
    val gap = with(LocalDensity.current) { headGap(tv, decked).roundToPx() }
    Layout(content, modifier) { measurables, constraints ->
        val loose = constraints.copy(minWidth = 0, minHeight = 0)
        val mark = measurables[0].measure(loose)
        val words = measurables[1].measure(loose)
        if (decked) {
            val height = maxOf(mark.height, words.height)
            layout(mark.width + gap + words.width, height) {
                mark.place(0, (height - mark.height) / 2)
                words.place(mark.width + gap, (height - words.height) / 2)
            }
        } else {
            val width = maxOf(mark.width, words.width)
            layout(width, mark.height + gap + words.height) {
                mark.place((width - mark.width) / 2, 0)
                words.place((width - words.width) / 2, mark.height + gap)
            }
        }
    }
}

/** From [from] at 0 to [to] at 1. */
private fun mix(
    from: Float,
    to: Float,
    t: Float,
) = from + (to - from) * t

private fun nameSize(
    tv: Boolean,
    decked: Boolean,
) = when {
    decked -> if (tv) 72.sp else 24.sp
    else -> if (tv) 120.sp else 56.sp
}

private fun wordsGap(
    tv: Boolean,
    decked: Boolean,
) = when {
    decked -> if (tv) 16.dp else 6.dp
    else -> if (tv) 40.dp else 16.dp
}

private fun headGap(
    tv: Boolean,
    decked: Boolean,
) = when {
    decked -> if (tv) 28.dp else 14.dp
    else -> if (tv) 40.dp else 16.dp
}

/**
 * "Choose another version" under the stage line (plans/versions-android-spec.md, section 6): drawn from the first
 * frame so nothing shifts when it shows, invisible, not focusable and silent until [shown]; then said once.
 */
@Composable
private fun ChooseAnother(
    choose: () -> Unit,
    shown: Boolean,
    focus: FocusRequester?,
    onFocusChange: ((Boolean) -> Unit)?,
) {
    // Said once, politely, from the visible slot itself: a live region with no size is not read.
    Box(
        Modifier.testTag(CHOOSE_TAG).then(
            if (shown) {
                Modifier.semantics {
                    liveRegion = LiveRegionMode.Polite
                    contentDescription = CHOOSE_SAID
                }
            } else {
                Modifier
            },
        ),
        contentAlignment = Alignment.Center,
    ) {
        SecondaryButton(
            CHOOSE_ANOTHER,
            { if (shown) choose() },
            Modifier
                .then(if (shown) Modifier else Modifier.alpha(0f).clearAndSetSemantics { })
                .focusProperties { canFocus = shown },
            icon = Icons.Layers,
            focusRequester = focus,
            onFocusChange = onFocusChange,
        )
    }
}

const val CHOOSE_ANOTHER = StreamChoiceCopy.CHOOSE_ANOTHER
private const val CHOOSE_SAID = StreamChoiceCopy.CHOOSE_ANOTHER_SAID
const val CHOOSE_TAG = "choose-another"

/** The faint copy of [content] and over it the solid copy revealed from the left to [fill], its edge feathered. */
@Composable
private fun Filled(
    fill: () -> Float,
    content: @Composable () -> Unit,
) {
    // The layer says the title once, in its own words: the two copies are only for the eye.
    Box(Modifier.clearAndSetSemantics { }) {
        Box(Modifier.graphicsLayer { alpha = FAINT }) { content() }
        Box(
            Modifier
                .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
                .drawWithContent {
                    drawContent()
                    val (from, to) = revealEdge(fill())
                    drawRect(
                        Brush.horizontalGradient(
                            listOf(Color.Black, Color.Transparent),
                            startX = size.width * from,
                            endX = size.width * to,
                        ),
                        blendMode = BlendMode.DstIn,
                    )
                },
        ) { content() }
    }
}

/** A slow breath of the mark while it waits: opacity and a small scale, two seconds each way. */
@Composable
private fun Pulse(
    enabled: Boolean,
    content: @Composable () -> Unit,
) {
    if (!enabled) return content()
    val breath = rememberInfiniteTransition(label = "pulse")
    val t by breath.animateFloat(0f, 1f, infiniteRepeatable(tween(PULSE_MS), RepeatMode.Reverse), label = "breath")
    Box(
        Modifier.graphicsLayer {
            alpha = 1f - 0.15f * t
            scaleX = 1f + 0.03f * t
            scaleY = 1f + 0.03f * t
        },
    ) { content() }
}

/**
 * Where the solid copy's edge runs, as shares of the mark's width: solid to the first, clear from the second, the
 * feather 6 percent wide between them; at 0 nothing shows, at 1 all of it (the frames' `p * 106 - 6`).
 */
fun revealEdge(fill: Float): Pair<Float, Float> {
    val from = fill.coerceIn(0f, 1f) * (1f + FEATHER) - FEATHER
    return from to from + FEATHER
}

/** The lines under the mark: what the player says now (the pick's "Starting ..."), then the core's words on a long wait. */
fun loadingLines(
    status: String?,
    caption: String?,
): List<String> = listOfNotNull(status, caption?.takeIf { it != status })

/**
 * The fill once the player has the URL (plans/core-protocol.md, `start`): from where the core's fill got ([base]) to
 * full as the player's buffer ahead of the playhead reaches its start threshold, as Stremio fills a link from the
 * player's own buffer.
 */
fun bufferFill(
    base: Float,
    aheadMs: Long,
    thresholdMs: Long,
): Float = base + (1f - base) * (aheadMs.toFloat() / thresholdMs).coerceIn(0f, 1f)

/** The drawn box of a logo inside its transparent margins: the rows and columns with a pixel over [alpha]; null if none. */
fun drawnBox(
    pixels: IntArray,
    width: Int,
    height: Int,
    alpha: Int = 16,
): IntRect? {
    var left = width
    var top = height
    var right = -1
    var bottom = -1
    for (y in 0 until height) {
        for (x in 0 until width) {
            if (pixels[y * width + x] ushr 24 > alpha) {
                if (x < left) left = x
                if (x > right) right = x
                if (y < top) top = y
                bottom = y
            }
        }
    }
    return if (right < 0) null else IntRect(left, top, right + 1, bottom + 1)
}

/** What the loading screen fills: the title's logo, its name when it has no logo (or it does not load), nothing yet. */
sealed interface TitleMark {
    /** A logo is on its way: an empty mark, so the name never shows for a moment and gives way to it. */
    data object Waiting : TitleMark

    data class Logo(
        val image: ImageBitmap,
    ) : TitleMark

    data object Name : TitleMark
}

/** The mark for a logo at [url], [image] once it loaded, [done] once the load ended either way. */
fun titleMark(
    url: String?,
    image: ImageBitmap?,
    done: Boolean,
): TitleMark =
    when {
        image != null -> TitleMark.Logo(image)
        url != null && !done -> TitleMark.Waiting
        else -> TitleMark.Name
    }

/**
 * The title's mark from its logo at [url], trimmed to its drawn box (logos come with wide transparent margins, Apple
 * trims them too): nothing while it loads, the name for no logo or one that does not load.
 */
@Composable
fun rememberTitleMark(url: String?): TitleMark {
    val context = LocalContext.current
    val mark by produceState<TitleMark>(titleMark(url, null, done = false), url) {
        value = titleMark(url, null, done = false)
        if (url == null) return@produceState
        val request =
            ImageRequest
                .Builder(context)
                .data(url)
                .size(LOGO_PX)
                .allowHardware(false)
                .build()
        val image =
            (SingletonImageLoader.get(context).execute(request) as? SuccessResult)?.let {
                withContext(Dispatchers.Default) { trimmed(it.image.toBitmap()) }
            }
        value = titleMark(url, image, done = true)
    }
    return mark
}

private fun trimmed(bitmap: Bitmap): ImageBitmap? {
    val pixels = IntArray(bitmap.width * bitmap.height)
    bitmap.getPixels(pixels, 0, bitmap.width, 0, 0, bitmap.width, bitmap.height)
    val box = drawnBox(pixels, bitmap.width, bitmap.height) ?: return null
    return Bitmap.createBitmap(bitmap, box.left, box.top, box.width, box.height).asImageBitmap()
}

/** The loading layer, for tests. */
const val LOADING_TAG = "player-loading"

private const val BACKDROP_ALPHA = 0.3f
private const val SHADE_MS = 400
private val SHADE_TOP = Color.Black.copy(alpha = 0.3f)
private val SHADE_FOOT = Color.Black.copy(alpha = 0.55f)
private const val FAINT = 0.2f
private const val FEATHER = 0.06f
private const val FILL_EASE_MS = 900
private const val PULSE_MS = 2_000
private const val LOGO_PX = 800
