package app.marquee.player

import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.marquee.core.model.DeckCard
import app.marquee.core.model.DeckLayout
import app.marquee.core.model.DeckMap
import app.marquee.core.model.DeckPoint
import app.marquee.core.model.DeckView
import app.marquee.design.Form
import app.marquee.design.Marquee
import app.marquee.design.MarqueeFonts
import app.marquee.design.MqText
import app.marquee.design.SECONDARY_FILL
import app.marquee.design.TextRole

/*
 * The loading deck (plans/loading-deck-build.md 1, 2, 6; design/loading-ideas/deck.html): from 8 s into a start the
 * core sends one fact card at a time (`PlaybackSnapshot.deck`), and the loading layer draws it under the head. One
 * renderer for every kind: the sections the core filled, in one order, a thin bar for the card's time, a crossfade
 * from one card to the next. Nothing in it takes the focus or a key, and it sits outside the layer's live region: a
 * new card is never announced, a screen reader reaches it by swiping.
 */

/** The sections of a card, in the order every card draws them (the mock's order). */
enum class DeckPart { Eyebrow, Title, Strip, Body, Scores, Lines, Chips, List, Facts, Cover, Map }

/** A card's sections split into the text column and the right one; `side` is empty for a one-column card. */
data class DeckColumns(
    val main: List<DeckPart>,
    val side: List<DeckPart>,
)

private fun DeckCard.has(part: DeckPart): Boolean =
    when (part) {
        DeckPart.Eyebrow -> eyebrow.isNotEmpty()
        DeckPart.Title -> !title.isNullOrEmpty()
        DeckPart.Strip -> (strip?.count ?: 0) > 0
        DeckPart.Body -> !body.isNullOrEmpty()
        DeckPart.Scores -> scores.isNotEmpty()
        DeckPart.Lines -> lines.isNotEmpty()
        DeckPart.Chips -> chips.isNotEmpty()
        DeckPart.List -> list?.rows?.isNotEmpty() == true
        DeckPart.Facts -> facts.isNotEmpty()
        DeckPart.Cover -> cover != null
        DeckPart.Map -> map != null
    }

/**
 * The sections [card] has, in the drawing order: `split` puts its map in the right column (with no map, its list and
 * facts), `cover` its book cover; `stack` has one column.
 */
fun deckColumns(card: DeckCard): DeckColumns {
    val all = DeckPart.entries.filter(card::has)
    val right =
        when (card.layout) {
            DeckLayout.Cover -> listOf(DeckPart.Cover)
            DeckLayout.Split -> if (DeckPart.Map in all) listOf(DeckPart.Map) else listOf(DeckPart.List, DeckPart.Facts)
            else -> emptyList()
        }
    return DeckColumns(all.filter { it !in right }, all.filter { it in right })
}

/** Lines that are the card's whole message (a career moment: no name, no body, no scores) read at title size. */
fun leadLines(card: DeckCard): Boolean =
    card.layout == DeckLayout.Stack && card.title.isNullOrEmpty() && card.body.isNullOrEmpty() && card.scores.isEmpty()

/** The thin time bar: hidden once every card has been shown (the last one stays) and for a deck of one card. */
fun deckBarShown(view: DeckView): Boolean = !view.hold && view.count > 1

/** The points the dashed route runs through: the release places in their order, none for fewer than two. */
fun routePoints(map: DeckMap): List<DeckPoint> {
    if (!map.route) return emptyList()
    return map.points
        .filter { !it.main }
        .takeIf { it.size >= 2 }
        .orEmpty()
}

/** The deck, for tests. */
const val DECK_TAG = "loading-deck"

/**
 * The card on screen and its time bar, in the area under the head ([padding]). A new card (its place in the order
 * or its content) crossfades on the panel motion token, a cut under reduced motion; a push of the same card (the core
 * pushes the snapshot every second) changes nothing.
 */
