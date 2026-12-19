package app.marquee.design

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.core.net.toUri
import kotlinx.coroutines.flow.first

private enum class ButtonKind { Primary, Secondary, Key }

/**
 * A secondary's fill (design/DECISION.md, Secondary actions): white at 16 percent with a pure white
 * label and no edge. Over art it sits on a [Backdrop] ramp deep enough for that label (DesignTest).
 */
val SECONDARY_FILL = Color(0x29FFFFFF)

/** A segmented control's track (Apple's tertiary fill), under its unselected choices. */
internal val SEGMENT_TRACK = Color(0x3D767680)

/**
 * A button's fill (design/DECISION.md): the one primary action is the white pill; on TV it yields
 * its white ([yields]) while another button holds focus, so focus stays the one white thing. A
 * secondary is the 16 percent fill, a selected toggle (Watched, In Library) `selected.fill`, never white,
 * which on TV is focus; on TV focus whitens a secondary, which [colors] already says when it is the
 * [focusPalette] of a focused button, the player included. Over the picture ([overPicture], the player's
 * controls with no scrim) an unfocused secondary or round button keeps the opaque `raised` fill, so a white frame
 * never swallows it.
 */
internal fun buttonFill(
    primary: Boolean,
    selected: Boolean,
    tvFocused: Boolean,
    colors: Palette,
    yields: Boolean = false,
    overPicture: Boolean = false,
): Color =
    when {
        primary && !yields -> colors.primary
        tvFocused -> colors.raised
        selected -> Tokens.selectedFill
        overPicture -> colors.raised
        else -> SECONDARY_FILL
    }

/**
 * True over the picture: the player entry provides it (AppRoot), so the transport, the phone's Back 10 and Forward 10
 * and the secondary buttons over the video keep an opaque fill when unfocused and a white frame never swallows them.
 * The player's own panels (audio, Up Next, the end card, episodes) sit inside it too; on their dark fill the opaque
 * one is harmless. The subtitle picker, a panel with its own fills, sets it false. TV focus is the white invert either way.
 */
val LocalOverPicture = staticCompositionLocalOf { false }

@Composable
private fun ButtonShell(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier,
    icon: ImageVector?,
    kind: ButtonKind,
    big: Boolean,
    enabled: Boolean,
    selected: Boolean,
    focusRequester: FocusRequester?,
    onFocusChange: ((Boolean) -> Unit)?,
    busy: Boolean = false,
    spoken: String? = null,
    iconAfter: Boolean = false,
    quiet: Boolean = false,
) {
    val tv = Marquee.form == Form.Tv
    var focused by remember { mutableStateOf(false) }
    // On TV a focused secondary turns white with dark words (focusPalette).
    val colors = focusPalette(focused)
    val height = if (tv) (if (big) 84.dp else 72.dp) else (if (big) 56.dp else 48.dp)
    val pad = if (tv) (if (big) 36.dp else 30.dp) else (if (big) 24.dp else 20.dp)
    val gap = if (tv) 14.dp else 8.dp
    val corner = height / 2
    val shape = RoundedCornerShape(corner)
    // A white primary yields to a focused neighbour on TV (one white per screen).
    val buttons = LocalButtonFocus.current
    val yields = kind == ButtonKind.Primary && (quiet || (tv && !focused && (buttons?.intValue ?: 0) > 0))
    ButtonFocused(focused && (kind == ButtonKind.Secondary || quiet))
    // A sheet's primary off the TV (design/DECISION.md, Key color): `keyFill` with a white label.
    val background =
        if (kind == ButtonKind.Key) {
            colors.keyFill
        } else {
            buttonFill(
                kind == ButtonKind.Primary,
                selected,
                tvFocused = tv && focused,
                colors,
                yields,
                LocalOverPicture.current,
            )
        }
    // A secondary's label is pure white, never the 92 percent text, and dark on a TV focus's white.
    val content =
        when {
            kind == ButtonKind.Key -> colors.onKey
            kind == ButtonKind.Primary && !yields -> colors.onPrimary
            tv && focused -> colors.text
            else -> Color.White
        }
    Row(
        modifier =
            modifier
                .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                .alpha(if (enabled) 1f else 0.55f)
                .marqueeFocus(corner)
                .onFocusChanged {
                    focused = it.isFocused
                    onFocusChange?.invoke(it.isFocused)
                }.heightIn(min = height) // grows with a large system font instead of cutting the label
                .clip(shape)
                .background(background)
                .then(if (spoken != null) Modifier.semantics { contentDescription = spoken } else Modifier)
                .focusClickable(onClick, Role.Button, enabled)
                .padding(horizontal = pad, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(gap, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (busy) {
            Spinner(size = if (tv) 26.dp else 18.dp)
        } else if (icon != null && !iconAfter) {
            MqIcon(icon, tint = content)
        }
        // A label that does not fit (a small phone, a large font) takes a second line, never an ellipsis.
        MqText(
            label,
            // With [spoken] the button says that alone, not the label after it.
            modifier = if (spoken != null) Modifier.clearAndSetSemantics { } else Modifier,
            color = content,
            weight = FontWeight.SemiBold,
            maxLines = 2,
            textAlign = TextAlign.Center,
        )
        if (icon != null && iconAfter && !busy) MqIcon(icon, tint = content)
    }
}

/**
 * The one primary action of a screen: the white pill.
 * @param quiet another action holds the screen's white (a question's safe button): drawn as a secondary, on the same
 * node, so a focus held here stays.
 * @param busy its request runs: a spinner in place of the icon; the button stays, so focus does too.
 */
@Composable
fun PrimaryButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    big: Boolean = false,
    enabled: Boolean = true,
    focusRequester: FocusRequester? = null,
    onFocusChange: ((Boolean) -> Unit)? = null,
    quiet: Boolean = false,
    busy: Boolean = false,
) = ButtonShell(
    label,
    onClick,
    modifier,
    icon,
    ButtonKind.Primary,
    big,
    enabled,
    false,
    focusRequester,
    onFocusChange,
    busy = busy,
    quiet = quiet,
)

/** A sheet's primary on a phone or desktop, never on TV: the `keyFill` blue pill (Done on the six-digit sheet). */
@Composable
fun KeyButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    focusRequester: FocusRequester? = null,
) = ButtonShell(label, onClick, modifier, null, ButtonKind.Key, false, true, false, focusRequester, null)

