package app.marquee.android

import android.content.Context
import android.os.SystemClock
import android.util.Log
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.createSavedStateHandle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.media3.common.Player
import app.marquee.core.ErrorCopy
import app.marquee.core.Format
import app.marquee.core.PlayPick
import app.marquee.core.VersionsCopy
import app.marquee.core.ZapCopy
import app.marquee.core.client.CoreLog
import app.marquee.core.client.snapshotValues
import app.marquee.core.model.DeckForm
import app.marquee.core.model.Dial
import app.marquee.core.model.DownloadState
import app.marquee.core.model.EmptyKind
import app.marquee.core.model.NextEpisode
import app.marquee.core.model.SubtitleLayout
import app.marquee.core.model.SubtitleLook
import app.marquee.core.model.SubtitleSize
import app.marquee.core.model.VersionRow
import app.marquee.core.pickVersion
import app.marquee.core.route.Route
import app.marquee.core.session.CoreSession
import app.marquee.core.views.SettingsView
import app.marquee.core.views.VersionsView
import app.marquee.core.views.ViewStatus
import app.marquee.core.watchesAfterNone
import app.marquee.design.Form
import app.marquee.player.DEFAULT_POSITION
import app.marquee.player.DeviceWatch
import app.marquee.player.LargerUntilLeft
import app.marquee.player.PanelOverPlayer
import app.marquee.player.PlaybackController
import app.marquee.player.PlaybackController.Stage
import app.marquee.player.PlayerHost
import app.marquee.player.PlayerLifecycle
import app.marquee.player.ProfileSetting
import app.marquee.player.VersionsPanel
import app.marquee.player.ZapControls
import app.marquee.player.dialPress
import app.marquee.player.zapMissed
import app.marquee.ui.phone.PhonePlayer
import app.marquee.ui.tv.TvPlayer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.util.Locale

/** How long a recommendation stands unchanged before it plays (the web player waits the same). */
private const val SETTLE_MS = 3_000L

/** After an episode ends: how long the next one's versions have to show a pick before Versions opens instead. */
private const val BINGE_WAIT_MS = 6_000L

/**
 * Whether this player starts at the beginning: [Route.Player.startOver], once. The route is kept with the back stack,
 * so a player made again for it (the app back after the system ended its process) would start the film over and lose
 * the viewer's place; [saved] outlives that and remembers the start over was used.
 */
internal fun startsOver(
    route: Route.Player,
    saved: SavedStateHandle,
): Boolean {
    if (!route.startOver || saved.get<Boolean>(STARTED_OVER) == true) return false
    saved[STARTED_OVER] = true
    return true
}

private const val STARTED_OVER = "startedOver"

/** The Versions view a player route plays from. */
internal fun playKey(route: Route.Player): VersionsKey =
    keyFor(route.kind, route.id, route.videoId, route.title, route.binge)

/**
 * The player route Next and autoplay replace [route] with: the next episode, Play's pick from [binge]'s line; [auto]
 * when the app's own autoplay opened it.
 */
internal fun nextRoute(
    route: Route.Player,
    next: NextEpisode,
    binge: String?,
    auto: Boolean = false,
): Route.Player =
    Route.Player(route.kind, route.id, next.videoId, route.title, key = null, binge = binge, autoNext = auto)

/**
 * The next episode's Versions held open while [route] plays (plans/idle-prefetch.md 2.1): from the core's Ready on,
 * so Next and autoplay find its pick settled. None with no next episode, or one downloaded here (it plays from disk).
 */
internal fun nextToHold(
    route: Route.Player,
    ready: Boolean,
    next: NextEpisode?,
    binge: String?,
    downloaded: Boolean,
): VersionsKey? = if (!ready || next == null || downloaded) null else playKey(nextRoute(route, next, binge))

/**
 * The player of one Player route: the ExoPlayer, the controller that follows the core, and the
 * steps before them (find the ranked versions, pick one, open the core's playback). Lives as long
 * as the route is on the back stack, and lets go of the player when it leaves.
 */