@Composable
internal fun LoadingDeck(
    view: DeckView,
    padding: PaddingValues,
    modifier: Modifier = Modifier,
) {
    val tv = Marquee.form == Form.Tv
    Box(modifier.fillMaxSize().padding(padding).testTag(DECK_TAG)) {
        val fade = tween<Float>(Marquee.panelMs)
        Crossfade(view.index to view.card, Modifier.fillMaxSize(), fade, label = "deck") { shown ->
            // A card longer than its area (the largest text size) is cut rather than run under the head.
            Box(Modifier.fillMaxSize().clipToBounds(), contentAlignment = Alignment.CenterStart) { Card(shown.second) }
        }
        if (deckBarShown(view)) {
            TimeBar(
                view,
                Modifier
                    .align(Alignment.BottomStart)
                    .offset(y = if (tv) 24.dp else 12.dp),
            )
        }
    }
}

/** TV: the remote's Back under the deck, as the mock shows it: Back cancels the start. */
@Composable
internal fun BoxScope.BackHint() {
    val colors = Marquee.colors
    val safe = Marquee.safe
    Row(
        Modifier.align(Alignment.BottomStart).padding(start = safe.side, bottom = safe.bottom),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .heightIn(min = 44.dp)
                .border(2.dp, colors.lineStrong, RoundedCornerShape(10.dp))
                .padding(horizontal = 10.dp, vertical = 6.dp),
            contentAlignment = Alignment.Center,
        ) {
            MqText(BACK_KEY, role = TextRole.Caption, color = colors.muted, weight = FontWeight.SemiBold)
        }
        MqText(BACK_CANCELS, role = TextRole.Caption, color = colors.dim)
    }
}

const val BACK_KEY = "Back"
const val BACK_CANCELS = "Cancel"

/**
 * The card's time, restarted with each card and run on frame time: it keeps running under reduced motion, which
 * scales animations to nothing. Read only where it is drawn, so its run recomposes nothing.
 */
@Composable
private fun TimeBar(
    view: DeckView,
    modifier: Modifier,
) {
    val tv = Marquee.form == Form.Tv
    var done by remember(view.index, view.card) { mutableFloatStateOf(0f) }
    LaunchedEffect(view.index, view.card) {
        val dwell =
            view.card.dwellMs
                .coerceAtLeast(1)
                .toFloat()
        val start = withFrameMillis { it }
        while (done < 1f) done = withFrameMillis { ((it - start) / dwell).coerceAtMost(1f) }
    }
    Box(
        modifier
            .clearAndSetSemantics { }
            .size(if (tv) 120.dp else 50.dp, if (tv) 4.dp else 2.dp)
            .clip(RoundedCornerShape(2.dp))
            .background(BAR_TRACK)
            .drawBehind { drawRect(BAR_FILL, size = Size(size.width * done, size.height)) },
    )
}

@Composable
private fun Card(card: DeckCard) {
    val tv = Marquee.form == Form.Tv
    val columns = deckColumns(card)
    if (columns.side.isEmpty()) {
        Column { Parts(card, columns.main, beside = false) }
        return
    }
    val cover = columns.side == listOf(DeckPart.Cover)
    val (left, right) = if (columns.side == listOf(DeckPart.Map)) 1f to 1.3f else 1.15f to 1f
    val gap =
        when {
            cover -> if (tv) 80.dp else 24.dp
            else -> if (tv) 90.dp else 22.dp
        }
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(gap),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(if (cover) 1f else left)) { Parts(card, columns.main, beside = true) }
        Column(if (cover) Modifier else Modifier.weight(right)) { Parts(card, columns.side, beside = true) }
    }
}

/** [parts] of [card] down one column; [beside] when the card has two columns (facts then read as trail rows). */
@Composable
private fun Parts(
    card: DeckCard,
    parts: List<DeckPart>,
    beside: Boolean,
) {
    parts.forEachIndexed { i, part ->
        Box(if (i == 0) Modifier else Modifier.padding(top = gapAbove(part, beside))) {
            Part(card, part, beside)
        }
    }
}

/** The space above a section that is not the first of its column (the mock's margins). */
@Composable
private fun gapAbove(
    part: DeckPart,
    beside: Boolean,
): Dp {
    val tv = Marquee.form == Form.Tv
    val (onTv, onPhone) =
        when (part) {
            DeckPart.Title -> 12 to 6
            DeckPart.Strip -> 30 to 12
            DeckPart.Body -> 24 to 10
            DeckPart.Scores -> 26 to 10
            DeckPart.Lines -> 34 to 12
            DeckPart.Chips -> 24 to 10
            DeckPart.List -> 14 to 6
            DeckPart.Facts -> if (beside) 22 to 10 else 40 to 14
            DeckPart.Eyebrow, DeckPart.Cover, DeckPart.Map -> 0 to 0
        }
    return (if (tv) onTv else onPhone).dp
}

