package app.marquee.player

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.StreamChoiceCopy.Bar
import app.marquee.core.StreamChoiceCopy.Menu
import app.marquee.core.model.SubtitleSize
import app.marquee.design.Form
import app.marquee.design.Icons
import app.marquee.design.Marquee
import app.marquee.design.MqIcon
import app.marquee.design.MqText
import app.marquee.design.Spinner
import app.marquee.design.TextRole
import app.marquee.design.focusClickable
import app.marquee.design.inverted
import app.marquee.design.marqueeFocus

// The subtitle menu (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2, the design page's C3): what the Subtitles
// pill opens on every form, a panel over the pill. A search field, Off, every language with subtitles, a language's
// files opening in place under it, then a foot with the timing, Style, the second line and the full picker.

/** Every language of the menu (2.2.2): the one on, then the profile's languages and the core's, none left out. */
fun menuLanguages(rows: List<TrackChoice>): List<SubtitleLanguage> = stripLanguages(rows, Int.MAX_VALUE)

/** One badge of a file: its words, and whether it is the strong white one (Matches this file) or a filled one. */
data class FileBadge(
    val text: String,
    val kind: Kind,
) {
    enum class Kind { Strong, Filled, Quiet }
}

/**
 * A file's badges in the menu's order (2.2.3): Matches this file, Same release group, Same source (never beside a
 * hash match), the automatic timing while it is drawn ([timing] for the file on, which the viewer may have moved),
 * Hard of hearing, Forced.
 */
fun fileBadges(
    option: TrackChoice,
    timing: LineTiming? = null,
): List<FileBadge> {
    val ratio =
        if (option.selected &&
            timing != null
        ) {
            timing.ratio.takeIf { timing.automatic }
        } else {
            option.automaticRatio
        }
    val family = option.sameSource?.let { Menu.FAMILIES[it] }
    return listOfNotNull(
        FileBadge(Menu.Badges.MATCHES_FILE, FileBadge.Kind.Strong).takeIf { option.hashMatch },
        FileBadge(Menu.Badges.SAME_GROUP, FileBadge.Kind.Filled).takeIf { option.fits },
        family?.takeIf { !option.hashMatch }?.let {
            FileBadge(
                Menu.Badges.SAME_SOURCE.replace("{family}", it),
                FileBadge.Kind.Filled,
            )
        },
        ratio?.let { r ->
            val words =
                convertedFrom(r)?.let { Menu.Badges.CONVERTED_FROM.replace("{fps}", it) } ?: Menu.Badges.TIMING_ADJUSTED
            FileBadge(words, FileBadge.Kind.Filled)
        },
        FileBadge(Menu.Badges.HEARING_IMPAIRED, FileBadge.Kind.Quiet).takeIf { option.hearingImpaired },
        FileBadge(Menu.Badges.FORCED, FileBadge.Kind.Quiet).takeIf { option.forced },
    )
}

/** A file's spoken label: its name, then every badge (2.2.3). */
fun spokenFile(
    option: TrackChoice,
    timing: LineTiming? = null,
): String = (listOf(option.name) + fileBadges(option, timing).map { it.text }).joinToString(", ")

/** What the menu lists under Off, by the rows and whether the core still looks (2.2.5). */
enum class MenuState { Languages, StillLooking, None }

fun menuState(
    languages: List<SubtitleLanguage>,
    pending: Boolean,
): MenuState =
    when {
        languages.isNotEmpty() -> MenuState.Languages
        pending -> MenuState.StillLooking
        else -> MenuState.None
    }

/** The language open in the menu: the one opened, which stays open only while the search shows it. */
fun openLanguage(
    shown: List<SubtitleLanguage>,
    opened: String?,
): String? = opened?.takeIf { key -> shown.any { it.key == key } }

/**
 * The language a search opens (2.2.1): its one result, once as the search changes; the viewer may close it then, as
 * any other.
 */
fun searchOpens(
    shown: List<SubtitleLanguage>,
    query: String,
): String? = shown.singleOrNull()?.key?.takeIf { query.isNotBlank() }