class PlayerHolder(
    private val session: CoreSession,
    private val versions: VersionsHolder,
    private val route: Route.Player,
    context: Context,
    saved: SavedStateHandle,
    /** The form the player shows in: the loading deck's trims and reading times are its own. */
    private val form: Form,
    /** The play is over and its progress reported: what is new goes to the other devices. */
    private val onOver: () -> Unit = {},
) : ViewModel() {
    private val host = PlayerHost(context.applicationContext, DeviceCaps.deviceLanguage(Locale.getDefault()))
    private val deviceWatch = DeviceWatch(context.applicationContext)
    private val prefs: SettingsView = session.settings()

    /** The title's art for the loading screen (its backdrop and logo). */
    private val art = session.title(route.kind, route.id)
    private var finished = false

    /**
     * The next episode's Versions this play holds open ([nextToHold]): from Ready, or adopted at once from the player
     * this one replaced (Next's own view, or another version's same next episode), so a hand-over never leaks.
     */
    var heldNext: VersionsKey? = versions.adopt()
        private set

    val controller =
        PlaybackController(
            player = host.player,
            scope = viewModelScope,
            title = route.title,
            episode = Format.parseVideo(route.videoId)?.let { Format.episodeLabel(it.season, it.episode) },
            artwork = null,
            openedAtMs = SystemClock.elapsedRealtime(),
            subtitleDelay = host.subtitleDelay,
            speech = host.speech,
            refillMs = host::refillMs,
            startOver = startsOver(route, saved),
            // A zap hides the name until What is this? (plans/zap.md 2.3).
            revealed = route.zapAt == null,
            device = deviceWatch::read,
        )

    /** Playing, or buffering with play wanted: a process that ends in either leaves the mark ([Reports.markPlaying]). */
    private val playMark =
        object : Player.Listener {
            override fun onPlaybackStateChanged(playbackState: Int) = mark()

            override fun onPlayWhenReadyChanged(
                playWhenReady: Boolean,
                reason: Int,
            ) = mark()

            private fun mark() =
                Reports.markPlaying(
                    host.player.playWhenReady &&
                        host.player.playbackState in listOf(Player.STATE_BUFFERING, Player.STATE_READY),
                )
        }

    init {
        host.player.addListener(playMark)
    }

    /** Start the next episode by itself when one ends. A zap never does: the core offers it no next (zap.md 1.2). */
    val autoplayNext: Boolean get() = prefs.snapshot?.autoplayNext == true

    /** The profile's size cap, for the versions panel's foot while it lists the larger versions. */
    @Composable
    fun hideCap(): Long? = prefs.current()?.streams?.hideOverBytes

    /** The dial as pressed, until the profile's setting says it back; null shows the profile's. */
    private var pressedDial: Dial? by mutableStateOf(null)

    /** The last dial press, which a newer one cancels. */
    private var dialJob: Job? = null

    /** Where Zap picks from (plans/zap.md 1.1): the profile's `zapDial`, or the step just pressed. */
    @Composable
    fun dial(): Dial = pressedDial ?: prefs.current()?.zapDial ?: Dial.Near

    /**
     * A press on the dial: shown at once, kept as the profile's `zapDial`, then [then] zaps again with it. A write that
     * fails puts the dial back and zaps nothing.
     */
    fun setDial(
        step: Dial,
        then: () -> Unit,
    ) {
        pressedDial = step
        dialJob =
            viewModelScope.dialPress(
                dialJob,
                write = { session.ops.setPrefs(buildJsonObject { put("zapDial", JsonPrimitive(step.wire)) }) },
                failed = {
                    pressedDial = null
                    CoreLog.w("the zap dial was not kept: ${it.message}")
                },
                then = then,
            )
    }

    /** A zap's episode name for What is this?, from the title's episodes once its season shows; null for a film. */
    val episodeName: String? get() = art.episodes.firstOrNull { it.videoId == route.videoId }?.title

    /** The picker's Size: shown at once, and kept as the profile's setting, as Settings sets it. */
    private val sizes =
        ProfileSetting(
            viewModelScope,
            SubtitleSize.Medium,
            write = { size ->
                session.ops
                    .setPrefs(buildJsonObject { put("subtitleSize", JsonPrimitive(size.wire)) })
                    .subtitleSize
            },
            show = { controller.subtitleSize = it },
        )

    fun setSubtitleSize(size: SubtitleSize) = sizes.pick(size)

    /** The Style row's Position (plans/player-bar.md section 5): shown at once, kept as the profile's. */
    private val positions =
        ProfileSetting(
            viewModelScope,
            DEFAULT_POSITION,
            write = { at ->
                session.ops.setPrefs(buildJsonObject { put("subtitlePosition", JsonPrimitive(at)) }).subtitlePosition
            },
            show = { controller.subtitlePosition = it },
        )

    fun setSubtitlePosition(position: Int) = positions.pick(position)

    /** The second line's Layout and Only when paused (plans/dual-subtitles.md 5.1), as Settings sets them. */
    private val layouts =
        ProfileSetting(
            viewModelScope,
            SubtitleLayout.Stacked,
            write = { layout ->
                session.ops
                    .setPrefs(buildJsonObject { put("subtitleLayout", JsonPrimitive(layout.wire)) })
                    .subtitleLayout
            },
            show = { controller.subtitleLayout = it },
        )
    private val onPause =
        ProfileSetting(
            viewModelScope,
            false,
            write = { on ->
                session.ops.setPrefs(buildJsonObject { put("secondOnPause", JsonPrimitive(on)) }).secondOnPause
            },
            show = { controller.secondOnPause = it },
        )

    fun setSubtitleLayout(layout: SubtitleLayout) = layouts.pick(layout)

    fun setSecondOnPause(on: Boolean) = onPause.pick(on)

    /** The Spoken language row with no track of it here: the profile keeps it as its second line. */
    fun keepSpoken() {
        viewModelScope.launch {
            runCatching { session.ops.setPrefs(buildJsonObject { put("secondSubtitle", JsonPrimitive("audio")) }) }
                .onFailure { CoreLog.w("the spoken second line was not kept: ${it.message}") }
        }
    }

    init {
        viewModelScope.launch { start() }
        // A zapped episode: its season, so What is this? can name it.
        if (route.zapAt != null) Format.parseVideo(route.videoId)?.let { art.selectSeason(it.season) }
        // Subtitles show at the profile's size, and follow it when Settings change it.
        viewModelScope.launch {
            snapshotValues {
                prefs.snapshot?.subtitleSize
            }.collect { sizes.fromProfile(it ?: SubtitleSize.Medium) }
        }
        // The second line's settings, followed when Settings change them.
        viewModelScope.launch {
            snapshotValues { prefs.snapshot }.collect { p ->
                positions.fromProfile(p?.subtitlePosition ?: DEFAULT_POSITION)
                controller.subtitleLook = p?.subtitleLook ?: SubtitleLook.Standard
                layouts.fromProfile(p?.subtitleLayout ?: SubtitleLayout.Stacked)
                onPause.fromProfile(p?.secondOnPause == true)
                controller.secondPref = p?.secondSubtitle
            }
        }
        viewModelScope.launch {
            snapshotValues { art.header?.details }.collect {
                controller.backdrop = it?.background
                controller.logo = it?.logo
            }
        }
        // The stream server moved while the app was away: the play opens again where it was.
        viewModelScope.launch { session.serverMoved.collect { controller.serverMoved() } }
        // The Versions button names the quality of what plays, also after a failover.
        viewModelScope.launch {
            val key = playKey(route)
            snapshotValues {
                val playing = controller.playingKey
                val snapshot = versions.view(key)?.snapshot
                (listOfNotNull(snapshot?.recommended) + snapshot?.rows.orEmpty())
                    .firstOrNull { it.key == playing }
                    ?.let { VersionsCopy.cell(it.quality) }
            }.collect { controller.versionLabel = it }
        }
        // The next episode's Versions open at Ready and stay open while this one plays (plans/idle-prefetch.md 2.1).
        viewModelScope.launch {
            snapshotValues {
                val next = controller.next
                val downloaded =
                    art.episodes
                        .firstOrNull { it.videoId == next?.videoId }
                        ?.download
                        ?.state == DownloadState.Done
                controller.sourceReady to
                    nextToHold(route, controller.sourceReady, next, controller.bingeGroup, downloaded)
            }.collect { (ready, key) ->
                // Before Ready an adopted hold waits: this play's own next episode is not known yet.
                if (!ready || finished || key == heldNext) return@collect
                heldNext?.let(versions::release)
                heldNext = key
                key?.let(versions::hold)
            }
        }
    }

    private suspend fun start() {
        val key = playKey(route)
        versions.use(key)
        val view = snapshotValues { versions.view(key) }.filterNotNull().first()
        // After an episode the next one should start by itself: if no pick shows up in time, say so.
        val waiting = route.binge != null && route.key == null
        val choice = if (waiting) withTimeoutOrNull(BINGE_WAIT_MS) { choose(view) } else choose(view)
        if (choice == null) {
            if (controller.stage != PlaybackController.Stage.Failed &&
                waiting
            ) {
                controller.fail("No version was ready in time")
            }
            return
        }
        controller.pickArrived()
        controller.mark("versions")
        controller.showStatus(choice.row?.let(VersionsCopy::starting) ?: "Starting")
        val ref = Format.parseVideo(route.videoId)
        try {
            val playback =
                session.playback(
                    versions = view,
                    key = choice.key,
                    kind = route.kind,
                    itemId = route.id,
                    videoId = route.videoId,
                    name = route.title,
                    poster = null,
                    season = ref?.season,
                    episode = ref?.episode,
                    zapAt = route.zapAt,
                    form = if (form == Form.Tv) DeckForm.Tv else DeckForm.Phone,
                    autoNext = route.autoNext,
                )
            controller.attach(playback)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            // The version could not be opened (no longer listed): the reason under the headline, and Try
            // again opens it again (review 2026-10-20 r3 P3-9).
            controller.cannotOpen(ErrorCopy.words(e)) {
                viewModelScope.launch { start() }
            }
        }
    }

    /** What to open: the key, and its row when the list has it (for the "Starting" line). */
    private data class Choice(
        val key: String,
        val row: VersionRow?,
    )

    /** The version to play, or null after the controller was told why there is none. */
    private suspend fun choose(view: VersionsView): Choice? {
        val chosen = CompletableDeferred<Choice?>()
        val watcher =
            viewModelScope.launch {
                snapshotValues { view.snapshot to view.status }.collectLatest { (snapshot, status) ->
                    if (status is ViewStatus.Failed) {
                        controller.fail(status.reason)
                        chosen.complete(null)
                        return@collectLatest
                    }
                    var settled = false
                    while (true) {
                        when (val pick = pickVersion(snapshot, route.key, settled)) {
                            is PlayPick.Use -> {
                                chosen.complete(Choice(pick.row.key, pick.row))
                                return@collectLatest
                            }

                            is PlayPick.Open -> {
                                chosen.complete(Choice(pick.key, null))
                                return@collectLatest
                            }

                            is PlayPick.None -> {
                                // The core's state names the card's actions; Try again asks the addons again.
                                controller.fail(pick.reason, pick.kind, pick.key) {
                                    chosen.complete(null)
                                    view.retry()
                                    viewModelScope.launch { start() }
                                }
                                // Play's own pick keeps watching: a pick that lands later starts, as on the web.
                                if (!watchesAfterNone(route.key)) chosen.complete(null)
                                return@collectLatest
                            }

                            is PlayPick.Wait -> {
                                controller.showStatus(pick.line)
                            }
                        }
                        if (settled || snapshot?.recommended == null) return@collectLatest
                        delay(SETTLE_MS)
                        settled = true
                    }
                }
            }
        try {
            return chosen.await()
        } finally {
            watcher.cancel()
        }
    }

    /**
     * Reports where the player is and lets go of it; safe to call twice. Held Versions for [next], which the player
     * that comes next plays from or holds, are handed to it; any others close.
     */
    fun shutdown(next: VersionsKey? = null) {
        if (finished) return
        finished = true
        heldNext?.let { if (it == next) versions.handOver(it) else versions.release(it) }
        host.player.removeListener(playMark)
        Reports.markPlaying(false)
        controller.release()
        onOver()
        deviceWatch.close()
        host.release()
        prefs.close()
        art.close()
    }

    override fun onCleared() = shutdown()
}

