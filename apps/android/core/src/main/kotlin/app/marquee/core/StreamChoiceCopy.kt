package app.marquee.core

import app.marquee.core.model.BlockedReason
import app.marquee.core.model.EmptyKind
import app.marquee.core.model.LearnedChoice
import app.marquee.core.model.Network
import app.marquee.core.model.Prefs
import app.marquee.core.model.ReasonLine
import app.marquee.core.model.SectionQuality
import app.marquee.core.model.SourceFamily
import app.marquee.core.model.SourceKind
import app.marquee.core.model.Speed
import app.marquee.core.model.StreamPrefs
import app.marquee.core.model.SubtitleBackground
import app.marquee.core.model.SubtitleLayout
import app.marquee.core.model.SubtitleLook
import app.marquee.core.model.VersionRow
import app.marquee.core.model.VersionsConditions
import app.marquee.core.model.VersionsSnapshot
import java.util.Locale

/**
 * Smart stream choice words (plans/m13-stream-choice.md 3.7, 3.9, 3.11, 4.4, 4.5), word for word
 * `apps/shared/stream-choice-words.json` (StreamChoiceCopyTest checks every key), as the web's
 * `lib/words.ts` renders them. The rules are the JSON's "about": a line's details are parts joined with
 * ", ", a part shows only when every field it names is known, counts group thousands with a comma,
 * sizes use [Format.bytes], Mbit/s are whole numbers.
 */
object StreamChoiceCopy {
    class LineWords(
        val tone: VersionsCopy.Tone,
        val text: String,
        val details: List<String>,
        /** "Larger than the size you chose": the large line when the user set the limit. */
        val textChosen: String? = null,
        /** "May pause: only a few people are sharing it": the mayPause line when the swarm is small. */
        val textSmallSwarm: String? = null,
        /** The buffer line on mobile data, where it says no minutes. */
        val detailsMobile: List<String>? = null,
    )

    /** A line as shown: its tone, its default words and the details (empty when no part is known). */
    data class Line(
        val tone: VersionsCopy.Tone,
        val text: String,
        val details: String,
    )

    class Choice<T>(
        val label: String,
        val value: T,
    )

    class Setting<T>(
        val label: String,
        val choices: List<Choice<T>>,
        val help: String? = null,
        /** For a value no chip has ("Up to {size}", "{n} people"). */
        val custom: String? = null,
    )

    class UpDown(
        val up: String,
        val down: String,
    ) {
        fun of(up: Boolean) = if (up) this.up else down
    }

    class Answer(
        val label: String,
        val text: String,
        val sizeLimitBytes: Long?,
        val minSeeders: Int,
    )

    private const val GIB = 1L shl 30
    private val ok = VersionsCopy.Tone.Ok
    private val warn = VersionsCopy.Tone.Warn
    private val bad = VersionsCopy.Tone.Bad

    val PLURALS =
        mapOf(
            "playbacks" to ("{n} playback" to "{n} playbacks"),
            "versions" to ("{n} version" to "{n} versions"),
            "people" to ("{n} person" to "{n} people"),
            "languages" to ("{n} language" to "{n} languages"),
        )

    val LINES =
        mapOf(
            "copy" to LineWords(bad, "Recorded in a cinema, low quality", listOf("{quality} copy")),
            "fetch" to LineWords(bad, "Not ready yet, has to download first", listOf("{account} does not have it yet")),
            "stalled" to
                LineWords(
                    bad,
                    "Did not start here last time",
                    listOf("Almost nothing arrived when this device last tried it"),
                ),
            "noPicture" to
                LineWords(
                    bad,
                    "No picture on this device",
                    listOf("Its HEVC video is stored in a form this device cannot show"),
                ),
            "didNotPlay" to
                LineWords(
                    bad,
                    "Did not play on this device",
                    listOf("This device could not decode it when it last tried"),
                ),
            "veryFew" to LineWords(bad, "May not start", listOf("shared by {people}")),
            "otherYear" to LineWords(warn, "May be a different film or show", listOf("The release says {year}")),
            "mayPause" to
                LineWords(
                    warn,
                    "May pause on this connection",
                    listOf("Needs about {need} Mbit/s; this connection gives about {have} ({speedSource})"),
                    textSmallSwarm = "May pause: only a few people are sharing it",
                ),
            "washedOut" to
                LineWords(warn, "Colors may look washed out on this screen", listOf("HDR file, screen without HDR")),
            "large" to
                LineWords(
                    warn,
                    "Large file",
                    listOf("{size}; Momotus prefers files up to {limit}"),
                    textChosen = "Larger than the size you chose",
                ),
            "few" to LineWords(warn, "May start slowly", listOf("shared by {people}")),
            "ready" to LineWords(ok, "Starts right away", listOf("Ready now", "{size}")),
            "quick" to LineWords(ok, "Starts quickly", listOf("shared by {people}", "{size}")),
            "should" to
                LineWords(
                    ok,
                    "Should start quickly",
                    listOf("shared by {people}", "{size}", "may be ready in {account}"),
                ),
            "buffer" to
                LineWords(
                    ok,
                    "Plays without storing the whole file",
                    listOf("shared by {people}", "{size}", "room for about {minutes} min ahead in {budget}"),
                    detailsMobile =
                        listOf(
                            "shared by {people}",
                            "{size}",
                            "keeps only a short stretch ahead on mobile data",
                        ),
                ),
        )

