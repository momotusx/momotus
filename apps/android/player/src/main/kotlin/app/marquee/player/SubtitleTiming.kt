package app.marquee.player

import app.marquee.core.StreamChoiceCopy
import app.marquee.core.model.SubtitleTiming
import kotlin.math.abs

/**
 * The delay of the subtitle track that is on, in milliseconds (positive: the words come later). The file's own
 * tracks read it as they draw ([DelayedTextRenderer]), on the playback thread; an addon track through
 * [PlaybackController.addonCues]. Written on the main thread.
 */
class SubtitleDelay {
    @Volatile
    var ms = 0L
        set(value) {
            field = value
            onChange?.invoke()
        }

    /** Told of every change, on the writer's thread: the player wakes the file's renderer with it (PlayerHost). */
    @Volatile
    var onChange: (() -> Unit)? = null
}

/**
 * One subtitle line's applied timing (plans/2026-12-08-subtitle-auto-timing.md 6): a cue at `t` in its file shows at
 * `t * ratio + delayMs`. [delayMs] is the line's offset (the viewer's in this play, else the core's), [ratio] always the
 * snapshot's, [auto] the core's automatic timing of the track. The file's own tracks keep ratio 1 and no [auto].
 */
data class LineTiming(
    val delayMs: Long,
    val ratio: Float = 1f,
    val auto: SubtitleTiming? = null,
) {
    /** The offset Reset returns to: the automatic timing's, else 0. */
    val restMs: Long get() = auto?.offsetMs?.toLong() ?: 0L

    /** The ratio Reset returns to: the automatic timing's, else 1. */
    val restRatio: Float get() = auto?.ratio ?: 1f

    /** At the rest pair, where Reset and a press on the value do nothing, so neither is offered. */
    val atRest: Boolean get() = delayMs == restMs && abs(ratio - restRatio) < 1e-4f

    /** Drawn at its automatic timing: the quiet line under the stepper shows ([timingNote]). */
    val automatic: Boolean get() = auto != null && atRest

    /** The time in the track's own file, in microseconds, whose cues show at [positionMs]. */
    fun cueTimeUs(positionMs: Long): Long = ((positionMs - delayMs) * 1000.0 / ratio).toLong()
}

/** Film's 23.976 frames a second, exactly. */
private const val FILM = 24000.0 / 1001.0

/** The frame-rate conversions the core knows: a subtitle's own rate, named, over the video's. */
private val CONVERSIONS =
    listOf(
        "24" to 24.0 / FILM,
        "23.976" to FILM / 24.0,
        "25" to 25.0 / FILM,
        "23.976" to FILM / 25.0,
        "25" to 25.0 / 24.0,
        "24" to 24.0 / 25.0,
    )

/** The subtitle's own frame rate for a known conversion [ratio] ("25"), null for 1 or a ratio the core never sends. */
fun convertedFrom(ratio: Float): String? = CONVERSIONS.firstOrNull { abs(it.second - ratio) < 1e-4 }?.first

/**
 * The quiet line under the stepper while [timing] is drawn at its automatic timing: "Converted from 25 fps" for a
 * conversion, else "Timing adjusted to this video"; null when it is not (no automatic timing, or the viewer moved it).
 */
fun timingNote(timing: LineTiming): String? {
    if (!timing.automatic) return null
    val fps = convertedFrom(timing.ratio) ?: return StreamChoiceCopy.Bar.TIMING_ADJUSTED
    return StreamChoiceCopy.Bar.CONVERTED_FROM.replace("{fps}", fps)
}

/** What Reset does, for a screen reader: back to the automatic timing when the track has one, else to 0. */
fun resetHint(timing: LineTiming): String =
    with(StreamChoiceCopy.Bar.Names) { if (timing.auto != null) RESETS_TO_AUTOMATIC else RESETS_TO_ZERO }

/** How far one press of the Timing row's minus or plus moves the subtitles, as Stremio's delay steps. */
const val SUBTITLE_STEP_MS = 100L

/** The furthest the subtitles move either way (Kodi's and Nuvio's): room for a cut or an advert. */
const val SUBTITLE_MAX_MS = 60_000L

/**
 * How long minus or plus is held before its repeat interval starts, and the interval (stremio-web subtitleDelay.ts):
 * as its Stepper, the first repeat comes one interval after the wait, at 350 ms.
 */
internal const val HOLD_START_MS = 250L
internal const val HOLD_EVERY_MS = 100L

/**
 * The delay one step from [delayMs] in [direction] (1 later, -1 earlier). A press ([heldMs] null) moves a tenth of a
 * second; a repeat while held moves 0.3 s in the first second of holding, then 0.4, 0.5, and 0.6 s from the third
 * second on. The result snaps to [DELAY_GRID_MS] ([snapDelay]); it stays within [SUBTITLE_MAX_MS].
 */
