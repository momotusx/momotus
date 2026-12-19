package app.marquee.player

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.TextPaint
import android.text.style.CharacterStyle
import android.text.style.LineBackgroundSpan
import android.text.style.UpdateAppearance
import androidx.annotation.ColorInt
import androidx.core.content.res.ResourcesCompat
import androidx.media3.common.text.Cue
import androidx.media3.ui.CaptionStyleCompat
import app.marquee.core.model.SubtitleLook
import app.marquee.core.model.SubtitleSize
import kotlin.math.max
import android.graphics.Color as AndroidColor
import app.marquee.design.R as DesignR

/**
 * A subtitle look as this app draws it (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1, the design page's
 * `LOOKS` and `NETFLIX`). Media3's SubtitleView paints the text: the typeface, colour and outline go in through
 * [CaptionStyleCompat], the soft shadow and the rounded boxes as spans on each cue ([styled]), which its painter draws
 * with the text. Sizes and lengths are in em, of the text size.
 */
data class Look(
    /** The text's size as a share of the picture's own height, on a TV and on a phone. */
    val tv: Float,
    val phone: Float,
    val font: LookFont,
    @param:ColorInt val color: Int,
    /** A thin black outline (Media3's), under the [shadow]. */
    val edge: Boolean = false,
    val shadow: Shadow? = null,
    val box: Box? = null,
    /** The longest line before it wraps ([wrapLines]); null never wraps. */
    val limit: Int? = LINE_LIMIT,
    /** A dark floor rises from the picture's foot while a line shows. */
    val floor: Boolean = false,
    /** The foot's position over the picture's foot when the profile keeps the default (the system look's 4%). */
    val foot: Int? = null,
    /** The lines sit in the lower black band when it holds them. */
    val band: Boolean = false,
)

/** A soft shadow: its blur and its drop, em, as CSS `text-shadow: 0 dy blur color`. */
data class Shadow(
    val blur: Float,
    val dy: Float,
    @param:ColorInt val color: Int,
)

/**
 * A box behind the text: one per line, or [one] around every line. Padding across and over and under, em; [radius]
 * em, or [FULL] for pill ends; [gap] em between two lines' boxes.
 */
data class Box(
    @param:ColorInt val color: Int,
    val x: Float,
    val top: Float = 0f,
    val bottom: Float = 0f,
    val radius: Float = 0f,
    val one: Boolean = false,
    val gap: Float = 0f,
    /** The lines keep to the left of a centred block (the mono look). */
    val left: Boolean = false,
)

enum class LookFont { Inter500, Inter600, Inter700, System, Serif, Mono }

/** Pill ends: a radius of half the box's height. */
const val FULL = -1f

/** Lines longer than this many characters wrap (2.1.4); the large and mono looks keep to fewer. */
const val LINE_LIMIT = 42

private fun argb(
    alpha: Float,
    rgb: Int,
) = AndroidColor.argb(
    (alpha * 255 + 0.5f).toInt(),
    AndroidColor.red(rgb),
    AndroidColor.green(rgb),
    AndroidColor.blue(rgb),
)

private val BLACK = AndroidColor.BLACK

/** Every look's values, as the design page draws them (2.1.1); a look from a newer core draws as the default. */
fun look(of: SubtitleLook): Look =
    when (of) {
        SubtitleLook.Classic -> {
            Look(
                0.0407f,
                0.041f,
                LookFont.Inter500,
                argb(0.92f, AndroidColor.WHITE),
                box = Box(argb(0.6f, BLACK), x = 0.14f),
                limit = null,
            )
        }

        SubtitleLook.CleanEdge -> {
            Look(
                0.058f,
                0.062f,
                LookFont.Inter600,
                AndroidColor.WHITE,
                edge = true,
                shadow = Shadow(0.25f, 0.05f, argb(0.65f, BLACK)),
            )
        }

        SubtitleLook.SoftBox -> {
            Look(
                0.056f,
                0.059f,
                LookFont.Inter500,
                AndroidColor.WHITE,
                box = Box(argb(0.72f, BLACK), 0.75f, 0.3f, 0.36f, 0.2f, one = true),
            )
        }

        SubtitleLook.Bars -> {
            Look(0.059f, 0.062f, LookFont.Inter500, AndroidColor.WHITE, box = Box(BLACK, 0.45f, 0.06f, 0.1f))
        }

        SubtitleLook.Yellow -> {
            Look(
                0.058f,
                0.062f,
                LookFont.Inter600,
                0xFFFFE46B.toInt(),
                edge = true,
                shadow = Shadow(0.22f, 0.06f, argb(0.7f, BLACK)),
            )
        }

        SubtitleLook.System -> {
            Look(
                0.056f,
                0.06f,
                LookFont.System,
                AndroidColor.WHITE,
                shadow = Shadow(0.45f, 0.04f, argb(0.75f, BLACK)),
                foot = 4,
            )
        }

        SubtitleLook.Large -> {
            Look(
                0.064f,
                0.07f,
                LookFont.Inter700,
                AndroidColor.WHITE,
                shadow = Shadow(0.12f, 0.03f, argb(0.6f, BLACK)),
                limit = 37,
                floor = true,
            )
        }

        SubtitleLook.Serif -> {
            Look(
                0.059f,
                0.065f,
                LookFont.Serif,
                0xFFF6EFDF.toInt(),
                edge = true,
                shadow = Shadow(0.22f, 0.05f, argb(0.7f, BLACK)),
            )
        }

        // Flat glass at 80% here: Android's caption view cannot blur what is behind it (2.1.6).
        SubtitleLook.Glass -> {
            Look(
                0.056f,
                0.059f,
                LookFont.Inter500,
                AndroidColor.WHITE,
                box = Box(argb(0.8f, AndroidColor.rgb(38, 38, 40)), 0.6f, 0.08f, 0.12f, FULL, gap = 0.18f),
            )
        }

        SubtitleLook.Band -> {
            Look(
                0.048f,
                0.056f,
                LookFont.Inter500,
                AndroidColor.WHITE,
                edge = true,
                shadow = Shadow(0.14f, 0.04f, argb(0.8f, BLACK)),
                band = true,
            )
        }

        SubtitleLook.Mono -> {
            Look(
                0.052f,
                0.054f,
                LookFont.Mono,
                AndroidColor.WHITE,
                box = Box(argb(0.82f, BLACK), 0.7f, 0.35f, 0.4f, 0.18f, one = true, left = true),
                limit = 38,
            )
        }

        // The Netflix-like default: Inter 700, white, a soft black shadow all round, no box.
        SubtitleLook.Standard, SubtitleLook.Unknown -> {
            Look(0.056f, 0.06f, LookFont.Inter700, AndroidColor.WHITE, shadow = Shadow(0.14f, 0f, BLACK))
        }
    }

