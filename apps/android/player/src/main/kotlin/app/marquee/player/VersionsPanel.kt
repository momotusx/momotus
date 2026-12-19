package app.marquee.player

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.marquee.core.Format
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.VersionsCopy
import app.marquee.core.model.LargerHidden
import app.marquee.core.model.SectionQuality
import app.marquee.core.model.SourceKind
import app.marquee.core.model.VersionRow
import app.marquee.core.model.VersionStatus
import app.marquee.core.model.VersionsSnapshot
import app.marquee.core.views.VersionsView
import app.marquee.core.views.ViewStatus
import app.marquee.design.BadgeLook
import app.marquee.design.BadgeRow
import app.marquee.design.Chip
import app.marquee.design.FocusInk
import app.marquee.design.Form
import app.marquee.design.Icons
import app.marquee.design.Marquee
import app.marquee.design.MarqueeFonts
import app.marquee.design.MqIcon
import app.marquee.design.MqText
import app.marquee.design.RoundButton
import app.marquee.design.SecondaryButton
import app.marquee.design.Status
import app.marquee.design.TextRole
import app.marquee.design.ToneWord
import app.marquee.design.badgeRowWidth
import app.marquee.design.focusClickable
import app.marquee.design.inverted
import java.util.Locale

// The versions panel (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3, the design page's B11): every way into
// versions from the player opens it, a glass panel at the right with the film beside it. Filters by quality, one
// line per version in fixed columns, the size filter's foot.

/** A filter over the panel's list (2.3.3): every version, a quality section, or the direct links across them. */
enum class PanelFilter(
    val quality: SectionQuality?,
) {
    All(null),
    Uhd(SectionQuality.Uhd),
    Fhd(SectionQuality.Fhd),
    Hd(SectionQuality.Hd),
    Other(SectionQuality.Other),
    Direct(null),
    ;

    /** Its chip's words: All, the section's title, Direct links. */
    val label: String
        get() =
            when (this) {
                All -> StreamChoiceCopy.KIND_ALL
                Direct -> StreamChoiceCopy.KIND_NAMES.getValue(SourceKind.Direct)
                else -> StreamChoiceCopy.SECTIONS.getValue(quality!!)
            }
}

/**
 * A filter's chip: its filter and how many versions it lists. A [live] one takes focus and a press; one that lists
 * none, and had none left out by the size filter, shows dimmed.
 */
data class FilterChoice(
    val filter: PanelFilter,
    val count: Int,
    val live: Boolean = true,
)

/**
 * Every version the panel lists, in the list's order: the core's sections and groups, the plugins' rows, then the
 * Archive's, so every version the size filter counts can show once Show them is pressed.
 */
fun panelRows(snapshot: VersionsSnapshot?): List<VersionRow> =
    (
        VersionsCopy.sections(snapshot, snapshot?.rows.orEmpty()).flatMap { it.rows } +
            snapshot?.archive?.rows.orEmpty()
    ).distinctBy { it.key }

/** The versions under [filter]: each quality its rows by [rowQuality], Direct links every direct one. */
fun panelRows(
    snapshot: VersionsSnapshot?,
    filter: PanelFilter,
): List<VersionRow> {
    val rows = panelRows(snapshot)
    return when (filter) {
        PanelFilter.All -> rows
        PanelFilter.Direct -> rows.filter { it.kind == SourceKind.Direct }
        else -> rows.filter { rowQuality(it) == filter.quality }
    }
}

/**
 * A row's quality section (2.3.3): the core's `section`, which every list's rows carry (addons', Archive, plugins), so
 * each counts where the size filter counts it. An older core sends none (read as Other), a newer one may send a value
 * this app does not know: then its quality word, split as the core splits it.
 */
fun rowQuality(row: VersionRow): SectionQuality =
    row.section.takeIf { it != SectionQuality.Other && it != SectionQuality.Unknown } ?: qualityOf(row.quality)

/** The core's split of a quality word. */
fun qualityOf(quality: String): SectionQuality {
    val q = quality.lowercase()
    return when {
        "4k" in q || "2160" in q -> SectionQuality.Uhd
        "1440" in q || "1080" in q -> SectionQuality.Fhd
        "720" in q || "sd" in q || "576" in q || "480" in q || "360" in q -> SectionQuality.Hd
        else -> SectionQuality.Other
    }
}