fun steppedDelay(
    delayMs: Long,
    direction: Int,
    heldMs: Long? = null,
): Long {
    val times = if (heldMs == null) 1 else minOf(heldMs / 1000 + 3, 6)
    return snapDelay(delayMs + direction * SUBTITLE_STEP_MS * times, direction)
}

/** How far one tap of the bar's quick shift moves the subtitles (plans/player-bar.md D2). */
const val QUICK_STEP_MS = 250L

/** The quick shift held: its first repeat comes after this, then one every [QUICK_EVERY_MS] until it is let go (D2). */
const val QUICK_START_MS = 400L
const val QUICK_EVERY_MS = 150L

/** The grid every delay lands on, so the quick shift's 0.25 s and the picker's 0.1 s steps share one (D3). */
const val DELAY_GRID_MS = 50L

/**
 * The delay one quick shift tick from [delayMs] in [direction]: a tap ([heldMs] null) moves 0.25 s; a tick while held
 * moves 0.25 s times the whole seconds held plus one, at most four times, so a 2 s hold moves 4.5 s (D2).
 */
fun quickDelay(
    delayMs: Long,
    direction: Int,
    heldMs: Long? = null,
): Long {
    val times = if (heldMs == null) 1 else minOf(heldMs / 1000 + 1, 4)
    return snapDelay(delayMs + direction * QUICK_STEP_MS * times, direction)
}

/**
 * [moved] on the [DELAY_GRID_MS] grid, short of where it was going as Stremio's step is, so a delay off the grid lands
 * on it at the first press; within [SUBTITLE_MAX_MS].
 */
private fun snapDelay(
    moved: Long,
    direction: Int,
): Long {
    val steps = if (direction > 0) Math.floorDiv(moved, DELAY_GRID_MS) else -Math.floorDiv(-moved, DELAY_GRID_MS)
    return (steps * DELAY_GRID_MS).coerceIn(-SUBTITLE_MAX_MS, SUBTITLE_MAX_MS)
}

/**
 * The line said once a shift settles (D12): "Subtitles 0.25 seconds later", "Subtitles 1.0 seconds earlier",
 * "Subtitles in sync".
 */
fun shiftSaid(delayMs: Long): String =
    when {
        delayMs > 0 -> StreamChoiceCopy.Bar.SAID_LATER.replace("{n}", seconds(delayMs))
        delayMs < 0 -> StreamChoiceCopy.Bar.SAID_EARLIER.replace("{n}", seconds(delayMs))
        else -> StreamChoiceCopy.Bar.SAID_IN_SYNC
    }

/**
 * The shift's value as a screen reader names it: "+0.25 s, subtitles later, press to reset" ("press to reset" only
 * while it is away from its rest ([LineTiming.atRest]), where a press does nothing); on TV "press OK to adjust" at
 * every value.
 */
fun shiftName(
    timing: LineTiming,
    tv: Boolean,
): String {
    val delayMs = timing.delayMs
    val names = StreamChoiceCopy.Bar.Names
    val value =
        when {
            delayMs > 0 -> names.VALUE_LATER
            delayMs < 0 -> names.VALUE_EARLIER
            else -> names.VALUE_IN_SYNC
        }.replace("{value}", delayText(delayMs))
    return when {
        tv -> "$value, ${names.PRESS_OK_TO_ADJUST}"
        !timing.atRest -> "$value, ${names.PRESS_TO_RESET}"
        else -> value
    }
}

/** "+0.25 s", "+0.5 s", "0.0 s", "−1.2 s" (a true minus sign, U+2212): the delay as shown, later being plus (D3). */
fun delayText(delayMs: Long): String {
    val seconds = seconds(delayMs)
    return when {
        delayMs > 0 -> "+$seconds s"
        delayMs < 0 -> "\u2212$seconds s"
        else -> "$seconds s"
    }
}

/** "Plus 0.3 seconds", "0.0 seconds", "Minus 1.2 seconds": what a screen reader says for the Timing row, as on web and Apple. */
fun timingWords(delayMs: Long): String {
    val seconds = seconds(delayMs)
    return when {
        delayMs > 0 -> "Plus $seconds seconds"
        delayMs < 0 -> "Minus $seconds seconds"
        else -> "$seconds seconds"
    }
}

/** The seconds of [delayMs], unsigned, with one decimal or two when the second is not 0: "0.25", "0.5", "1.0". */
private fun seconds(delayMs: Long): String {
    val two = "%.2f".format(java.util.Locale.ROOT, kotlin.math.abs(delayMs) / 1000.0)
    return if (two.endsWith("0")) two.dropLast(1) else two
}
