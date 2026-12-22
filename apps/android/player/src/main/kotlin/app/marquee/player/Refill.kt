package app.marquee.player

import android.os.SystemClock
import androidx.media3.common.C
import androidx.media3.common.util.Util
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.LoadControl
import androidx.media3.exoplayer.upstream.DefaultAllocator

/**
 * How much media a stall fills before play goes on: [REBUFFER_MS], and as much again for each stall that began within
 * the last minute of play before it, up to [REFILL_MOST_MS]. A source a little slower than the file otherwise plays a
 * few seconds and stalls again for as long as it lasts (reports of 2026-12-22: 64 stalls in one film).
 */
internal class Refill {
    /** Where play stood at each stall of the last minute of play. */
    private val stalls = ArrayDeque<Long>()
    private var last = C.TIME_UNSET

    /** The stall on now fills to this; the loading screen reads it from the main thread. */
    @Volatile
    var targetMs = REBUFFER_MS
        private set

    /** The stall that began at [beganMs] (the clock), with play at [positionMs]; the same stall counts once. */
    fun stall(
        beganMs: Long,
        positionMs: Long,
    ) {
        if (beganMs == last) return
        last = beganMs
        stalls.removeAll { positionMs - it !in 0..STUTTER_WINDOW_MS }
        stalls += positionMs
        targetMs = (REBUFFER_MS * stalls.size).coerceAtMost(REFILL_MOST_MS)
    }

    /** Another source: its stalls are its own. */
    fun reset() {
        stalls.clear()
        last = C.TIME_UNSET
        targetMs = REBUFFER_MS
    }

    /** Whether play goes on with [bufferedMs] ahead after waiting [waitedMs]: a long wait takes what one stall takes. */
    fun enough(
        bufferedMs: Long,
        waitedMs: Long,
    ): Boolean = bufferedMs >= if (waitedMs >= REFILL_LONGEST_MS) REBUFFER_MS else targetMs
}

/**
 * Media3's load control with [Refill] for a stall. The base waits for [REFILL_MOST_MS], so its own way out stays: a
 * full byte buffer starts whatever it holds.
 */
internal class RefillLoadControl(
    private val refill: Refill,
) : DefaultLoadControl(
        DefaultAllocator(true, C.DEFAULT_BUFFER_SEGMENT_SIZE),
        DEFAULT_MIN_BUFFER_MS,
        DEFAULT_MIN_BUFFER_MS,
        DEFAULT_MAX_BUFFER_MS,
        DEFAULT_MAX_BUFFER_MS,
        START_BUFFER_MS,
        START_BUFFER_MS,
        REFILL_MOST_MS,
        REFILL_MOST_MS,
        DEFAULT_TARGET_BUFFER_BYTES,
        DEFAULT_PRIORITIZE_TIME_OVER_SIZE_THRESHOLDS,
        DEFAULT_PRIORITIZE_TIME_OVER_SIZE_THRESHOLDS,
        DEFAULT_BACK_BUFFER_DURATION_MS,
        DEFAULT_RETAIN_BACK_BUFFER_FROM_KEYFRAME,
    ) {
    /** The source asked about last. A move to the next version sets a new one on a player that is still prepared. */
    private var period: Any? = null

    override fun shouldStartPlayback(parameters: LoadControl.Parameters): Boolean {
        val now = parameters.mediaPeriodId.periodUid
        if (now != period) {
            period = now
            refill.reset()
        }
        val stalled = parameters.rebuffering && parameters.lastRebufferRealtimeMs != C.TIME_UNSET
        if (stalled) refill.stall(parameters.lastRebufferRealtimeMs, Util.usToMs(parameters.playbackPositionUs))
        if (super.shouldStartPlayback(parameters)) return true
        if (!stalled) return false
        val ahead = Util.getPlayoutDurationForMediaDuration(parameters.bufferedDurationUs, parameters.playbackSpeed)
        return refill.enough(
            Util.usToMs(ahead),
            SystemClock.elapsedRealtime() - parameters.lastRebufferRealtimeMs,
        )
    }
}

/** Media held before play goes on after a stall that follows none; the loading screen fills to it. */
internal const val REBUFFER_MS = 3_000

/** The most a stall fills. */
internal const val REFILL_MOST_MS = 9_000

/** A stall this long goes on with [REBUFFER_MS]: well before the core leaves a stalled source, at 30 s. */
internal const val REFILL_LONGEST_MS = 15_000L

/** The play a stall counts toward the next ones' fill in, as in the core's stutter rule. */
private const val STUTTER_WINDOW_MS = 60_000L
