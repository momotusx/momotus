package app.marquee.android

import androidx.activity.compose.ReportDrawnWhen
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.createSavedStateHandle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import app.marquee.core.Format
import app.marquee.core.KidsCopy
import app.marquee.core.Prepare
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.TitleCopy
import app.marquee.core.client.TitleFacts
import app.marquee.core.client.snapshotValues
import app.marquee.core.model.Episode
import app.marquee.core.model.LearnedNote
import app.marquee.core.model.Tile
import app.marquee.core.route.Route
import app.marquee.core.session.CoreSession
import app.marquee.core.session.DownloadScope
import app.marquee.core.views.TitleView
import app.marquee.core.views.ViewStatus
import app.marquee.design.Form
import app.marquee.design.Icons
import app.marquee.design.Marquee
import app.marquee.design.StateMessage
import app.marquee.design.Toast
import app.marquee.design.actionWindow
import app.marquee.ui.phone.PhoneTitle
import app.marquee.ui.phone.PhoneVersions
import app.marquee.ui.tv.FocusMemory
import app.marquee.ui.tv.TvTitle
import app.marquee.ui.tv.TvVersions
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/**
 * A title's core view and its TV focus memory; both live as long as the page is on the back stack.
 * The season to open on is selected once, when the seasons arrive: the one shown before the process
 * died (kept in [saved]), else [season] (a Calendar episode). From then on the season shown is
 * kept, so a restore brings back the user's pick rather than the route's.
 */
class TitleHolder(
    session: CoreSession,
    kind: String,
    id: String,
    season: Int?,
    saved: SavedStateHandle,
) : ViewModel() {
    val view: TitleView = session.title(kind, id)
    val focus = FocusMemory()

    init {
        val want = saved.get<Int>(SEASON) ?: season
        viewModelScope.launch {
            val header = snapshotValues { view.header }.first { !it?.seasons.isNullOrEmpty() } ?: return@launch
            if (want != null && want in header.seasons && header.selectedSeason != want) view.selectSeason(want)
            snapshotValues { view.header?.selectedSeason }.collect { if (it != null) saved[SEASON] = it }
        }
    }

    override fun onCleared() = view.close()
}

/**
 * Tells the core whether the title page shows (`titleVisible`): TMDB and Trakt are asked only while it does, so it is
 * true once resumed and false when paused (the player or another screen on top, the app in the background) or gone.
 */
@Composable
internal fun TitleVisibility(view: TitleView) {
    LifecycleResumeEffect(view) {
        view.setVisible(true)
        onPauseOrDispose { view.setVisible(false) }
    }
}

/** The Versions screen's TV focus memory. */
class VersionsFocus : ViewModel() {
    val focus = FocusMemory()
}

internal fun keyFor(
    kind: String,
    itemId: String,
    videoId: String,
    title: String,
    bingeGroup: String? = null,
): VersionsKey {
    val ref = Format.parseVideo(videoId)
    return VersionsKey(
        kind,
        itemId,
        videoId,
        title,
        season = ref?.season,
        episode = ref?.episode,
        bingeGroup = bingeGroup,
    )
}