    const val SPEED_MEASURED = "measured from {playbacks}"

    /**
     * By reason: the words and the one action, if any. Shown nowhere since every page reads [EMPTY]; kept until the core
     * stops sending `blocked` and stream-choice-words.json drops it (plans/play-every-version.md Step 3 item 6).
     */
    val BLOCKED =
        mapOf(
            // Said quietly, with no action: an account is set up in Settings only.
            BlockedReason.NeedsAccount to ("Found {versions}, but none plays on this device." to null),
            BlockedReason.NothingPlaysHere to ("Found {versions}, but none plays on this device." to "Show them"),
        )

    /** Why nothing can play, by kind (plans/play-every-version.md 2a): the words and the one action, if any. */
    val EMPTY =
        mapOf(
            EmptyKind.NoSource to ("Add a source in Settings" to "Settings"),
            EmptyKind.Unreachable to ("Can't reach any source" to "Try again"),
            // Said quietly, with no action: an account is set up in Settings only (the owner, 2026-10-23).
            EmptyKind.NeedsAccount to ("None of these plays on this device" to null),
            EmptyKind.KidsNothing to ("There's nothing here for you to watch" to null),
            EmptyKind.NoResults to ("No source has this yet" to null),
            EmptyKind.NothingPlaysHere to ("None of these plays on this device" to "Choose a version"),
            EmptyKind.NotStarted to ("This didn't start" to "Try again"),
        )

    /** Try again, the unreachable and notStarted states' action. */
    val EMPTY_TRY_AGAIN = EMPTY.getValue(EmptyKind.NotStarted).second!!

    /** What each dimmed row of an empty state says in place of its line: why it is dimmed, never how fast it starts. */
    val EMPTY_ROWS =
        mapOf(
            EmptyKind.NeedsAccount to "Won't play here",
            EmptyKind.NothingPlaysHere to "Won't play here",
        )

    /** A dimmed row's line, in the neutral tone (a reason, not a warning); a newer kind reads as nothingPlaysHere's. */
    fun emptyRowLine(kind: EmptyKind): Line =
        Line(VersionsCopy.Tone.Idle, EMPTY_ROWS[kind] ?: EMPTY_ROWS.getValue(EmptyKind.NothingPlaysHere), "")

    /** The action for `playFromDevice`, with the unreachable kind's words. */
    const val PLAY_FROM_DEVICE = "Play from this device"

    const val SHOW_ROWS = "Show them"

    /** Where a source is added, from a page with none. */
    const val SETTINGS = "Settings"

    /** The Versions page's own words ("page"): its status line while the core asks, the section folds, Back. */
    const val FINDING = "Finding versions"
    const val STILL_LOOKING = "Still looking for more versions"
    const val SHOW_ALL = "Show all {n}"
    const val SHOW_FEWER = "Show fewer"
    const val BACK = "Back"

    /** A row's source in plain words, after its size ("2 GB, shared by 412 people"). */
    const val SOURCE_READY = "ready now"
    const val SOURCE_DIRECT = "direct link"
    const val SOURCE_DOWNLOAD = "downloads first"
    const val SOURCE_SHARED = "shared by {people}"

    /** A row's details: its info button's and its screen-reader action's words, and the sheet's title. */
    const val DETAILS = "Details"

    /** The card's kicker, by form. */
    const val BEST_TV = "Best for this TV"
    const val BEST_PHONE = "Best for this phone"

    /** The list's mark on the row that is the card's pick. */
    const val BEST_PICK = "Best pick"

    /** The shortcuts under the card (plans/play-every-version.md 2f), in the core's order. */
    const val SMALLER = "Smaller file"
    const val SHARPER = "Sharper"

    /** The kind chips (plans/plugins-and-marketplace.md 4.2, "kind"): the group's name, each kind's chip, a chip's spoken
     * label, and the card's kicker under a kind; the debrid chip says the core's `debridService` when it names one. */
    const val KIND_LABEL = "Sources"
    const val KIND_ALL = "All"
    val KIND_NAMES =
        mapOf(
            SourceKind.Torrent to "Torrents",
            SourceKind.Direct to "Direct links",
            SourceKind.Debrid to "Debrid",
        )
    const val KIND_SPOKEN = "{kind}, {versions}"
    val KIND_BEST =
        mapOf(
            SourceKind.Torrent to "Best torrent",
            SourceKind.Direct to "Best direct link",
            SourceKind.Debrid to "Best debrid link",
        )
    const val KIND_BEST_SERVICE = "Best on {service}"

