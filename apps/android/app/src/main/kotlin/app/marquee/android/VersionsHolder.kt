package app.marquee.android

import androidx.compose.runtime.mutableStateMapOf
import app.marquee.core.client.CoreLog
import app.marquee.core.client.TitleFacts
import app.marquee.core.session.CoreSession
import app.marquee.core.views.VersionsView
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** What the ranking needs to know about one video; screens asking for the same share one view. */
data class VersionsKey(
    val kind: String,
    /** The title's id: a kids profile is refused without it. */
    val itemId: String,
    val videoId: String,
    /** The movie or series name, never an episode title (ranking uses it to hide wrong content). */
    val title: String,
    val season: Int? = null,
    val episode: Int? = null,
    /** The release line of the episode that just played, so the next one is picked from the same line. */
    val bingeGroup: String? = null,
    /** The versions are ranked to keep for a download. */
    val download: Boolean = false,
)

/**
 * The open `versions` views, shared by the title page (for its play target, so the line under
 * Play is ready), the Versions screen and the player, which keeps the core to one fan-out over
 * the addons per video. At most [MAX_OPEN] stay open, the least recently asked for is closed
 * first, so a title page's own view survives a visit to the Versions screen of an episode and
 * Back finds it still full. [closeAll] runs when no screen that needs one is left. Main thread only.
 */
class VersionsHolder(
    private val session: CoreSession,
    private val caps: CapsSource,
    private val scope: CoroutineScope,
) {
    private val views = mutableStateMapOf<VersionsKey, VersionsView>()
    private val opening = HashMap<VersionsKey, Job>()
    private val recent = ArrayList<VersionsKey>()
    private val held = HashSet<VersionsKey>()

    /** What the open title page knows of its videos (runtime, dates), sent when a view for one of them opens. */
    private var facts: Map<String, TitleFacts> = emptyMap()

    fun know(facts: Map<String, TitleFacts>) {
        this.facts = facts
    }

    /** The open view for [key], or null while the device capabilities are read or before [use]. Read by composables. */
    fun view(key: VersionsKey): VersionsView? = views[key]

    fun use(key: VersionsKey) {
        held.remove(key)
        recent.remove(key)
        recent.add(key)
        if (key !in views && key !in opening) opening[key] = scope.launch { open(key) }
        while (recent.count { it !in held } > MAX_OPEN) close(recent.first { it !in held })
    }

    /**
     * Opens [key] for a play still to come (the next episode's, plans/idle-prefetch.md 2.1) outside the [MAX_OPEN]
     * count, so it never closes the playing video's view or the title page's. A screen's [use] takes it over; a
     * view a screen already uses is left as it is.
     */
    fun hold(key: VersionsKey) {
        if (key in recent) return
        held.add(key)
        recent.add(key)
        opening[key] = scope.launch { open(key) }
    }

    /** Closes a view [hold] opened, unless a screen has used it since. */
    fun release(key: VersionsKey) {
        if (key in held) close(key)
    }

    /** A held view a leaving player passed to the player replacing it, until that one [adopt]s it. */
    private var handed: VersionsKey? = null

    /** Passes held [key] to the player that comes next; one passed before and never adopted closes. */
    fun handOver(key: VersionsKey?) {
        handed?.takeIf { it != key }?.let(::release)
        handed = key
    }

    /** The view the last player handed over, now the caller's to [release]; null when there is none. */
    fun adopt(): VersionsKey? = handed.also { handed = null }

    private suspend fun open(key: VersionsKey) {
        try {
            val params = caps()
            views[key] =
                session.versions(
                    kind = key.kind,
                    itemId = key.itemId,
                    videoId = key.videoId,
                    title = key.title,
                    caps = params,
                    season = key.season,
                    episode = key.episode,
                    bingeGroup = key.bingeGroup,
                    // Read once at open: what arrives later is the core's to read from the meta.
                    facts = facts[key.videoId],
                    download = key.download,
                )
            opening.remove(key)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            opening.remove(key)
            CoreLog.w("versions could not open: ${e.message}")
        }
    }

    private fun close(key: VersionsKey) {
        held.remove(key)
        recent.remove(key)
        opening.remove(key)?.cancel()
        views.remove(key)?.close()
    }

    fun closeAll() = recent.toList().forEach(::close)

    /** Every kind of [videoId] is listed again on its open views (plans/plugins-and-marketplace.md 4.2). */
    fun listEveryKind(videoId: String) {
        for ((key, view) in views) if (key.videoId == videoId && view.snapshot?.selectedKind != null) view.setKind(null)
    }

    private companion object {
        const val MAX_OPEN = 2
    }
}
