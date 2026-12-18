@file:OptIn(ExperimentalComposeUiApi::class)

package app.marquee.ui.tv

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import app.marquee.core.KidsCopy
import app.marquee.core.PendingRemoval
import app.marquee.core.TileCopy
import app.marquee.core.client.CoreLog
import app.marquee.core.client.snapshotValues
import app.marquee.core.model.Hero
import app.marquee.core.model.HomeRow
import app.marquee.core.model.RowNotice
import app.marquee.core.model.RowState
import app.marquee.core.model.Tile
import app.marquee.core.model.allFailed
import app.marquee.core.model.notice
import app.marquee.core.model.playable
import app.marquee.core.model.tileKeys
import app.marquee.core.model.withoutRemoved
import app.marquee.core.views.HomeView
import app.marquee.core.views.ViewStatus
import app.marquee.design.ActionMenu
import app.marquee.design.Backdrop
import app.marquee.design.HeroClock
import app.marquee.design.HeroDots
import app.marquee.design.Icons
import app.marquee.design.LocalReducedMotion
import app.marquee.design.Logo
import app.marquee.design.Marquee
import app.marquee.design.MenuAction
import app.marquee.design.MqText
import app.marquee.design.PlayFilled
import app.marquee.design.PosterTile
import app.marquee.design.PrimaryButton
import app.marquee.design.ProvideCaptionMeasurer
import app.marquee.design.RatingLine
import app.marquee.design.RowHeader
import app.marquee.design.RunHeroClock
import app.marquee.design.Scrims
import app.marquee.design.SecondaryButton
import app.marquee.design.Skeleton
import app.marquee.design.StateMessage
import app.marquee.design.TextRole
import app.marquee.design.TileMetrics
import app.marquee.design.TileShape
import app.marquee.design.Tokens
import app.marquee.design.actionWindow
import app.marquee.design.describe
import app.marquee.design.focusSoon
import app.marquee.design.heroClockRuns
import app.marquee.design.heroPageAt
import app.marquee.design.laneHeight
import app.marquee.design.rememberScreenReader
import app.marquee.design.windowDp
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

private const val HERO_PLAY = "hero:play"
private const val HERO_DETAILS = "hero:details"
private const val HERO_ROW = "hero"

/** Where the first shelf starts on the TV, under the top shelf (the home-tv frame): Continue Watching rises into the ramp. */
private val FIRST_SHELF = 850.dp

/** The top shelf's left column: its width, and its foot over the first shelf (the frame's column, 80 in). */
private val HERO_TEXT = 900.dp
private val HERO_FOOT = 80.dp

/**
 * The top shelf's column as the home-tv frame (tv.ts, tvHome) sets it, in TV points. ponytail: named here, not in
 * design/tokens.json, which has no hero group yet; a token when another platform needs the same numbers.
 */
private object TopShelf {
    val LOGO = 160.dp
    val LOGO_WIDTH = 640.dp
    val SYNOPSIS = 820.dp
    val UNDER_LOGO = 24.dp
    val UNDER_GENRES = 10.dp
    val LINE_GAP = 12.dp
    val BUTTON_GAP = 40.dp
}

private const val FOCUS_WAIT_MS = 15_000L

/** How long after the last key the hero's timed pages wait. */
private const val KEY_HOLD_MS = 5_000L

private fun Hero?.focusKey(): String? =
    when {
        this == null -> null
        playable() -> HERO_PLAY
        else -> HERO_DETAILS
    }

/**
 * Home on TV: a hero, then one lane per catalog. Focus starts on the first tile of Continue
 * Watching when there is one, else on the hero's Play, comes back to the exact tile after a title
 * page, and enters each lane on the tile that lane last had focused.
 *
 * @param onOpen a tile or Details was chosen: the title page.
 * @param onPlay the hero's Play, or a Continue Watching tile, was chosen.
 */
