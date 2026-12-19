package app.marquee.player

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Rect
import android.graphics.Typeface
import android.text.Layout
import android.text.SpannableStringBuilder
import android.text.Spanned
import android.text.style.StyleSpan
import android.view.View
import androidx.media3.common.text.Cue
import androidx.media3.ui.CaptionStyleCompat
import androidx.media3.ui.SubtitleView
import app.marquee.core.model.SubtitleLook
import app.marquee.core.model.SubtitleSize
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.io.File
import kotlin.test.assertEquals
import kotlin.test.assertNotEquals
import kotlin.test.assertNotNull
import kotlin.test.assertSame
import kotlin.test.assertTrue

/**
 * The subtitle looks (plans/2026-12-18-subtitle-menu-versions-panel.md 2.1) as Media3's own SubtitleView paints them:
 * the spike of 2.1.7 kept as tests. Each look is drawn on a transparent frame and read back pixel by pixel; every
 * shot is also written over the preview still to build/reports/look-shots for a look by eye.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class SubtitleLooksTest {
    private val context = RuntimeEnvironment.getApplication()
    private val width = 1280
    private val height = 720

    /** A WebVTT foot line as Media3 hands it over: centred, 100% wide. */
    private fun vtt(words: CharSequence) =
        Cue
            .Builder()
            .setText(words)
            .setLine(-1f, Cue.LINE_TYPE_NUMBER)
            .setPosition(0.5f)
            .setPositionAnchor(Cue.ANCHOR_TYPE_MIDDLE)
            .setSize(1f)
            .setTextAlignment(Layout.Alignment.ALIGN_CENTER)
            .build()

    /** A drawn frame: ARGB pixels, unpremultiplied. */
    private class Shot(
        val pixels: IntArray,
        val width: Int,
        val height: Int,
    ) {
        fun at(
            x: Int,
            y: Int,
        ) = if (x in 0 until width && y in 0 until height) pixels[y * width + x] else 0

        /** The letters: near opaque (classic's are 92% white) and light. */
        fun ink(p: Int) = Color.alpha(p) > 220 && Color.red(p) > 200

        /** A shadow or an edge: dark and showing. */
        fun dark(p: Int) = Color.alpha(p) > 8 && Color.red(p) < 90 && Color.green(p) < 90

        fun count(what: (Int) -> Boolean) = pixels.count(what)

        fun bounds(what: (Int) -> Boolean): Rect {
            val r = Rect(width, height, -1, -1)
            for (y in 0 until height) {
                for (x in 0 until width) {
                    if (what(pixels[y * width + x])) r.union(x, y)
                }
            }
            assertTrue(r.right >= 0, "nothing of it drawn")
            return r
        }
    }

    private fun draw(
        look: Look,
        name: String,
        words: String = "You never saw the ship.\nJust admit it.",
        style: CaptionStyleCompat = look.captionStyle(look.typeface(context)),
        dressed: Look? = look,
    ): Shot {
        val text = look.tv
        val frame = CueFrame(bottom = 0.1f, text = text)
        val view = SubtitleView(context)
        view.setStyle(style)
        view.setFractionalTextSize(text)
        view.setCues(
            fitted(listOf(wrapLines(vtt(words), look.limit)), frame, style, width.toFloat(), height.toFloat(), dressed),
        )
        view.measure(
            View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
            View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY),
        )
        view.layout(0, 0, width, height)
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        view.draw(Canvas(bitmap))
        save(bitmap, name)
        val pixels = IntArray(width * height).also { bitmap.getPixels(it, 0, width, 0, 0, width, height) }
        return Shot(pixels, width, height)
    }

    /** The shot over the preview still, for a look by eye (a failed CI run uploads build/reports). */
    private fun save(
        cues: Bitmap,
        name: String,
    ) {
        runCatching {
            val out = File("build/reports/look-shots").apply { mkdirs() }
            val shot = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(shot)
            BitmapFactory.decodeFile("../../shared/subtitle-look-still.jpg")?.let {
                canvas.drawBitmap(it, null, Rect(0, 0, width, height), null)
            }
            canvas.drawBitmap(cues, 0f, 0f, null)
            File(out, "$name.png").outputStream().use { shot.compress(Bitmap.CompressFormat.PNG, 100, it) }
        }
    }

    @Test
    fun `every look draws its letters in its colour, and each is written as a shot`() {
        for (of in SubtitleLook.entries - SubtitleLook.Unknown) {
            val look = look(of)
            val shot = draw(look, of.wire)
            val (r, g, b) = Triple(Color.red(look.color), Color.green(look.color), Color.blue(look.color))
            val near = { p: Int ->
                Color.red(p) - r in -20..20 && Color.green(p) - g in -20..20 &&
                    Color.blue(p) - b in -20..20
            }
            val letters = shot.bounds { Color.alpha(it) > 200 && near(it) }
            assertTrue(letters.width() > 100, "${of.wire}: no letters drawn ($letters)")
            assertTrue(
                shot.count { Color.alpha(it) > 200 && near(it) } > 200,
                "${of.wire}: its letters are not ${Integer.toHexString(look.color)}",
            )
        }
    }

    @Test
    fun `the default look's soft shadow reaches the painter all round, where Media3's drop shadow cannot`() {
        val standard = look(SubtitleLook.Standard)
        val soft = draw(standard, "spike-soft")
        // Media3's own drop shadow, its radius and offset fixed: the hard edge the spike had to beat.
        val drop =
            CaptionStyleCompat(
                Color.WHITE,
                Color.TRANSPARENT,
                Color.TRANSPARENT,
                CaptionStyleCompat.EDGE_TYPE_DROP_SHADOW,
                Color.BLACK,
                standard.typeface(context),
            )
        val hard = draw(standard, "spike-drop", style = drop, dressed = null)
        for ((name, shot) in listOf("soft" to soft, "drop" to hard)) assertTrue(shot.count(shot::ink) > 500, name)

        // All round: dark halo pixels 3 px and more over each column's topmost letter pixel, which a shadow dropped
        // down never reaches.
        fun over(shot: Shot): Int {
            val ink = shot.bounds(shot::ink)
            return (ink.left..ink.right).count { x ->
                val top = (ink.top..ink.bottom).firstOrNull { y -> shot.ink(shot.at(x, y)) } ?: return@count false
                (3..6).any { d -> shot.dark(shot.at(x, top - d)) }
            }
        }
        assertTrue(over(soft) > 20, "no shadow over the letters: ${over(soft)}")
        // The drop shadow reaches over a short letter only from its taller neighbour, shifted right (107 columns
        // against the soft shadow's 387 on CI).
        assertTrue(over(hard) * 2 < over(soft), "the drop shadow reached as far: ${over(hard)} against ${over(soft)}")
        // Soft: a halo that fades, more pixels part-dark than the hard edge has (1.48 times measured on CI).
        val halo = { s: Shot -> s.count { s.dark(it) && Color.alpha(it) < 200 } }
        assertTrue(halo(soft) > halo(hard) * 5 / 4, "the halo is no softer: ${halo(soft)} against ${halo(hard)}")
    }

    @Test
    fun `the look's typeface reaches the painter, Inter 700 heavier than Inter 500`() {
        val bold = look(SubtitleLook.Standard).copy(shadow = null)
        val medium = bold.copy(font = LookFont.Inter500)
        val heavy = draw(bold, "spike-inter700")
        val light = draw(medium, "spike-inter500")
        assertNotEquals(bold.typeface(context), Typeface.DEFAULT, "Inter did not load")
        assertTrue(
            heavy.count(heavy::ink) > light.count(light::ink) * 11 / 10,
            "700 drew no heavier: ${heavy.count(heavy::ink)} against ${light.count(light::ink)}",
        )
    }

    /** The box's pixels: dark, opaque enough, not the letters. */
    private fun boxBounds(
        shot: Shot,
        box: Box,
    ): Rect {
        val a = Color.alpha(box.color)
        return shot.bounds { Color.alpha(it) in a - 12..a + 12 && Color.red(it) < 60 }
    }

    @Test
    fun `boxes, square per line for classic and bars, a pill per line for glass, one rounded box for soft box`() {
        for (of in listOf(
            SubtitleLook.Classic,
            SubtitleLook.Glass,
            SubtitleLook.SoftBox,
            SubtitleLook.Mono,
            SubtitleLook.Bars,
        )) {
            val look = look(of)
            val box = assertNotNull(look.box)
            val shot = draw(look, "box-${of.wire}")
            val r = boxBounds(shot, box)
            val ink = shot.bounds(shot::ink)
            assertTrue(
                r.left < ink.left && r.right > ink.right,
                "${of.wire}: the box does not hold the letters, $r, $ink",
            )
            val corner = Color.alpha(shot.at(r.left, r.top))
            val side = Color.alpha(shot.at(r.left, r.top + r.height() / 4))
            if (box.radius == 0f) {
                assertTrue(corner > 100, "${of.wire}: a square box has its corner ($corner)")
            } else {
                assertTrue(corner < 40, "${of.wire}: a rounded box has no corner ($corner)")
                assertTrue(side > 100 || box.radius == FULL, "${of.wire}: its side is drawn ($side)")
            }
            // One box: no clear row between the two lines inside it, down its middle.
            val middle = (r.left + r.right) / 2
            val gaps = (r.top..r.bottom).count { y -> Color.alpha(shot.at(middle, y)) < 20 }
            if (box.one) assertEquals(0, gaps, "${of.wire}: one box, yet a gap between its lines")
            if (box.gap > 0f) assertTrue(gaps > 0, "${of.wire}: its lines' pills touch")
        }
    }

    @Test
    fun `the edged looks draw a dark outline the default look has not`() {
        val edged = draw(look(SubtitleLook.CleanEdge), "edge-cleanEdge")
        val plain = draw(look(SubtitleLook.Standard), "edge-standard")
        val solid = { s: Shot -> s.count { Color.alpha(it) > 230 && Color.red(it) < 40 } }
        assertTrue(solid(edged) > solid(plain) * 2, "no outline: ${solid(edged)} against ${solid(plain)}")
    }

    @Test
    fun `mono puts a line at the foot to the left, a line the file placed keeps its alignment`() {
        val mono = look(SubtitleLook.Mono)
        val foot =
            Cue
                .Builder()
                .setText("Nobody leaves.")
                .setTextAlignment(Layout.Alignment.ALIGN_CENTER)
                .build()
        assertEquals(Layout.Alignment.ALIGN_NORMAL, mono.styled(foot).textAlignment)
        // A WebVTT line placed by the file, two lines down from the top.
        val placed = foot.buildUpon().setLine(2f, Cue.LINE_TYPE_NUMBER).build()
        assertEquals(Layout.Alignment.ALIGN_CENTER, mono.styled(placed).textAlignment)
    }

    @Test
    fun `mono keeps its lines to the left of a centred block`() {
        val look = look(SubtitleLook.Mono)
        val shot = draw(look, "mono-left", words = "Nobody leaves.\nNot until we know who did it.")
        val box = boxBounds(shot, assertNotNull(look.box))
        assertEquals(width / 2f, (box.left + box.right) / 2f, width * 0.02f, "the block is not centred: $box")
        // Each line's first letter is at the block's left, the short line's too: a line's left is its leftmost ink
        // (a row under the baseline holds only a descender, the y of Nobody).
        val rows = (box.top..box.bottom).filter { y -> (box.left..box.right).any { x -> shot.ink(shot.at(x, y)) } }
        val lines =
            rows.fold(mutableListOf<MutableList<Int>>()) { acc, y ->
                if (acc.lastOrNull()?.last() == y - 1) acc.last().add(y) else acc.add(mutableListOf(y))
                acc
            }
        assertEquals(2, lines.size, "two lines: ${lines.map { it.first()..it.last() }}")
        val starts =
            lines.map { line -> line.minOf { y -> (box.left..box.right).first { x -> shot.ink(shot.at(x, y)) } } }
        assertTrue(
            starts.max() - starts.min() < 12,
            "the lines do not start together: ${starts.min()}..${starts.max()}",
        )
    }

    @Test
    fun `a look's style is its colour, typeface and outline, with no Media3 box, and the device's style wins`() {
        for (of in SubtitleLook.entries) {
            val look = look(of)
            val style = look.captionStyle(look.typeface(context))
            assertEquals(look.color, style.foregroundColor, of.wire)
            assertEquals(Color.TRANSPARENT, style.backgroundColor, of.wire)
            assertEquals(Color.TRANSPARENT, style.windowColor, of.wire)
            assertEquals(
                if (look.edge) CaptionStyleCompat.EDGE_TYPE_OUTLINE else CaptionStyleCompat.EDGE_TYPE_NONE,
                style.edgeType,
            )
        }
        assertEquals(
            look(SubtitleLook.Standard),
            look(SubtitleLook.Unknown),
            "a newer core's look draws as the default",
        )
        val system = CaptionStyleCompat.DEFAULT
        val looked = look(SubtitleLook.Yellow)
        assertSame(system, cueStyle(system, looked, Typeface.DEFAULT))
        assertEquals(looked.color, cueStyle(null, looked, Typeface.DEFAULT).foregroundColor)
    }

    @Test
    fun `sizes are the look's share of the picture on a TV and a phone, times the profile's size`() {
        assertEquals(0.056f, lookText(SubtitleLook.Standard, tv = true, SubtitleSize.Medium), 1e-6f)
        assertEquals(0.06f, lookText(SubtitleLook.Standard, tv = false, SubtitleSize.Medium), 1e-6f)
        assertEquals(0.064f * 1.5f, lookText(SubtitleLook.Large, tv = true, SubtitleSize.ExtraLarge), 1e-6f)
        assertEquals(0.0407f * 0.8f, lookText(SubtitleLook.Classic, tv = true, SubtitleSize.Small), 1e-6f)
        assertEquals(0.054f * 1.25f, lookText(SubtitleLook.Mono, tv = false, SubtitleSize.Large), 1e-6f)
    }

    @Test
    fun `the band look sits in the lower band when it holds the lines, else over the picture`() {
        // A 2.39:1 film on a 16:9 screen: a band of 92 px under a 536 px picture on 720.
        val picture = 1280f / 2.39f
        val foot = assertNotNull(bandFoot(720f, picture, block = 60f))
        val band = (720f - picture) / 2
        assertEquals(720f - (band - 60f) / 2, foot, 0.5f)
        // Three lines do not fit it; a 16:9 picture has none.
        assertEquals(null, bandFoot(720f, picture, block = 90f))
        assertEquals(null, bandFoot(720f, 720f, block = 30f))
    }

    @Test
    fun `cue lines wrap as the shared vectors say`() {
        val vectors = Json.parseToJsonElement(File("../../shared/cue-wrap-vectors.json").readText()).jsonObject
        for ((wire, limit) in vectors.getValue("limits").jsonObject) {
            val of = SubtitleLook.entries.first { it.wire == wire }
            assertEquals(if (limit is JsonNull) null else limit.jsonPrimitive.int, look(of).limit, wire)
        }
        val cases = vectors.getValue("cases").jsonArray
        assertTrue(cases.size >= 16)
        for (case in cases.map { it.jsonObject }) {
            val rule = case.getValue("rule").jsonPrimitive.content
            val of = SubtitleLook.entries.first { it.wire == case.getValue("look").jsonPrimitive.content }
            val positioned = case["positioned"]?.jsonPrimitive?.boolean == true
            val (visible, italics) = untagged(case.getValue("in").jsonPrimitive.content)
            val cue =
                if (positioned) {
                    Cue
                        .Builder()
                        .setText(visible)
                        .setLine(0.1f, Cue.LINE_TYPE_FRACTION)
                        .setLineAnchor(Cue.ANCHOR_TYPE_START)
                        .build()
                } else {
                    vtt(visible)
                }
            val drawn = assertNotNull(wrapLines(cue, look(of).limit).text)
            assertEquals(case.getValue("out").jsonPrimitive.content, tagged(drawn, italics), rule)
        }
    }

    /** The cue text a parser makes of a tagged line: <i> becomes an italic span. */
    private fun untagged(line: String): Pair<SpannableStringBuilder, List<IntRange>> {
        val out = SpannableStringBuilder()
        val italics = mutableListOf<IntRange>()
        var open = -1
        var i = 0
        while (i < line.length) {
            when {
                line.startsWith("<i>", i) -> {
                    open = out.length
                    i += 3
                }

                line.startsWith("</i>", i) -> {
                    out.setSpan(StyleSpan(Typeface.ITALIC), open, out.length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
                    italics += open until out.length
                    i += 4
                }

                else -> {
                    out.append(line[i])
                    i++
                }
            }
        }
        return out to italics
    }

    /** The drawn text written back with its tags, from its italic spans, which must still cover the same words. */
    private fun tagged(
        text: CharSequence,
        italics: List<IntRange>,
    ): String {
        val spans =
            (text as? Spanned)
                ?.let { s ->
                    s.getSpans(0, s.length, StyleSpan::class.java).map {
                        s.getSpanStart(it) until
                            s.getSpanEnd(it)
                    }
                }.orEmpty()
        assertEquals(italics, spans, "the italics moved")
        val out = StringBuilder()
        for (i in text.indices) {
            if (spans.any { it.first == i }) out.append("<i>")
            out.append(text[i])
            if (spans.any { it.last == i }) out.append("</i>")
        }
        return out.toString()
    }
}
