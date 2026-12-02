package app.marquee.android

import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.ViewModelStoreOwner
import androidx.lifecycle.viewModelScope
import app.marquee.core.DefaultsCard
import app.marquee.core.FirstProfileStep
import app.marquee.core.FirstSetup
import app.marquee.core.InstallCards
import app.marquee.core.LinkInstall
import app.marquee.core.PendingRemoval
import app.marquee.core.client.CoreLog
import app.marquee.core.session.CoreSession
import app.marquee.core.startsFresh
import app.marquee.core.views.HomeView
import app.marquee.design.WallDrift
import app.marquee.ui.tv.FocusMemory
import app.marquee.ui.tv.TvHomeState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** Where the app starts: a new user chooses addons first, everyone else lands on Home. */
enum class Start { Loading, Onboarding, Home }

/**
 * What lives as long as the activity: the start decision, and Home, which stays open under the
 * pages above it so Back finds its rows, scroll positions and focus exactly as they were. The
 * core's view is closed when the activity is finished for good.
 */
class AppState(
    private val session: CoreSession,
    caps: CapsSource,
    /** The gate's shuts before this state existed (a new activity in a running process): nothing to reset. */
    shutsBefore: Int,
    /** Low on RAM by the system's word: TV Home composes fewer lanes ahead (MarqueeApp.lowMemory). */
    private val lowMemory: Boolean = false,
) : ViewModel() {
    var start: Start by mutableStateOf(Start.Loading)
        private set

    /**
     * The profiles whose back stack this state composed already. A profile's first one may be what the saved
     * state brought back after the process died, also when it is picked later in the process (this state is
     * new after the process died, and survives a configuration change).
     */
    val stacksSeen = HashSet<String?>()

    /** Downloads started from the screens; on the session's scope, so a start outlives its page. */
    val downloads = DownloadActions(session, caps, session.scope)

    /** The one open Versions view, shared by the title page, the Versions screen and the player. */
    val versions = VersionsHolder(session, caps, viewModelScope)

    /**
     * A genre chip's ask of Discover (a kind and a genre), sent once Discover has its first snapshot: a select sent
     * before it may be dropped (plans/title-page-ratings-genres-similar.md). The one route every genre link takes.
     */
    var discoverRequest: DiscoverRequest? by mutableStateOf(null)

    /** Discover's selected kind as it shows, which a Zap pressed there sends (plans/zap.md 2.1); null for All. */
    var discoverKind: String? by mutableStateOf(null)

    /** A person's name from a title page, for Search to look up once it is open. */
    var searchRequest: String? by mutableStateOf(null)

    /** Find addons cards' Installing and failure states: they outlive the page, never the profile. */
    val installCards = InstallCards(viewModelScope)

    /** Adding an addon by its link (Settings, Find addons): it outlives the page, never the profile. */
    val linkInstall = LinkInstall(viewModelScope)

    /** Home's one-time recommended addons card: its answer is written on this scope, never the page's. */
    val defaultsCard = DefaultsCard(session.ops, viewModelScope)

    /**
     * First run's wall (`firstRunWall`, plans/first-screens.md 3.1): asked as soon as the start is first run, and at
     * each first-run step or sign-in sheet while it has none, so an empty answer (offline, past the core's budget) is
     * asked again and the art comes late instead of never; a list that came is kept for the run.
     */
    var wall: List<String> by mutableStateOf(emptyList())
        private set
    private var wallAsking = false

    fun askWall() {
        if (wall.isNotEmpty() || wallAsking) return
        wallAsking = true
        viewModelScope.launch {
            wall =
                try {
                    session.ops.firstRunWall()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    CoreLog.w("first-run wall: ${CoreLog.describe(e)}")
                    emptyList()
                } finally {
                    wallAsking = false
                }
        }
    }

    /** The wall's drift, kept for the run: back on Welcome it goes on where it stopped. */
    val drift = WallDrift()

    /** A first-run join opened Who's watching? over the wall, until a profile is picked. */
    var who by mutableStateOf(false)

    /** The provider of a first-run sign-in, for Who's watching?'s line; memory only. */
    var joinedWith: String? = null

    /** Make your first profile's and the setup sheet's writes, shared by the setup sheet and Import after it. */
    val firstProfile = FirstProfileStep(session.ops, viewModelScope)
    val setup = FirstSetup(session.ops, viewModelScope)

    private var homeView: HomeView? = null

    /** Opened on first use (main thread only), so a launch that never reaches Home never subscribes. */
    val home: HomeView get() = homeView ?: session.home().also { homeView = it }
    var tvHome by mutableStateOf(TvHomeState(lowMemory))
        private set

    /** Where focus was on Discover (TV), so the tab bar's Down and Back to Discover land on it (plans/discover-v2.md 6.5). */
    val discoverFocus = FocusMemory()

    /** Where focus was on Search, Library and Calendar (TV), so Back from a title lands on it (plans/tv-dpad.md A1). */
    val searchFocus = FocusMemory()
    val libraryFocus = FocusMemory()
    val calendarFocus = FocusMemory()

    /**
     * The browse screens forget where focus was: another profile must never be put on a tile by an id of this one,
     * and an Incognito's ids never outlive it.
     */
    fun forgetFocus() {
        discoverFocus.clear()
        searchFocus.clear()
        libraryFocus.clear()
        calendarFocus.clear()
    }

    /** "Remove from Continue Watching" on a held tile, with five seconds for Undo before it goes to the core. */
    val removal = PendingRemoval(viewModelScope) { session.ops.removeFromContinue(it.id) }

    /**
     * Where the screens' view models live: one profile's worth. A switch or a lock clears it, so
     * every screen's views close (the core switches only with the picker open).
     */
    val screens =
        object : ViewModelStoreOwner {
            override val viewModelStore = ViewModelStore()
        }

    /** The gate's shut this state last answered. */
    var resetAt = shutsBefore
        private set

    /** A switch or a lock sent the app Home: the start decision no longer applies. */
    private var sentHome = false

    /**
     * A switch, a lock or a core that stopped: the screens, Home, Versions and the TV focus memory
     * belong to the old core or profile. A switch or a lock opens the next profile on Home, as a cold
     * start of a known user would; a restart keeps where the app started (onboarding stays onboarding).
     */
    fun resetProfile(
        shut: Int,
        home: Boolean,
    ) {
        resetAt = shut
        screens.viewModelStore.clear()
        versions.closeAll()
        homeView?.close()
        homeView = null
        tvHome = TvHomeState(lowMemory)
        forgetFocus()
        installCards.forgetAll()
        linkInstall.forget()
        defaultsCard.forget()
        removal.forget()
        if (home) {
            sentHome = true
            start = Start.Home
        }
    }

    /** D13's removal went through: every screen of the old library goes, and the app starts at the first run. */
    fun wiped() {
        resetProfile(resetAt, home = false)
        sentHome = true
        start = Start.Onboarding
        askWall()
    }

    /** Onboarding is done: a restart from here on opens Home, not onboarding again. */
    fun onboarded() {
        if (start == Start.Onboarding) start = Start.Home
    }

    /** Where [decide] waits, for the log when it takes too long. */
    private var step = "waiting for the core"

    init {
        viewModelScope.launch {
            // What the main thread is doing at the limit, read off it: a busy one names its call.
            val mainAtLimit =
                async(Dispatchers.Default) {
                    delay(START_WAIT_MS)
                    mainThreadStack()
                }
            // Never a blank screen for good: past the limit Home opens, and says why if the core is silent.
            val decided =
                withTimeoutOrNull(START_WAIT_MS) { decide() } ?: Start.Home.also {
                    // The core's state then tells a slow open (still starting, no open time) from a missed change.
                    val main = withTimeoutOrNull(1_000) { mainAtLimit.await() } ?: "not read"
                    CoreLog.w(
                        "start: no decision in $START_WAIT_MS ms at \"$step\" (core ${session.health}, " +
                            "open ${session.openMillis} ms), opening Home; main thread at the limit: $main",
                    )
                }
            mainAtLimit.cancel()
            // A switch or a lock meanwhile (a lock at start) already chose Home for the next profile.
            if (!sentHome) start = decided
            // First run's wall is asked at once, and only then: never on an ordinary start.
            if (start == Start.Onboarding) askWall()
        }
    }

    /**
     * Asks the addons view once the core runs: `fresh` (no list ever, no sync account, not a kids
     * profile) means a new user, who starts at onboarding until the defaults step is done.
     */
    private suspend fun decide(): Start {
        try {
            session.awaitOpen()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Throwable) {
            // The core could not open: Home says why.
            return Start.Home
        }
        step = "reading the addons view"
        CoreLog.d("start: the core runs")
        val start =
            try {
                if (startsFresh(session.addons())) Start.Onboarding else Start.Home
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // Home shows its own explanation when the core cannot answer.
                Start.Home
            }
        CoreLog.d("start: $start")
        return start
    }

    override fun onCleared() {
        // Back out of the app inside the Undo window: the removal goes, on the session's own scope.
        removal.sendNow(session.scope)
        screens.viewModelStore.clear()
        versions.closeAll()
        homeView?.close()
    }
}

/** How long the start decision may wait for the core before Home opens anyway. */
private const val START_WAIT_MS = 10_000L

/** The main thread's stack, innermost first, for a log line. */
private fun mainThreadStack(): String =
    Looper
        .getMainLooper()
        .thread.stackTrace
        .take(24)
        .joinToString(" < ") { "${it.className.substringAfterLast('.')}.${it.methodName}:${it.lineNumber}" }

/** Discover on [kind], filtered to [genre]: the core opens the first catalog of the kind that lists it (C40). */
data class DiscoverRequest(
    val kind: String,
    val genre: String,
)