@Composable
fun TitleScreen(
    route: Route.Title,
    session: CoreSession,
    app: AppState,
    form: Form,
    onPlay: (key: String?, videoId: String, title: String) -> Unit,
    /** Start over: [onPlay] from the video's beginning. */
    onStartOver: (key: String?, videoId: String, title: String) -> Unit,
    onVersions: (videoId: String, title: String) -> Unit,
    onPlayEpisode: (videoId: String, title: String) -> Unit,
    onGenre: (kind: String, genre: String) -> Unit,
    onOpen: (Tile) -> Unit,
    onPerson: (String) -> Unit,
    /** Download controls show (a phone, not a kids profile). */
    canDownload: Boolean = false,
    /** Versions, to pick the version a download keeps. */
    onDownloadVersion: (videoId: String, title: String) -> Unit = { _, _ -> },
    onBack: () -> Unit = {},
) {
    val holder =
        viewModel<TitleHolder>(
            key = "title:${route.kind}:${route.id}",
            factory =
                viewModelFactory {
                    initializer { TitleHolder(session, route.kind, route.id, route.season, createSavedStateHandle()) }
                },
        )
    TitleVisibility(holder.view)
    val header = holder.view.header
    // A kids profile opened a title off its list: the core's line and Back, nothing that loads or adds a source.
    KidsCopy.titleRefusal(header)?.let { (line, ask) ->
        val back = remember { FocusRequester() }
        StateMessage(
            title = line,
            body = ask,
            icon = Icons.CircleAlert,
            actionLabel = StreamChoiceCopy.BACK,
            onAction = onBack,
            actionIcon = Icons.ArrowLeft,
            actionFocus = back,
            spoken = true,
            modifier = Modifier.windowInsetsPadding(WindowInsets.statusBars).padding(Marquee.safe.side),
        )
        if (form == Form.Tv) LaunchedEffect(Unit) { runCatching { back.requestFocus() } }
        return
    }
    val name = header?.details?.name
    // Fully drawn once the details show, when a start opens on a title page.
    ReportDrawnWhen { name != null }
    val videoId = header?.playTarget?.videoId
    // The line under Play is the recommended version of what Play starts, so open it early.
    val playKey = if (videoId != null && name != null) keyFor(route.kind, route.id, videoId, name) else null
    // The runtime and dates go with each video's view, so the bitrate and year checks need not wait for the meta.
    val facts = TitleFacts.of(header?.details, videoId, holder.view.episodes.toList())
    LaunchedEffect(playKey, facts) {
        app.versions.know(facts)
        playKey?.let(app.versions::use)
    }
    // A resume: the core may load its start while idle (plans/idle-prefetch.md 2.3.1).
    val ready = Prepare.resume(route.kind, route.id, header?.playTarget)
    LaunchedEffect(ready) { ready?.let { session.ops.prepare(it.kind, it.itemId, it.videoId) } }
    val versions = playKey?.let(app.versions::view)
    val snapshot = versions?.current()
    val failed = versions?.status is ViewStatus.Failed
    val title = name.orEmpty()
    // A tap on an episode plays it (the player picks its version); its versions are in the hold menu.
    // One that has not aired says when it does instead, in a passing note: a player could only fail.
    // Keyed by a count, so the same episode pressed again shows and says its note again.
    var note by remember { mutableStateOf<Pair<Int, String>?>(null) }
    val accessibility = LocalAccessibilityManager.current
    LaunchedEffect(note) {
        if (note == null) return@LaunchedEffect
        delay(
            accessibility?.calculateRecommendedTimeoutMillis(NOTE_MS, containsIcons = true, containsText = true)
                ?: NOTE_MS,
        )
        note = null
    }
    val episode: (Episode) -> Unit = {
        val airs = TitleCopy.airs(it)
        if (airs == null) onPlayEpisode(it.videoId, title) else note = (note?.first ?: 0) + 1 to airs
    }
    val episodeVersions: (Episode) -> Unit = { onVersions(it.videoId, title) }
    val play: (String?, String) -> Unit = { key, id -> onPlay(key, id, title) }
    val again: (String?, String) -> Unit = { key, id -> onStartOver(key, id, title) }
    // Remove from Continue Watching with its Undo (app.removal, as the hold on Home's tile): the button goes while
    // the removal waits; Undo brings it back with the focus on it, and when the time runs out the focus goes to Play.
    val removal = app.removal
    val waiting = removal.removing?.id == route.id
    // This page removed the title: its note (and a failure's) shows here, never one started elsewhere.
    var mine by remember { mutableStateOf(false) }
    var undid by remember { mutableStateOf(false) }
    val uncontinue: (() -> Unit)? =
        if (waiting || name == null) {
            null
        } else {
            {
                mine = true
                undid = false
                removal.remove(
                    Tile(id = route.id, kind = route.kind, name = name, posterShape = "poster"),
                    accessibility::actionWindow,
                )
            }
        }
    LaunchedEffect(waiting) {
        if (waiting || !mine || form != Form.Tv) return@LaunchedEffect
        withFrameNanos {}
        holder.focus.requester(if (undid) "uncontinue" else "play")?.requestFocus()
    }
    val undoFocus = remember { FocusRequester() }
    val downloads =
        if (canDownload && form != Form.Tv) {
            app.downloads.forTitle(
                route.kind,
                route.id,
                onVersion = { onDownloadVersion(it, title) },
                onPlay = { onPlayEpisode(it, title) },
            )
        } else {
            null
        }
    Box(Modifier.fillMaxSize()) {
        if (form == Form.Tv) {
            TvTitle(
                holder.view,
                snapshot,
                holder.focus,
                play,
                onVersions = { onVersions(it, title) },
                onEpisode = episode,
                onEpisodeVersions = episodeVersions,
                versionsFailed = failed,
                onGenre = onGenre,
                onOpen = onOpen,
                onPerson = onPerson,
                onUncontinue = uncontinue,
                onStartOver = again,
            )
        } else {
            PhoneTitle(
                holder.view,
                snapshot,
                play,
                onVersions = { onVersions(it, title) },
                onEpisode = episode,
                onEpisodeVersions = episodeVersions,
                versionsFailed = failed,
                onGenre = onGenre,
                onOpen = onOpen,
                onPerson = onPerson,
                downloads = downloads,
                onUncontinue = uncontinue,
                onStartOver = again,
            )
        }
        if (waiting || (mine && removal.removing == null)) {
            RemovalNote(
                removal,
                Modifier
                    .align(Alignment.BottomCenter)
                    .windowInsetsPadding(WindowInsets.navigationBars)
                    .padding(horizontal = Marquee.safe.side)
                    .padding(bottom = if (form == Form.Tv) Marquee.safe.bottom else Marquee.space.m)
                    .clip(RoundedCornerShape(Marquee.radius.pill))
                    .background(Marquee.colors.raised)
                    .padding(horizontal = Marquee.space.m, vertical = Marquee.space.xs),
                undoFocus = undoFocus.takeIf { form == Form.Tv },
                onUndo = {
                    undid = true
                    removal.undo()
                },
            )
        }
        note?.let { (id, words) ->
            key(id) {
                Toast(
                    words,
                    Icons.CalendarDays,
                    Modifier
                        .align(Alignment.BottomCenter)
                        .windowInsetsPadding(WindowInsets.navigationBars)
                        .padding(bottom = if (form == Form.Tv) Marquee.safe.bottom else Marquee.space.m),
                )
            }
        }
    }
}

