package app.marquee.ui.tv

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.layout.LazyLayoutCacheWindow
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import app.marquee.core.client.snapshotValues
import app.marquee.design.Form
import app.marquee.design.KeyPresses
import app.marquee.design.Marquee
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Where focus was on one screen, by stable string keys (`tile:<rowId>:<tileId>`), never by list
 * position: a row that gains items ahead of the saved one must not move the saved focus.
 *
 * The fields are plain, not Compose state, on purpose: a focus move only writes them, so nothing
 * recomposes (reading focus in a parent composable recomposed all of Home on every key press in
 * other TV apps). The one exception is [onFirstRow], which the Back chain reads and which flips
 * only when focus crosses between the first row and the rest.
 *
 * Instances are held by the screen's view model, so they outlive the composition: leaving a
 * screen for a title and coming back finds the key again.
 */
class FocusMemory {
    private val requesters = HashMap<String, FocusRequester>()
    private val chosenInRow = HashMap<String, String>()

    /** The key that last had focus on this screen, or null before any did. */
    var focusedKey: String? = null
        private set

    /**
     * Counts D-pad presses (arrows and select). A restore that sees it change knows the user took
     * over. Focus arrivals do not count: the system gives the window a default focus of its own
     * when it appears, before any key is pressed.
     */
    var interactions = 0
        private set

    /** True while the node of [focusedKey] has focus (it keeps the key when focus moves elsewhere). */
    var hasFocus = false
        private set

    private var focusedRow: String? = null

    /** The id of the screen's first row; the screen sets it on every composition and calls [refresh]. */
    var firstRow: String? = null

    /** True while focus is on a tile of the first row. Compose state, written only when it changes. */
    val onFirstRow = mutableStateOf(false)

    /**
     * True while another screen is on top of this one (Home stays composed under a title page during
     * the fade). Arrivals are not recorded then: when the page above drops its focused node, the system
     * hands focus to the first node of the page below, and that must not become where Back returns to.
     */
    var paused = false

    /** Focus arrived on [key], which belongs to the row [rowId] (or to a part of the page with no row). */
    fun arrived(
        rowId: String?,
        key: String,
    ) {
        if (paused) return
        focusedKey = key
        focusedRow = rowId
        hasFocus = true
        if (rowId != null) chosenInRow[rowId] = key
        refresh()
    }

    /** The node of [key] lost focus. */
    fun lost(key: String) {
        if (focusedKey != key) return
        hasFocus = false
        refresh()
    }

    /** Recomputes [onFirstRow]; also needed when a lane is inserted above the focused one. */
    fun refresh() {
        val first = hasFocus && focusedRow != null && focusedRow == firstRow
        if (onFirstRow.value != first) onFirstRow.value = first
    }

    /** A D-pad key went down (called by the shell). */
    fun interacted() {
        interactions++
    }

    /** Focus moved out of the content (to the pill). */
    fun leftContent() {
        hasFocus = false
        refresh()
    }

    fun attach(
        key: String,
        requester: FocusRequester,
    ) {
        requesters[key] = requester
    }

    fun detach(
        key: String,
        requester: FocusRequester,
    ) {
        if (requesters[key] === requester) requesters.remove(key)
    }

    /** The requester of a key whose node is composed right now. */
    fun requester(key: String): FocusRequester? = requesters[key]

    /** Where vertical entry into a row lands: the tile that row last had focused, if it is composed. */
    fun rowEntry(rowId: String): FocusRequester? = chosenInRow[rowId]?.let(requesters::get)

    /** Where entry into the screen from the pill lands. */
    fun lastEntry(): FocusRequester? = focusedKey?.let(requesters::get)

    /**
     * Forgets where focus was (plans/tv-dpad.md A1): a profile switch, a lock or the end of Incognito, so no other
     * profile's tile is focused by key and no Incognito id stays in memory. The composed nodes keep their requesters.
     */
    fun clear() {
        focusedKey = null
        focusedRow = null
        hasFocus = false
        chosenInRow.clear()
        refresh()
    }
}

/** A requester that is registered under [key] while its node is composed, so focus can be sent to it by key. */
@Composable
fun FocusMemory.requesterFor(key: String): FocusRequester {
    val requester = remember(key) { FocusRequester() }
    DisposableEffect(key, requester) {
        attach(key, requester)
        onDispose { detach(key, requester) }
    }
    return requester
}

/** The callback for a node's focus changes: it tells this memory where focus is. */
fun FocusMemory.watch(
    rowId: String?,
    key: String,
): (Boolean) -> Unit = { gained -> if (gained) arrived(rowId, key) else lost(key) }

/**
 * What Home keeps while it is not on screen: scroll positions and focus memory. Lives in the
 * screen's view model; the lists are plain objects so their positions survive the composition.
 */