@Composable
private fun Part(
    card: DeckCard,
    part: DeckPart,
    beside: Boolean,
) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    // Text keeps to a readable measure (the mock's 1100 on TV, 520 on the phone).
    val measure = Modifier.widthIn(max = if (tv) 1100.dp else 520.dp)
    when (part) {
        DeckPart.Eyebrow -> {
            MqText(card.eyebrow, role = TextRole.Callout, color = colors.dim)
        }

        DeckPart.Title -> {
            MqText(
                card.title.orEmpty(),
                measure,
                role = if (card.big) TextRole.Hero else TextRole.Title2,
                color = colors.text,
            )
        }

        DeckPart.Strip -> {
            card.strip?.let { Strip(it.index, it.count, measure) }
        }

        DeckPart.Body -> {
            MqText(card.body.orEmpty(), measure, role = TextRole.Body, color = colors.muted)
        }

        DeckPart.Scores -> {
            Scores(card)
        }

        DeckPart.Lines -> {
            Lines(card, measure)
        }

        DeckPart.Chips -> {
            Chips(card.chips)
        }

        DeckPart.List -> {
            card.list?.let { list ->
                Column(verticalArrangement = Arrangement.spacedBy(if (tv) 14.dp else 6.dp)) {
                    MqText(list.heading, role = TextRole.Callout, color = colors.dim)
                    list.rows.forEach { ListRow(it.text, it.value) }
                }
            }
        }

        DeckPart.Facts -> {
            if (beside) Trail(card) else KeyValues(card)
        }

        DeckPart.Cover -> {
            card.cover?.let { Cover(it.title, it.author) }
        }

        DeckPart.Map -> {
            card.map?.let { MapCanvas(it) }
        }
    }
}

/** The season strip: one mark per episode, this one filled. A picture of the eyebrow's words, so not spoken. */
@Composable
private fun Strip(
    index: Int,
    count: Int,
    modifier: Modifier,
) {
    val tv = Marquee.form == Form.Tv
    Row(
        modifier.fillMaxWidth().clearAndSetSemantics { },
        horizontalArrangement = Arrangement.spacedBy(if (tv) 16.dp else 6.dp),
    ) {
        repeat(count) { i ->
            Box(
                Modifier
                    .weight(1f)
                    .height(if (tv) 10.dp else 4.dp)
                    .clip(RoundedCornerShape(Marquee.radius.pill))
                    .background(if (i == index) Marquee.colors.text else BAR_TRACK),
            )
        }
    }
}

@Composable
private fun Scores(card: DeckCard) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(if (tv) 64.dp else 22.dp),
        verticalArrangement = Arrangement.spacedBy(if (tv) 24.dp else 10.dp),
    ) {
        card.scores.forEach { score ->
            Column {
                MqText(score.value, role = TextRole.Title1, color = colors.text, softWrap = false)
                MqText(
                    score.source,
                    Modifier.padding(top = if (tv) 10.dp else 4.dp),
                    role = TextRole.Callout,
                    color = colors.text,
                    weight = FontWeight.SemiBold,
                )
                score.note?.let {
                    MqText(it, Modifier.padding(top = 2.dp), role = TextRole.Caption, color = colors.dim)
                }
            }
        }
    }
}

/** Lines of spans, a strong span bold; a career moment's lines ([leadLines]) at title size. */
@Composable
private fun Lines(
    card: DeckCard,
    modifier: Modifier,
) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    val lead = leadLines(card)
    val gap =
        when {
            lead -> if (tv) 18.dp else 8.dp
            else -> if (tv) 10.dp else 4.dp
        }
    Column(verticalArrangement = Arrangement.spacedBy(gap)) {
        card.lines.forEach { line ->
            val text =
                buildAnnotatedString {
                    line.forEach { span ->
                        if (span.strong) {
                            withStyle(SpanStyle(fontWeight = FontWeight.SemiBold, color = colors.text)) {
                                append(span.text)
                            }
                        } else {
                            append(span.text)
                        }
                    }
                }
            if (lead) {
                MqText(text, modifier, role = TextRole.Title3, color = colors.text, weight = FontWeight.Bold)
            } else {
                MqText(text, modifier, role = TextRole.Body, color = colors.muted)
            }
        }
    }
}