    /** The quality sections' titles, by the core's section. */
    val SECTIONS =
        mapOf(
            SectionQuality.Uhd to "4K",
            SectionQuality.Fhd to "1080p",
            SectionQuality.Hd to "720p and below",
            SectionQuality.Other to "Other",
        )

    /** A sheet's close ("Done"), one word on every platform. */
    const val DONE = "Done"

    /** The versions panel's column header (plans/2026-12-18-subtitle-menu-versions-panel.md 2.3.4). */
    object Columns {
        const val FEATURES = "Picture, sound"
        const val SHARED_BY = "Shared by"
        const val STARTS = "Starts"
        const val SIZE = "Size"
    }

    /** A row's Shared by when it has no people count: its kind's word. */
    val BY =
        mapOf(
            SourceKind.Torrent to "Torrent",
            SourceKind.Debrid to "Debrid",
            SourceKind.Direct to "Direct link",
        )

    /** Marks the version playing. */
    const val PLAYING = "Playing"

    /** The size filter's foot under every versions list (2.4.6), its emptied section (2.3.6) and Show them. */
    val LARGER_FOOT = "{n} version over {size} is not listed" to "{n} versions over {size} are not listed"
    val LARGER_EMPTIED = "The {quality} version is over {size}" to "All {n} {quality} versions are over {size}"
    const val LARGER_SHOW = "Show them"

    /** While `showingLarger`: what the foot says instead, and its button (`showLarger` with show false). */
    const val LARGER_SHOWING = "Versions over {size} are listed"
    const val LARGER_HIDE = "Hide them"

    /** "Versions over 10 GB are listed". */
    fun largerShowing(overBytes: Long): String = LARGER_SHOWING.replace("{size}", Format.bytes(overBytes))

    /** The size filter's foot under a versions list (2.4.6): its line, and whether its button hides the larger ones. */
    data class LargerFoot(
        val line: String,
        val hide: Boolean,
    ) {
        val button get() = if (hide) LARGER_HIDE else LARGER_SHOW
    }

    /**
     * What the foot says: what the filter left out with Show them, or while `showingLarger` that the larger ones are
     * listed with Hide them ([cap] the profile's `streams.hideOverBytes`); null with nothing left out, or while
     * listing them with the cap unknown.
     */
    fun largerFoot(
        snapshot: VersionsSnapshot?,
        cap: Long?,
    ): LargerFoot? {
        if (snapshot?.showingLarger == true) return cap?.let { LargerFoot(largerShowing(it), hide = true) }
        val larger = snapshot?.largerHidden?.takeIf { it.count > 0 } ?: return null
        return LargerFoot(largerFoot(larger.count, larger.overBytes), hide = false)
    }

    /** "3 versions over 10 GB are not listed". */
    fun largerFoot(
        n: Int,
        overBytes: Long,
    ): String = (if (n == 1) LARGER_FOOT.first else LARGER_FOOT.second).larger(n, overBytes)

    /** "All 4 4K versions are over 10 GB". */
    fun largerEmptied(
        n: Int,
        quality: String,
        overBytes: Long,
    ): String =
        (if (n == 1) LARGER_EMPTIED.first else LARGER_EMPTIED.second)
            .larger(n, overBytes)
            .replace("{quality}", quality)

    private fun String.larger(
        n: Int,
        overBytes: Long,
    ) = replace("{n}", thousands(n)).replace("{size}", Format.bytes(overBytes))

    /** What the player says while a version starts ("player"), never an addon's name. */
    const val FINDING_BEST = "Finding the best version"
    const val FINDING_CHOSEN = "Finding this version"
    const val CHOOSE_ANOTHER = "Choose another version"
    const val CHOOSE_ANOTHER_SAID = "Still loading. Choose another version is available"

    /** Every start subtitle failed to read (`startSubtitleFailed`): said with no source. */
    const val SUBTITLES_FAILED = "Subtitles could not be loaded"

    /** The subtitle picker's second line (plans/dual-subtitles.md): its switch, rows and options. */
    const val FIRST_LINE = "First line"
    const val SECOND_LINE = "Second line"
    const val SPOKEN_LANGUAGE = "Spoken language"
    const val SPOKEN_NOT_KNOWN = "not known for this video"
    const val ON_FIRST_LINE = "On the first line"
    const val ON_SECOND_LINE = "On the second line"
    const val LAYOUT = "Layout"
    val LAYOUTS =
        mapOf(
            SubtitleLayout.Stacked to "Stacked",
            SubtitleLayout.Split to "Split",
            SubtitleLayout.OneBox to "One box",
        )
    const val ONLY_WHEN_PAUSED = "Only when paused"

    /** An audio track inside the file that names no language: the file's only one, else by its place ("{n}"). */
    const val AUDIO_ONE = "Audio"
    const val AUDIO_NUMBERED = "Audio {n}"

    /** The player bar (plans/player-bar.md): the quick shift, the strips and their Style row ("player.bar"). */
    object Bar {
        const val EARLIER = "Earlier"
        const val LATER = "Later"
        const val RESET = "Reset"
        const val STYLE = "Style"
        const val SIZE = "Size"
        const val POSITION = "Position"
        const val DEFAULT = "Default"
        const val LOWER = "Lower"
        const val HIGHER = "Higher"
        const val BACKGROUND = "Background"