/** How many versions the size filter left out of [filter] (2.4.4); the quality counts never hold Direct's. */
fun hiddenIn(
    larger: LargerHidden?,
    filter: PanelFilter,
): Int {
    val q = larger?.byQuality ?: return 0
    return when (filter) {
        PanelFilter.All -> larger.count
        PanelFilter.Uhd -> q.uhd
        PanelFilter.Fhd -> q.fhd
        PanelFilter.Hd -> q.hd
        PanelFilter.Other -> q.other
        PanelFilter.Direct -> larger.direct
    }
}

/**
 * The filters (2.3.3): All and the four qualities always, the same chips on every title; Direct links when it lists
 * a version or had one left out. A quality with no version is dimmed, unless the size filter left one out (its chip
 * then opens on the line that says why it is empty).
 */
fun panelFilters(snapshot: VersionsSnapshot?): List<FilterChoice> =
    PanelFilter.entries.mapNotNull { f ->
        val count = panelRows(snapshot, f).size
        val live = f == PanelFilter.All || count > 0 || hiddenIn(snapshot?.largerHidden, f) > 0
        FilterChoice(f, count, live).takeIf { live || f != PanelFilter.Direct }
    }

/** The filter the panel opens on: the playing version's quality, else All (2.3.3). */
fun panelOpensOn(
    snapshot: VersionsSnapshot?,
    playing: String?,
): PanelFilter =
    listOf(PanelFilter.Uhd, PanelFilter.Fhd, PanelFilter.Hd, PanelFilter.Other).firstOrNull { f ->
        playing != null && panelRows(snapshot, f).any { it.key == playing }
    } ?: PanelFilter.All

/**
 * The line in place of an emptied filter's list (2.3.6): "All 4 4K versions are over 10 GB" when the size filter left
 * every one of its versions out; null when it lists some, or none was left out.
 */
fun emptiedLine(
    snapshot: VersionsSnapshot?,
    filter: PanelFilter,
): String? {
    val larger = snapshot?.largerHidden ?: return null
    val n = hiddenIn(larger, filter)
    if (n == 0 || panelRows(snapshot, filter).isNotEmpty()) return null
    return if (filter == PanelFilter.All) {
        StreamChoiceCopy.largerFoot(n, larger.overBytes)
    } else {
        StreamChoiceCopy.largerEmptied(n, emptiedWord(filter), larger.overBytes)
    }
}

/** A filter as its emptied line names it: in lower case ("4K" keeps its capital), Direct links as one "direct link". */
private fun emptiedWord(filter: PanelFilter): String =
    when (filter) {
        PanelFilter.Direct -> StreamChoiceCopy.BY.getValue(SourceKind.Direct)
        else -> filter.label
    }.replaceFirstChar { it.lowercase() }

/** A row's Shared by (2.3.4): how many people share it, else how it plays ("Debrid", "Direct link"). */
fun sharedBy(row: VersionRow): String =
    (row.status as? VersionStatus.Torrent)?.seeds?.let { String.format(Locale.US, "%,d", it) }
        ?: StreamChoiceCopy.BY[row.kind]
        ?: StreamChoiceCopy.BY.getValue(SourceKind.Direct)

/** A row as a screen reader says it: its badges and size, its line, Shared by, and Playing on the one playing. */
fun panelSpoken(
    row: VersionRow,
    playing: Boolean,
): String =
    listOfNotNull(
        VersionsCopy.rowSpoken(row),
        "${StreamChoiceCopy.Columns.SHARED_BY} ${sharedBy(row)}",
        StreamChoiceCopy.rowLine(row).text,
        StreamChoiceCopy.PLAYING.takeIf { playing },
    ).distinct().joinToString(", ")

/**
 * The panel over the player. [playing] is the version on screen; OK or a tap on a row plays it ([onPlay]) and the
 * panel closes; a remote's Back in it, or a tap on the film beside it, closes it ([onClose]). The screen handles the
 * system Back and puts the focus back on the pill it came from.
 */