/**
 * @param selected a toggle that is on (Watched, In Library): drawn in the selected grey.
 * @param busy its request runs: a spinner in place of the icon; the button stays, so focus does too.
 * @param spoken what a screen reader says in place of the label (the label with what it acts on).
 * @param iconAfter the icon follows the label (a pull-down's chevron).
 */
@Composable
fun SecondaryButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    big: Boolean = false,
    enabled: Boolean = true,
    selected: Boolean = false,
    focusRequester: FocusRequester? = null,
    onFocusChange: ((Boolean) -> Unit)? = null,
    busy: Boolean = false,
    spoken: String? = null,
    iconAfter: Boolean = false,
) = ButtonShell(
    label,
    onClick,
    modifier,
    icon,
    ButtonKind.Secondary,
    big,
    enabled,
    selected,
    focusRequester,
    onFocusChange,
    busy,
    spoken,
    iconAfter,
)

/**
 * A chip's detail: `dim` beside its label, in a lighter weight (5.46:1 on the track over `surface`); on
 * the selected grey the label's `text` (5.37:1), as the web's `.chip.on small`; in a TV focus's inverted
 * palette both are dark.
 */
internal fun chipDetailColor(
    selected: Boolean,
    colors: Palette,
): Color = if (selected) colors.text else colors.dim

/**
 * One choice of a segmented control (design/DECISION.md, Selected): a pill on the control's track with a
 * 64 percent label, the selected one `selected.fill` with a white label, never white, which on TV is
 * focus. [inTrack] leaves the track to the row of choices around it. [switch] makes it an on/off control
 * on its own rather than one choice of a group.
 */