        /**
         * By the profile's `subtitleBackground`. [SubtitleBackground.Unknown] (a newer core's value) reads as Box:
         * `BACKGROUNDS[bg] ?: BACKGROUNDS.getValue(SubtitleBackground.Box)`; never send `Unknown.wire` in a patch.
         */
        val BACKGROUNDS =
            mapOf(
                SubtitleBackground.Box to "Box",
                SubtitleBackground.Outline to "Outline",
                SubtitleBackground.Shadow to "Shadow",
            )

        /** The subtitle strip's first chip. */
        const val OFF = "Off"

        /** The subtitle strip while the core still looks and nothing is listed yet (plans/player-bar.md 7). */
        const val STILL_SEARCHING = "Still searching"
        const val MORE_LANGUAGES = "More languages"

        /**
         * The subtitle strip (plans/subtitle-strip.md): its full list, its states, a file card's words and the quick
         * swap's toast.
         */
        const val ALL_LANGUAGES = "All languages"
        const val NONE_FOUND = "None found"
        const val IN_THE_FILE = "In the file"
        const val FILE_COUNT = "{n} files"
        const val FILE_ONE = "1 file"
        const val LAST_TIME = "{value} last time"

        /**
         * The quiet line under the timing stepper while a track is drawn at its automatic timing
         * (plans/2026-12-08-subtitle-auto-timing.md 6): [CONVERTED_FROM] for a frame-rate conversion, `{fps}` the
         * subtitle's own rate (23.976, 24 or 25), else [TIMING_ADJUSTED]; [USE_ORIGINAL] its action.
         */
        const val TIMING_ADJUSTED = "Timing adjusted to this video"
        const val CONVERTED_FROM = "Converted from {fps} fps"
        const val USE_ORIGINAL = "Use original timing"
        const val SWAP_PLACE = "{language}, {n} of {total}"
        const val SWAP_KEYS = "Up and Down change the file"

        /** The audio strip's way to Versions. */
        const val CHOOSE_VERSION = "Choose a version"
        const val NEXT = "Next"
        const val CLOSE = "Close"

        /** The Background row while the device's caption style decides it (D8). */
        const val SET_BY_DEVICE = "Set by your device's caption settings"

        /** The Position row on an upright phone, where lines sit under the picture (D7). */
        const val SIDEWAYS_ONLY = "Applies with the phone sideways"

        /** Said once a shift settles (D12); `{n}` is the value in seconds, without a sign. */
        const val SAID_LATER = "Subtitles {n} seconds later"
        const val SAID_EARLIER = "Subtitles {n} seconds earlier"
        const val SAID_IN_SYNC = "Subtitles in sync"

        /** Size's and Position's value, `{n}` a whole number (Size its scale, 130%); Position at 8 shows [DEFAULT]. */
        const val PERCENT = "{n}%"

        /**
         * What screen readers say (plans/player-bar.md section 8). `{episode}` is the episode as the bar shows it;
         * `{value}` the shift's visible text, then ", " and [PRESS_TO_RESET] only while the value is away from its rest
         * (the track's automatic timing, else 0; at the rest the press does nothing); on TV ", " and
         * [PRESS_OK_TO_ADJUST] at every value. [RESETS_TO_AUTOMATIC] or [RESETS_TO_ZERO] is Reset's hint, by whether
         * the track has an automatic timing. [SMALLER] and [LARGER] are Size's minus and plus.
         */
        object Names {
            const val AUDIO = "Audio"
            const val SPEED = "Speed"
            const val VERSIONS = "Versions"
            const val SUBTITLES = "Subtitles"
            const val EPISODES = "Episodes"
            const val NEXT_EPISODE = "Next episode, {episode}"
            const val FULL_SCREEN = "Full screen"
            const val EXIT_FULL_SCREEN = "Exit full screen"
            const val TIMING = "Subtitle timing"
            const val EARLIER = "Subtitles earlier"
            const val LATER = "Subtitles later"
            const val VALUE_LATER = "{value}, subtitles later"
            const val VALUE_EARLIER = "{value}, subtitles earlier"
            const val VALUE_IN_SYNC = "{value}, subtitles in sync"
            const val PRESS_TO_RESET = "press to reset"
            const val RESETS_TO_AUTOMATIC = "Resets to the automatic timing"
            const val RESETS_TO_ZERO = "Resets to 0.0 seconds"
            const val PRESS_OK_TO_ADJUST = "press OK to adjust"
            const val SMALLER = "Smaller"
            const val LARGER = "Larger"
            const val SUBTITLE_LANGUAGE = "Subtitle language"
            const val FILES = "{language} files"
            const val AUDIO_TRACK = "Audio track"

            /** Style's state where the platform has no expanded state of its own (Apple). */
            const val EXPANDED = "Expanded"
            const val COLLAPSED = "Collapsed"
        }
    }