@Composable
fun VersionsPanel(
    heading: String,
    versions: VersionsView?,
    playing: String?,
    onPlay: (String) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
    /** The profile's `streams.hideOverBytes`, for the foot while the larger versions are listed. */
    hideCap: Long? = null,
) {
    val tv = Marquee.form == Form.Tv
    val snapshot = versions?.current()
    val filters = panelFilters(snapshot)
    var chosen by rememberSaveable { mutableStateOf<PanelFilter?>(null) }
    // Opens on the playing quality once the list knows it; a filter the viewer chose stays.
    val filter = chosen ?: panelOpensOn(snapshot, playing)
    val rows = panelRows(snapshot, filter)
    val failure = (versions?.status as? ViewStatus.Failed)?.reason
    val first = remember { FocusRequester() }
    // With no row to land on (offline, failed, nothing found) a remote lands on the chosen filter's chip.
    val chip = remember { FocusRequester() }
    val play: (String) -> Unit = {
        onClose()
        onPlay(it)
    }
    // Upright on a phone it is a sheet over the screen's lower half, the film above it.
    val sheet = uprightPhone()
    BoxWithConstraints(modifier.fillMaxSize()) {
        val share = if (tv) TV_SHARE else PHONE_SHARE
        val film =
            if (sheet) {
                Modifier.align(Alignment.TopCenter).fillMaxWidth().height(maxHeight * (1f - SHEET_SHARE))
            } else {
                Modifier.align(Alignment.CenterStart).fillMaxHeight().width(maxWidth * (1f - share))
            }
        val place =
            if (sheet) {
                Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(maxHeight * SHEET_SHARE)
            } else {
                Modifier.align(Alignment.CenterEnd).fillMaxHeight().width(maxWidth * share)
            }
        val padStart = if (tv) 28.dp else 18.dp
        val padEnd =
            if (tv) {
                40.dp
            } else if (sheet) {
                18.dp
            } else {
                Marquee.safe.side
            }
        // The rows' width, for the Starts column's share of it.
        val inner = (if (sheet) maxWidth else maxWidth * share) - padStart - padEnd
        // A tap on the film beside (or above) the panel closes it, and reaches nothing under it.
        Box(film.pointerInput(Unit) { detectTapGestures { onClose() } })
        Column(
            place
                // On a phone the panel is opaque: the bar and the lines under it would show through and meet its foot.
                .background(if (tv) Marquee.colors.glassStrong else Marquee.colors.bg)
                // A remote's Back while the focus is in the panel: it closes, the player never sees it.
                .onPreviewKeyEvent { e ->
                    if (e.key != Key.Back) return@onPreviewKeyEvent false
                    if (e.type == KeyEventType.KeyDown) onClose()
                    true
                }.semantics { paneTitle = StreamChoiceCopy.Bar.Names.VERSIONS }
                .testTag(VERSIONS_PANEL_TAG)
                .padding(
                    start = padStart,
                    end = padEnd,
                    top = if (tv) 28.dp else 12.dp,
                    bottom = if (tv) 28.dp else 12.dp,
                ),
            verticalArrangement = Arrangement.spacedBy(if (tv) 12.dp else 8.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                MqText(
                    StreamChoiceCopy.Bar.Names.VERSIONS,
                    role = if (tv) TextRole.Title2 else TextRole.Headline,
                    weight = FontWeight.Bold,
                )
                MqText(
                    heading,
                    Modifier.weight(1f),
                    role = TextRole.Callout,
                    color = Marquee.colors.muted,
                    maxLines = 1,
                )
                if (!tv) RoundButton(Icons.X, StreamChoiceCopy.DONE, onClose)
            }
            Filters(filters, filter, chip) { chosen = it }
            failure?.let { MqText(it, role = TextRole.Callout, color = Marquee.colors.muted, maxLines = 2) }
            // An upright sheet has no room for the header; each row says its columns.
            val starts = startsWidth(panelRows(snapshot), inner)
            if (!sheet) Header(starts)
            val list = rememberLazyListState(rows.indexOfFirst { it.key == playing }.coerceAtLeast(0))
            val foot = StreamChoiceCopy.largerFoot(snapshot, hideCap)
            val emptied = emptiedLine(snapshot, filter)
            LazyColumn(Modifier.weight(1f), state = list, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                itemsIndexed(rows, key = { _, row -> row.key }) { at, row ->
                    val entry = row.key == playing || (at == 0 && rows.none { it.key == playing })
                    PanelRow(
                        row,
                        row.key == playing,
                        { play(row.key) },
                        if (entry) Modifier.focusRequester(first) else Modifier,
                        starts,
                    )
                }
            }
            // The foot is pinned to the panel's bottom, only the rows scroll: Show them is never below the fold.
            if (emptied != null) {
                Foot(emptied, StreamChoiceCopy.LARGER_SHOW) { versions?.showLarger() }
            } else if (foot != null) {
                Foot(foot.line, foot.button) { versions?.showLarger(!foot.hide) }
            }
        }
    }
    // A remote lands on the playing row, else the first (2.3.5); a filter switch keeps the focus on its chip.
    if (tv) {
        LaunchedEffect(rows.isNotEmpty()) {
            if (chosen == null) {
                withFrameNanos { }
                runCatching { (if (rows.isNotEmpty()) first else chip).requestFocus() }
            }
        }
    }
}