/** The cues' text size as a share of the picture's height: the look's, on a TV or a phone, times the profile's size. */
fun lookText(
    of: SubtitleLook,
    tv: Boolean,
    size: SubtitleSize,
): Float = look(of).let { if (tv) it.tv else it.phone } * subtitleScale(size)

/** The look's typeface: Inter at its weight from the app's fonts, the platform's own, its serif, or IBM Plex Mono. */
fun Look.typeface(context: Context): Typeface =
    when (font) {
        LookFont.Inter500 -> font(context, DesignR.font.inter_medium)
        LookFont.Inter600 -> font(context, DesignR.font.inter_semibold)
        LookFont.Inter700 -> font(context, DesignR.font.inter_bold)
        LookFont.Mono -> font(context, DesignR.font.ibm_plex_mono_medium)
        LookFont.System -> Typeface.create("sans-serif-medium", Typeface.NORMAL)
        LookFont.Serif -> Typeface.SERIF
    }

private fun font(
    context: Context,
    id: Int,
): Typeface = ResourcesCompat.getFont(context, id) ?: Typeface.DEFAULT

/**
 * The style Media3 draws a look's text in: its colour and typeface, its outline; no background or window of
 * Media3's own, as the boxes are spans ([styled]).
 */
fun Look.captionStyle(typeface: Typeface): CaptionStyleCompat =
    CaptionStyleCompat(
        color,
        AndroidColor.TRANSPARENT,
        AndroidColor.TRANSPARENT,
        if (edge) CaptionStyleCompat.EDGE_TYPE_OUTLINE else CaptionStyleCompat.EDGE_TYPE_NONE,
        BLACK,
        typeface,
    )

/**
 * A text cue in the look: its shadow and its box as spans over the whole text. A picture cue, and One box's joined
 * cue (which draws its own window), keep theirs.
 */
fun Look.styled(cue: Cue): Cue {
    val text = cue.text
    if (cue.bitmap != null || text.isNullOrEmpty()) return cue
    val lineBox = if (box != null && !cue.windowColorSet) LineBoxSpan(box, cue.textAlignment) else null
    val spans = listOfNotNull(shadow?.let(::ShadowSpan), lineBox)
    if (spans.isEmpty()) return cue
    val styled = SpannableStringBuilder(text)
    spans.forEach { styled.setSpan(it, 0, styled.length, Spanned.SPAN_INCLUSIVE_INCLUSIVE) }
    val built = cue.buildUpon().setText(styled)
    // Mono's left edge is for lines at the foot; a line the file placed keeps its own alignment.
    if (box?.left == true && linesOverFoot(cue) != null) built.setTextAlignment(Layout.Alignment.ALIGN_NORMAL)
    return built.build()
}

/**
 * A soft shadow round the letters (CSS `text-shadow` with a blur), which Media3's own drop shadow cannot draw: its
 * radius and offset are fixed. Skia blurs with a sigma of 0.577 radius + 0.5, CSS with half the blur.
 */
