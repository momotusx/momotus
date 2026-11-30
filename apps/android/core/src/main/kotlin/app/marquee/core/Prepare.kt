package app.marquee.core

import app.marquee.core.model.HomeRow
import app.marquee.core.model.PlayTarget

/**
 * What the app asks the core to get ready while the device is idle (plans/idle-prefetch.md 2.3.1): Continue
 * Watching's first item as Home shows, and a title page's resume. The core checks the rest (a torrent played here
 * before, what the device holds, the network and the setting).
 */
object Prepare {
    data class Target(
        val kind: String,
        val itemId: String,
        val videoId: String,
    )

    /** Continue Watching's first tile, when it is Home's first row and names its video. */
    fun continueFirst(rows: List<HomeRow>): Target? {
        val tile =
            rows
                .firstOrNull()
                ?.takeIf { TileCopy.isContinue(it.rowId) }
                ?.tiles
                ?.firstOrNull() ?: return null
        return tile.videoId?.let { Target(tile.kind, tile.id, it) }
    }

    private val asked = mutableSetOf<Target>()

    /**
     * True the first time [target] is asked in this process: Home and a title page come back often, and the core
     * keeps what it prepared or gave up on (ponytail: a resume that moved on is asked again only after a restart).
     */
    fun firstAsk(target: Target): Boolean = synchronized(asked) { asked.add(target) }

    /** A title page's Play target when it resumes. */
    fun resume(
        kind: String,
        id: String,
        target: PlayTarget?,
    ): Target? = target?.takeIf { it.resumeMs != null }?.let { Target(kind, id, it.videoId) }
}