/** How a chip with no version shows. */
private const val DEAD_CHIP = 0.38f

/**
 * Show them lasts while the player does: the panel, the player and the title page share one view, so leaving the
 * player leaves the larger versions out again (2.4.5). The player screen calls it for its video's view.
 */
@Composable
fun LargerUntilLeft(versions: VersionsView?) {
    DisposableEffect(versions) { onDispose { versions?.showLarger(false) } }
}

/**
 * The versions panel over the player screen's film ([panel], drawn while [open]): while open nothing plays the film,
 * not the media session's Play, and it is never drawn inside the small picture-in-picture window; as the player
 * leaves the film is covered for good.
 */
@Composable
fun PanelOverPlayer(
    controller: PlaybackController,
    open: Boolean,
    inPip: Boolean,
    panel: @Composable () -> Unit,
) {
    DisposableEffect(controller, open) {
        controller.covered = open
        onDispose { controller.covered = true }
    }
    if (open && !inPip) panel()
}

/** The filter chips (2.3.3): a divider before Direct links, each with its count; OK switches. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Filters(
    filters: List<FilterChoice>,
    on: PanelFilter,
    chosen: FocusRequester,
    onChoose: (PanelFilter) -> Unit,
) {
    val tv = Marquee.form == Form.Tv
    // An upright sheet wraps the chips to a second row, every one whole at rest; elsewhere the row scrolls sideways
    // where they outgrow the panel.
    val wrap = uprightPhone()
    FlowRow(
        if (wrap) Modifier.fillMaxWidth() else Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(if (tv) 10.dp else 6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        for (choice in filters) {
            // The rule between kinds and sources would end or start a wrapped row, so a wrapped one has none.
            if (choice.filter == PanelFilter.Direct && !wrap) {
                Box(Modifier.width(1.dp).height(if (tv) 32.dp else 22.dp).background(Marquee.colors.line))
            }
            val versions = StreamChoiceCopy.counted("versions", choice.count)
            Chip(
                choice.filter.label,
                choice.filter == on,
                { if (choice.live) onChoose(choice.filter) },
                if (choice.live) {
                    Modifier
                } else {
                    // Dimmed, passed over by a remote and said as unavailable: it lists no version.
                    Modifier
                        .alpha(DEAD_CHIP)
                        .focusProperties { canFocus = false }
                        .semantics { disabled() }
                },
                focusRequester = chosen.takeIf { choice.filter == on },
                detail = String.format(Locale.US, "%,d", choice.count),
                spoken =
                    StreamChoiceCopy.KIND_SPOKEN
                        .replace(
                            "{kind}",
                            choice.filter.label,
                        ).replace("{versions}", versions),
            )
        }
    }
}

/** The column header (2.3.4). */
@Composable
private fun Header(starts: Dp) {
    val c = StreamChoiceCopy.Columns
    Columns(Modifier.clearAndSetSemantics {}.padding(bottom = 4.dp), quiet = true) { ink ->
        MqText(c.FEATURES, Modifier.weight(1f), role = TextRole.Caption, color = ink, maxLines = 1)
        Cell(c.SHARED_BY, widths().shared, ink, end = true)
        Cell(c.STARTS, starts, ink)
        Cell(c.SIZE, widths().size, ink, end = true)
        Spacer(Modifier.width(widths().playing))
    }
}