class TvHomeState(
    /** The system calls this device low on RAM (ActivityManager.isLowRamDevice): fewer lanes composed ahead. */
    lowMemory: Boolean = false,
) {
    val focus = FocusMemory()

    /** How far ahead of the screen the page composes lanes, in screens: see [page]. */
    internal val ahead = aheadFraction(lowMemory)

    /**
     * The lanes ahead are composed while the page is idle, tile by tile: a Down brings the next lane into view
     * within its first frames, too soon for the default prefetch, which starts with the scroll, so the lane's
     * tiles composed inside those frames. A screen ahead and 0.3 behind (for a Down right after an Up). On the
     * top shelf layout every Down finds its lane composed from 0.4 ahead, from the hero too, but not at 0.9 nor
     * below 0.4 (TvHomeScrollTest): the margin is not monotonic, so a change here needs those tests.
     * ponytail: on the Pixel in TV form the window cost +21.9 MB PSS at Row 5 (bench/android/scroll.jsonl,
     * 2026-10-23), so a low-memory device keeps 0.5 ahead; none at all there if a stick still runs short.
     */
    @OptIn(ExperimentalFoundationApi::class)
    val page = LazyListState(LazyLayoutCacheWindow(aheadFraction = ahead, behindFraction = 0.3f))
    private val rows = HashMap<String, LazyListState>()

    fun rowState(rowId: String): LazyListState = rows.getOrPut(rowId) { LazyListState() }

    /** Home shows a card between its lanes (the recommended addons card): the lanes under it sit one item lower. */
    var cardShown = false

    /** Home shows an urgent account alert as its first item (with no hero to lie over): every lane sits one item lower. */
    var alertShown by mutableStateOf(false)

    /** The hero's page item: first, or under the alert. */
    val heroItem: Int get() = if (alertShown) 1 else 0

    /** The hero page shown, by its title: start focus and Back aim at its buttons (review r1, H1). */
    var heroId by mutableStateOf<String?>(null)
}

/** How far ahead of the screen Home composes lanes, in screens: see [TvHomeState.page]. */
internal fun aheadFraction(lowMemory: Boolean): Float = if (lowMemory) 0.5f else 1f

/**
 * A screen's first focus: on [target] once there is one (it often comes late, with the data), or on
 * the key this screen last had focused while that is still composed. Never after a D-pad press since
 * the screen asked (on entry, or when [ask] changes, as on Try again): the viewer's move stands even
 * when the target came after it, as on the web (d8aa39f1).
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun FocusMemory.FirstFocus(
    target: String?,
    ask: Any? = null,
) {
    val asked = remember(this, ask) { interactions }
    val input = LocalInputModeManager.current
    LaunchedEffect(this, target, asked) {
        if (target == null) return@LaunchedEffect
        // This matters for the TV form on a touch device (the debug walks on a phone): it starts in touch mode, where
        // a button takes no focus until the first key press, so the first focus asks for the remote's mode. A real TV
        // is always in keyboard mode and this does nothing there. Not after the viewer has pressed a key.
        if (interactions == asked) input.requestInputMode(InputMode.Keyboard)
        // A remembered key that is no longer composed (a row that moved into the card) is not a target.
        val wanted = focusedKey?.takeIf { requester(it) != null } ?: target
        focusWhenReady(wanted, asked, waitMs = 10_000)
    }
}

/**
 * Puts focus on [key] as soon as its node exists, trying once per frame for up to [waitMs]; stops
 * when it lands or when a key went down since [asked] (the count of [FocusMemory.interactions] when
 * the focus was asked for). For screens whose targets are always composed (a title page); Home
 * scrolls its lists first and has its own routine.
 */
suspend fun FocusMemory.focusWhenReady(
    key: String,
    asked: Int,
    waitMs: Long = 4_000,
) {
    val started = withFrameNanos { it }
    while ((withFrameNanos { it } - started) / 1_000_000 < waitMs) {
        if (interactions != asked) return
        val requester = requester(key) ?: continue
        try {
            requester.requestFocus()
        } catch (e: IllegalStateException) {
            continue // not attached yet
        }
        if (focusedKey == key && hasFocus) return
    }
}

/**
 * TV, Back from a page this screen opened: focus returns to the key it last had focused (the tile that opened the
 * page), as on Home. The screen's scroll is saved with the page, so that key is composed again. Not when the page was
 * shown from the bar, and never after a D-pad press since the screen came back: the viewer's move stands. The key is
 * the one held when the screen came back, before the system's own focus on the way in could move it.
 *
 * It waits for [ready] (the screen's data, which can come back loading) for up to [READY_MS], then gives the list a
 * few frames to compose the key. When that key is gone (a tile that left, a row renamed), focus goes to [fallback].
 */
@Composable
fun FocusMemory.RestoreOnReturn(
    ready: Boolean = true,
    fallback: FocusRequester? = null,
) {
    val tv = Marquee.form == Form.Tv
    val nav = LocalTvNav.current
    val key = remember(this) { focusedKey }
    val isReady by rememberUpdatedState(ready)
    LaunchedEffect(this) {
        if (!tv || nav?.heldByKey == true || key == null) return@LaunchedEffect
        val asked = KeyPresses.count
        withTimeoutOrNull(READY_MS) { snapshotValues { isReady }.first { it } } ?: return@LaunchedEffect
        if (KeyPresses.count != asked) return@LaunchedEffect
        repeat(RESTORE_FRAMES) {
            withFrameNanos { }
            if (KeyPresses.count != asked) return@LaunchedEffect
            val requester = requester(key) ?: return@repeat
            if (runCatching { requester.requestFocus() }.getOrDefault(false)) return@LaunchedEffect
        }
        if (KeyPresses.count == asked) runCatching { fallback?.requestFocus() }
    }
}

/** Frames a return tries to put focus back once the data is there, while the screen composes its tiles. */
private const val RESTORE_FRAMES = 60

/** How long a return waits for the screen's data before it leaves the focus to the viewer. */
private const val READY_MS = 10_000L
