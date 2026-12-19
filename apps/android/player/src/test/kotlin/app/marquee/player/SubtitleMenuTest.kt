package app.marquee.player

import app.marquee.core.model.SourceFamily
import app.marquee.core.model.SubtitleTiming
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

/** The subtitle menu's rules (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2). */
class SubtitleMenuTest {
    private val file = TrackChoice("a", "CAKES, WEB 1080p", section = "English", language = "en")

    private fun words(
        option: TrackChoice,
        timing: LineTiming? = null,
    ) = fileBadges(option, timing).map { it.text }

    @Test
    fun `a file's badges come in the menu's order, every one said`() {
        val all =
            file.copy(
                hashMatch = true,
                fits = true,
                sameSource = SourceFamily.Web,
                automaticRatio = 1f,
                hearingImpaired = true,
                forced = true,
            )
        // Same source is never beside a hash match.
        assertEquals(
            listOf("Matches this file", "Same release group", "Timing adjusted", "Hard of hearing", "Forced"),
            words(all),
        )
        assertEquals(
            listOf("Same release group", "Same source, WEB", "Timing adjusted", "Hard of hearing", "Forced"),
            words(all.copy(hashMatch = false)),
        )
        assertEquals(listOf("Same source, BluRay"), words(file.copy(sameSource = SourceFamily.Disc)))
        assertEquals(emptyList(), words(file))
        assertEquals(
            "CAKES, WEB 1080p, Matches this file, Same release group, Timing adjusted, Hard of hearing, Forced",
            spokenFile(all),
        )
        // Matches this file is the white one.
        assertEquals(FileBadge.Kind.Strong, fileBadges(all).first().kind)
    }

    @Test
    fun `the timing badge names a conversion, and for the file on follows the timing the viewer set`() {
        assertEquals(listOf("Converted from 25 fps"), words(file.copy(automaticRatio = 25f / 24f)))
        val on = file.copy(selected = true, automaticRatio = 25f / 24f)
        val auto = SubtitleTiming(25f / 24f, 0)
        assertEquals(listOf("Converted from 25 fps"), words(on, LineTiming(0, 25f / 24f, auto)))
        // Moved off the automatic timing: no badge.
        assertEquals(emptyList(), words(on, LineTiming(300, 25f / 24f, auto)))
        // An offset only: Timing adjusted.
        assertEquals(listOf("Timing adjusted"), words(on, LineTiming(-1200, 1f, SubtitleTiming(1f, -1200))))
        // The timing given is the file on's: another file keeps its own.
        assertEquals(listOf("Converted from 25 fps"), words(file.copy(automaticRatio = 25f / 24f), LineTiming(300)))
    }

    @Test
    fun `every language is listed, the one on first, and the states follow the rows and the core`() {
        val rows =
            listOf(TrackChoice(TRACK_OFF, "Off")) +
                listOf("de", "es", "fr", "it", "nl", "pt").map {
                    TrackChoice(it, it, section = it, language = it)
                } + TrackChoice("tr", "Türkçe", selected = true, section = "Turkish", language = "tr")
        val languages = menuLanguages(rows)
        assertEquals(7, languages.size)
        assertEquals("tr", languages.first().key)
        assertEquals("tr", menuOpensOn(rows))
        assertNull(menuOpensOn(rows.map { it.copy(selected = it.id == TRACK_OFF) }))
        assertEquals(MenuState.Languages, menuState(languages, pending = true))
        assertEquals(MenuState.StillLooking, menuState(emptyList(), pending = true))
        assertEquals(MenuState.None, menuState(emptyList(), pending = false))
    }

    @Test
    fun `after the one on, the profile's languages come first as the core lists them, then the core's others`() {
        // The core lists the profile's languages (Turkish, then German) before the rest, in no A to Z order.
        val rows =
            listOf(TrackChoice(TRACK_OFF, "Off")) +
                listOf("tr", "de", "nl", "es", "en").map { TrackChoice(it, it, section = it, language = it) }
        val on = rows.map { it.copy(selected = it.id == "es") }
        assertEquals(listOf("es", "tr", "de", "nl", "en"), menuLanguages(on).map { it.key })
        assertEquals(listOf("tr", "de", "nl", "es", "en"), menuLanguages(rows).map { it.key })
    }

    @Test
    fun `a search with one result opens it, an open language closes when the search hides it`() {
        val rows =
            listOf(
                TrackChoice(TRACK_OFF, "Off", selected = true),
                TrackChoice("e", "e", section = "English", language = "en"),
                TrackChoice("t", "t", section = "Turkish", language = "tr", nativeName = "Türkçe"),
            )
        val languages = menuLanguages(rows)
        assertEquals("tr", searchOpens(filterLanguages(languages, "türk"), "türk"))
        assertNull(searchOpens(filterLanguages(languages, "xyz"), "xyz"))
        assertNull(searchOpens(languages.take(1), ""))
        // Opened, a language stays open only while the search shows it; closed, none is forced open.
        assertNull(openLanguage(filterLanguages(languages, "türk"), "en"))
        assertNull(openLanguage(filterLanguages(languages, "türk"), null))
        assertEquals("en", openLanguage(languages, "en"))
        assertNull(openLanguage(languages, null))
        assertNull(openLanguage(filterLanguages(languages, "xyz"), "en"))
    }
}
