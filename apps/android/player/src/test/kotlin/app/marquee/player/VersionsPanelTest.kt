package app.marquee.player

import androidx.compose.ui.unit.dp
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.StreamChoiceCopy.LargerFoot
import app.marquee.core.model.Group
import app.marquee.core.model.HiddenSummary
import app.marquee.core.model.LargerHidden
import app.marquee.core.model.Network
import app.marquee.core.model.Playability
import app.marquee.core.model.QualityCounts
import app.marquee.core.model.RankKey
import app.marquee.core.model.ReasonLine
import app.marquee.core.model.SectionQuality
import app.marquee.core.model.SourceClass
import app.marquee.core.model.SourceKind
import app.marquee.core.model.SourceRows
import app.marquee.core.model.Speed
import app.marquee.core.model.VersionRow
import app.marquee.core.model.VersionSection
import app.marquee.core.model.VersionStatus
import app.marquee.core.model.VersionsConditions
import app.marquee.core.model.VersionsSnapshot
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** The versions panel's rules (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3, 2.4.6). */
class VersionsPanelTest {
    private val gib = 1L shl 30

    private fun row(
        key: String,
        quality: String = "1080p",
        kind: SourceKind = SourceKind.Torrent,
        status: VersionStatus = VersionStatus.Torrent(1204),
    ) = VersionRow(
        key = key,
        quality = quality,
        sizeBytes = 2 * gib,
        status = status,
        via = "Torrentio",
        releaseName = "$key.mkv",
        group = Group.Best,
        failoverCount = 0,
        line = ReasonLine.Quick(1204, 2 * gib),
        sourceClass = SourceClass.Swarm,
        kind = kind,
        score = RankKey(true, true, true, true, true, true, 3, 0, Playability.Native, true, 2, false, 1080, 3, 0),
    )

    private val uhd = row("u1", "4K")
    private val fhd = listOf(row("f1"), row("f2", kind = SourceKind.Direct, status = VersionStatus.Direct))
    private val other = row("o1", "WEB-DL")

    private fun snapshot(larger: LargerHidden? = null) =
        VersionsSnapshot(
            conditions =
                VersionsConditions(
                    screenClass = 1080,
                    hdr = false,
                    network = Network.Wifi,
                    http = Speed(42f, 3),
                    p2p = Speed(10f, 0),
                    minSeeders = 50,
                    engine = true,
                    account = false,
                ),
            rows = listOf(uhd) + fhd + other,
            hidden = HiddenSummary(0),
            done = true,
            frozen = false,
            nobodySharing = false,
            sections =
                listOf(
                    VersionSection(SectionQuality.Uhd, listOf("u1")),
                    VersionSection(SectionQuality.Fhd, listOf("f1", "f2")),
                    VersionSection(SectionQuality.Other, listOf("o1")),
                ),
            largerHidden = larger,
        )

    @Test
    fun `the filters count their versions, the four qualities always shown, an empty one dimmed`() {
        val s = snapshot()
        assertEquals(
            listOf(
                FilterChoice(PanelFilter.All, 4),
                FilterChoice(PanelFilter.Uhd, 1),
                FilterChoice(PanelFilter.Fhd, 2),
                FilterChoice(PanelFilter.Hd, 0, live = false),
                FilterChoice(PanelFilter.Other, 1),
                FilterChoice(PanelFilter.Direct, 1),
            ),
            panelFilters(s),
        )
        assertEquals(listOf("f2"), panelRows(s, PanelFilter.Direct).map { it.key })
        assertEquals(listOf("u1", "f1", "f2", "o1"), panelRows(s, PanelFilter.All).map { it.key })
        assertEquals(
            listOf("4K", "1080p", "720p and below", "Other", "Direct links"),
            PanelFilter.entries.drop(1).map {
                it.label
            },
        )
    }

    @Test
    fun `plugin and Archive rows count under their own quality, as the size filter counts them`() {
        val s =
            snapshot().copy(
                plugins = SourceRows(listOf(row("p1", "2160p")), pending = false),
                archive = SourceRows(listOf(row("a1", "480p")), pending = false),
            )
        assertEquals(listOf("u1", "p1"), panelRows(s, PanelFilter.Uhd).map { it.key })
        assertEquals(listOf("a1"), panelRows(s, PanelFilter.Hd).map { it.key })
        assertEquals(listOf("o1"), panelRows(s, PanelFilter.Other).map { it.key })
        assertEquals(6, panelRows(s, PanelFilter.All).size)
        assertEquals(
            listOf(SectionQuality.Uhd, SectionQuality.Fhd, SectionQuality.Fhd, SectionQuality.Hd, SectionQuality.Hd),
            listOf("4K", "1440p", "1080p", "720p", "SD").map(::qualityOf),
        )
        assertEquals(SectionQuality.Other, qualityOf("WEB-DL"))
    }

    @Test
    fun `a row files under the section the core gives it, its quality word only when the core gives none`() {
        // A plugin's row the core files under 4K counts under 4K, whatever its quality word says.
        val filed = row("p1").copy(section = SectionQuality.Uhd)
        assertEquals(SectionQuality.Uhd, rowQuality(filed))
        assertEquals(SectionQuality.Fhd, rowQuality(row("p2")))
        assertEquals(SectionQuality.Hd, rowQuality(row("p3", "720p").copy(section = SectionQuality.Unknown)))
        val s = snapshot().copy(plugins = SourceRows(listOf(filed), pending = false))
        assertEquals(listOf("u1", "p1"), panelRows(s, PanelFilter.Uhd).map { it.key })
    }