@Composable
fun TvHome(
    home: HomeView,
    state: TvHomeState,
    onOpen: (Tile) -> Unit,
    onPlay: (Tile) -> Unit,
    onSetup: () -> Unit,
    onAddons: () -> Unit,
    modifier: Modifier = Modifier,
    /** Catalogs exist and every one is hidden: the empty state points to Home rows, not setup. */
    rowsHidden: Boolean = false,
    onHomeRows: () -> Unit = {},
    /** A kids session: its empty Home asks for a grown-up, never for addons (plans/m11-kids.md 6.4). */
    kids: Boolean = false,
    /**
     * An urgent account alert (a deletion, the account gone, a new device): first, above the hero (the owner,
     * 2026-11-02). It lies over the top of the hero's art, under the tabs, so one that comes while Home shows is
     * seen at once and moves neither the hero nor the focus (QA r2, Q2 row 33); Up reaches it.
     */
    alert: (@Composable () -> Unit)? = null,
    /** A one-time card (new recommended addons): under Continue Watching, or first when there is none. */
    card: (@Composable () -> Unit)? = null,
    /**
     * "Remove from Continue Watching", from a held select on one of its tiles, with its Undo under the row;
     * null offers no menu.
     */
    removal: PendingRemoval? = null,
) {
    // A snapshot that came while this page first drew reaches every reader (LiveView.follow).
    home.follow()
    val safe = Marquee.safe
    val metrics = Marquee.tiles
    // The hero carousel (plans/appletv-polish.md 4.1): one page, kept by its title so a page leaving before it never
    // moves it, read by the art behind the page and by the column over it, so the two never disagree after Back;
    // one clock for the dots and the timed pages.
    val heroes = home.heroes
    val heroPage = heroes.indexOfFirst { it.tile.id == state.heroId }.coerceAtLeast(0)
    // B2: the page going out and the new one slide together, the art at 0.85 of the words.
    var heroFrom by remember { mutableStateOf<Hero?>(null) }
    var heroDir by remember { mutableIntStateOf(1) }
    val heroSlide = remember { Animatable(1f) }
    val heroClock = remember { HeroClock(heroes.size) }
    SideEffect { heroClock.count = heroes.size }
    val reduced = LocalReducedMotion.current
    val resumed by LocalLifecycleOwner.current.lifecycle.currentStateAsState()
    val slideScope = rememberCoroutineScope()
    val pageHero: (Int, Int) -> Unit = { to, dir ->
        heroes.getOrNull(to)?.let { next ->
            // Focus goes with the page to the same button: Play to Play, Details where the new page has no Play,
            // before the old Play leaves (the owner, 2026-10-26: the TV hero slides while focus rests on it).
            if (state.focus.focusedKey == HERO_PLAY && state.focus.hasFocus && !next.playable()) {
                state.focus.requester(HERO_DETAILS)?.requestFocus()
            }
            heroFrom = heroes.getOrNull(heroPage)
            heroDir = dir
            state.heroId = next.tile.id
            slideScope.launch {
                heroSlide.snapTo(if (reduced) 1f else 0f)
                heroSlide.animateTo(1f, tween(HeroClock.SLIDE_MS, easing = Tokens.ease))
                heroFrom = null
            }
        }
    }
    // Read in a derived state: a row move recomposes nothing here (review r1, M3).
    val atTop by remember(state.page) { derivedStateOf { state.page.firstVisibleItemIndex <= state.heroItem } }
    // A key pressed holds the pages for 5 s after it, so nothing slides while the viewer moves; focus resting on a
    // hero button does not hold them (the owner, 2026-10-26).
    var keyAt by remember { mutableLongStateOf(0L) }
    var keyHeld by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        snapshotValues { keyAt }.collectLatest {
            if (it == 0L) return@collectLatest
            keyHeld = true
            delay(KEY_HOLD_MS)
            keyHeld = false
        }
    }
    val screenReader = rememberScreenReader()
    RunHeroClock(
        heroClock,
        running = {
            heroClockRuns(
                active = resumed.isAtLeast(Lifecycle.State.RESUMED),
                visible = atTop,
                reducedMotion = reduced,
                sliding = heroFrom != null,
                trailerPlaying = false,
                pages = heroes.size,
                screenReader = screenReader,
                held = keyHeld,
            )
        },
    ) { pageHero((heroPage + 1) % heroes.size, 1) }
    // The held tile and its key, while its menu is open.
    var menuFor by remember { mutableStateOf<Pair<Tile, String>?>(null) }
    val scope = rememberCoroutineScope()
    val accessibility = LocalAccessibilityManager.current
    val undoFocus = remember { FocusRequester() }
    // After Remove: where focus goes when the note leaves. The next tile (the next one, the one before, or the
    // next row) when the removal went through; the title itself after Undo or a failure, when it is back.
    var leaving by remember { mutableStateOf<Pair<String?, String>?>(null) }
    var undone by remember { mutableStateOf(false) }
    // The D-pad presses counted when the viewer last acted on the removal (Remove, or Undo): one after that
    // means they moved on, and their move stands.
    var actedAt by remember { mutableStateOf(0) }
    menuFor?.let { (tile, key) ->
        ActionMenu(
            title = tile.name,
            actions =
                listOfNotNull(
                    // A Continue Watching tile plays on select: its title page is here (the owner, 2026-12-18).
                    MenuAction(TileCopy.DETAILS, Icons.Info) { onOpen(tile) }.takeIf { tile.videoId != null },
                    MenuAction(TileCopy.REMOVE_CONTINUE, Icons.X) {
                        leaving = focusAfterRemove(home.rows.toList(), key) to key
                        undone = false
                        actedAt = state.focus.interactions
                        removal?.remove(tile, accessibility::actionWindow)
                        // Undo is the one thing the viewer may want now: it takes the focus at once.
                        scope.launch { focusSoon(undoFocus, UNDO_FOCUS_FRAMES) }
                    },
                ),
            onDismiss = { menuFor = null },
        )
    }
    val hold: ((Tile, String) -> Unit)? = removal?.let { { tile, key -> menuFor = tile to key } }
    // A failed row's Try again: the row turns to a skeleton and its focused button goes, so focus goes to the
    // row's first tile when the tiles come, unless the viewer has moved on by then.
    val retry: (String) -> Unit = { rowId ->
        home.retryRow(rowId)
        scope.launch {
            val seen = state.focus.interactions
            val first =
                withTimeoutOrNull(FOCUS_WAIT_MS) {
                    snapshotValues {
                        home.rows
                            .toList()
                            .firstOrNull { it.rowId == rowId }
                            ?.tileKeys()
                            ?.firstOrNull()
                    }.filterNotNull()
                        .first()
                }
            if (first != null && state.focus.interactions == seen) restoreFocus(home, state, first)
        }
    }
    val removing = removal?.removing
    LaunchedEffect(removing) {
        val (next, held) = leaving ?: return@LaunchedEffect
        if (removing != null) return@LaunchedEffect
        leaving = null
        // Not after the viewer moved on (the note going lets focus fall on a neighbour by itself, so where
        // focus is now says nothing).
        if (state.focus.interactions != actedAt) return@LaunchedEffect
        val back = if (undone || removal?.failed != null) held else next
        if (back != null) restoreFocus(home, state, back)
    }
    // Read from the snapshot, not in a SideEffect: lanes arrive without recomposing this function,
    // and a stale start row would make every Back refocus the same tile.
    LaunchedEffect(state) {
        snapshotValues { startRow(home.rows.toList(), state.shownHero(home)) }.collect {
            state.focus.firstRow = it
            state.focus.refresh()
        }
    }
    // Shown from the bar (focus rested on its tab, or Back from the bar), Home leaves focus there: Down comes in.
    // At a start the system's own focus may sit on the bar before any key; Home takes it then.
    val nav = LocalTvNav.current
    LaunchedEffect(state) {
        if (nav?.heldByKey == true) return@LaunchedEffect
        restoreFocus(home, state, state.focus.focusedKey)
    }
    // On the first lane the hero shows above it: the page rests at its top. The page's anchor leaves
    // that move to this alone, so two scrolls never take turns; it runs again when the hero arrives
    // (the list keeps the first lane in place, so a hero that arrives later starts out of view).
    val hasHero = home.hero != null
    // Read by the art and the scrolls below, which find the hero one item lower under an alert of its own: one with no
    // hero to lie over is the page's first item.
    state.alertShown = alert != null && heroes.getOrNull(heroPage) == null
    LaunchedEffect(state, hasHero) {
        // Nobody has scrolled yet: a hero that arrives now belongs in view.
        if (hasHero && state.page.firstVisibleItemIndex <= 1 && state.page.firstVisibleItemScrollOffset == 0) {
            state.page.scrollToItem(0)
        }
        // The one scroll of this move: the page's anchor holds while focus is on the first row.
        snapshotValues { state.focus.onFirstRow.value }.collectLatest { onFirst ->
            if (onFirst) state.page.animateScrollToItem(state.heroItem)
        }
    }

    // A focused row rests under the pill with its header, never behind it: a focused tile comes to rest
    // its header's room lower than the content's top (the lanes scroll on their own, TileLane).
    var headerRoom by remember { mutableStateOf(0.dp) }
    Box(
        modifier.fillMaxSize().onPreviewKeyEvent { e ->
            if (e.type == KeyEventType.KeyDown) keyAt = System.nanoTime()
            false
        },
    ) {
        heroFrom?.let { gone ->
            key(gone.tile.id) {
                TopShelfArt(gone.tile, state.page, { state.heroItem }) { heroPageAt(false, heroDir, heroSlide.value) }
            }
        }
        heroes.getOrNull(heroPage)?.let { shown ->
            key(shown.tile.id) {
                TopShelfArt(shown.tile, state.page, { state.heroItem }) { heroPageAt(true, heroDir, heroSlide.value) }
            }
        }
        // A focused card's art is what the page brings into view; its lines under it must show too, so the
        // page moves whenever they would be cut (a card under the top shelf).
        val onFirst = state.focus.onFirstRow
        AnchoredScrolling(
            lead = tvContentTop() + headerRoom,
            trail = cardLines(),
            list = state.page,
            hold = { onFirst.value },
        ) {
            LazyColumn(
                state = state.page,
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(top = tvContentTop(), bottom = safe.bottom),
                verticalArrangement = Arrangement.spacedBy(Marquee.space.s),
            ) {
                val hero = heroes.getOrNull(heroPage)
                if (alert != null && hero == null) item(key = "alert", contentType = "alert") { alert() }
                if (hero != null) {
                    item(key = "hero", contentType = "hero") {
                        Box {
                            TvHero(
                                hero,
                                state,
                                onOpen,
                                onPlay,
                                heroPage,
                                heroes.size,
                                heroClock,
                                heroFrom,
                                at = { heroPageAt(it, heroDir, heroSlide.value) },
                                hasPlay = { heroes.getOrNull(it)?.playable() == true },
                                playWords = PLAY_WIDEST + heroes.mapNotNull { it.play?.label }.distinct(),
                            ) { to ->
                                heroClock.manual()
                                pageHero(to, if (to > heroPage) 1 else -1)
                            }
                            // Over the top of the hero's art, under the tabs: it takes no room of its own.
                            if (alert != null) alert()
                        }
                    }
                }
                if (home.rows.isEmpty()) {
                    item(
                        key = "state",
                        contentType = "state",
                    ) { HomeState(home, onSetup, onAddons, rowsHidden, onHomeRows, kids) }
                }
                if (hero == null && home.rows.toList().allFailed()) {
                    item(
                        key = "failed",
                        contentType = "failed",
                    ) { AllFailed(home, Modifier.padding(start = Marquee.safe.side)) }
                } else {
                    val rows = home.rows.toList().withoutRemoved(removing?.id)
                    val split = cardSplit(rows)
                    state.cardShown = card != null
                    val room: (Dp) -> Unit = { headerRoom = it }
                    items(
                        rows.subList(0, split),
                        key = { it.rowId },
                        contentType = { "row" },
                    ) { row -> TvRow(row, state, onOpen, onPlay, hold, retry, room) }
                    val said = removing?.let { TileCopy.removed(it.name) } ?: removal?.failed
                    if (said != null) {
                        item(key = "notice", contentType = "notice") {
                            RemovalNote(said, removing != null, undoFocus, state) {
                                undone = true
                                actedAt = state.focus.interactions
                                removal?.undo()
                            }
                        }
                    }
                    if (card != null) item(key = "card", contentType = "card") { card() }
                    items(
                        rows.subList(split, rows.size),
                        key = { it.rowId },
                        contentType = { "row" },
                    ) { row -> TvRow(row, state, onOpen, onPlay, hold, retry, room) }
                }
            }
        }
    }
}