    /**
     * A subtitle source that gave nothing this time, by the note's problem ("other" for a newer core's): the same
     * lines whichever source it was, never its name (the owner's rule).
     */
    val SUBTITLE_NOTES =
        mapOf(
            "unreachable" to "A subtitle source did not answer. Try its subtitles again in a moment.",
            "blocked" to "A subtitle source is turning requests away. Momotus will try again in a few minutes.",
            "changed" to "A subtitle source changed its pages, so Momotus cannot read them. An update will fix this.",
            "trackFailed" to "This subtitle could not be read.",
            "other" to "Some subtitles did not load.",
        )

    /** The subtitle menu the Subtitles pill opens (plans/2026-12-18-subtitle-menu-versions-panel.md 2.2). */
    object Menu {
        const val SEARCH = "Search {languages}"
        const val CLEAR_SEARCH = "Clear the search"
        const val NO_MATCH = "No language matches"
        const val STILL_LOOKING = "Still looking for subtitles"
        const val NONE = "No subtitles for this title"
        const val ALL_OPTIONS = "All subtitle options"

        /** A file's badges, in the order they show. */
        object Badges {
            const val MATCHES_FILE = "Matches this file"
            const val SAME_GROUP = "Same release group"
            const val SAME_SOURCE = "Same source, {family}"
            const val TIMING_ADJUSTED = "Timing adjusted"
            const val CONVERTED_FROM = "Converted from {fps} fps"
            const val HEARING_IMPAIRED = "Hard of hearing"
            const val FORCED = "Forced"
        }

        /** A source family's word, by `SubtitleTrack.sameSource`. */
        val FAMILIES =
            mapOf(
                SourceFamily.Web to "WEB",
                SourceFamily.Disc to "BluRay",
                SourceFamily.Dvd to "DVD",
                SourceFamily.Screener to "Screener",
                SourceFamily.Cam to "Cam",
                SourceFamily.Telesync to "Telesync",
            )

        /** "Search 5 languages". */
        fun search(languages: Int) = SEARCH.replace("{languages}", counted("languages", languages))
    }

    /** Settings' Subtitle look (2.6): each look's name and its one line, by `subtitleLook`. */
    object Looks {
        const val TITLE = "Subtitle look"
        val ALL =
            mapOf(
                SubtitleLook.Standard to ("Default" to "White letters with a soft shadow, no box"),
                SubtitleLook.Classic to ("Classic" to "A dark box behind each line"),
                SubtitleLook.CleanEdge to ("Clean edge" to "A thin black edge around white letters"),
                SubtitleLook.SoftBox to ("Soft box" to "Both lines in one rounded box"),
                SubtitleLook.Bars to ("Broadcast bars" to "A solid black bar behind each line"),
                SubtitleLook.Yellow to ("Yellow" to "Pale yellow with a heavy black edge"),
                SubtitleLook.System to ("System font" to "This device's own font, sitting lower"),
                SubtitleLook.Large to ("Large" to "The biggest letters, over a soft dark floor"),
                SubtitleLook.Serif to ("Cinema serif" to "A book serif in warm white"),
                SubtitleLook.Glass to ("Glass" to "Each line on a rounded glass pill"),
                SubtitleLook.Band to ("Black band" to "In the film's lower black band when it has one"),
                SubtitleLook.Mono to ("Mono" to "A typewriter face in a tight dark block"),
            )

        /** The cue every preview draws in each look over the still. */
        const val SAMPLE = "Just admit it."

        /** The preview still's attribution, said in About beside the other licences. */
        const val CREDIT = "Picture: Tears of Steel, (CC) Blender Foundation, mango.blender.org, CC BY 3.0"
    }

    /** "Show all 12". */
    fun showAll(n: Int): String = SHOW_ALL.replace("{n}", "$n")

    val LEARNED =
        mapOf(
            LearnedChoice.Size to
                UpDown(
                    "On {device} you often picked bigger files, so Momotus now picks files up to {limit}.",
                    "On {device} you often picked smaller files, so Momotus now picks files up to {limit}.",
                ),
            LearnedChoice.Height to
                UpDown(
                    "On {device} you often picked sharper versions, so Momotus now picks up to {height}.",
                    "On {device} you often picked lower resolutions, so Momotus now picks up to {height}.",
                ),
            LearnedChoice.Ready to
                UpDown(
                    "On {device} you often picked files ready on your streaming service, so Momotus now prefers them.",
                    "On {device} you often picked torrents over ready files, so Momotus now treats them like the rest.",
                ),
            LearnedChoice.Hdr to
                UpDown(
                    "On {device} you often picked HDR versions, so Momotus now prefers HDR.",
                    "On {device} you often picked versions without HDR, so Momotus now leaves HDR off.",
                ),
        )
    const val UNDO = "Undo"
    val SETTINGS_LINES =
        mapOf(
            LearnedChoice.Size to
                UpDown("On {screens} you often picked bigger files.", "On {screens} you often picked smaller files."),
            LearnedChoice.Height to
                UpDown(
                    "On {screens} you often picked sharper versions.",
                    "On {screens} you often picked lower resolutions.",
                ),
            LearnedChoice.Ready to
                UpDown(
                    "On {screens} you often picked files ready on your streaming service.",
                    "On {screens} you often picked torrents over ready files.",
                ),
            LearnedChoice.Hdr to
                UpDown(
                    "On {screens} you often picked HDR versions.",
                    "On {screens} you often picked versions without HDR.",
                ),
        )
    val LEARNED_SCREENS =
        mapOf(
            2160 to "4K screens",
            1080 to "1080p screens",
            720 to "720p screens",
            480 to "SD screens",
        )