/**
 * The Starts column: its longest line whole ("Plays without storing the whole file", a larger text size) whenever the
 * row has the room, taken from the Picture column down to its widest badges; never under its form's width.
 */
@Composable
private fun startsWidth(
    rows: List<VersionRow>,
    inner: Dp,
): Dp {
    val tv = Marquee.form == Form.Tv
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val style = TextStyle(fontSize = Marquee.type.callout, fontFamily = MarqueeFonts.text)
    val lines = rows.map { StreamChoiceCopy.rowLine(it).text }.distinct()
    val badges = rows.map { row -> VersionsCopy.badges(row).map { it.text to badgeLook(it.look) } }.distinct()
    val (line, picture) =
        remember(lines, badges, style, tv, density) {
            val widest =
                lines.maxOfOrNull { measurer.measure(it, style, maxLines = 1, softWrap = false).size.width } ?: 0
            with(density) { widest.toDp() } to (badges.maxOfOrNull { badgeRowWidth(it, tv, measurer, density) } ?: 0.dp)
        }
    return startsColumn(line, picture, inner, tv, uprightPhone())
}

/**
 * [startsWidth] from its measures: the longest line's [line] (its words) and the widest badges' [picture], in a row
 * [inner] wide, on a TV or a phone, upright or not.
 */
internal fun startsColumn(
    line: Dp,
    picture: Dp,
    inner: Dp,
    tv: Boolean,
    upright: Boolean,
): Dp {
    val w = widthsFor(tv, upright)
    // The row past its inset, its four gaps, the fixed columns and the Picture column's badges.
    val room = inner - columnInset(tv) * 2 - columnGap(tv) * 4 - w.shared - w.size - w.playing - picture
    // The tone's icon and its gap before the words, as ToneWord draws them.
    val icon = if (tv) 36.dp else 24.dp
    return (line + icon + 1.dp).coerceAtMost(room).coerceAtLeast(w.starts)
}

/** The fixed columns' widths, by form. */
private class Widths(
    val shared: Dp,
    val starts: Dp,
    val size: Dp,
    val playing: Dp,
)

@Composable
private fun widths() = widthsFor(Marquee.form == Form.Tv, uprightPhone())

private fun widthsFor(
    tv: Boolean,
    upright: Boolean,
) = when {
    tv -> Widths(140.dp, 250.dp, 90.dp, 120.dp)

    // An upright sheet leaves the playing row its check alone (its tint and its spoken label say the rest).
    upright -> Widths(68.dp, 120.dp, 56.dp, 18.dp)

    else -> Widths(68.dp, 128.dp, 60.dp, 72.dp)
}

private fun columnInset(tv: Boolean) = if (tv) 12.dp else 8.dp

private fun columnGap(tv: Boolean) = if (tv) 14.dp else 8.dp

@Composable
private fun Columns(
    modifier: Modifier = Modifier,
    quiet: Boolean = false,
    content: @Composable RowScope.(Color) -> Unit,
) {
    val tv = Marquee.form == Form.Tv
    Row(
        modifier.fillMaxWidth().padding(horizontal = columnInset(tv)),
        horizontalArrangement = Arrangement.spacedBy(columnGap(tv)),
        verticalAlignment = Alignment.CenterVertically,
    ) { content(if (quiet) Marquee.colors.dim else Marquee.colors.text) }
}

@Composable
private fun Cell(
    text: String,
    width: Dp,
    ink: Color,
    end: Boolean = false,
    weight: FontWeight? = null,
) = MqText(
    text,
    Modifier.width(width),
    role = TextRole.Caption,
    color = ink,
    weight = weight,
    maxLines = 1,
    textAlign = if (end) TextAlign.End else null,
    softWrap = false,
)

/**
 * One version on one line (2.3.4): its badges (Best pick among them, the last cut first, all said), Shared by, Starts
 * with its tone, Size and Playing in words. The playing one is tinted; on a TV the focused one takes the white fill.
 */