@Composable
private fun HomeState(
    home: HomeView,
    onSetup: () -> Unit,
    onAddons: () -> Unit,
    rowsHidden: Boolean,
    onHomeRows: () -> Unit,
    kids: Boolean,
) {
    val inset = Marquee.safe.side
    when (val status = home.status) {
        is ViewStatus.Failed -> {
            StateMessage(
                title = "Home could not load",
                body = status.reason,
                icon = Icons.CircleAlert,
                actionLabel = "Try again",
                onAction = home::retry,
                modifier = Modifier.padding(start = inset, top = Marquee.safe.top),
            )
        }

        ViewStatus.Opening -> {
            SkeletonLane(TileShape.Poster)
        }

        ViewStatus.Open -> {
            if (kids) {
                StateMessage(
                    KidsCopy.HOME_EMPTY_TITLE,
                    KidsCopy.HOME_EMPTY,
                    Modifier.padding(start = inset, top = Marquee.safe.top),
                )
                return
            }
            if (rowsHidden) {
                // Catalogs exist and every one is hidden: setup would change nothing.
                StateMessage(
                    title = "Every Home row is hidden",
                    body =
                        "Your addons have catalogs, and each one is hidden from Home. " +
                            "Show them again in Home rows.",
                    actionLabel = "Show rows",
                    onAction = onHomeRows,
                    modifier = Modifier.padding(start = inset, top = Marquee.safe.top),
                )
                return
            }
            // Open with no rows: no addon that is on has a catalog, or every row is hidden.
            StateMessage(
                title = "Home fills up from your addons",
                body =
                    "None of the addons you have on shows a catalog here. " +
                        "Set up Momotus offers the recommended addons in one step, or add an addon yourself.",
                actionLabel = "Set up Momotus",
                onAction = onSetup,
                secondaryLabel = "Add an addon",
                onSecondary = onAddons,
                modifier = Modifier.padding(start = inset, top = Marquee.safe.top),
            )
        }
    }
}

