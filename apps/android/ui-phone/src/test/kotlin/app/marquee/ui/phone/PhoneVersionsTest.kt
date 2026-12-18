package app.marquee.ui.phone

import android.os.Handler
import android.os.Looper
import androidx.activity.OnBackPressedDispatcher
import androidx.activity.compose.LocalOnBackPressedDispatcherOwner
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.marquee.core.PluginCopy
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.VersionsCopy
import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.client.StateThreadRule
import app.marquee.core.model.EmptyAction
import app.marquee.core.model.EmptyKind
import app.marquee.core.model.EmptyVersions
import app.marquee.core.model.Group
import app.marquee.core.model.HiddenSummary
import app.marquee.core.model.KindChip
import app.marquee.core.model.LargerHidden
import app.marquee.core.model.LearnedChoice
import app.marquee.core.model.LearnedNote
import app.marquee.core.model.Network
import app.marquee.core.model.Playability
import app.marquee.core.model.QualityCounts
import app.marquee.core.model.QualityPref
import app.marquee.core.model.RankKey
import app.marquee.core.model.ReasonLine
import app.marquee.core.model.RowOrigin
import app.marquee.core.model.SourceClass
import app.marquee.core.model.SourceKind
import app.marquee.core.model.SourceRows
import app.marquee.core.model.Speed
import app.marquee.core.model.StreamPrefs
import app.marquee.core.model.VersionRow
import app.marquee.core.model.VersionStatus
import app.marquee.core.model.VersionsConditions
import app.marquee.core.model.VersionsSnapshot
import app.marquee.core.views.VersionsView
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.coroutines.CoroutineContext
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/** The Versions screen on a phone with the core's stream choice (plans/m13-stream-choice.md 3.7, 3.9, 3.11). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], qualifiers = "w411dp-h2400dp")
class PhoneVersionsTest {
    @get:Rule
    val compose = createComposeRule()

    @get:Rule
    val stateThread = StateThreadRule()
    private val client = CoreClient(stateThread.dispatcher)
    private val main =
        object : CoroutineDispatcher() {
            private val handler = Handler(Looper.getMainLooper())

            override fun dispatch(
                context: CoroutineContext,
                block: Runnable,
            ) {
                handler.post(block)
            }
        }
    private val scope = CoroutineScope(SupervisorJob() + main)

    @After
    fun stop() {
        scope.cancel()
        client.close()
    }

    private val gib = 1L shl 30

    private fun row(
        key: String,
        line: ReasonLine,
        kind: SourceKind = SourceKind.Torrent,
    ) = VersionRow(
        key = key,
        quality = "1080p",
        features = listOf("HDR10"),
        sizeBytes = 2 * gib,
        status = VersionStatus.Torrent(1204),
        via = "Torrentio",
        releaseName = "$key.2010.1080p.mkv",
        group = Group.Best,
        failoverCount = 0,
        line = line,
        sourceClass = SourceClass.Swarm,
        kind = kind,
        score = RankKey(true, true, true, true, true, true, 3, 0, Playability.Native, true, 2, false, 1080, 3, 0),
    )

    private fun streams(sizeLimitBytes: Long?) =
        StreamPrefs(
            quality = QualityPref.Balanced,
            sizeLimitBytes = sizeLimitBytes,
            minSeeders = 50,
            hdr = true,
            preferReady = true,
            learn = true,
        )

    private fun snapshot(
        recommended: VersionRow? = null,
        rows: List<VersionRow> = emptyList(),
        empty: EmptyVersions? = null,
        note: LearnedNote? = null,
        nobodySharing: Boolean = false,
    ) = VersionsSnapshot(
        conditions =
            VersionsConditions(
                screenClass = 1080,
                hdr = false,
                network = Network.Wifi,
                http = Speed(42.2f, 3),
                p2p = Speed(10f, 0),
                minSeeders = 50,
                engine = false,
                account = true,
            ),
        empty = empty,
        note = note,
        recommended = recommended,
        rows = rows,
        hidden = HiddenSummary(0),
        done = true,
        frozen = false,
        nobodySharing = nobodySharing,
    )

    private val played = mutableListOf<String>()
    private var sources = 0
    private var back: OnBackPressedDispatcher? = null
    private var backs = 0
    private val undone = mutableListOf<LearnedNote>()

    /** What the screen sent the core, in order: written on the state thread, read on the test thread. */
    private val sent = CopyOnWriteArrayList<String>()

    /** The screen on a view whose core answers the subscribe with [snapshot]. */
    private fun show(
        snapshot: VersionsSnapshot,
        hideCap: Long? = null,
    ) {
        client.attach { text ->
            sent += text
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val result =
                if (msg["op"]?.jsonPrimitive?.content == "subscribe") {
                    """{"sub":7,"snapshot":${CoreJson.encodeToString(VersionsSnapshot.serializer(), snapshot)}}"""
                } else {
                    "{}"
                }
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        val view = VersionsView(client, scope, JsonObject(emptyMap()))
        compose.setContent {
            back = LocalOnBackPressedDispatcherOwner.current?.onBackPressedDispatcher
            MarqueeTheme(Form.Phone) {
                PhoneVersions(
                    "Sintel",
                    view,
                    onPlay = { played += it },
                    onAddSource = { sources++ },
                    onBack = { backs++ },
                    onUndo = { undone += it },
                    hideCap = hideCap,
                )
            }
        }
        // The view opens once the screen composed and its recomposer runs: a snapshot the core's state thread
        // writes in the moment between the first composition and the recomposer starting is never heard of,
        // and the screen stays on "Opening" (seen once in about 75 gate runs, on a cold build).
        compose.waitForIdle()
        view.open()
        // Each round applies, idles and looks again: the header leaves "Finding versions" once the screen drew the snapshot.
        val deadline = System.currentTimeMillis() + 120_000
        while (view.snapshot == null ||
            compose.onAllNodesWithText(StreamChoiceCopy.FINDING).fetchSemanticsNodes().isNotEmpty()
        ) {
            check(System.currentTimeMillis() < deadline) {
                "the screen never drew the snapshot (snapshot ${view.snapshot != null}, status ${view.status})"
            }
            Snapshot.sendApplyNotifications()
            compose.waitForIdle()
            Thread.sleep(10)
        }
    }

    @Test
    fun `the size filter's foot says what it left out, and Show them asks the core for them`() {
        val larger = LargerHidden(3, 10 * gib, QualityCounts(3, 0, 0, 0), 0)
        show(
            snapshot(row("best", ReasonLine.Ready("TorBox", gib)), listOf(row("a", ReasonLine.Quick(1204, 2 * gib))))
                .copy(largerHidden = larger),
        )
        compose.onNodeWithText("3 versions over 10 GB are not listed").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Show them").performScrollTo().performClick()
        compose.waitUntil(5_000) { sent.any { "\"showLarger\"" in it && "\"show\":true" in it } }
    }

    @Test
    fun `while the larger versions are listed the foot says so, and Hide them asks the core to leave them out`() {
        show(
            snapshot(row("best", ReasonLine.Ready("TorBox", gib)), emptyList()).copy(showingLarger = true),
            hideCap = 10 * gib,
        )
        compose.onNodeWithText("Versions over 10 GB are listed").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Hide them").performScrollTo().performClick()
        compose.waitUntil(5_000) { sent.any { "\"showLarger\"" in it && "\"show\":false" in it } }
    }

    @Test
    fun `no foot while the size filter left nothing out`() {
        val none = LargerHidden(0, 10 * gib, QualityCounts(0, 0, 0, 0), 0)
        show(snapshot(row("best", ReasonLine.Ready("TorBox", gib)), emptyList()).copy(largerHidden = none))
        compose.onAllNodesWithText("Show them").assertCountEquals(0)
    }

    @Test
    fun `one tap plays a row, its Details open a sheet with its own Play, and Back closes the sheet first`() {
        show(snapshot(row("best", ReasonLine.Ready("TorBox", gib)), listOf(row("a", ReasonLine.Quick(1204, 2 * gib)))))
        compose.onAllNodesWithText("This phone", substring = true).assertCountEquals(0)
        compose.onAllNodesWithText("Torrentio", substring = true).assertCountEquals(0)
        // One tap plays: no open-first step.
        compose.onNodeWithText("2 GB, shared by 1,204 people, starts quickly").assertIsDisplayed().performClick()
        assertEquals(listOf("a"), played)
        // The info button, the row's sibling at its trailing edge, opens the sheet; the reader has the row's Details.
        val rowNode = compose.onNodeWithContentDescription("1080p, HDR, 2 GB, shared by 1,204 people, starts quickly")
        val bounds = rowNode.fetchSemanticsNode().boundsInRoot
        compose.onRoot().performTouchInput { click(Offset(bounds.right + 24 * density, bounds.center.y)) }
        compose.onNodeWithTag(DETAILS_SHEET).assertIsDisplayed()
        // The sheet starts with the row's face; the core's details that say the same again are left out.
        compose
            .onNode(
                hasText("2 GB, shared by 1,204 people, starts quickly") and hasAnyAncestor(hasTestTag(DETAILS_SHEET)),
            ).assertIsDisplayed()
        compose.onAllNodesWithText("Shared by 1,204 people", substring = true).assertCountEquals(0)
        compose.onNode(hasText("Play this version") and hasAnyAncestor(hasTestTag(DETAILS_SHEET))).performClick()
        assertEquals(listOf("a", "a"), played)
        // Back closes the sheet; the page stays.
        compose.runOnIdle { back!!.onBackPressed() }
        compose.onAllNodesWithTag(DETAILS_SHEET).assertCountEquals(0)
        assertEquals(0, backs)
        // The reader's way in: the row's Details action.
        compose.runOnIdle {
            rowNode
                .fetchSemanticsNode()
                .config[SemanticsActions.CustomActions]
                .single { it.label == "Details" }
                .action()
        }
        compose.onNodeWithTag(DETAILS_SHEET).assertIsDisplayed()
    }

    @Test
    fun `the details sheet starts with what the row shows, then the people sharing it, the file and the language`() {
        val tr =
            row("a", ReasonLine.VeryFew(0)).copy(
                sizeBytes = 117L shl 20,
                group = Group.OtherLanguages,
                languages = listOf("tr"),
            )
        show(snapshot(row("best", ReasonLine.Ready("TorBox", gib)), listOf(tr)))
        // The row itself: its badges, its language, its size, the people sharing it and its warning.
        compose.onNodeWithText("117 MB, shared by 1,204 people, may not start", useUnmergedTree = true).assertExists()
        compose.runOnIdle {
            compose
                .onNodeWithContentDescription("1080p, HDR, Turkish", substring = true)
                .fetchSemanticsNode()
                .config[SemanticsActions.CustomActions]
                .single { it.label == "Details" }
                .action()
        }
        compose.onNodeWithTag(DETAILS_SHEET).assertIsDisplayed()
        val inSheet = hasAnyAncestor(hasTestTag(DETAILS_SHEET))

        fun top(text: String) =
            compose
                .onAllNodes(hasText(text, substring = true) and inSheet, useUnmergedTree = true)
                .fetchSemanticsNodes()
                .first()
                .boundsInRoot.top
        // Nothing the row shows is dropped: the badge, the language, the size and the warning come first.
        val line = "117 MB, shared by 1,204 people, may not start"
        val tops = listOf(top("1080p"), top(line), top("Shared by 0 people"), top("a.2010"))
        assertEquals(tops.sorted(), tops, "badges, the row's line, the people sharing it, then the file")
        assertTrue(
            compose
                .onAllNodes(
                    hasText("Turkish") and inSheet,
                    useUnmergedTree = true,
                ).fetchSemanticsNodes()
                .isNotEmpty(),
        )
    }

    @Test
    fun `an open sheet is modal, the page under it is out of the reader's reach and the focus is in the sheet`() {
        show(snapshot(row("best", ReasonLine.Ready("TorBox", gib)), listOf(row("a", ReasonLine.Quick(1204, 2 * gib)))))
        val spoken = "1080p, HDR, 2 GB, shared by 1,204 people, starts quickly"
        compose.runOnIdle {
            compose
                .onNodeWithContentDescription(spoken)
                .fetchSemanticsNode()
                .config[SemanticsActions.CustomActions]
                .single { it.label == "Details" }
                .action()
        }
        compose.onNodeWithTag(DETAILS_SHEET).assertIsDisplayed()
        // Nothing under the sheet is in the tree a screen reader walks: not the row, not the card, not the heading.
        compose.onAllNodesWithContentDescription(spoken).assertCountEquals(0)
        compose.onAllNodesWithTag(CARD).assertCountEquals(0)
        compose.onAllNodesWithText("Versions").assertCountEquals(0)
        compose.onNode(hasText("Play this version") and hasAnyAncestor(hasTestTag(DETAILS_SHEET))).assertIsFocused()
        // Closed, the page is back for the reader, and the focus is back on the row's info button at its trailing edge.
        compose.runOnIdle { back!!.onBackPressed() }
        val rowBounds =
            compose
                .onNodeWithContentDescription(
                    spoken,
                ).assertIsDisplayed()
                .fetchSemanticsNode()
                .boundsInRoot
        val focused = compose.onNode(isFocused(), useUnmergedTree = true).fetchSemanticsNode().boundsInRoot
        assertTrue(focused.left >= rowBounds.right - 1 && focused.center.y in rowBounds.top..rowBounds.bottom)
    }

    @Test
    fun `a re-rank between the press and the release plays the pressed version`() {
        val a = row("a", ReasonLine.Quick(1204, gib)).copy(sizeBytes = 1 * gib)
        val b = row("b", ReasonLine.Quick(1204, gib)).copy(sizeBytes = 3 * gib)
        val best = row("best", ReasonLine.Ready("TorBox", gib))
        show(snapshot(best, listOf(a, b)))
        val pressed = compose.onNodeWithContentDescription("1080p, HDR, 1 GB", substring = true)
        val at = pressed.fetchSemanticsNode().boundsInRoot.center
        compose.onRoot().performTouchInput { down(at) }
        // The core puts b over a while the finger is down.
        val reranked = snapshot(best, listOf(b, a))
        client.onMessage(
            """{"sub":7,"updates":[${CoreJson.encodeToString(VersionsSnapshot.serializer(), reranked)}]}""",
        )
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            shadowOf(Looper.getMainLooper()).idle()
            val top = { size: String ->
                compose
                    .onNodeWithContentDescription(
                        "1080p, HDR, $size",
                        substring = true,
                    ).fetchSemanticsNode()
                    .boundsInRoot.top
            }
            top("3 GB") < top("1 GB")
        }
        compose.onRoot().performTouchInput { up() }
        compose.waitForIdle()
        assertEquals(listOf("a"), played)
    }

    @Test
    fun `account-only versions say one quiet line over dimmed rows, Back alone, with no account step`() {
        val rows = listOf(row("a", ReasonLine.Few(31)))
        show(snapshot(empty = EmptyVersions(EmptyKind.NeedsAccount, EmptyAction.None, 12, rows)))
        compose.onNodeWithText("None of these plays on this device", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("12 versions").assertIsDisplayed()
        // Accounts are set up in Settings only (the owner, 2026-10-23): no button, no service, no account words.
        for (gone in listOf(
            "No playable",
            "Add an account",
            "Show them",
            "Hidden (",
            "Choose a version",
            "Settings",
            "account",
        )) {
            compose.onAllNodesWithText(gone, substring = true, ignoreCase = true).assertCountEquals(0)
        }
        // A dimmed row says why it is dimmed, never how fast it would start.
        compose.onNodeWithText("2 GB, won't play here").assertIsDisplayed()
        compose.onAllNodesWithText("may start slowly", substring = true, ignoreCase = true).assertCountEquals(0)
        compose.onNodeWithText("Back").performClick()
        assertEquals(0 to 1, sources to backs)
    }

    @Test
    fun `none plays here says the core's line over dimmed rows that still start, with Back only`() {
        val rows = listOf(row("a", ReasonLine.Few(31)))
        show(snapshot(empty = EmptyVersions(EmptyKind.NothingPlaysHere, EmptyAction.ChooseVersion, 1, rows)))
        compose.onNodeWithText("None of these plays on this device", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("Back").assertIsDisplayed()
        for (gone in listOf("Choose a version", "Try again", StreamChoiceCopy.SETTINGS, "Play from this device")) {
            compose.onAllNodesWithText(gone).assertCountEquals(0)
        }
        // Dimmed, and still startable: a tap opens it to its own Play.
        compose.onAllNodesWithText("may start slowly", substring = true, ignoreCase = true).assertCountEquals(0)
        compose.onNodeWithText("2 GB, won't play here").performClick()
        assertEquals(listOf("a"), played)
        compose.onNodeWithText("Back").performClick()
        assertEquals(1, backs)
    }

    @Test
    fun `no source answering with one kept here plays it from this device`() {
        show(snapshot(empty = EmptyVersions(EmptyKind.Unreachable, EmptyAction.PlayFromDevice, 0, key = "kept")))
        compose.onNodeWithText("Can't reach any source", useUnmergedTree = true).assertIsDisplayed()
        compose.onNodeWithText("Try again").assertIsDisplayed()
        compose.onNodeWithText("Play from this device").performClick()
        assertEquals(listOf("kept"), played)
    }

    @Test
    fun `only plugin rows count in the header, and no empty card sits over them`() {
        val found = row("plugin:r/castle:h1", ReasonLine.Few(0)).copy(origin = RowOrigin.Plugin, sourceName = "Castle")
        show(snapshot().copy(plugins = SourceRows(listOf(found), pending = false)))
        compose.onNodeWithText("1 version").assertIsDisplayed()
        compose.onNodeWithText(PluginCopy.CHOOSE).assertIsDisplayed()
        compose.onAllNodesWithTag(CARD_PLACEHOLDER).assertCountEquals(0)
        compose.onAllNodesWithText("0 versions").assertCountEquals(0)
    }

    @Test
    fun `a version in another language than the viewer's carries its language`() {
        val turkish = row("tr", ReasonLine.Few(31)).copy(group = Group.OtherLanguages, languages = listOf("tr"))
        show(snapshot(row("best", ReasonLine.Ready("TorBox", gib)), listOf(turkish)))
        compose.onNodeWithText("Turkish").assertIsDisplayed()
    }

    @Test
    fun `the learned note shows with Undo, and Undo sends it back`() {
        val note = LearnedNote(1080, LearnedChoice.Size, up = true, prefs = streams(10 * gib))
        show(snapshot(row("best", ReasonLine.Ready("TorBox", gib)), note = note))
        // Its words are a live region (LiveSpoken), checked in StreamChoiceCopyTest.
        compose.onNodeWithText("Undo").performClick()
        compose.waitUntil(120_000) { undone.isNotEmpty() }
        assertEquals(listOf(note), undone)
        compose.onAllNodesWithText("Undo").assertCountEquals(0)
    }

    @Test
    fun `almost nobody sharing never shows its own bar, the why line says it`() {
        show(snapshot(row("best", ReasonLine.Few(1)), listOf(row("a", ReasonLine.Few(0))), nobodySharing = true))
        compose.onAllNodesWithText(StreamChoiceCopy.NOBODY_SHARING).assertCountEquals(0)
        compose.onAllNodesWithText(StreamChoiceCopy.NOBODY_SHARING_DETAILS).assertCountEquals(0)
    }

    @Test
    fun `a shortcut under the card plays in one tap`() {
        // The coherent page the core would send: a 1080p pick of 4 GB, Smaller file a 720p of 1.5 GB, Sharper a
        // 4K of 12 GB.
        val pick =
            row(
                "pick",
                ReasonLine.Ready("TorBox", 4 * gib),
            ).copy(sizeBytes = 4 * gib, status = VersionStatus.Ready("TorBox"))
        val small = row("small", ReasonLine.Quick(1204, 3 * gib / 2)).copy(quality = "720p", sizeBytes = 3 * gib / 2)
        val sharp = row("sharp", ReasonLine.Few(31)).copy(quality = "4K", sizeBytes = 12 * gib)
        show(snapshot(pick, listOf(sharp, small)).copy(smaller = small, sharper = sharp))
        compose.onNodeWithText("Sharper: 4K, 12 GB").performClick()
        compose.onNodeWithText("Smaller file: 720p, 1.5 GB").performClick()
        assertEquals(listOf("sharp", "small"), played)
    }

    @Test
    fun `one kind of version draws no kind chips`() {
        val one = listOf(KindChip(SourceKind.Torrent, null, 2))
        show(snapshot(row("best", ReasonLine.Few(31)), listOf(row("a", ReasonLine.Few(31)))).copy(kinds = one))
        compose.onAllNodesWithText(StreamChoiceCopy.KIND_ALL).assertCountEquals(0)
    }

    @Test
    fun `a kind chip asks the core for that kind, and the card says the kind the core lists`() {
        val a = row("a", ReasonLine.Quick(1204, 2 * gib)).copy(quality = "4K")
        val kinds =
            listOf(
                KindChip(SourceKind.Torrent, null, 1),
                KindChip(SourceKind.Direct, null, 1),
                KindChip(SourceKind.Debrid, null, 1),
            )
        show(snapshot(a, emptyList()).copy(kinds = kinds, selectedKind = SourceKind.Torrent))
        // The core's torrent pass is on: its chip is the one on, the card says so.
        compose.onNodeWithContentDescription("Torrents, 1 version").assertIsSelected()
        compose.onNodeWithContentDescription(VersionsCopy.cardSpoken("Best torrent", a)).assertExists()
        // Several services or none named: the debrid chip says Debrid.
        compose.onNodeWithContentDescription("Debrid, 1 version").performClick()
        compose.waitForIdle()
        compose.waitUntil(5_000) { sent.any { "\"setKind\"" in it && "\"debrid\"" in it } }
        compose.onNodeWithContentDescription("All").performClick()
        compose.waitForIdle()
        compose.waitUntil(5_000) { sent.any { "\"setKind\"" in it && "\"kind\":null" in it } }
    }

    @Test
    fun `chips that arrive after the page opened leave Play where it was`() {
        val a = row("a", ReasonLine.Quick(1204, 2 * gib)).copy(quality = "4K")
        val first = snapshot(a, listOf(row("b", ReasonLine.Few(31))))
        show(first.copy(kinds = listOf(KindChip(SourceKind.Torrent, null, 2))))
        val play = compose.onNodeWithText("Play this version").fetchSemanticsNode().boundsInRoot
        val kinds = listOf(KindChip(SourceKind.Torrent, null, 1), KindChip(SourceKind.Direct, null, 1))
        client.onMessage(
            """{"sub":7,"updates":[${CoreJson.encodeToString(
                VersionsSnapshot.serializer(),
                first.copy(kinds = kinds),
            )}]}""",
        )
        compose.waitUntil(10_000) {
            Snapshot.sendApplyNotifications()
            compose.onAllNodesWithContentDescription("All").fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals(play, compose.onNodeWithText("Play this version").fetchSemanticsNode().boundsInRoot)
    }

    @Test
    fun `the chips sit under the card, with their counts, and a chip asks the core for its kind`() {
        val a = row("a", ReasonLine.Quick(1204, 2 * gib)).copy(quality = "4K")
        val kinds = listOf(KindChip(SourceKind.Torrent, null, 37), KindChip(SourceKind.Direct, null, 1))
        show(snapshot(a, listOf(row("b", ReasonLine.Few(31)))).copy(kinds = kinds))
        val play = compose.onNodeWithText("Play this version").fetchSemanticsNode().boundsInRoot
        val chip = compose.onNodeWithContentDescription("Torrents, 37 versions").fetchSemanticsNode().boundsInRoot
        assertTrue(chip.top >= play.bottom, "chips $chip under Play $play")
        compose.onNodeWithText("37", useUnmergedTree = true).assertExists()
        compose.onNodeWithContentDescription("Torrents, 37 versions").performClick()
        compose.waitUntil(5_000) { sent.any { "\"setKind\"" in it && "\"torrent\"" in it } }
    }

    @Test
    @Config(fontScale = 2f)
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    fun `at a large font the chip that is on starts wholly in view, by the track's own scroll`() {
        val a = row("a", ReasonLine.Quick(1204, 2 * gib)).copy(quality = "4K")
        val kinds =
            listOf(
                KindChip(SourceKind.Torrent, null, 1204),
                KindChip(SourceKind.Direct, null, 12),
                KindChip(SourceKind.Debrid, "Real-Debrid", 31),
            )
        show(snapshot(a, emptyList()).copy(kinds = kinds, selectedKind = SourceKind.Debrid))
        compose.waitForIdle()
        val track = compose.onNodeWithContentDescription(StreamChoiceCopy.KIND_LABEL).fetchSemanticsNode().boundsInRoot
        val all = compose.onNodeWithContentDescription("All").fetchSemanticsNode().boundsInRoot
        val on = compose.onNodeWithContentDescription("Real-Debrid, 31 versions").fetchSemanticsNode().boundsInRoot
        assertTrue(all.left < track.left, "the track scrolled: All $all, track $track")
        assertTrue(
            on.left >= track.left - 0.5f && on.right <= track.right + 0.5f,
            "Real-Debrid $on out of the track $track",
        )
    }

    @Test
    fun `back from Settings the page asks the core again, so what was added shows without a press`() {
        var subscribes = 0
        val snapshot = snapshot(empty = EmptyVersions(EmptyKind.NoSource, EmptyAction.SettingsAddons, 0, emptyList()))
        client.attach { text ->
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val result =
                if (msg["op"]?.jsonPrimitive?.content == "subscribe") {
                    subscribes++
                    """{"sub":7,"snapshot":${CoreJson.encodeToString(VersionsSnapshot.serializer(), snapshot)}}"""
                } else {
                    "{}"
                }
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        val view = VersionsView(client, scope, JsonObject(emptyMap()))
        val entry = Entry()
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                CompositionLocalProvider(LocalLifecycleOwner provides entry) {
                    PhoneVersions("Sintel", view, {}, { sources++ }, {}, {})
                }
            }
        }
        compose.waitForIdle()
        view.open()
        compose.waitUntil(60_000) {
            Snapshot.sendApplyNotifications()
            compose.onAllNodesWithText(StreamChoiceCopy.SETTINGS).fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals(1, subscribes)
        compose.onNodeWithText(StreamChoiceCopy.SETTINGS).performClick()
        assertEquals(1, sources)
        // Settings covers the page, then the viewer comes back.
        compose.runOnIdle { entry.covered() }
        compose.runOnIdle { entry.back() }
        compose.waitUntil(10_000) {
            shadowOf(Looper.getMainLooper()).idle()
            subscribes == 2
        }
        // Once: coming back again without Settings asks nothing.
        compose.runOnIdle { entry.covered() }
        compose.runOnIdle { entry.back() }
        compose.waitForIdle()
        Thread.sleep(200)
        assertEquals(2, subscribes)
    }
}

/** A navigation entry's lifecycle: covered by Settings it stops, back on top it resumes, and it stays composed. */
internal class Entry : LifecycleOwner {
    private val registry = LifecycleRegistry.createUnsafe(this).apply { currentState = Lifecycle.State.RESUMED }
    override val lifecycle: Lifecycle get() = registry

    fun covered() {
        registry.currentState = Lifecycle.State.CREATED
    }

    fun back() {
        registry.currentState = Lifecycle.State.RESUMED
    }
}