@Composable
private fun PanelRow(
    row: VersionRow,
    playing: Boolean,
    onPlay: () -> Unit,
    modifier: Modifier,
    starts: Dp,
) {
    val tv = Marquee.form == Form.Tv
    var focused by remember { mutableStateOf(false) }
    val lit = tv && focused
    val colors = if (lit) Marquee.colors.inverted() else Marquee.colors
    val line = StreamChoiceCopy.rowLine(row)
    Box(
        modifier
            .fillMaxWidth()
            // 48 dp on a phone, the least a finger is given (Material).
            .heightIn(min = 48.dp)
            .onFocusChanged { focused = it.isFocused }
            .clip(RoundedCornerShape(if (tv) 12.dp else 8.dp))
            .background(
                when {
                    lit -> Marquee.colors.primary
                    playing -> Color.White.copy(alpha = 0.1f)
                    else -> Color.Transparent
                },
            ).focusClickable(onPlay, Role.Button)
            .clearAndSetSemantics {
                contentDescription = panelSpoken(row, playing)
                selected = playing
            },
        contentAlignment = Alignment.CenterStart,
    ) {
        // A lit row's words, badges and status draw in its dark ink, never white on its white fill.
        FocusInk(colors) { RowCells(row, playing, line, starts) }
    }
}

@Composable
private fun RowCells(
    row: VersionRow,
    playing: Boolean,
    line: StreamChoiceCopy.Line,
    starts: Dp,
) {
    val colors = Marquee.colors
    val tv = Marquee.form == Form.Tv
    val w = widths()
    Columns { _ ->
        BadgeRow(
            VersionsCopy.badges(row).map { it.text to badgeLook(it.look) },
            Modifier.weight(1f),
        )
        Cell(
            sharedBy(row),
            w.shared,
            if (row.status is VersionStatus.Torrent) colors.text else colors.muted,
            end = true,
        )
        ToneWord(line.text, tone(line.tone), Modifier.width(starts), maxLines = 1)
        Cell(row.sizeBytes?.let(Format::bytes).orEmpty(), w.size, colors.text, end = true, weight = FontWeight.Bold)
        Row(
            Modifier.width(w.playing),
            horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.End),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (playing) MqIcon(Icons.Check, tint = colors.text, size = if (tv) 22.dp else 14.dp)
            if (playing && w.playing > WORD_ROOM) {
                MqText(
                    StreamChoiceCopy.PLAYING,
                    role = TextRole.Caption,
                    color = colors.text,
                    weight = FontWeight.Bold,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

/** The size filter's line with Show them or Hide them (2.3.6, 2.4.6), under the rows or in place of an emptied filter's. */
@Composable
private fun Foot(
    text: String,
    button: String,
    onClick: () -> Unit,
) = Row(
    Modifier.fillMaxWidth().padding(vertical = 10.dp, horizontal = 8.dp),
    horizontalArrangement = Arrangement.spacedBy(Marquee.space.s),
    verticalAlignment = Alignment.CenterVertically,
) {
    MqText(text, Modifier.weight(1f), role = TextRole.Callout, color = Marquee.colors.muted, maxLines = 2)
    SecondaryButton(button, onClick)
}

private fun tone(tone: VersionsCopy.Tone) =
    when (tone) {
        VersionsCopy.Tone.Idle -> Status.Idle
        VersionsCopy.Tone.Ok -> Status.Ok
        VersionsCopy.Tone.Warn -> Status.Warn
        VersionsCopy.Tone.Bad -> Status.Bad
    }

private fun badgeLook(look: VersionsCopy.Badge.Look) =
    when (look) {
        VersionsCopy.Badge.Look.Filled -> BadgeLook.Filled
        VersionsCopy.Badge.Look.Plain -> BadgeLook.Plain
        VersionsCopy.Badge.Look.Outlined -> BadgeLook.Outlined
    }

/** The panel's share of the screen's width: the design's 1260 of 1920 on a TV, 640 of 844 on a phone (2.3.2). */
private const val TV_SHARE = 1260f / 1920f
private const val PHONE_SHARE = 640f / 844f

/** The panel, for tests. */
const val VERSIONS_PANEL_TAG = "versions-panel"

/** The least room for the Playing word beside its check. */
private val WORD_ROOM = 40.dp