    const val QUESTION_TITLE = "How should Momotus pick what to play?"
    const val QUESTION_LEAD = "You can change this later in Settings, under Stream choice."
    val FAST = Answer("Start fast", "Smaller files that many people share. Starts in seconds.", 5 * GIB, 50)
    val BEST = Answer("Best quality", "The best version your screen and connection can play.", null, 20)
    const val SKIP = "Skip"

    /** What Skip means: the defaults are Start fast's, so Skip writes nothing. */
    const val SKIP_MEANS = "fast"

    const val TITLE = "Stream choice"
    const val LEDE =
        "How Momotus picks the version to play, and which versions the list shows. " +
            "A version left out is one press away."
    const val SUMMARY = "{size}, shared by at least {people}"
    val SIZE =
        Setting(
            "File size",
            listOf(
                Choice("Up to 2 GB", 2 * GIB),
                Choice("Up to 5 GB", 5 * GIB),
                Choice("Up to 10 GB", 10 * GIB),
                Choice("Up to 20 GB", 20 * GIB),
                Choice<Long?>("Any size", null),
            ),
            custom = "Up to {size}",
        )

    /** The switch under File size (2.4.7): help names the cap in use (`hideOverBytes`), anySize while there is none. */
    object HideLarger {
        const val LABEL = "Leave larger files out of the list"
        const val HELP = "Versions over {size} are left out of the list."
        const val ANY_SIZE = "Any size: nothing is left out."

        /** The help line under the switch for the cap in use, null at Any size. */
        fun help(hideOverBytes: Long?) = hideOverBytes?.let { HELP.replace("{size}", Format.bytes(it)) } ?: ANY_SIZE
    }

    val SEEDERS =
        Setting(
            "Shared by at least",
            listOf(
                Choice("10 people", 10),
                Choice("20 people", 20),
                Choice("50 people", 50),
                Choice("100 people", 100),
            ),
            help = "Files shared by more people start faster.",
            custom = "{n} people",
        )
    val RESOLUTION =
        Setting("Resolution", listOf(Choice<Int?>("This screen's", null), Choice("1080p", 1080), Choice("720p", 720)))
    val HDR = Setting("HDR", listOf(Choice("Use it when the screen shows it", true), Choice("Off", false)))
    val READY =
        Setting(
            "Streaming service",
            listOf(
                Choice("Prefer files that are ready on your account", true),
                Choice("Treat them like the rest", false),
            ),
        )

    /** The Streaming service row shows only with an account. */
    const val READY_ONLY_WITH_ACCOUNT = true
    const val AUDIO = "Audio language"
    const val AUDIO_HELP = "Listed in the order you turn them on; the first one wins."
    val LEARN = Setting("Learn from my picks", listOf(Choice("On", true), Choice("Off", false)))
    const val FORGET = "Forget what was learned"
    const val DEVICE = "This device"
    const val MEASURE_AGAIN = "Measure again"
    const val MEASURING = "Measuring at the next playback"

    /** The Versions state `nobodySharing`, on the list and the recommended card. */
    const val NOBODY_SHARING = "Almost nobody is sharing this right now"
    const val NOBODY_SHARING_DETAILS = "Every version has one seeder or none at the moment, so it may not start."

    const val HEADER = "{device}: {conditions}"
    val DEVICES = mapOf("tv" to "this TV", "desktop" to "this computer", "phone" to "this phone")
    val SCREENS = mapOf(2160 to "4K", 1080 to "1080p", 720 to "720p", 480 to "SD")
    const val SCREEN_HDR = "{screen} HDR"
    const val SPEED = "about {mbps} Mbit/s on {network}"
    val NETWORKS =
        mapOf(
            Network.Wifi to "Wi-Fi",
            Network.Ethernet to "Ethernet",
            Network.Cellular to "mobile data",
            Network.Other to "this network",
        )

    // The rules

    /** Fills `{name}` fields; null when one is unknown, so the part is left out. */
    private fun part(
        line: String,
        fields: Map<String, Any?>,
    ): String? {
        var known = true
        val text =
            Regex("\\{(\\w+)\\}").replace(line) { m ->
                val v = fields[m.groupValues[1]]
                if (v == null) known = false
                v?.toString().orEmpty()
            }
        return text.takeIf { known }
    }

    private fun capital(s: String) = s.replaceFirstChar { it.uppercaseChar() }