class ShadowSpan(
    private val shadow: Shadow,
) : CharacterStyle(),
    UpdateAppearance {
    override fun updateDrawState(paint: TextPaint) {
        val px = paint.textSize
        val radius = max(MIN_RADIUS, (shadow.blur * px / 2 - SKIA_SIGMA_BIAS) / SKIA_SIGMA_SCALE)
        paint.setShadowLayer(radius, 0f, shadow.dy * px, shadow.color)
    }

    private companion object {
        const val SKIA_SIGMA_SCALE = 0.57735f
        const val SKIA_SIGMA_BIAS = 0.5f
        const val MIN_RADIUS = 0.01f
    }
}

/**
 * A look's box: behind each line, fitted to its words, or one box round them all ([Box.one]) the width of the widest,
 * with rounded corners Media3's line background does not have. The layout Media3 makes is the cue's width, so a line's
 * own extent comes from measuring it and the cue's [alignment].
 */
class LineBoxSpan(
    private val box: Box,
    private val alignment: Layout.Alignment?,
) : LineBackgroundSpan {
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val rect = RectF()
    private val path = Path()

    override fun drawBackground(
        canvas: Canvas,
        paint: Paint,
        left: Int,
        right: Int,
        top: Int,
        baseline: Int,
        bottom: Int,
        text: CharSequence,
        start: Int,
        end: Int,
        lineNumber: Int,
    ) {
        val measure = paint as? TextPaint ?: TextPaint(paint)
        val px = measure.textSize
        val words = trimmedEnd(text, start, end)
        if (!box.one && words <= start) return
        val measured =
            if (box.one) {
                lines(text).maxOf { (a, b) -> Layout.getDesiredWidth(text, a, b, measure) }
            } else {
                Layout.getDesiredWidth(text, start, words, measure)
            }
        val width = measured.coerceAtMost((right - left).toFloat())
        val from =
            when {
                box.left || alignment == Layout.Alignment.ALIGN_NORMAL -> left.toFloat()
                alignment == Layout.Alignment.ALIGN_OPPOSITE -> right - width
                else -> (left + right - width) / 2
            }
        val first = !box.one || lineNumber == 0
        val last = !box.one || end >= text.length
        // One box's padding over its first line and under its last; a line's box keeps to its line's height (its
        // padding is the line's own leading), less half the gap between two lines.
        val over = if (box.one) (if (first) box.top * px else 0f) else -box.gap * px / 2
        val under = if (box.one) (if (last) box.bottom * px else 0f) else -box.gap * px / 2
        rect.set(from - box.x * px, top - over, from + width + box.x * px, bottom + under)
        val r = if (box.radius == FULL) rect.height() / 2 else box.radius * px
        val topR = if (first) r else 0f
        val bottomR = if (last) r else 0f
        path.reset()
        path.addRoundRect(
            rect,
            floatArrayOf(topR, topR, topR, topR, bottomR, bottomR, bottomR, bottomR),
            Path.Direction.CW,
        )
        fill.color = box.color
        canvas.drawPath(path, fill)
    }

    /** The text's own lines (its breaks), as start and end. ponytail: lines the layout wraps on its own count as one. */
    private fun lines(text: CharSequence): List<Pair<Int, Int>> {
        val out = mutableListOf<Pair<Int, Int>>()
        var at = 0
        for (i in 0..text.length) {
            if (i == text.length || text[i] == '\n') {
                out += at to trimmedEnd(text, at, i)
                at = i + 1
            }
        }
        return out
    }

    private fun trimmedEnd(
        text: CharSequence,
        start: Int,
        end: Int,
    ): Int {
        var e = end
        while (e > start && text[e - 1].isWhitespace()) e--
        return e
    }
}

/**
 * The text cues set from the foot wrapped at the look's [limit] (2.1.4): a line longer than it breaks greedily at
 * spaces, the file's breaks kept, a word longer than the limit alone on its line; a line with no space (CJK) and a cue
 * its file placed (a sign) stay as they are. Spans (italics) keep to their words, as only spaces turn into breaks.
 */
fun wrapLines(
    cue: Cue,
    limit: Int?,
): Cue {
    val text = cue.text
    if (limit == null || text.isNullOrEmpty() || linesOverFoot(cue) == null) return cue
    val breaks = wrapBreaks(text.toString(), limit)
    if (breaks.isEmpty()) return cue
    val wrapped = SpannableStringBuilder(text)
    breaks.forEach { wrapped.replace(it, it + 1, "\n") }
    return cue.buildUpon().setText(wrapped).build()
}

/** The spaces in [text] that turn into breaks so no line runs over [limit] characters (UTF-16 units). */
fun wrapBreaks(
    text: String,
    limit: Int,
): List<Int> {
    val out = mutableListOf<Int>()
    var start = 0
    for (end in (text.indices.filter { text[it] == '\n' } + text.length)) {
        if (end - start > limit) {
            var lineStart = start
            var lastSpace = -1
            for (i in start until end) {
                if (text[i] == ' ') {
                    if (i - lineStart > limit && lastSpace >= 0) {
                        out += lastSpace
                        lineStart = lastSpace + 1
                    }
                    lastSpace = i
                }
            }
            if (end - lineStart > limit && lastSpace >= lineStart) out += lastSpace
        }
        start = end + 1
    }
    return out
}