/** Every lane failed and none has a tile (most often no network): one way on instead of a column of failures. */
@Composable
private fun AllFailed(
    home: HomeView,
    modifier: Modifier = Modifier,
) {
    StateMessage(
        title = "Home could not load",
        body = "None of your addons answered. Check the network, then try again.",
        icon = Icons.CircleAlert,
        actionLabel = "Try again",
        onAction = home::retry,
        modifier = modifier,
    )
}

/**
 * The top shelf's art (design/DECISION.md, Home): full bleed from the top of the TV, up behind the bar
 * ([TvNavRoom]), under Apple's layered ramps; it scrolls away with the page's first item. A title with no
 * backdrop shows its poster's upper part.
 */
@Composable
private fun TopShelfArt(
    tile: Tile,
    page: LazyListState,
    /** The hero's page item (under an alert, the second), read while drawing. */
    lead: () -> Int,
    /** Where the page sits in a slide, in page widths (heroPageAt), read while drawing. */
    at: () -> Float = { 0f },
) {
    val room = TvNavRoom.current
    // Known without seeing the hero: back from a title page the list can come back with the hero already gone.
    val (gap, hero) = with(LocalDensity.current) { Marquee.space.s.roundToPx() to heroHeight().roundToPx() }
    Backdrop(
        TileCopy.art(tile, wide = true).first,
        Modifier
            .layout { measurable, constraints ->
                val up = room.roundToPx()
                val art = measurable.measure(Constraints.fixed(constraints.maxWidth, constraints.maxHeight + up))
                layout(constraints.maxWidth, constraints.maxHeight) { art.place(0, -up) }
            }.graphicsLayer {
                translationX = at() * size.width
                // Read here, while drawing: a scroll moves the art and recomposes nothing. The art reaches below the
                // hero item, behind the first row, so it follows the hero's real place, and once the hero has left the
                // list's layout, the first row's; it goes only when both have.
                val items = page.layoutInfo.visibleItemsInfo
                val top = items.firstOrNull { it.index == lead() }
                val next = items.firstOrNull { it.index == lead() + 1 }
                translationY =
                    when {
                        top != null -> top.offset.toFloat()
                        next != null -> (next.offset - gap - hero).toFloat()
                        else -> -size.height
                    }
            }.testTag(TOP_SHELF_ART),
        side = Scrims.topShelfSide,
        foot = Scrims.topShelfFoot,
        alignment = if (tile.background == null) Alignment.TopCenter else Alignment.Center,
        lag = at,
    )
}

/** The hero item's height: the first shelf starts [FIRST_SHELF] down the screen, a list gap under it. */
@Composable
private fun heroHeight(): Dp = FIRST_SHELF - TvNavRoom.current - tvContentTop() - Marquee.space.s

/** The top shelf's art, for tests of where it sits. */
internal const val TOP_SHELF_ART = "top-shelf-art"

/**
 * The top shelf's column over its art (the home-tv frame): the logo, the kind and genres, two lines of
 * synopsis, the facts and the ratings row, the core's reason on Apple's explainability line 16 over the
 * buttons, then Play and Details. Its height ends the shelf where Continue Watching rises into the ramp.
 */