/**
 * The menu. [first] takes a remote's focus when it opens: the file on (its language open), else Off (2.2.6). OK on a
 * language opens or closes it ([opened], kept by the screen, whose Back closes it before the menu), on a file turns it
 * on and the menu stays. [query] is the search, kept by the screen too: its Back clears it first, and closes the
 * language open, so a search's one result, which it opened, goes with it. [style] shows the Style row (Size and Position) in the foot; [onAllOptions] opens today's full picker,
 * [onSecondLine] it on its Second line tab (null while there is no second line to have).
 */
@Composable
fun SubtitleMenu(
    controller: PlaybackController,
    opened: String?,
    onOpen: (String?) -> Unit,
    query: String,
    onQuery: (String) -> Unit,
    style: Boolean,
    onStyle: (Boolean) -> Unit,
    onSize: (SubtitleSize) -> Unit,
    onPosition: (Int) -> Unit,
    onAllOptions: () -> Unit,
    onSecondLine: (() -> Unit)?,
    modifier: Modifier = Modifier,
    first: FocusRequester? = null,
    /** The tallest the panel grows; its list scrolls inside. */
    maxHeight: Dp = Dp.Unspecified,
) {
    val tv = Marquee.form == Form.Tv
    val rows = controller.text
    val languages = menuLanguages(rows)
    val state = menuState(languages, controller.subtitlesPending)
    val off = rows.none { it.selected && it.id != TRACK_OFF }
    val shown = filterLanguages(languages, query)
    val open = shown.singleOrNull()?.key ?: openLanguage(shown, opened)
    val single = searchOpens(shown, query)
    LaunchedEffect(query, single) { single?.let(onOpen) }
    val timing = controller.quickShift
    // A remote's way in: the file on when its language is open, else Off, so [first] always has a row (2.2.6, 2.2.9).
    val onFile = shown.any { lang -> lang.key == open && lang.options.any { it.selected } }
    Column(
        modifier
            // The design's C3 widths: 900 of a TV's 1920, 440 on a phone.
            .widthIn(max = if (tv) 900.dp else 440.dp)
            .fillMaxWidth()
            .heightIn(max = maxHeight)
            .clip(RoundedCornerShape(if (tv) 15.dp else 18.dp))
            // Opaque on a phone, where it sits over the bar's right half; glass over a TV's picture.
            .background(if (tv) Marquee.colors.glassStrong else Marquee.colors.bg)
            .semantics { paneTitle = Bar.Names.SUBTITLES }
            .testTag(SUBTITLE_MENU_TAG)
            .padding(horizontal = if (tv) 9.dp else 6.dp, vertical = if (tv) 11.dp else 8.dp),
    ) {
        if (state == MenuState.Languages) {
            SearchLanguages(
                query,
                onQuery,
                Modifier.padding(start = 4.dp, end = 4.dp, bottom = 6.dp),
                placeholder = Menu.search(languages.size),
            )
        }
        // A short menu (a sideways phone, an upright sheet) scrolls as one, the list and the foot together, so Style's
        // rows never squeeze the languages out of sight; a tall one keeps its foot pinned under the scrolling list.
        val compact = !tv && maxHeight != Dp.Unspecified && maxHeight < COMPACT_UNDER
        val whole = rememberScrollState()
        if (compact) LaunchedEffect(style) { if (style) whole.animateScrollTo(whole.maxValue) }
        Column(Modifier.weight(1f, fill = false).then(if (compact) Modifier.verticalScroll(whole) else Modifier)) {
            Column(
                if (compact) {
                    Modifier
                } else {
                    Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())
                },
            ) {
                MenuRow(
                    off,
                    { if (!off) controller.selectText(TRACK_OFF) },
                    Bar.OFF,
                    if (!onFile && first != null) Modifier.focusRequester(first) else Modifier,
                    role = Role.RadioButton,
                ) { ink, _ ->
                    MqText(Bar.OFF, Modifier.weight(1f), role = TextRole.Callout, color = ink.text, maxLines = 1)
                    if (off) MqIcon(Icons.Check, tint = ink.text, size = checkSize())
                }
                when (state) {
                    MenuState.StillLooking -> Quiet(Menu.STILL_LOOKING, spinner = true)
                    MenuState.None -> Quiet(Menu.NONE)
                    MenuState.Languages -> Unit
                }
                if (state == MenuState.Languages && shown.isEmpty()) Quiet(Menu.NO_MATCH)
                for (lang in shown) {
                    key(lang.key) {
                        val isOpen = lang.key == open
                        val row = remember { FocusRequester() }
                        // Back on one of its files closes the language and takes that row away: the focus goes to
                        // the language, never nowhere. Read as it closes, before its files leave.
                        val inFiles = remember { booleanArrayOf(false) }
                        val fromFiles = remember(isOpen) { !isOpen && inFiles[0] }
                        LaunchedEffect(fromFiles) {
                            if (fromFiles) {
                                withFrameNanos { }
                                runCatching { row.requestFocus() }
                            }
                        }
                        LanguageRow(
                            lang,
                            isOpen,
                            Modifier.focusRequester(row),
                        ) { onOpen(if (isOpen) null else lang.key) }
                        if (isOpen) {
                            Column(Modifier.onFocusChanged { inFiles[0] = it.hasFocus }) {
                                for (option in lang.options) {
                                    key(option.id) {
                                        FileRow(
                                            option,
                                            timing,
                                            { if (!option.selected) controller.selectText(option.id) },
                                            if (option.selected &&
                                                first != null
                                            ) {
                                                Modifier.focusRequester(first)
                                            } else {
                                                Modifier
                                            },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
                if (state == MenuState.Languages &&
                    controller.subtitlesPending
                ) {
                    Quiet(Menu.STILL_LOOKING, spinner = true)
                }
            }
            MenuFoot(controller, timing, style, onStyle, onSize, onPosition, onAllOptions, onSecondLine)
        }
    }
}

@Composable
private fun checkSize(): Dp = if (Marquee.form == Form.Tv) 26.dp else 17.dp

/** A quiet line in the list (still looking, none, no match), with the spinner while the core looks. */
@Composable
private fun Quiet(
    text: String,
    spinner: Boolean = false,
) {
    val tv = Marquee.form == Form.Tv
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = if (tv) 16.dp else 12.dp, vertical = if (tv) 12.dp else 8.dp),
        horizontalArrangement = Arrangement.spacedBy(if (tv) 12.dp else 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (spinner) Spinner(size = if (tv) 24.dp else 16.dp, color = Marquee.colors.muted)
        MqText(text, role = TextRole.Callout, color = Marquee.colors.muted, maxLines = 2)
    }
}

/**
 * One row of the menu, the picker's TV row look: on a TV the focused row takes the primary fill with inverted words
 * (design/DECISION.md "TV focus"), the row on the raised grey; on a phone a plain row with the focus ring. [content]
 * is told its words' colours and whether the row is [lit] (focused on a TV).
 */
@Composable
private fun MenuRow(
    on: Boolean,
    onClick: () -> Unit,
    spoken: String,
    modifier: Modifier = Modifier,
    role: Role = Role.Button,
    indent: Dp = 0.dp,
    state: String? = null,
    content: @Composable RowScope.(ink: RowInk, lit: Boolean) -> Unit,
) {
    val tv = Marquee.form == Form.Tv
    val colors = Marquee.colors
    var focused by remember { mutableStateOf(false) }
    val lit = tv && focused
    val ink =
        if (lit) {
            colors.inverted().let {
                RowInk(it.text, it.dim, FontWeight.Medium)
            }
        } else {
            RowInk(colors.text, colors.dim, FontWeight.Medium)
        }
    Row(
        modifier
            .fillMaxWidth()
            // 48 dp on a phone, the least a finger is given (Material).
            .heightIn(min = if (tv) 56.dp else 48.dp)
            .then(if (tv) Modifier else Modifier.marqueeFocus(Marquee.radius.m, scale = 1f))
            .onFocusChanged { focused = it.isFocused }
            .clip(RoundedCornerShape(if (tv) 16.dp else Marquee.radius.m))
            .background(
                when {
                    lit -> colors.primary
                    on && tv -> colors.raised
                    else -> Color.Transparent
                },
            )
            // The click first: what is cleared after it is the row's words, said once as [spoken].
            .focusClickable(onClick, role)
            .clearAndSetSemantics {
                contentDescription = spoken
                if (role == Role.RadioButton) selected = on
                state?.let { stateDescription = it }
            }.padding(start = (if (tv) 16.dp else 12.dp) + indent, end = if (tv) 16.dp else 12.dp),
        horizontalArrangement = Arrangement.spacedBy(if (tv) 12.dp else 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) { content(ink, lit) }
}

/** A language: its flag, its names, how many files, and the chevron; OK opens or closes it in place. */
@Composable
private fun LanguageRow(
    lang: SubtitleLanguage,
    open: Boolean,
    modifier: Modifier,
    onToggle: () -> Unit,
) {
    val tv = Marquee.form == Form.Tv
    val count = lang.options.size
    val files = if (count == 1) Bar.FILE_ONE else Bar.FILE_COUNT.replace("{n}", "$count")
    val spoken = listOfNotNull(lang.name, lang.nativeName, files).joinToString(", ")
    MenuRow(
        lang.chosen,
        onToggle,
        spoken,
        modifier,
        state = if (open) Bar.Names.EXPANDED else Bar.Names.COLLAPSED,
    ) { ink, _ ->
        LanguageFlag(lang.key, if (tv) 30.dp else 20.dp)
        LanguageName(lang, ink.text, ink.quiet, Modifier.weight(1f))
        MqText("$count", role = TextRole.Callout, color = ink.quiet, maxLines = 1)
        if (lang.chosen && !open) MqIcon(Icons.Check, tint = ink.text, size = checkSize())
        MqIcon(if (open) Icons.ChevronUp else Icons.ChevronDown, tint = ink.quiet, size = checkSize())
    }
}

/** A file of an open language: its name, its badges at the right (the last cut first, all said) and the check. */
@Composable
private fun FileRow(
    option: TrackChoice,
    timing: LineTiming?,
    onPick: () -> Unit,
    modifier: Modifier,
) {
    val tv = Marquee.form == Form.Tv
    MenuRow(
        option.selected,
        onPick,
        spokenFile(option, timing),
        modifier,
        role = Role.RadioButton,
        indent = if (tv) 42.dp else 28.dp,
    ) { ink, lit ->
        val badges = fileBadges(option, timing)
        // With no badges the name has the row's width; with them it shares it, the badges at the right.
        MqText(
            option.name,
            Modifier.weight(1f, fill = false),
            role = TextRole.Callout,
            color = ink.text,
            weight = if (option.selected) FontWeight.SemiBold else FontWeight.Medium,
            maxLines = 1,
        )
        if (badges.isNotEmpty()) {
            Row(
                Modifier.weight(1f).horizontalScroll(rememberScrollState(), enabled = false),
                horizontalArrangement = Arrangement.spacedBy(if (tv) 8.dp else 4.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) { badges.forEach { BadgeChip(it, ink, lit) } }
        }
        Box(
            Modifier.size(checkSize()),
        ) { if (option.selected) MqIcon(Icons.Check, tint = ink.text, size = checkSize()) }
    }
}

/**
 * A badge: Matches this file white with black words, the fits on a quiet fill, the rest quiet words. On the lit TV
 * row a white badge is outlined, so it never melts into the fill (2.2.8).
 */
@Composable
private fun BadgeChip(
    badge: FileBadge,
    ink: RowInk,
    lit: Boolean,
) {
    val tv = Marquee.form == Form.Tv
    val shape = RoundedCornerShape(Marquee.radius.pill)
    val fill =
        when (badge.kind) {
            FileBadge.Kind.Strong -> Color.White
            FileBadge.Kind.Filled -> ink.text.copy(alpha = 0.14f)
            FileBadge.Kind.Quiet -> Color.Transparent
        }
    val words =
        when (badge.kind) {
            FileBadge.Kind.Strong -> Color.Black
            FileBadge.Kind.Filled -> ink.text
            FileBadge.Kind.Quiet -> ink.quiet
        }
    val edge = if (lit && badge.kind == FileBadge.Kind.Strong) Modifier.border(1.5.dp, Color.Black, shape) else Modifier
    MqText(
        badge.text,
        Modifier
            .clip(shape)
            .background(fill)
            .then(edge)
            .padding(horizontal = if (tv) 10.dp else 6.dp, vertical = if (tv) 3.dp else 2.dp),
        role = TextRole.Caption,
        color = words,
        weight = FontWeight.SemiBold,
        maxLines = 1,
        softWrap = false,
    )
}

/**
 * The menu's foot (2.2.4): the 0.1 s timing stepper while a subtitle can be timed, then Style (its Size and Position
 * row over it when open), Second line and All subtitle options, the arrows across them on a TV.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun MenuFoot(
    controller: PlaybackController,
    timing: LineTiming?,
    style: Boolean,
    onStyle: (Boolean) -> Unit,
    onSize: (SubtitleSize) -> Unit,
    onPosition: (Int) -> Unit,
    onAllOptions: () -> Unit,
    onSecondLine: (() -> Unit)?,
) {
    val tv = Marquee.form == Form.Tv
    val line = Marquee.colors.line
    val styleChip = remember { FocusRequester() }
    // A remote that closes the Style row (Back) lands back on Style (2.2.6).
    var styled by remember { mutableStateOf(false) }
    LaunchedEffect(style) {
        if (style) {
            styled = true
        } else if (styled && tv) {
            withFrameNanos { }
            runCatching { styleChip.requestFocus() }
        }
    }
    Column(
        Modifier
            .fillMaxWidth()
            .padding(top = 6.dp)
            .drawBehind { drawLine(line, Offset.Zero, Offset(size.width, 0f), 1.dp.toPx()) }
            .padding(horizontal = if (tv) 8.dp else 6.dp, vertical = if (tv) 8.dp else 6.dp),
        verticalArrangement = Arrangement.spacedBy(if (tv) 10.dp else 6.dp),
    ) {
        if (timing != null) {
            TimingRow(
                timing,
                controller::setSubtitleDelay,
                { controller.resetTiming() },
                { controller.useOriginalTiming() },
            )
        }
        if (style &&
            !controller.subtitlePicture
        ) {
            StyleRow(controller, onSize, onPosition, remember { FocusRequester() })
        }
        // On a TV and an upright phone the chips wrap, so All subtitle options is never cut off at the menu's edge;
        // sideways a phone's menu has no height to spare and they scroll instead (a flow row never wraps in a scroll).
        FlowRow(
            when {
                // A ghost chip's text in line with Timing's, as far as the menu's edge lets its focused fill go.
                tv -> Modifier.offset(x = -CHIP_INSET)

                uprightPhone() -> Modifier

                else -> Modifier.horizontalScroll(rememberScrollState())
            },
            horizontalArrangement = Arrangement.spacedBy(if (tv) 12.dp else 8.dp),
            verticalArrangement = Arrangement.spacedBy(if (tv) 8.dp else 4.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            if (!controller.subtitlePicture) {
                StripChip(
                    Bar.STYLE,
                    { onStyle(!style) },
                    Modifier.focusRequester(styleChip),
                    ghost = true,
                    expanded = style,
                    icon = Icons.Type,
                )
            }
            onSecondLine?.let {
                StripChip(
                    StreamChoiceCopy.SECOND_LINE,
                    it,
                    ghost = true,
                    trailing = Icons.ChevronRight,
                )
            }
            StripChip(Menu.ALL_OPTIONS, onAllOptions, ghost = true, trailing = Icons.ChevronRight)
        }
    }
}

/** The menu, for tests. */
const val SUBTITLE_MENU_TAG = "subtitle-menu"

/** The language the menu opens with: the one on, so a remote lands on its file (2.2.6). */
fun menuOpensOn(rows: List<TrackChoice>): String? = subtitleLanguages(rows).firstOrNull { it.chosen }?.key

/**
 * An upright phone: there the subtitle menu and the versions panel are bottom sheets of at most half the screen, and
 * the picture moves above them, so the line stays in sight while its look changes.
 */
@Composable
fun uprightPhone(): Boolean =
    Marquee.form == Form.Phone && LocalWindowInfo.current.containerSize.let { it.height > it.width }

/** A phone menu allowed less height than this scrolls as one (Style's rows would leave the list no room). */
private val COMPACT_UNDER = 480.dp

/** How far the TV foot's chips move left: the room between Timing's text and the menu's edge. */
private val CHIP_INSET = 17.dp

/** The most of the screen's height a sheet takes on an upright phone; the picture keeps the rest. */
const val SHEET_SHARE = 0.5f