    @Test
    fun `it opens on the playing version's quality, else All`() {
        val s = snapshot()
        assertEquals(PanelFilter.Fhd, panelOpensOn(s, "f2"))
        assertEquals(PanelFilter.Uhd, panelOpensOn(s, "u1"))
        assertEquals(PanelFilter.All, panelOpensOn(s, "gone"))
        assertEquals(PanelFilter.All, panelOpensOn(s, null))
    }

    @Test
    fun `a quality the size filter emptied keeps its chip and says why, one that lists versions says nothing`() {
        val larger = LargerHidden(4, 10 * gib, QualityCounts(0, 0, 3, 0), 1)
        val s = snapshot(larger)
        assertEquals(FilterChoice(PanelFilter.Hd, 0), panelFilters(s).single { it.filter == PanelFilter.Hd })
        assertEquals("All 3 720p and below versions are over 10 GB", emptiedLine(s, PanelFilter.Hd))
        assertEquals(
            "The 720p and below version is over 10 GB",
            emptiedLine(snapshot(larger.copy(byQuality = QualityCounts(0, 0, 1, 0))), PanelFilter.Hd),
        )
        assertNull(emptiedLine(s, PanelFilter.Fhd))
        assertNull(emptiedLine(snapshot(), PanelFilter.Hd))
        // Direct links is left out when it lists none and had none left out.
        val torrents = snapshot().let { it.copy(rows = it.rows.filter { r -> r.kind != SourceKind.Direct }) }
        assertTrue(panelFilters(torrents).none { it.filter == PanelFilter.Direct })
        // A word in lower case, Direct links as one direct link.
        val emptied =
            torrents.copy(
                rows = listOf(uhd),
                largerHidden = LargerHidden(5, 10 * gib, QualityCounts(0, 0, 0, 2), 3),
            )
        assertEquals("All 3 direct link versions are over 10 GB", emptiedLine(emptied, PanelFilter.Direct))
        assertEquals("All 2 other versions are over 10 GB", emptiedLine(emptied, PanelFilter.Other))
        assertEquals(
            FilterChoice(PanelFilter.Other, 0),
            panelFilters(emptied).single { it.filter == PanelFilter.Other },
        )
        assertEquals(1, hiddenIn(larger, PanelFilter.Direct))
        assertEquals(4, hiddenIn(larger, PanelFilter.All))
    }

    @Test
    fun `Shared by is the people count, else the kind's word, and a row says Playing`() {
        assertEquals("1,204", sharedBy(fhd[0]))
        assertEquals("Direct link", sharedBy(fhd[1]))
        assertEquals("Debrid", sharedBy(row("d", kind = SourceKind.Debrid, status = VersionStatus.Ready("TorBox"))))
        assertEquals("Torrent", sharedBy(row("t", status = VersionStatus.Torrent(null))))
        val said = panelSpoken(fhd[0], playing = true)
        assertEquals(true, said.endsWith(", Playing"), said)
        assertEquals(true, "Shared by 1,204" in said, said)
        assertEquals(false, panelSpoken(fhd[0], playing = false).endsWith("Playing"))
    }

    @Test
    fun `the foot offers Show them while some are left out, Hide them while they are listed, none without a cap`() {
        val larger = LargerHidden(3, 10 * gib, QualityCounts(1, 2, 0, 0), 0)
        assertEquals(
            LargerFoot("3 versions over 10 GB are not listed", hide = false),
            StreamChoiceCopy.largerFoot(snapshot(larger), 10 * gib),
        )
        assertEquals("Show them", StreamChoiceCopy.largerFoot(snapshot(larger), null)?.button)
        val listing = snapshot().copy(showingLarger = true)
        assertEquals(
            LargerFoot("Versions over 10 GB are listed", hide = true),
            StreamChoiceCopy.largerFoot(
                listing,
                10 * gib,
            ),
        )
        assertEquals("Hide them", StreamChoiceCopy.largerFoot(listing, 10 * gib)?.button)
        assertNull(StreamChoiceCopy.largerFoot(listing, null))
        assertNull(StreamChoiceCopy.largerFoot(snapshot(), 10 * gib))
        assertNull(StreamChoiceCopy.largerFoot(snapshot(larger.copy(count = 0)), 10 * gib))
        assertNull(StreamChoiceCopy.largerFoot(null, 10 * gib))
    }

    @Test
    fun `the Starts column takes its longest line whole from the Picture column's room, never under its own width`() {
        // The Pixel walk sideways (816 dp): a 577 dp row, "Plays without storing the whole file" 197 dp, badges 91 dp.
        assertEquals(222.dp, startsColumn(197.dp, 91.dp, 577.dp, tv = false, upright = false))
        // Short lines keep the form's width.
        assertEquals(128.dp, startsColumn(80.dp, 91.dp, 577.dp, tv = false, upright = false))
        // With no room past the badges the line is cut at the room left, never into the badges.
        assertEquals(150.dp, startsColumn(197.dp, 179.dp, 577.dp, tv = false, upright = false))
        // Upright the sheet has no room: the form's width.
        assertEquals(120.dp, startsColumn(197.dp, 91.dp, 354.dp, tv = false, upright = true))
    }
}