    private fun thousands(n: Int) = String.format(Locale.US, "%,d", n)

    /** "1 person", "1,204 people". */
    fun counted(
        what: String,
        n: Int,
    ): String {
        val (one, many) = PLURALS.getValue(what)
        return (if (n == 1) one else many).replace("{n}", thousands(n))
    }

    private fun whole(mbps: Float) = Math.round(mbps.toDouble())

    /** The viewer's streaming service, said as their account and never by its name, as no addon is named. */
    private fun account(service: String?) = service?.let { "your account" }

    private fun fields(l: ReasonLine): Pair<String, Map<String, Any?>> =
        when (l) {
            is ReasonLine.Copy -> {
                "copy" to mapOf("quality" to l.quality)
            }

            is ReasonLine.Fetch -> {
                "fetch" to mapOf("account" to account(l.service))
            }

            ReasonLine.Stalled -> {
                "stalled" to emptyMap()
            }

            ReasonLine.NoPicture -> {
                "noPicture" to emptyMap()
            }

            ReasonLine.DidNotPlay -> {
                "didNotPlay" to emptyMap()
            }

            is ReasonLine.VeryFew -> {
                "veryFew" to mapOf("people" to counted("people", l.seeders))
            }

            is ReasonLine.OtherYear -> {
                "otherYear" to mapOf("year" to l.year)
            }

            is ReasonLine.MayPause -> {
                // A speed is said only once a playback measured it; before that the details are left out.
                val playbacks = if (l.samples > 0) counted("playbacks", l.samples) else null
                val source = playbacks?.let { SPEED_MEASURED.replace("{playbacks}", it) }
                "mayPause" to mapOf("need" to whole(l.needMbps), "have" to whole(l.haveMbps), "speedSource" to source)
            }

            ReasonLine.WashedOut -> {
                "washedOut" to emptyMap()
            }

            is ReasonLine.Large -> {
                "large" to mapOf("size" to Format.bytes(l.sizeBytes), "limit" to Format.bytes(l.limitBytes))
            }

            is ReasonLine.Few -> {
                "few" to mapOf("people" to counted("people", l.seeders))
            }

            is ReasonLine.Ready -> {
                "ready" to mapOf("size" to l.sizeBytes?.let(Format::bytes))
            }

            is ReasonLine.Quick -> {
                "quick" to
                    mapOf(
                        "people" to l.seeders?.let { counted("people", it) },
                        "size" to l.sizeBytes?.let(Format::bytes),
                    )
            }

            is ReasonLine.Should -> {
                "should" to
                    mapOf(
                        "people" to l.seeders?.let { counted("people", it) },
                        "size" to l.sizeBytes?.let(Format::bytes),
                        "account" to account(l.service),
                    )
            }

            is ReasonLine.Buffer -> {
                "buffer" to
                    mapOf(
                        "people" to l.seeders?.let { counted("people", it) },
                        "size" to l.sizeBytes?.let(Format::bytes),
                        "minutes" to l.aheadMin,
                        "budget" to Format.bytes(l.budgetBytes),
                    )
            }
        }

    /**
     * A version's line: the tone, the default text, and the details shown on focus (TV) or in the opened
     * row (phone). A large file says "Larger than the size you chose" when the user set the limit; a version
     * that may pause because few people share it says so; a window on mobile data says it keeps only a short
     * stretch ahead instead of its minutes.
     */
    fun line(l: ReasonLine): Line {
        val w = LINES.getValue(fields(l).first)
        val text =
            when {
                l is ReasonLine.Large && l.chosen -> w.textChosen ?: w.text
                l is ReasonLine.MayPause && l.smallSwarm -> w.textSmallSwarm ?: w.text
                else -> w.text
            }
        return Line(w.tone, text, capital(parts(l).joinToString(", ")))
    }

    /** A line's details as its parts, each filled, before they are joined: "shared by 89 people", "4 GB". */
    fun parts(l: ReasonLine): List<String> {
        val (kind, f) = fields(l)
        val w = LINES.getValue(kind)
        val details = if (l is ReasonLine.Buffer && l.aheadMin == null) w.detailsMobile ?: w.details else w.details
        return details.mapNotNull { part(it, f) }
    }

    /** Why nothing can play, in the core's words; a kind from a newer core reads as noResults, the plainest. */
    fun emptyLine(kind: EmptyKind): String = (EMPTY[kind] ?: EMPTY.getValue(EmptyKind.NoResults)).first

    /**
     * A version row's line: the core's "On this device" where this device holds the start of the version last
     * played (plans/player-polish.md 2b), with the line's details kept for focus; else its [line].
     */
    fun rowLine(row: VersionRow): Line {
        val line = line(row.line)
        return row.onDevice?.let { Line(VersionsCopy.Tone.Ok, it, line.details) } ?: line
    }

    /** The speed that decides here: HTTP with a streaming service account or without the engine, else the engine's. */
    fun speedFor(
        http: Speed,
        p2p: Speed,
        engine: Boolean,
        account: Boolean,
    ): Speed = if (account || !engine) http else p2p