@Composable
private fun TvHero(
    hero: Hero,
    state: TvHomeState,
    onOpen: (Tile) -> Unit,
    onPlay: (Tile) -> Unit,
    page: Int,
    pages: Int,
    clock: HeroClock,
    /** The page sliding out, drawn without buttons beside the new one until the slide ends. */
    from: Hero?,
    /** Where the incoming (true) or outgoing (false) page sits in the slide, in page widths. */
    at: (Boolean) -> Float,
    /** Whether page `n` has Play: paging from Play to a page without one first moves focus to Details. */
    hasPlay: (Int) -> Boolean,
    /** Every label Play can say on these pages, the long ones the core may give included: its place fits them all. */
    playWords: List<String>,
    onPage: (Int) -> Unit,
) {
    val tile = hero.tile
    val playRequester = state.focus.requesterFor(HERO_PLAY)
    val detailsRequester = state.focus.requesterFor(HERO_DETAILS)
    val width = with(LocalDensity.current) { windowDp().width.toPx() }
    var focused by remember { mutableStateOf<String?>(null) }
    Box(Modifier.fillMaxWidth().height(heroHeight())) {
        Column(
            Modifier
                .align(Alignment.BottomStart)
                .padding(start = Marquee.safe.side, bottom = HERO_FOOT)
                // Held on the ramps' dark side; DesignTest checks each line over white art there.
                .widthIn(max = HERO_TEXT),
        ) {
            // The words slide with their art; the buttons stay where they are, so the focus never moves.
            Box(contentAlignment = Alignment.BottomStart) {
                from?.let { gone ->
                    key(gone.tile.id) {
                        TvHeroLines(
                            gone,
                            Modifier.graphicsLayer {
                                translationX =
                                    at(false) * width
                            },
                        )
                    }
                }
                key(tile.id) { TvHeroLines(hero, Modifier.graphicsLayer { translationX = at(true) * width }) }
            }
            // Coming up from the rows, focus lands on Play, the hero's primary, wherever it came from.
            val play = hero.play
            val playable = play != null
            Row(
                Modifier
                    .padding(top = Marquee.space.s)
                    .focusProperties { enter = { if (playable) playRequester else FocusRequester.Default } }
                    .focusGroup()
                    // Right from the last button pages on, Left from the first comes back, the focus staying on the
                    // same button, or on Details when the new page has no Play; no wrap by key. Any other key starts
                    // the page's time over.
                    .onPreviewKeyEvent { e ->
                        if (e.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                        clock.input()
                        val last = HERO_DETAILS
                        val first = if (playable) HERO_PLAY else HERO_DETAILS
                        val to =
                            when {
                                e.key == Key.DirectionRight && focused == last && page < pages - 1 -> page + 1
                                e.key == Key.DirectionLeft && focused == first && page > 0 -> page - 1
                                else -> return@onPreviewKeyEvent false
                            }
                        if (focused == HERO_PLAY && !hasPlay(to)) detailsRequester.requestFocus()
                        onPage(to)
                        true
                    },
                horizontalArrangement = Arrangement.spacedBy(TopShelf.BUTTON_GAP),
                verticalAlignment = Alignment.Top,
            ) {
                if (play != null || hero.playPending) {
                    // Play's place is as wide as the widest words it can say, measured in the font drawn, so Details
                    // never moves whichever label lands, or when a late Play does (review r4). The pill fills it, its
                    // words in the middle, as the web's: Details sits one button gap after it, never a wider one.
                    Box(contentAlignment = Alignment.CenterStart) {
                        Box(
                            Modifier.alpha(0f).clearAndSetSemantics {
                                if (play == null) testTag = TV_PLAY_SLOT
                            },
                        ) {
                            playWords.forEach { PrimaryButton(it, {}, icon = PlayFilled, enabled = false) }
                        }
                        if (play != null) {
                            PrimaryButton(
                                label = play.label,
                                icon = PlayFilled,
                                onClick = { onPlay(tile.copy(videoId = play.videoId)) },
                                modifier = Modifier.matchParentSize().describe("${play.label} ${tile.name}"),
                                focusRequester = playRequester,
                                onFocusChange =
                                    state.focus.watch(HERO_ROW, HERO_PLAY).let { watch ->
                                        { f: Boolean ->
                                            watch(f)
                                            if (f) {
                                                focused =
                                                    HERO_PLAY
                                            }
                                        }
                                    },
                            )
                        }
                    }
                }
                SecondaryButton(
                    "Details",
                    { onOpen(tile) },
                    icon = Icons.Info,
                    focusRequester = detailsRequester,
                    onFocusChange =
                        state.focus.watch(HERO_ROW, HERO_DETAILS).let { watch ->
                            { f: Boolean ->
                                watch(f)
                                if (f) {
                                    focused =
                                        HERO_DETAILS
                                }
                            }
                        },
                )
            }
        }
        if (pages > 1) {
            HeroDots(
                pages,
                page,
                { clock.progress },
                Modifier.align(Alignment.BottomCenter).padding(bottom = 18.dp),
                tv = true,
            )
        }
    }
}

/**
 * A top shelf page's words (the home-tv frame): the logo, the kind and genres, two lines of synopsis, the facts and
 * the ratings row, and the core's reason on Apple's explainability line 16 over the buttons.
 */
@Composable
private fun TvHeroLines(
    hero: Hero,
    modifier: Modifier = Modifier,
) {
    val colors = Marquee.colors
    val tile = hero.tile
    Column(modifier) {
        Logo(tile.logo, tile.name, height = TopShelf.LOGO, maxWidth = TopShelf.LOGO_WIDTH, color = colors.text)
        MqText(
            TileCopy.heroGenres(hero),
            Modifier.padding(top = TopShelf.UNDER_LOGO),
            role = TextRole.Body,
            weight = FontWeight.SemiBold,
            maxLines = 1,
        )
        hero.description?.let {
            MqText(
                it,
                Modifier.padding(top = TopShelf.UNDER_GENRES).widthIn(max = TopShelf.SYNOPSIS),
                role = TextRole.Body,
                color = colors.muted,
                weight = FontWeight.Medium,
                maxLines = 2,
            )
        }
        RatingLine(
            TileCopy.ratings(tile.ratings),
            TileCopy.heroFacts(hero).orEmpty(),
            Modifier.padding(top = TopShelf.LINE_GAP),
            factsColor = colors.dim,
        )
        // The core's reason on Apple's explainability line, 16 over the buttons; never an eyebrow.
        if (hero.reason.isNotBlank()) {
            MqText(
                hero.reason,
                Modifier.padding(top = TopShelf.LINE_GAP),
                role = TextRole.Caption,
                weight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
    }
}

/** The room under a focused card's art: its lift, then its caption, three lines under a poster. */
@Composable
private fun cardLines(): Dp {
    val metrics = Marquee.tiles
    return metrics.laneHeight(TileShape.Poster) - metrics.pad - metrics.poster.height
}

/**
 * Continue Watching is a lane of 16:9 stills with their progress; every catalog row is posters, the covers carrying
 * RPDB's ratings band, as Stremio shows them (the owner, 2026-10-23).
 */
internal fun shapeOf(row: HomeRow): TileShape =
    when {
        TileCopy.isContinue(row.rowId) -> TileShape.Landscape
        else -> TileShape.Poster
    }

@Composable
private fun TvRow(
    row: HomeRow,
    state: TvHomeState,
    onOpen: (Tile) -> Unit,
    onPlay: (Tile) -> Unit,
    onHold: ((Tile, String) -> Unit)?,
    /** A failed row's Try again: that catalog only. */
    onRetry: (String) -> Unit,
    /**
     * The room a row's header takes over its tiles (its height, the gap under it and the tiles' lift room), for the
     * page's anchor: the anchor places a focused tile, and its header has to fit above.
     */
    onHeaderRoom: (Dp) -> Unit,
) {
    val inset = Marquee.safe.side
    val density = LocalDensity.current
    val gap = Marquee.space.xs
    val lift = Marquee.tiles.pad
    Column(verticalArrangement = Arrangement.spacedBy(gap)) {
        // A remote has no long press to discover: Continue Watching says how to remove a title.
        val hint = TileCopy.HOLD_TO_REMOVE.takeIf { onHold != null && TileCopy.removable(row.rowId) }
        RowHeader(
            // The catalog's name and kind alone, never its addon (design/DECISION.md, Shelves).
            row.title,
            hint,
            Modifier
                .padding(horizontal = inset)
                .onSizeChanged { if (it.height > 0) onHeaderRoom(with(density) { it.height.toDp() } + gap + lift) },
        )
        when (val notice = row.notice()) {
            is RowNotice.Waiting -> {
                SkeletonLane(shapeOf(row))
                val detail = notice.detail
                if (detail != null) {
                    MqText(
                        detail,
                        role = TextRole.Callout,
                        color = Marquee.colors.muted,
                        modifier = Modifier.padding(start = inset),
                    )
                }
            }

            is RowNotice.Explained -> {
                StateMessage(
                    title = notice.title,
                    body = notice.body,
                    icon = if (notice.failed) Icons.CircleAlert else null,
                    actionLabel = "Try again".takeIf { notice.failed },
                    onAction = { onRetry(row.rowId) }.takeIf { notice.failed },
                    modifier = Modifier.padding(start = inset),
                )
            }

            null -> {
                TileLane(row, state, onOpen, onPlay, onHold?.takeIf { TileCopy.removable(row.rowId) })
            }
        }
    }
}

@Composable
private fun SkeletonLane(shape: TileShape) {
    val metrics = Marquee.tiles
    val size =
        if (shape ==
            TileShape.Poster
        ) {
            metrics.poster
        } else if (shape == TileShape.Landscape) {
            metrics.landscape
        } else {
            metrics.square
        }
    Row(
        Modifier.height(Marquee.tiles.laneHeight(shape)).padding(start = Marquee.safe.side, top = metrics.pad),
        horizontalArrangement = Arrangement.spacedBy(metrics.gap),
    ) {
        repeat(SKELETON_TILES) { Skeleton(Modifier.size(size.width, size.height)) }
    }
}

private const val SKELETON_TILES = 8

@Composable
private fun TileLane(
    row: HomeRow,
    state: TvHomeState,
    onOpen: (Tile) -> Unit,
    onPlay: (Tile) -> Unit,
    onHold: ((Tile, String) -> Unit)?,
) {
    val metrics = Marquee.tiles
    val shape = shapeOf(row)
    val keys = remember(row.tiles) { row.tileKeys() }
    // The next tile peeks past the focused one at either end, as on the web (its inset and peek).
    LaneScrolling(metrics.inset + metrics.peek) { Lane(row, state, onOpen, onPlay, onHold, metrics, shape, keys) }
}

@Composable
private fun Lane(
    row: HomeRow,
    state: TvHomeState,
    onOpen: (Tile) -> Unit,
    onPlay: (Tile) -> Unit,
    onHold: ((Tile, String) -> Unit)?,
    metrics: TileMetrics,
    shape: TileShape,
    keys: List<String>,
) {
    // One caption measurer for the lane's tiles, not two per tile.
    ProvideCaptionMeasurer {
        LazyRow(
            state = state.rowState(row.rowId),
            modifier =
                Modifier
                    .height(Marquee.tiles.laneHeight(shape))
                    .focusProperties { enter = { state.focus.rowEntry(row.rowId) ?: FocusRequester.Default } }
                    .focusGroup(),
            contentPadding = PaddingValues(horizontal = Marquee.safe.side),
            horizontalArrangement = Arrangement.spacedBy(metrics.gap),
        ) {
            itemsIndexed(row.tiles, key = { index, _ -> keys[index] }) { index, tile ->
                TvTile(row.rowId, keys[index], tile, shape, state, onOpen, onPlay, onHold)
            }
        }
    }
}

@Composable
private fun TvTile(
    rowId: String,
    key: String,
    tile: Tile,
    shape: TileShape,
    state: TvHomeState,
    onOpen: (Tile) -> Unit,
    onPlay: (Tile) -> Unit,
    onHold: ((Tile, String) -> Unit)?,
) {
    val requester = remember { FocusRequester() }
    DisposableEffect(key, requester) {
        state.focus.attach(key, requester)
        onDispose { state.focus.detach(key, requester) }
    }
    val wide = shape == TileShape.Landscape
    val (art, fallback) = TileCopy.art(tile, wide)
    // Continue Watching plays on select, as the hero's Play; its hold menu has Details.
    val plays = TileCopy.plays(rowId, tile)
    PosterTile(
        title = tile.name,
        imageUrl = art,
        fallbackImageUrl = fallback,
        onClick = { if (plays) onPlay(tile) else onOpen(tile) },
        clickLabel = TileCopy.playVerb(tile).takeIf { plays },
        modifier = Modifier.padding(top = Marquee.tiles.pad),
        shape = shape,
        progress = tile.progress,
        // A Top 10 tile reads its genre under its name, as Apple's (plans/appletv-polish.md 4.3).
        caption = TileCopy.caption(rowId, tile) ?: tile.genre ?: tile.releaseInfo,
        // Continue Watching carries the core's line alone, no scores or badges; every other card its year and scores.
        ratings = if (TileCopy.isContinue(rowId)) emptyList() else TileCopy.ratings(tile.ratings),
        // A poster in a 16:9 card keeps its upper part, where the title and faces are.
        artAlignment = if (wide && tile.background == null) Alignment.TopCenter else Alignment.Center,
        focusRequester = requester,
        onFocusChange = { if (it) state.focus.arrived(rowId, key) else state.focus.lost(key) },
        onLongClick = onHold?.let { { it(tile, key) } },
        longClickLabel = "More options".takeIf { onHold != null },
        rank = tile.rank,
    )
}

/**
 * Puts focus on [wanted], or on the first tile when there is no [wanted] (first entry), and waits
 * for data when it is not there yet. Scrolls the lists so the node exists, asks for focus once
 * per frame, and checks focus actually landed on the intended key (a request can succeed on the
 * wrong node, and a fixed delay is flaky on slow TVs). Stops when the user moves first.
 */
internal suspend fun restoreFocus(
    home: HomeView,
    state: TvHomeState,
    wanted: String?,
    waitMs: Long = FOCUS_WAIT_MS,
) {
    val focus = state.focus
    // Counted before the first frame: a press during it is the viewer's move, not something to undo.
    val seen = focus.interactions
    val started = withFrameNanos { it }
    while (true) {
        val elapsed = (withFrameNanos { it } - started) / 1_000_000
        if (elapsed >= waitMs) return
        // A D-pad key went down since we started: the user took over.
        if (focus.interactions != seen) return
        val rows = home.rows.toList()
        val hasHero = home.hero != null
        val settled = rows.none { it.state == RowState.Loading || it.state == RowState.Slow }
        // A wanted tile that is gone for good (a finished Continue Watching item) gives way to
        // the first tile once the lanes have answered.
        val gone = wanted != null && settled && !exists(rows, state.shownHero(home), wanted)
        val key =
            if (wanted == null ||
                gone
            ) {
                // A first entry waits for the hero's Play; a remembered key that is gone falls back at once.
                firstTarget(
                    rows,
                    state.shownHero(home),
                    patient = elapsed < PATIENCE_MS,
                    playPatient = wanted == null && elapsed < PATIENCE_MS,
                )
            } else {
                wanted
            }
        if (key == null || !reveal(rows, hasHero, state, key)) continue
        val requester = focus.requester(key) ?: continue
        try {
            requester.requestFocus()
        } catch (e: IllegalStateException) {
            continue // not attached yet: the next frame tries again
        }
        // A request can succeed on the wrong node: check that focus really is on the key now.
        if (focus.focusedKey == key && focus.hasFocus) {
            CoreLog.d(
                "focus on $key after ${(withFrameNanos { it } - started) / 1_000_000} ms, restore=${wanted != null}",
            )
            return
        }
    }
}

/** Whether [key] is on Home now: a hero button only on the page shown, Play only where it has one (review r2, N2). */
private fun exists(
    rows: List<HomeRow>,
    shown: Hero?,
    key: String,
): Boolean =
    when {
        key == HERO_PLAY -> shown?.playable() == true
        key.startsWith("hero:") -> shown != null
        else -> rows.any { key in it.tileKeys() }
    }

/** The note under Continue Watching after Remove: its words, and Undo while it can be taken back. */
@Composable
private fun RemovalNote(
    words: String,
    canUndo: Boolean,
    undoFocus: FocusRequester,
    state: TvHomeState,
    onUndo: () -> Unit,
) {
    Row(
        Modifier.padding(start = Marquee.safe.side),
        horizontalArrangement = Arrangement.spacedBy(Marquee.space.s),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MqText(
            words,
            role = TextRole.Callout,
            color = Marquee.colors.muted,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        )
        if (canUndo) {
            SecondaryButton(
                "Undo",
                onUndo,
                focusRequester = undoFocus,
                onFocusChange = state.focus.watch(null, UNDO_KEY),
            )
        }
    }
}

/** The focus key of the removal's Undo. */
private const val UNDO_KEY = "removal:undo"

/** How long Undo waits for its node to take the focus (it comes in with the note). */
private const val UNDO_FOCUS_FRAMES = 60

/**
 * Where focus goes when the tile [key] leaves its row (Remove from Continue Watching): the next tile, else
 * the one before it, else the first tile of the next row with tiles, else of the row before; null when
 * nothing is left.
 */
internal fun focusAfterRemove(
    rows: List<HomeRow>,
    key: String,
): String? {
    val at = rows.indexOfFirst { key in it.tileKeys() }
    if (at < 0) return null
    val keys = rows[at].tileKeys()
    val index = keys.indexOf(key)
    keys.getOrNull(index + 1)?.let { return it }
    keys.getOrNull(index - 1)?.let { return it }
    rows.drop(at + 1).firstNotNullOfOrNull { it.tileKeys().firstOrNull() }?.let { return it }
    return rows.take(at).asReversed().firstNotNullOfOrNull { it.tileKeys().firstOrNull() }
}

/**
 * What gets focus on first entry: the hero's Play when there is a hero, with Continue Watching peeking under
 * it as tvOS has it (the top shelf fills the first screen, so a focused card there would sit half off it),
 * else the first tile of the first lane. While the first lane is still loading and [patient], there is no target yet, so
 * focus never lands on a lower lane just because it answered first; lanes that came back empty or
 * failed are skipped. The hero's Play comes from the core a moment after its page: while [playPatient], a page
 * whose Play may still come (`playPending`) waits for it rather than settle on Details; one with none goes there.
 */
fun firstTarget(
    rows: List<HomeRow>,
    hero: Hero?,
    patient: Boolean,
    playPatient: Boolean = patient,
): String? {
    if (hero != null && !hero.playable() && hero.playPending && playPatient) return null
    hero.focusKey()?.let { return it }
    for (row in rows) {
        row.tileKeys().firstOrNull()?.let { return it }
        if (patient && (row.state == RowState.Loading || row.state == RowState.Slow)) return null
    }
    return null
}

/**
 * The row where the first visit starts and where Back returns focus to: the row of [firstTarget],
 * so a lane that came back empty or failed is never named while focus lands below it. Focus on it
 * means the next Back leaves.
 */
internal fun startRow(
    rows: List<HomeRow>,
    hero: Hero?,
): String? {
    val key = firstTarget(rows, hero, patient = false) ?: return null
    return if (key.startsWith("hero:")) HERO_ROW else rows.firstOrNull { key in it.tileKeys() }?.rowId
}

private const val PATIENCE_MS = 3_000L

/** Play's invisible place on a hero page whose Play may still come. */
internal const val TV_PLAY_SLOT = "hero-play-slot"

/**
 * The longest words the hero's Play usually says ("Resume S12:E10"), measured with the pages' own labels (a long
 * anime's "Resume S1:E1122"): its place is the widest of them.
 */
private val PLAY_WIDEST = listOf("Resume S12:E10", "Play S12:E10", "Play again")

/** Where Home's one-time card goes: under Continue Watching, else first. */
internal fun cardSplit(rows: List<HomeRow>): Int = rows.indexOfFirst { it.rowId == TileCopy.CONTINUE_ROW } + 1

/** The page item of lane [rowIndex]: after the alert and the hero, and one lower under the card. */
internal fun pageIndex(
    rows: List<HomeRow>,
    rowIndex: Int,
    hasHero: Boolean,
    card: Boolean,
    alert: Boolean = false,
): Int =
    rowIndex + (if (alert) 1 else 0) + (if (hasHero) 1 else 0) + (if (card && rowIndex >= cardSplit(rows)) 1 else 0)

/** Scrolls the page and the key's lane until the key's node is composed. False when the key is not in the data (yet). */
private suspend fun reveal(
    rows: List<HomeRow>,
    hasHero: Boolean,
    state: TvHomeState,
    key: String,
): Boolean {
    if (key.startsWith("hero:")) {
        if (state.page.firstVisibleItemIndex != 0) state.page.scrollToItem(0)
        return true
    }
    for ((rowIndex, row) in rows.withIndex()) {
        val tileIndex = row.tileKeys().indexOf(key)
        if (tileIndex < 0) continue
        val itemIndex = pageIndex(rows, rowIndex, hasHero, state.cardShown, state.alertShown)
        if (state.page.layoutInfo.visibleItemsInfo
                .none { it.index == itemIndex }
        ) {
            // The first lane shows with the hero above it, so its page position is the top.
            state.page.scrollToItem(if (rowIndex == 0) state.heroItem else itemIndex)
        }
        val lane = state.rowState(row.rowId)
        if (lane.layoutInfo.visibleItemsInfo.none { it.index == tileIndex }) lane.scrollToItem(tileIndex)
        return true
    }
    return false
}

/** Back from anywhere on Home: focus where the first visit started (Continue Watching, else the hero, else the first lane). */
suspend fun focusFirstRow(
    home: HomeView,
    state: TvHomeState,
) {
    val key = firstTarget(home.rows.toList(), state.shownHero(home), patient = false) ?: return
    restoreFocus(home, state, key, waitMs = 1_500)
}

/** The hero page shown, else the first: what start focus and Back aim at, never another page's buttons (review r1, H1). */
fun TvHomeState.shownHero(home: HomeView): Hero? =
    home.heroes.firstOrNull { it.tile.id == heroId } ?: home.heroes.firstOrNull()