@Composable
fun Chip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    focusRequester: FocusRequester? = null,
    onFocusChange: ((Boolean) -> Unit)? = null,
    switch: Boolean = false,
    /** A quieter word after the label: the addon a catalog comes from, as on the web and Apple TV. */
    detail: String? = null,
    inTrack: Boolean = false,
    /** What pressing it does, for a screen reader ("Opens Discover"). */
    clickLabel: String? = null,
    /** What a screen reader says for it in place of its words ("Torrents, 37 versions"). */
    spoken: String? = null,
) {
    val tv = Marquee.form == Form.Tv
    var focused by remember { mutableStateOf(false) }
    // On TV a focused chip turns white with dark words (focusPalette).
    val colors = focusPalette(focused)
    val lit = tv && focused
    // The pill is 36 dp on a phone inside a 48 dp touch target; on TV they are the same.
    val pill = if (tv) 52.dp else 36.dp
    val target = if (tv) pill else 48.dp
    val shape = RoundedCornerShape(pill / 2)
    Box(
        modifier =
            modifier
                .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                // No rise, so no shadow: a chip is as wide as its words (a person's name, a catalog), and the
                // window keeps one shadow bitmap per size for the session, so linked names grew the Fire TV's
                // heap title after title (FocusShadowTest). The white invert is the chip's focus.
                .marqueeFocus(target / 2, Tokens.FOCUS_SCALE_CARD, rise = false)
                .onFocusChanged {
                    focused = it.isFocused
                    onFocusChange?.invoke(it.isFocused)
                }.heightIn(min = target)
                .then(
                    if (switch) {
                        Modifier.focusToggleable(
                            selected,
                            onClick,
                        )
                    } else {
                        Modifier.focusSelectable(selected, onClick)
                    },
                ).then(
                    if (clickLabel != null) {
                        Modifier.semantics {
                            onClick(label = clickLabel) {
                                onClick()
                                true
                            }
                        }
                    } else {
                        Modifier
                    },
                ).then(if (spoken != null) Modifier.semantics { contentDescription = spoken } else Modifier)
                .padding(vertical = (target - pill) / 2),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .heightIn(min = pill)
                .clip(shape)
                .background(
                    when {
                        lit -> colors.raised
                        selected -> Tokens.selectedFill
                        inTrack -> Color.Transparent
                        else -> SEGMENT_TRACK
                    },
                ).padding(horizontal = if (tv) 24.dp else 14.dp),
            contentAlignment = Alignment.Center,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(if (tv) 10.dp else 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                // With [spoken] the chip says that alone, not its words after it.
                modifier = if (spoken != null) Modifier.clearAndSetSemantics { } else Modifier,
            ) {
                MqText(
                    label,
                    role = TextRole.Callout,
                    color =
                        when {
                            lit -> colors.text
                            selected -> Color.White
                            else -> colors.dim
                        },
                    weight = FontWeight.SemiBold,
                    maxLines = 1,
                )
                if (detail != null) {
                    MqText(
                        detail,
                        role = TextRole.Callout,
                        color = chipDetailColor(selected, colors),
                        weight = FontWeight.Normal,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

/**
 * A segmented control (design/DECISION.md, Selected): the track around [content], [Chip]s with `inTrack`.
 * It scrolls sideways when its choices outrun the width (three catalogs, each with its addon, on a phone),
 * from [side] in; the room above and below lets a focused segment rise and cast its shadow.
 *
 * @param kept the segment kept wholly in view by the track's own scroll, at first layout and whenever it changes
 *   or moves (a held choice on a narrow track or at a large font); the page around the track never scrolls for it.
 *   The segments are laid out by a plain Layout, which answers no intrinsic sizes: keep the track out of
 *   IntrinsicSize parents.
 */
@Composable
fun SegmentTrack(
    modifier: Modifier = Modifier,
    side: Dp = 0.dp,
    kept: Int = -1,
    content: @Composable () -> Unit,
) {
    val room = Marquee.tiles.pad
    val scroll = rememberScrollState()
    val inset = with(LocalDensity.current) { (side + TRACK_PAD).roundToPx() }
    // The kept segment's span on the track, with the inset on both sides.
    var span by remember { mutableStateOf<IntRange?>(null) }
    LaunchedEffect(span, scroll.viewportSize) {
        val s = span ?: return@LaunchedEffect
        val view = scroll.viewportSize
        when {
            view == 0 -> Unit
            s.first < scroll.value -> scroll.scrollTo(s.first)
            s.last > scroll.value + view -> scroll.scrollTo(s.last - view)
        }
    }
    Box(
        modifier
            .liftRoom(room)
            .horizontalScroll(scroll)
            .padding(horizontal = side, vertical = room),
    ) {
        // A row, centred vertically, that knows where its segments sit.
        Layout(
            content,
            Modifier.background(SEGMENT_TRACK, RoundedCornerShape(Marquee.radius.pill)).padding(TRACK_PAD),
        ) { measurables, constraints ->
            val placeables = measurables.map { it.measure(constraints.copy(minWidth = 0, minHeight = 0)) }
            val height = placeables.maxOfOrNull { it.height } ?: 0
            layout(placeables.sumOf { it.width }, height) {
                var x = 0
                placeables.forEachIndexed { i, p ->
                    if (i == kept) span = x..(x + p.width + 2 * inset)
                    p.place(x, (height - p.height) / 2)
                    x += p.width
                }
                if (kept !in placeables.indices) span = null
            }
        }
    }
}

private val TRACK_PAD = 4.dp

/**
 * Scrolls [state] so item [index] is wholly on screen, at first layout and whenever [index] changes:
 * a selected chip far along a row (season 38, opened from Calendar) is never off screen.
 */
@Composable
fun KeepInView(
    state: LazyListState,
    index: Int,
) {
    LaunchedEffect(state, index) {
        if (index < 0) return@LaunchedEffect
        val info = snapshotFlow { state.layoutInfo }.first { it.totalItemsCount > index }
        val item = info.visibleItemsInfo.firstOrNull { it.index == index }
        val shown =
            item != null && item.offset >= 0 &&
                item.offset + item.size <= info.viewportEndOffset - info.afterContentPadding
        if (!shown) state.scrollToItem(index)
    }
}

/** A watched-progress line for the foot of a tile: white on a dark track, never a hue (design/DECISION.md). */
@Composable
fun ProgressBar(
    progress: Float,
    modifier: Modifier = Modifier,
) {
    val height = if (Marquee.form == Form.Tv) 8.dp else 4.dp
    Box(modifier.fillMaxWidth().height(height).background(PROGRESS_TRACK)) {
        Box(
            Modifier
                .fillMaxWidth(progress.coerceIn(0f, 1f))
                .height(height)
                .background(Color.White),
        )
    }
}

private val PROGRESS_TRACK = Color(0x8C000000)

/**
 * One setup check: a status mark plus its name. The mark differs in shape as well as color (a
 * check, a triangle, a cross, an empty circle) and screen readers get the status as words.
 */
@Composable
fun StatusLine(
    kind: Status,
    label: String,
    modifier: Modifier = Modifier,
) {
    val colors = Marquee.colors
    val (icon, tint, words) =
        when (kind) {
            Status.Ok -> Triple(Icons.CircleCheck, colors.ok, "OK")
            Status.Warn -> Triple(Icons.TriangleAlert, colors.warn, "Warning")
            Status.Bad -> Triple(Icons.CircleX, colors.bad, "Problem")
            Status.Idle -> Triple(Icons.Circle, colors.muted, "Not checked")
        }
    Row(
        modifier.semantics(mergeDescendants = true) { stateDescription = words },
        horizontalArrangement = Arrangement.spacedBy(if (Marquee.form == Form.Tv) 12.dp else 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MqIcon(icon, tint = tint)
        MqText(label, color = colors.text)
    }
}

enum class Status { Ok, Warn, Bad, Idle }

/**
 * The explained empty or failed state, as text on the page (design/DECISION.md, States): what happened,
 * why, and a fix. A second way out ([secondaryLabel]) sits beside the fix.
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun StateMessage(
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
    actionFocus: FocusRequester? = null,
    secondaryLabel: String? = null,
    onSecondary: (() -> Unit)? = null,
    actionIcon: ImageVector? = null,
    secondaryIcon: ImageVector? = null,
    /** Where the D-pad goes from the second button (a TV list beside the message). */
    secondaryModifier: Modifier = Modifier,
    /** Read out once when it appears or changes (a failure or an empty result): off for a hint or a line in a list. */
    spoken: Boolean = false,
) {
    val tv = Marquee.form == Form.Tv
    Column(
        modifier = modifier.padding(vertical = if (tv) 18.dp else 10.dp),
        verticalArrangement = Arrangement.spacedBy(if (tv) 18.dp else 10.dp),
    ) {
        val words: @Composable () -> Unit = {
            Column(verticalArrangement = Arrangement.spacedBy(if (tv) 18.dp else 10.dp)) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(if (tv) 16.dp else 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (icon != null) MqIcon(icon, tint = Marquee.colors.bad)
                    MqText(title, role = TextRole.Title3)
                }
                MqText(body, role = TextRole.Callout, color = Marquee.colors.dim)
            }
        }
        if (spoken) LiveSpoken("$title. $body", ON_ARRIVAL_MS, words) else words()
        // The fix is a secondary pill. Coming into the buttons from anywhere (Down from the TV
        // pill) lands on it, not on its nearest neighbour.
        val fix = actionFocus ?: remember { FocusRequester() }
        val hasFix = actionLabel != null && onAction != null
        FlowRow(
            modifier = Modifier.focusProperties { if (hasFix) enter = { fix } }.focusGroup(),
            horizontalArrangement = Arrangement.spacedBy(if (tv) 18.dp else 10.dp),
            verticalArrangement = Arrangement.spacedBy(if (tv) 18.dp else 10.dp),
        ) {
            if (actionLabel != null && onAction != null) {
                SecondaryButton(actionLabel, onAction, icon = actionIcon, focusRequester = fix)
            }
            if (secondaryLabel != null && onSecondary != null) {
                SecondaryButton(secondaryLabel, onSecondary, secondaryModifier, icon = secondaryIcon)
            }
        }
    }
}

/** A placeholder block that pulses while content loads (static when animations are off). */
@Composable
fun Skeleton(
    modifier: Modifier = Modifier,
    /** `raised` when the block sits on a `surface` card, so it stays seen there. */
    color: Color = Marquee.colors.surface,
) {
    val reduced = LocalReducedMotion.current
    val pulse =
        rememberInfiniteTransition(label = "skeleton").animateFloat(
            initialValue = 0.55f,
            targetValue = 1f,
            animationSpec = infiniteRepeatable(tween(1600), RepeatMode.Reverse),
            label = "pulse",
        )
    Box(
        modifier
            // Read in the draw phase: the pulse redraws this block and recomposes nothing.
            .graphicsLayer { alpha = if (reduced) 1f else pulse.value }
            .clip(RoundedCornerShape(Marquee.radius.m))
            .background(color),
    )
}

/** Gives a node a spoken label. */
fun Modifier.describe(text: String): Modifier = semantics { contentDescription = text }

/** A turning arc: something is being waited for (a source, the buffer). Still when animations are off. */
@Composable
fun Spinner(
    modifier: Modifier = Modifier,
    size: Dp = if (LocalForm.current == Form.Tv) 40.dp else 28.dp,
    color: Color = Marquee.colors.text,
) {
    val turn =
        rememberInfiniteTransition(label = "spinner").animateFloat(
            initialValue = 0f,
            targetValue = 360f,
            animationSpec = infiniteRepeatable(tween(1200, easing = LinearEasing), RepeatMode.Restart),
            label = "turn",
        )
    val reduced = LocalReducedMotion.current
    Canvas(modifier.size(size)) {
        val stroke = size.toPx() / 9f
        rotate(if (reduced) 0f else turn.value) {
            drawArc(
                color = color,
                startAngle = 0f,
                sweepAngle = 270f,
                useCenter = false,
                topLeft = Offset(stroke / 2, stroke / 2),
                size = Size(this.size.width - stroke, this.size.height - stroke),
                style = Stroke(width = stroke, cap = StrokeCap.Round),
            )
        }
    }
}

private val Status.tint: Color
    @Composable get() =
        when (this) {
            Status.Ok -> Marquee.colors.ok
            Status.Warn -> Marquee.colors.warn
            Status.Bad -> Marquee.colors.bad
            Status.Idle -> Marquee.colors.muted
        }

@Composable
private fun StatusDot(tone: Status) {
    val size = if (Marquee.form == Form.Tv) 12.dp else 8.dp
    Box(Modifier.size(size).clip(CircleShape).background(tone.tint))
}

/**
 * A version's line (plans/m13-stream-choice.md 3.7): the words after an icon whose shape says the tone
 * (a check, a triangle, an octagon), so the tone never rests on color alone.
 */
@Composable
fun ToneWord(
    text: String,
    tone: Status,
    modifier: Modifier = Modifier,
    maxLines: Int = 2,
    /** In place of the tone's own icon, for words that are no warning (a row dimmed for a reason). */
    icon: ImageVector? = null,
) {
    val tv = Marquee.form == Form.Tv
    // The icon stays by the first line when the words take two.
    Row(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(if (tv) 10.dp else 6.dp),
        verticalAlignment = Alignment.Top,
    ) {
        MqIcon(
            icon ?: when (tone) {
                Status.Bad -> Icons.OctagonAlert
                Status.Warn -> Icons.TriangleAlert
                else -> Icons.CircleCheck
            },
            tint = tone.tint,
            size = if (tv) 26.dp else 18.dp,
        )
        MqText(text, role = TextRole.Callout, maxLines = maxLines)
    }
}

/** A status as a word with a dot in front (the word always carries the meaning; the dot only tints it). */
@Composable
fun StatusWord(
    text: String,
    tone: Status,
    modifier: Modifier = Modifier,
    color: Color = Marquee.colors.text,
    /** A state said in a whole sentence takes the lines it needs. */
    maxLines: Int = 2,
) {
    Row(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(if (Marquee.form == Form.Tv) 10.dp else 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusDot(tone)
        // A second line on a small phone or a large font, never an ellipsis over what happened.
        MqText(text, role = TextRole.Callout, color = color, maxLines = maxLines)
    }
}

/**
 * The version a title will play, under its Play button: the facts, then a status with a dot ("1080p  1.6 GB
 * ● shared by 10 people"), never the addon it comes from (design/DECISION.md, Shelves); no status, no dot. It wraps
 * at the gaps and never inside a fact. Screen readers get [spoken] as one sentence.
 */
@Composable
fun ChosenVersion(
    facts: List<String>,
    status: String,
    tone: Status,
    spoken: String,
    modifier: Modifier = Modifier,
) {
    val tv = Marquee.form == Form.Tv
    FlowRow(
        modifier.clearAndSetSemantics { contentDescription = spoken },
        horizontalArrangement = Arrangement.spacedBy(if (tv) 20.dp else 12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        for (fact in facts) MqText(fact, role = TextRole.Callout, maxLines = 1)
        if (status.isNotEmpty()) StatusWord(status, tone)
    }
}

/**
 * A status line: a spinner and [text] while [busy] (16 dp, 24 dp on TV), else a dot in [tone]. The
 * text wraps to two lines unless [maxLines] says more.
 */
@Composable
fun StatusNote(
    text: String,
    modifier: Modifier = Modifier,
    tone: Status = Status.Idle,
    busy: Boolean = false,
    /** Why nothing plays is said whole ("Marquee found 9 versions. This version of the app..."). */
    maxLines: Int = 2,
) {
    val tv = Marquee.form == Form.Tv
    Row(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(if (tv) 12.dp else 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (busy) Spinner(size = if (tv) 24.dp else 16.dp) else StatusDot(tone)
        MqText(text, role = TextRole.Callout, color = Marquee.colors.muted, maxLines = maxLines)
    }
}

/**
 * A round control. With [showLabel] its label shows under the ring (Details, Trailer, Library);
 * without it the label is only spoken (the player's transport). [main] is the white one (play and
 * pause); [selected] is a held toggle, drawn in the selected grey and reported to screen readers. The
 * rest are the secondary's 16 percent fill with a white glyph, no edge.
 */
@Composable
fun RoundButton(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    main: Boolean = false,
    selected: Boolean = false,
    showLabel: Boolean = false,
    enabled: Boolean = true,
    focusRequester: FocusRequester? = null,
    onFocusChange: ((Boolean) -> Unit)? = null,
    onLongClick: (() -> Unit)? = null,
    longClickLabel: String? = null,
    /** A short text in the middle of the icon: the seconds a skip button jumps ("10"). */
    badge: String? = null,
    /** What a screen reader says, when the visible label needs its target ("Remove Torrentio"). */
    spoken: String = label,
    /** Waiting (a player filling its buffer): the spinner turns in the circle in place of the icon. */
    busy: Boolean = false,
    /** A toggle (Watched): spoken as a switch under one name, on or off, not as a button whose name changes. */
    toggle: Boolean = false,
    /** A download's progress: a ring around the icon at this fill. */
    ring: Float? = null,
    /** What a screen reader says of its state ("45 percent"). */
    value: String? = null,
    /** What a press does, where the label alone does not say it ("Shows download options"). */
    clickLabel: String? = null,
    /** A size of its own (the player bar's transport); the glyph keeps its share of it. */
    diameter: Dp? = null,
) {
    val colors = Marquee.colors
    val tv = Marquee.form == Form.Tv
    val standard =
        when {
            main -> if (tv) 104.dp else 60.dp
            showLabel -> if (tv) 72.dp else 48.dp
            else -> if (tv) 84.dp else 48.dp
        }
    val size = diameter ?: standard
    val glyph =
        when {
            main -> if (tv) 44.dp else 26.dp
            showLabel -> if (tv) 30.dp else 20.dp
            else -> if (tv) 36.dp else 22.dp
        } * (size / standard)
    var focused by remember { mutableStateOf(false) }
    ButtonFocused(focused)
    // White is the main action or a TV focus, in the player too; a selected circle is the selected grey with a
    // white glyph. The main action yields its white on TV while another control holds the focus (one white per screen).
    val buttons = LocalButtonFocus.current
    val yields = tv && main && !focused && (buttons?.intValue ?: 0) > 0
    val lit = (main && !yields) || (tv && focused)
    val fill = buttonFill(primary = lit, selected, tvFocused = false, colors, overPicture = LocalOverPicture.current)
    val ink = if (lit) colors.onPrimary else Color.White
    Column(
        modifier.alpha(if (enabled) 1f else 0.55f),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(if (tv) 10.dp else 6.dp),
    ) {
        Box(
            Modifier
                .then(if (focusRequester != null) Modifier.focusRequester(focusRequester) else Modifier)
                .size(size)
                .marqueeFocus(size / 2)
                .onFocusChanged {
                    focused = it.isFocused
                    onFocusChange?.invoke(it.isFocused)
                }.clip(CircleShape)
                .background(fill)
                .semantics {
                    contentDescription = spoken
                    if (toggle) {
                        toggleableState = ToggleableState(selected)
                    } else if (selected) {
                        stateDescription = "On"
                    }
                    value?.let { stateDescription = it }
                }.focusClickable(
                    onClick,
                    if (toggle) Role.Switch else Role.Button,
                    enabled,
                    onLongClick,
                    longClickLabel,
                    clickLabel,
                ),
            contentAlignment = Alignment.Center,
        ) {
            when {
                busy -> {
                    Spinner(size = glyph, color = ink)
                }

                ring != null -> {
                    ProgressRing(ring, size = glyph + 6.dp, color = ink)
                    MqIcon(icon, tint = ink, size = glyph * 0.55f)
                }

                else -> {
                    MqIcon(icon, tint = ink, size = glyph)
                }
            }
            if (badge != null && !busy) {
                // The label already says the seconds; the badge is only for the eye. A third of the
                // glyph, so it sits inside the arrow as on the web rather than over it.
                BasicText(
                    badge,
                    modifier = Modifier.clearAndSetSemantics { },
                    style =
                        TextStyle(
                            color = ink,
                            fontSize = with(LocalDensity.current) { (glyph * 0.34f).toSp() },
                            fontFamily = MarqueeFonts.text,
                            fontWeight = FontWeight.Bold,
                        ),
                )
            }
        }
        if (showLabel) {
            MqText(
                label,
                // Spoken once, as the ring's name; on touch the word presses the button too.
                modifier =
                    Modifier
                        .clearAndSetSemantics { }
                        .then(
                            if (!tv && enabled) {
                                Modifier.pointerInput(onClick) { detectTapGestures { onClick() } }
                            } else {
                                Modifier
                            },
                        ),
                role = ROUND_LABEL_ROLE,
                color = if (tv && focused) colors.text else colors.muted,
                weight = ROUND_LABEL_WEIGHT,
                // A narrow slot (equal widths in a row, a large font) wraps the word under its ring.
                maxLines = 2,
                textAlign = TextAlign.Center,
            )
        }
    }
}

/** The words under a [RoundButton]'s circle: drawn by it, measured by [roundLabelsFit]. */
private val ROUND_LABEL_ROLE = TextRole.Caption
private val ROUND_LABEL_WEIGHT = FontWeight.SemiBold

/**
 * Whether a row of [RoundButton]s with their words (`showLabel`) can keep those words, each circle taking an equal
 * share of [width] at the reader's text size: every word on two lines at most and no word broken across lines. When
 * they cannot (a large font on a narrow phone) the row goes without words; each circle keeps its name for TalkBack.
 */
@Composable
fun roundLabelsFit(
    labels: List<String>,
    width: Dp,
): Boolean {
    if (labels.isEmpty()) return true
    val measurer = rememberTextMeasurer()
    // The very style the circles draw their words in.
    val style = mqTextStyle(ROUND_LABEL_ROLE, weight = ROUND_LABEL_WEIGHT)
    val column = with(LocalDensity.current) { (width / labels.size).roundToPx() }
    return labels.all { label ->
        val whole = measurer.measure(label, style, maxLines = 2, constraints = Constraints(maxWidth = column))
        val words = label.split(" ").map { measurer.measure(it, style, maxLines = 1, softWrap = false).size.width }
        !whole.hasVisualOverflow && words.all { it <= column }
    }
}

/**
 * A shelf's title in the `title3` role and its source in `dim`, with no bar, hairline or All pill
 * (design/DECISION.md, Shelves and cards).
 */
@Composable
fun RowHeader(
    title: String,
    source: String?,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier.fillMaxWidth().semantics(mergeDescendants = true) { heading() },
        horizontalArrangement = Arrangement.spacedBy(if (Marquee.form == Form.Tv) 18.dp else 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MqText(title, role = TextRole.Title3, maxLines = 1)
        if (source != null) MqText(source, role = TextRole.Callout, color = Marquee.colors.dim, maxLines = 1)
    }
}

/**
 * The facts ("2026 · 145 min"), then the ratings row ([RatingsRow]): the meta line of a hero and a title page,
 * the year first (design/DECISION.md, Title page). Without scores it is the facts alone. [onFirst] makes the
 * first score a link (the title page's IMDb score, never on TV).
 */
@Composable
fun RatingLine(
    ratings: List<String>,
    facts: String,
    modifier: Modifier = Modifier,
    onFirst: (() -> Unit)? = null,
    role: TextRole = TextRole.Callout,
    factsColor: Color = Marquee.colors.muted,
    /** Over artwork (a hero, a title page): the scores in pure white; on the page, the text level. */
    onArt: Boolean = true,
) {
    Row(
        modifier,
        horizontalArrangement = Arrangement.spacedBy(if (Marquee.form == Form.Tv) 24.dp else 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        // Measured after the scores (a weight), so a long line of facts is what gets cut, never a score.
        if (facts.isNotEmpty()) {
            MqText(
                facts,
                Modifier.weight(1f, fill = false),
                role = role,
                color = factsColor,
                weight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
        RatingsRow(ratings, role = role, onFirst = onFirst, onArt = onArt)
    }
}

/**
 * The scores as text (design/DECISION.md, Status and ratings), today IMDb's alone, as Stremio shows it: the source's
 * name at 70 percent and 400, its number at 600, pure white over artwork ([onArt]) and the 92 percent text level on
 * the page, one unbroken line ("IMDb 8.4"); no star, no logo. A score the data lacks has no slot. [onFirst] makes
 * the first score a link a finger can hit.
 */
@Composable
fun RatingsRow(
    ratings: List<String>,
    modifier: Modifier = Modifier,
    role: TextRole = TextRole.Caption,
    onFirst: (() -> Unit)? = null,
    onArt: Boolean = false,
) {
    if (ratings.isEmpty()) return
    val source = Marquee.colors.muted
    // Pure white only on artwork (design/DECISION.md, Text).
    val number = if (onArt) Color.White else Marquee.colors.text
    val gap = Arrangement.spacedBy(if (Marquee.form == Form.Tv) 14.dp else 8.dp)
    val pairs: @Composable () -> Unit = {
        ratings.forEachIndexed { index, score ->
            val text =
                buildAnnotatedString {
                    withStyle(
                        SpanStyle(color = source, fontWeight = FontWeight.Normal),
                    ) { append(score.substringBefore(' ')) }
                    append(" ")
                    withStyle(SpanStyle(color = number, fontWeight = FontWeight.SemiBold)) {
                        append(score.substringAfter(' '))
                    }
                }
            val line: @Composable (Modifier) -> Unit = {
                MqText(
                    text,
                    modifier = it,
                    role = role,
                    maxLines = 1,
                    overflow = TextOverflow.Visible,
                    softWrap = false,
                )
            }
            if (index == 0 && onFirst != null) {
                // A link a finger can hit: 48 dp tall, the text centred in it.
                Box(
                    Modifier.heightIn(min = 48.dp).focusClickable(onFirst, Role.Button),
                    contentAlignment = Alignment.Center,
                ) { line(Modifier) }
            } else {
                line(Modifier)
            }
        }
    }
    Row(modifier, horizontalArrangement = gap, verticalAlignment = Alignment.CenterVertically) { pairs() }
}

/**
 * Opens a web page (a trailer's watch page, a sign-in link) in the app that handles it or a
 * browser. False when the device has neither (some TVs), so the caller can say so.
 */
fun openLink(
    context: android.content.Context,
    url: String,
): Boolean =
    try {
        context.startActivity(
            android.content
                .Intent(android.content.Intent.ACTION_VIEW, url.toUri())
                .addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK),
        )
        true
    } catch (e: android.content.ActivityNotFoundException) {
        false
    }

/**
 * A title's facts as a key-value table on glass (design/DECISION.md v2, Title page): a `dim`
 * label and its value per row. Over artwork the strong glass keeps both readable.
 */
@Composable
fun FactsTable(
    facts: List<Pair<String, String>>,
    modifier: Modifier = Modifier,
) {
    if (facts.isEmpty()) return
    val colors = Marquee.colors
    val shape = RoundedCornerShape(Marquee.radius.l)
    FactsGrid(
        facts,
        modifier
            .clip(shape)
            .background(colors.glassStrong)
            .border(1.dp, colors.edge, shape)
            .padding(if (Marquee.form == Form.Tv) 28.dp else 16.dp),
    )
}

/**
 * The rows of [FactsTable] without its glass, for a card that is glass already. A label in
 * [tones] puts a status dot before its value ("Status: ● Direct link").
 */
@Composable
fun FactsGrid(
    facts: List<Pair<String, String>>,
    modifier: Modifier = Modifier,
    tones: Map<String, Status> = emptyMap(),
) {
    val colors = Marquee.colors
    val tv = Marquee.form == Form.Tv
    Column(modifier, verticalArrangement = Arrangement.spacedBy(if (tv) 14.dp else 10.dp)) {
        for ((label, value) in facts) {
            Row(
                Modifier.semantics(mergeDescendants = true) {},
                horizontalArrangement = Arrangement.spacedBy(if (tv) 20.dp else 12.dp),
                // A label stays on the first line of a value that wraps.
                verticalAlignment = Alignment.Top,
            ) {
                MqText(
                    label,
                    modifier = Modifier.width(if (tv) 170.dp else 104.dp),
                    role = TextRole.Caption,
                    color = colors.dim,
                    weight = FontWeight.SemiBold,
                    maxLines = 1,
                )
                tones[label]?.let { StatusDot(it) }
                MqText(value, role = TextRole.Caption, maxLines = 2)
            }
        }
    }
}

/** How one of Apple's badges is drawn: the resolution filled, the Dolby words plain, the short marks outlined. */
enum class BadgeLook { Filled, Plain, Outlined }

/**
 * Apple's badge row as measured (design/exploration/v3 `badgeRow`, design/reference/apple-tv.md): one badge per family,
 * at least 31 tall on TV at its meta row and 13 on the phone (11 sp, the phone's floor), in the palette's `muted`
 * (64 percent white, and dark on a focused row's white); a filled badge's word takes the `surface` color on it, so it
 * reads in both.
 */
@Composable
fun BadgeRow(
    badges: List<Pair<String, BadgeLook>>,
    modifier: Modifier = Modifier,
) {
    val tv = Marquee.form == Form.Tv
    val ink = Marquee.colors.muted
    val shape = RoundedCornerShape(if (tv) 5.dp else 2.5.dp)
    // The badge line keeps its height with no badge in it, so a row whose quality is not stated is one height too.
    Row(
        modifier.heightIn(min = if (tv) 31.dp else 13.dp),
        horizontalArrangement = Arrangement.spacedBy(badgeGap(tv)),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for ((text, look) in badges) {
            val box =
                when (look) {
                    BadgeLook.Filled -> Modifier.background(ink, shape)
                    BadgeLook.Outlined -> Modifier.border(if (tv) 2.dp else 1.dp, ink, shape)
                    BadgeLook.Plain -> Modifier
                }
            Box(
                Modifier
                    // On the phone a floor, not a height: large text grows the badge instead of spilling out of it.
                    // TV keeps Apple's measured 31, its text drawn on the fixed point canvas.
                    .then(if (tv) Modifier.height(31.dp) else Modifier.heightIn(min = 13.dp))
                    .then(box)
                    .padding(horizontal = badgePad(look, tv), vertical = if (tv) 0.dp else 1.dp),
                contentAlignment = Alignment.Center,
            ) {
                BasicText(
                    text,
                    style = badgeStyle(tv).copy(color = if (look == BadgeLook.Filled) Marquee.colors.surface else ink),
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

/**
 * The width [BadgeRow] draws [badges] in, on a TV or a phone: each word at its size, each badge's padding, the gaps
 * between. A column that keeps its badges whole gives up no less.
 */
fun badgeRowWidth(
    badges: List<Pair<String, BadgeLook>>,
    tv: Boolean,
    measurer: TextMeasurer,
    density: Density,
): Dp {
    if (badges.isEmpty()) return 0.dp
    val words =
        badges.sumOf { (text, _) ->
            measurer.measure(text, badgeStyle(tv), maxLines = 1, softWrap = false).size.width
        }
    return with(density) { words.toDp() } + badges.fold(0.dp) { sum, (_, look) -> sum + badgePad(look, tv) * 2 } +
        badgeGap(tv) * (badges.size - 1)
}

private fun badgeStyle(tv: Boolean) =
    TextStyle(fontSize = if (tv) 23.sp else 11.sp, fontWeight = FontWeight.SemiBold, fontFamily = MarqueeFonts.text)

private fun badgePad(
    look: BadgeLook,
    tv: Boolean,
) = if (look == BadgeLook.Plain) {
    0.dp
} else if (tv) {
    8.dp
} else {
    3.dp
}

private fun badgeGap(tv: Boolean) = if (tv) 14.dp else 8.dp

/** A version's language when it is not the viewer's ("Turkish"): a quiet tag on the `raised` fill beside its quality. */
@Composable
fun LanguageTag(
    text: String,
    modifier: Modifier = Modifier,
) {
    val tv = Marquee.form == Form.Tv
    val shape = RoundedCornerShape(Marquee.radius.s)
    MqText(
        text,
        modifier =
            modifier
                .background(Marquee.colors.raised, shape)
                .padding(horizontal = if (tv) 10.dp else 6.dp, vertical = if (tv) 2.dp else 1.dp),
        role = TextRole.Caption,
        color = Marquee.colors.muted,
        maxLines = 1,
    )
}

/** A small label in `dim` spaced capitals: a card's kicker, a table's column, a group's name. */
@Composable
fun CapsLabel(
    text: String,
    modifier: Modifier = Modifier,
    color: Color = Marquee.colors.dim,
) {
    MqText(
        text.uppercase(),
        modifier = modifier,
        role = TextRole.Caption,
        color = color,
        weight = FontWeight.Bold,
        maxLines = 2,
        letterSpacing = 0.12.em,
    )
}

/** A bar on glass with an edge: a group's name and count, or the hidden summary. */
@Composable
fun GlassBar(
    modifier: Modifier = Modifier,
    content: @Composable RowScope.() -> Unit,
) {
    val colors = Marquee.colors
    val tv = Marquee.form == Form.Tv
    val shape = RoundedCornerShape(Marquee.radius.m)
    Row(
        modifier
            .fillMaxWidth()
            .clip(shape)
            .background(colors.glass)
            .border(1.dp, colors.edge, shape)
            .padding(horizontal = if (tv) 22.dp else 16.dp, vertical = if (tv) 12.dp else 10.dp),
        horizontalArrangement = Arrangement.spacedBy(if (tv) 14.dp else 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

/**
 * Fades the last [length] of the content toward its end (right, or bottom when [vertical]) while
 * [on]: the sign that a row or a block scrolls on.
 */
fun Modifier.endFade(
    on: Boolean,
    vertical: Boolean = false,
    length: Dp = 32.dp,
): Modifier =
    if (!on) {
        this
    } else {
        graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithContent {
            drawContent()
            val px = length.toPx()
            val fade = listOf(Color.Black, Color.Transparent)
            val brush =
                if (vertical) {
                    Brush.verticalGradient(fade, startY = size.height - px, endY = size.height)
                } else {
                    Brush.horizontalGradient(fade, startX = size.width - px, endX = size.width)
                }
            drawRect(brush, blendMode = BlendMode.DstIn)
        }
    }

/**
 * A passing note (design/DECISION.md, States): its words beside a white glyph on solid `raised`, read out
 * once. It holds no control, so focus never lands on it.
 */
@Composable
fun Toast(
    text: String,
    icon: ImageVector,
    modifier: Modifier = Modifier,
) {
    val tv = Marquee.form == Form.Tv
    LiveSpoken(text) {
        Row(
            modifier
                .clip(RoundedCornerShape(Marquee.radius.pill))
                .background(Marquee.colors.raised)
                .padding(horizontal = if (tv) 28.dp else 18.dp, vertical = if (tv) 16.dp else 12.dp),
            horizontalArrangement = Arrangement.spacedBy(if (tv) 14.dp else 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MqIcon(icon, tint = Color.White)
            MqText(text, role = TextRole.Callout, maxLines = 2)
        }
    }
}