@Composable
private fun Chips(chips: List<String>) {
    val tv = Marquee.form == Form.Tv
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(if (tv) 14.dp else 8.dp),
        verticalArrangement = Arrangement.spacedBy(if (tv) 14.dp else 8.dp),
    ) {
        chips.forEach { chip ->
            MqText(
                chip,
                Modifier
                    .clip(RoundedCornerShape(Marquee.radius.pill))
                    .background(SECONDARY_FILL)
                    .padding(horizontal = if (tv) 22.dp else 10.dp, vertical = if (tv) 10.dp else 4.dp),
                role = TextRole.Callout,
                color = Marquee.colors.text,
            )
        }
    }
}

/** A list row under a hairline: the work at the left, its year at the right. */
@Composable
private fun ListRow(
    text: String,
    value: String,
) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    Row(
        Modifier
            .fillMaxWidth()
            .drawBehind { drawRect(colors.line, size = Size(size.width, 1.dp.toPx())) }
            .padding(top = if (tv) 14.dp else 6.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        MqText(text, Modifier.weight(1f), role = TextRole.Body, color = colors.muted)
        MqText(value, role = TextRole.Body, color = colors.dim, softWrap = false)
    }
}

/** Facts beside a map or a list: a trail of rows, a place or a name, then its date or role (the release order). */
@Composable
private fun Trail(card: DeckCard) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    Column(verticalArrangement = Arrangement.spacedBy(if (tv) 16.dp else 6.dp)) {
        card.facts.forEach { fact ->
            Row(horizontalArrangement = Arrangement.spacedBy(if (tv) 16.dp else 8.dp)) {
                MqText(
                    fact.label,
                    Modifier.width(if (tv) 380.dp else 150.dp),
                    role = TextRole.Body,
                    color = colors.text,
                    weight = FontWeight.SemiBold,
                )
                MqText(fact.value, Modifier.weight(1f), role = TextRole.Body, color = colors.muted)
            }
        }
    }
}

/** Facts in a one-column card: up to three to a row, a quiet label over its value. */
@Composable
private fun KeyValues(card: DeckCard) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    FlowRow(
        horizontalArrangement = Arrangement.spacedBy(if (tv) 70.dp else 22.dp),
        verticalArrangement = Arrangement.spacedBy(if (tv) 24.dp else 8.dp),
        maxItemsInEachRow = 3,
    ) {
        card.facts.forEach { fact ->
            Column {
                MqText(fact.label, role = TextRole.Caption, color = colors.dim)
                MqText(
                    fact.value,
                    Modifier.padding(top = if (tv) 4.dp else 2.dp),
                    role = TextRole.Headline,
                    color = colors.text,
                    weight = FontWeight.SemiBold,
                )
            }
        }
    }
}

