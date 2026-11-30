package app.marquee.core

import app.marquee.core.model.HomeRow
import app.marquee.core.model.PlayTarget
import app.marquee.core.model.RowState
import app.marquee.core.model.Tile
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class PrepareTest {
    private fun tile(
        id: String,
        videoId: String?,
    ) = Tile(id = id, kind = "series", name = "N", posterShape = "landscape", videoId = videoId)

    private fun row(
        rowId: String,
        vararg tiles: Tile,
    ) = HomeRow(rowId = rowId, title = "T", source = "", state = RowState.Ready, tiles = tiles.toList())

    @Test
    fun `Home asks for Continue Watching's first item only`() {
        val first = tile("tt1", "tt1:1:2")
        val rows =
            listOf(row(TileCopy.CONTINUE_ROW, first, tile("tt2", "tt2:1:1")), row("a:movie:top", tile("tt3", null)))
        assertEquals(Prepare.Target("series", "tt1", "tt1:1:2"), Prepare.continueFirst(rows))
        assertNull(Prepare.continueFirst(rows.drop(1)), "no Continue Watching")
        assertNull(Prepare.continueFirst(listOf(row(TileCopy.CONTINUE_ROW, tile("tt1", null)))), "no video")
        assertNull(Prepare.continueFirst(emptyList()))
    }

    @Test
    fun `each target is asked once`() {
        val target = Prepare.Target("movie", "tt-once", "tt-once")
        assertEquals(true, Prepare.firstAsk(target))
        assertEquals(false, Prepare.firstAsk(target.copy()))
        assertEquals(true, Prepare.firstAsk(target.copy(videoId = "tt-other")))
    }

    @Test
    fun `a title page asks for its resume only`() {
        val resume = PlayTarget(videoId = "tt1", label = "Resume", resumeMs = 60_000)
        assertEquals(Prepare.Target("movie", "tt1", "tt1"), Prepare.resume("movie", "tt1", resume))
        assertNull(Prepare.resume("movie", "tt1", resume.copy(resumeMs = null)), "a first play")
        assertNull(Prepare.resume("movie", "tt1", null))
    }
}