/** How long a passing note stays (a short system toast's two seconds), unless accessibility asks for longer. */
private const val NOTE_MS = 2_000L

@Composable
fun VersionsScreen(
    route: Route.Versions,
    app: AppState,
    session: CoreSession,
    form: Form,
    onPlay: (String) -> Unit,
    onAddSource: (() -> Unit)?,
    onBack: () -> Unit,
    onUndo: suspend (LearnedNote) -> Unit,
    /** Open over the paused player: rows keep the order they opened in. */
    held: Boolean = false,
) {
    val key =
        keyFor(route.kind, route.id, route.videoId, route.title).copy(download = route.download)
    LaunchedEffect(key) { app.versions.use(key) }
    val view = app.versions.view(key)
    // The profile's size cap, for the size filter's foot while it lists the larger versions.
    val prefs = remember(session) { session.settings() }
    DisposableEffect(prefs) { onDispose { prefs.close() } }
    val hideCap = prefs.current()?.streams?.hideOverBytes
    // A download's pick is added with this view's subscription, and the page gives way to the title.
    val chosen: (String) -> Unit =
        if (route.download) {
            { picked ->
                // With no subscription yet the pick cannot be named: the page stays for another tap.
                view?.currentSubscription?.sub?.let { sub ->
                    app.downloads.add(route.kind, route.id, DownloadScope.Video, route.videoId, pick = sub to picked)
                    onBack()
                }
            }
        } else {
            onPlay
        }
    val heading =
        key.episode?.let { "${route.title}, ${Format.episodeLabel(key.season ?: 0, it)}" } ?: route.title
    if (form == Form.Tv) {
        val focus = viewModel<VersionsFocus>(key = "versions:${route.videoId}").focus
        TvVersions(heading, view, focus, onPlay, onAddSource, onBack, onUndo, held = held, hideCap = hideCap)
    } else {
        PhoneVersions(
            heading,
            view,
            chosen,
            onAddSource,
            onBack,
            onUndo,
            held = held,
            download = route.download,
            hideCap = hideCap,
        )
    }
}

private const val SEASON = "season"