/** The book a film is based on as a cover: its title and author, also said in the card's text, so not spoken. */
@Composable
private fun Cover(
    title: String,
    author: String?,
) {
    val tv = Marquee.form == Form.Tv
    val shape =
        if (tv) {
            RoundedCornerShape(6.dp, 14.dp, 14.dp, 6.dp)
        } else {
            RoundedCornerShape(3.dp, 8.dp, 8.dp, 3.dp)
        }
    Column(
        Modifier
            .clearAndSetSemantics { }
            .width(if (tv) 330.dp else 120.dp)
            .aspectRatio(2f / 3f)
            .shadow(if (tv) 30.dp else 12.dp, shape)
            .background(COVER_PAPER, shape)
            .drawBehind { drawRect(COVER_SPINE, size = Size((if (tv) 10.dp else 4.dp).toPx(), size.height)) }
            .padding(if (tv) 30.dp else 11.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        BasicText(
            title,
            style =
                TextStyle(
                    color = COVER_INK,
                    fontSize = if (tv) 36.sp else 13.sp,
                    lineHeight = if (tv) 40.sp else 15.sp,
                    fontFamily = MarqueeFonts.display,
                    fontWeight = FontWeight.Bold,
                ),
        )
        author?.let {
            BasicText(
                it,
                style =
                    TextStyle(
                        color = COVER_AUTHOR,
                        fontSize = if (tv) 22.sp else 10.sp,
                        fontFamily = MarqueeFonts.text,
                        fontWeight = FontWeight.Medium,
                    ),
            )
        }
    }
}

/**
 * The core's map in its own units, scaled to the column's width: land as its integer rings, the filming place as a
 * larger dot with a halo, the release places with their numbers and the dashed route through them. Its places are
 * named in the card's text too, so the picture is not spoken. A label that would leave the map goes left of its dot.
 */
@Composable
private fun MapCanvas(map: DeckMap) {
    val tv = Marquee.form == Form.Tv
    val measurer = rememberTextMeasurer()
    val label =
        TextStyle(
            color = Marquee.colors.text,
            fontSize = Marquee.type.caption,
            fontFamily = MarqueeFonts.text,
            fontWeight = FontWeight.SemiBold,
        )
    val shape = RoundedCornerShape(if (tv) Marquee.radius.card else Marquee.radius.m)
    Canvas(
        Modifier
            .clearAndSetSemantics { }
            .fillMaxWidth()
            .aspectRatio(map.w.coerceAtLeast(1).toFloat() / map.h.coerceAtLeast(1))
            .clip(shape)
            .background(MAP_SEA),
    ) {
        val k = size.width / map.w.coerceAtLeast(1)

        fun at(
            x: Int,
            y: Int,
        ) = Offset((x - map.x) * k, (y - map.y) * k)

        val land = Path()
        map.land.forEach { ring ->
            for (i in 0 until ring.size - 1 step 2) {
                val o = at(ring[i], ring[i + 1])
                if (i == 0) land.moveTo(o.x, o.y) else land.lineTo(o.x, o.y)
            }
            if (ring.size >= 2) land.close()
        }
        drawPath(land, MAP_LAND)
        drawPath(land, MAP_COAST, style = Stroke(1.dp.toPx()))
        val trail = routePoints(map)
        if (trail.isNotEmpty()) {
            val route = Path()
            trail.forEachIndexed { i, p ->
                val o = at(p.x, p.y)
                if (i == 0) route.moveTo(o.x, o.y) else route.lineTo(o.x, o.y)
            }
            val dash = 5.dp.toPx()
            val dashed = Stroke(1.5.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(dash, dash)))
            drawPath(route, MAP_ROUTE, style = dashed)
        }
        val px = { onTv: Int, onPhone: Int -> (if (tv) onTv else onPhone).dp.toPx() }
        map.points.forEach { p ->
            val o = at(p.x, p.y)
            if (p.main) drawCircle(MAP_HALO, px(14, 8), o)
            drawCircle(if (p.main) Color.White else MAP_PIN, if (p.main) px(7, 4) else px(5, 3), o)
            p.label?.let { text ->
                val words = measurer.measure(text, label)
                val dx = px(14, 8)
                val right = o.x + dx
                val x = if (right + words.size.width > size.width) o.x - dx - words.size.width else right
                drawText(words, topLeft = Offset(x, o.y - px(12, 7) - words.firstBaseline))
            }
        }
    }
}

private val BAR_TRACK = Color.White.copy(alpha = 0.18f)
private val BAR_FILL = Color.White.copy(alpha = 0.6f)
private val MAP_SEA = Color.Black.copy(alpha = 0.35f)
private val MAP_LAND = Color.White.copy(alpha = 0.1f)
private val MAP_COAST = Color.White.copy(alpha = 0.22f)
private val MAP_ROUTE = Color.White.copy(alpha = 0.45f)
private val MAP_HALO = Color.White.copy(alpha = 0.18f)
private val MAP_PIN = Color.White.copy(alpha = 0.7f)

// The mock's paper cover: a book, not the player's chrome.
private val COVER_PAPER = Color(0xFFE9E4D8)
private val COVER_SPINE = Color.Black.copy(alpha = 0.12f)
private val COVER_INK = Color(0xFF1C1C1E)
private val COVER_AUTHOR = Color(0xFF48484A)
