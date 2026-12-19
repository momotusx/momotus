package app.marquee.player

import app.marquee.core.DeckSamples
import app.marquee.core.model.DeckFact
import app.marquee.core.model.DeckLayout
import app.marquee.core.model.DeckPoint
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** The loading deck's render rules (plans/loading-deck-build.md 1, 2): what draws, in what order, where. */
class LoadingDeckTest {
    @Test
    fun `sections draw in the mock's order, the right column holding the map, the list or the cover`() {
        assertEquals(
            DeckColumns(listOf(DeckPart.Eyebrow, DeckPart.Title, DeckPart.Body, DeckPart.Chips), listOf(DeckPart.List)),
            deckColumns(DeckSamples.crew),
        )
        assertEquals(
            DeckColumns(listOf(DeckPart.Eyebrow, DeckPart.Facts), listOf(DeckPart.Map)),
            deckColumns(DeckSamples.where),
        )
        assertEquals(
            DeckColumns(listOf(DeckPart.Eyebrow, DeckPart.Title, DeckPart.Body), listOf(DeckPart.Cover)),
            deckColumns(DeckSamples.page),
        )
        // The scores above the lines that name the awards; the strip under the episode's name.
        assertEquals(
            DeckColumns(listOf(DeckPart.Eyebrow, DeckPart.Scores, DeckPart.Lines), emptyList()),
            deckColumns(DeckSamples.reception),
        )
        assertEquals(
            DeckColumns(listOf(DeckPart.Eyebrow, DeckPart.Title, DeckPart.Strip, DeckPart.Facts), emptyList()),
            deckColumns(DeckSamples.episode),
        )
    }

    @Test
    fun `a split card with no map puts its list and facts at the right, and a stack card has one column`() {
        val trail = DeckSamples.crew.copy(facts = listOf(DeckFact("Born", "1937")))
        assertEquals(listOf(DeckPart.List, DeckPart.Facts), deckColumns(trail).side)
        assertEquals(emptyList(), deckColumns(trail.copy(layout = DeckLayout.Stack)).side)
        // A layout from a newer core draws as one column.
        assertEquals(emptyList(), deckColumns(trail.copy(layout = DeckLayout.Unknown)).side)
    }

    @Test
    fun `empty sections are left out`() {
        val bare = DeckSamples.episode.copy(title = "", strip = DeckSamples.episode.strip?.copy(count = 0))
        assertEquals(listOf(DeckPart.Eyebrow, DeckPart.Facts), deckColumns(bare).main)
    }

    @Test
    fun `a career moment's lines are the whole card and read at title size`() {
        assertTrue(leadLines(DeckSamples.career))
        assertFalse(leadLines(DeckSamples.reception), "lines under scores stay body text")
        assertFalse(leadLines(DeckSamples.career.copy(title = "Ridley Scott")))
        assertFalse(leadLines(DeckSamples.career.copy(layout = DeckLayout.Split)))
    }

    @Test
    fun `the time bar hides on hold and for a deck of one card`() {
        assertTrue(deckBarShown(DeckSamples.view(DeckSamples.crew, index = 1, count = 4)))
        assertFalse(deckBarShown(DeckSamples.view(DeckSamples.crew, index = 3, count = 4, hold = true)))
        assertFalse(deckBarShown(DeckSamples.view(DeckSamples.episode, count = 1)))
    }

    @Test
    fun `the dashed route runs through the release places in order, never the filming place`() {
        val map = requireNotNull(DeckSamples.where.map)
        assertEquals(listOf("1", "2", "3", "4"), routePoints(map).map { it.label })
        assertEquals(emptyList(), routePoints(map.copy(route = false)))
        val one = map.copy(points = listOf(DeckPoint(1, 2, "Filmed here", true), DeckPoint(3, 4, "1", false)))
        assertEquals(emptyList(), routePoints(one), "no route through a single place")
    }
}