    private fun screenWord(screenClass: Int) = SCREENS[screenClass] ?: "${screenClass}p"

    /** "4K HDR, about 42 Mbit/s on Wi-Fi": the screen and the connection, never the disk (plans/no-space-warnings.md). */
    fun conditionsLine(
        screenClass: Int,
        hdr: Boolean,
        network: Network,
        speed: Speed,
    ): String {
        val screen = screenWord(screenClass)
        val net = NETWORKS[network] ?: NETWORKS.getValue(Network.Other)
        // A speed only once a playback measured it; before that the network alone.
        val measured = speed.samples > 0
        val said = if (measured) SPEED.replace("{mbps}", "${whole(speed.mbps)}").replace("{network}", net) else net
        return listOf(if (hdr) SCREEN_HDR.replace("{screen}", screen) else screen, said).joinToString(", ")
    }

    /** "this TV" or "this phone". */
    fun deviceName(tv: Boolean) = DEVICES.getValue(if (tv) "tv" else "phone")

    /** The Versions header from the conditions the ranking read: "This TV: 4K HDR, about 42 Mbit/s on Wi-Fi". */
    fun header(
        tv: Boolean,
        c: VersionsConditions,
    ): String =
        capital(
            HEADER.replace("{device}", deviceName(tv)).replace(
                "{conditions}",
                conditionsLine(
                    c.screenClass,
                    c.hdr,
                    c.network,
                    speedFor(c.http, c.p2p, c.engine, c.account),
                ),
            ),
        )

    /**
     * The one-time note on Versions (3.9) with the preferences now in effect: "On this TV you often picked
     * bigger files, so Marquee now picks files up to 10 GB." Null when the change names no number.
     */
    fun learnedNote(
        choice: LearnedChoice,
        up: Boolean,
        tv: Boolean,
        prefs: StreamPrefs,
    ): String? {
        val words = LEARNED[choice] ?: return null
        val fields =
            mapOf(
                "device" to deviceName(tv),
                "limit" to prefs.sizeLimitBytes?.let(Format::bytes),
                "height" to prefs.maxHeight?.let(::screenWord),
            )
        return part(words.of(up), fields)
    }

    /** One thing the picks taught, for Settings, with what Undo sends. */
    data class LearnedRow(
        val screenClass: Int,
        val choice: LearnedChoice,
        val up: Boolean,
        val text: String,
    )

    private val CHOICES = listOf(LearnedChoice.Size, LearnedChoice.Height, LearnedChoice.Ready, LearnedChoice.Hdr)

    // Largest screen first.
    private fun classes(p: Prefs) =
        listOf(
            2160 to p.learned.uhd,
            1080 to p.learned.fhd,
            720 to p.learned.hd,
            480 to p.learned.sd,
        )

    private fun count(
        l: app.marquee.core.model.Learned,
        choice: LearnedChoice,
    ) = when (choice) {
        LearnedChoice.Size -> l.size
        LearnedChoice.Height -> l.height
        LearnedChoice.Ready -> l.ready
        LearnedChoice.Hdr -> l.hdr
        LearnedChoice.Unknown -> 0
    }

    /**
     * Each choice at 3 or more either way, by screen class, unless undone or forgotten (a class stamped
     * with an older epoch reads as zero): largest screens first, then size, height, ready, HDR.
     */
    fun learnedRows(p: Prefs): List<LearnedRow> =
        classes(p).flatMap { (cls, l) ->
            if (l.epoch < p.learnedEpoch) return@flatMap emptyList()
            CHOICES.filter { Math.abs(count(l, it)) >= 3 && it !in l.muted }.map { choice ->
                val up = count(l, choice) > 0
                val text = SETTINGS_LINES.getValue(choice).of(up).replace("{screens}", LEARNED_SCREENS.getValue(cls))
                LearnedRow(cls, choice, up, text)
            }
        }

    /** Anything learned that Forget would clear. */
    fun anyLearned(p: Prefs): Boolean =
        classes(p).any { (_, l) -> l.epoch >= p.learnedEpoch && CHOICES.any { count(l, it) != 0 } }

    /** "Up to 5 GB, shared by at least 50 people": the Settings row's line. */
    fun summary(s: StreamPrefs): String {
        val size =
            SIZE.choices.firstOrNull { it.value == s.sizeLimitBytes }?.label
                ?: SIZE.custom!!.replace("{size}", Format.bytes(s.sizeLimitBytes ?: 0))
        val people =
            SEEDERS.choices.firstOrNull { it.value == s.minSeeders }?.label
                ?: SEEDERS.custom!!.replace("{n}", thousands(s.minSeeders))
        return SUMMARY.replace("{size}", size).replace("{people}", people)
    }

    /** `displayHeight` to the core's screen class (3.3): a 1440 phone is 1080. */
    fun screenClass(lines: Int) =
        when {
            lines >= 2000 -> 2160
            lines >= 1000 -> 1080
            lines >= 700 -> 720
            else -> 480
        }
}