/**
 * The Player route: the player of the current form with the window effects it needs, and the way
 * out. Leaving pauses first, so the sound stops with the tap and not after the fade.
 *
 * @param onTitle the title page of a series, for its episodes; null for a movie.
 * @param onNext the next episode (it replaces the player); true when the app's own autoplay opened it.
 * @param onOffer the version the failure card offers, by its key (it replaces the player).
 */
@Composable
fun PlayerScreen(
    route: Route.Player,
    session: CoreSession,
    app: AppState,
    form: Form,
    active: Boolean,
    onBack: () -> Unit,
    onTitle: (() -> Unit)?,
    onNext: (NextEpisode, String?, Boolean) -> Unit,
    onOffer: (String) -> Unit,
    /** The failure card's Settings: the addons or the accounts, by the core's state; null leaves it out (kids). */
    onSettings: ((EmptyKind) -> Unit)? = null,
    /** A zap's ways on (plans/zap.md 2.3), each replacing this player: another zap, a plain play, the title page. */
    onReplace: (Route) -> Unit = {},
) {
    val context = LocalContext.current
    val holder =
        viewModel<PlayerHolder>(
            key = "player:$route",
            factory =
                viewModelFactory {
                    initializer {
                        val sync = (context.applicationContext as MarqueeApp).sync
                        PlayerHolder(
                            session,
                            app.versions,
                            route,
                            context,
                            createSavedStateHandle(),
                            form,
                            sync::request,
                        )
                    }
                },
        )
    val controller = holder.controller
    // Leaving stops the sound; a start under way goes on in the background (plans/player-polish.md 2c).
    PlayerLifecycle(controller)
    // A page over the player (Versions, an install link) leaves it paused, and nothing plays it from under
    // there: not the remote's Play key through the media session, nor picture in picture.
    // The versions panel (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3): every way into versions from the
    // player opens it over the paused film, which covers it as a page would; a version chosen there plays in this
    // player's place.
    var panel by rememberSaveable { mutableStateOf(false) }
    // Show them in the panel lasts until the player leaves (2.4.5).
    LargerUntilLeft(app.versions.view(playKey(route)))
    val window = rememberPlayerWindow(controller, phone = form == Form.Phone)
    val leave = {
        controller.pause()
        onBack()
    }
    val versions = {
        controller.pause()
        panel = true
    }
    // A press, or the app's own autoplay at the end ([nextRoute]'s auto): the loading deck tells them apart.
    val nextBy = { auto: Boolean ->
        { episode: NextEpisode, binge: String? ->
            holder.shutdown(next = playKey(nextRoute(route, episode, binge)))
            onNext(episode, binge, auto)
        }
    }
    val next = nextBy(false)
    // Another version of this video: the same next episode, so its held Versions go on to that player.
    val offer: (String) -> Unit = { key ->
        holder.shutdown(next = holder.heldNext)
        onOffer(key)
    }
    val zap = if (route.zapAt == null) null else zapControls(route, holder, holder.dial(), onReplace)
    // A zap that did not play zaps on by itself, one more try (plans/zap.md 2.3).
    if (route.zapAt != null) {
        LaunchedEffect(controller) {
            snapshotValues {
                zapMissed(controller.stage == Stage.Failed, controller.firstFrameMs != null)
            }.first { it }
            holder.shutdown()
            onReplace(ZapCopy.next(route, auto = true))
        }
    }
    Box(Modifier.fillMaxSize()) {
        if (form == Form.Tv) {
            TvPlayer(
                controller,
                holder.autoplayNext,
                versions,
                onTitle,
                next,
                leave,
                active = active,
                onAutoNext = nextBy(true),
                onOffer = offer,
                onSubtitleSize = holder::setSubtitleSize,
                onSubtitleLayout = holder::setSubtitleLayout,
                onSecondOnPause = holder::setSecondOnPause,
                onSpokenKept = holder::keepSpoken,
                onSettings = onSettings,
                onSubtitlePosition = holder::setSubtitlePosition,
                zap = zap,
                versionsOpen = panel,
            )
        } else {
            PhonePlayer(
                controller,
                holder.autoplayNext,
                window.inPip,
                versions,
                onTitle,
                next,
                window::enterPip,
                leave,
                onAutoNext = nextBy(true),
                onOffer = offer,
                onSubtitleSize = holder::setSubtitleSize,
                onSubtitleLayout = holder::setSubtitleLayout,
                onSecondOnPause = holder::setSecondOnPause,
                onSpokenKept = holder::keepSpoken,
                onSettings = onSettings,
                brightness = window.brightness,
                onSubtitlePosition = holder::setSubtitlePosition,
                zap = zap,
                versionsOpen = panel,
            )
        }
        PanelOverPlayer(controller, panel, window.inPip) {
            BackHandler { panel = false }
            val key = playKey(route)
            val heading =
                key.episode?.let { "${route.title}, ${Format.episodeLabel(key.season ?: 0, it)}" } ?: route.title
            VersionsPanel(
                heading,
                app.versions.view(key),
                controller.playingKey,
                onPlay = offer,
                onClose = { panel = false },
                hideCap = holder.hideCap(),
            )
        }
    }
}

/** A zap's controls: every press starts the try count again (plans/zap.md 2.3). */
private fun zapControls(
    route: Route.Player,
    holder: PlayerHolder,
    dial: Dial,
    onReplace: (Route) -> Unit,
): ZapControls {
    val go = { to: Route ->
        holder.shutdown()
        onReplace(to)
    }
    val again = {
        Log.d(MarqueeApp.TAG, "zap again pressed at ${SystemClock.elapsedRealtime()}")
        go(ZapCopy.next(route, auto = false))
    }
    val ref = Format.parseVideo(route.videoId)
    return ZapControls(
        name = route.title,
        line = ZapCopy.episodeLine(ref?.season, ref?.episode, holder.episodeName),
        dial = dial,
        onAgain = again,
        onDial = { holder.setDial(it, again) },
        onFromStart = { go(ZapCopy.fromStart(route)) },
        onOpenTitle = { go(Route.Title(route.kind, route.id)) },
    )
}
