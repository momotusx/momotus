package app.marquee.player

import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.SystemClock
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MimeTypes
import androidx.media3.common.ParserException
import androidx.media3.common.Player
import androidx.media3.datasource.HttpDataSource
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import java.io.IOException
import java.net.SocketTimeoutException

/**
 * What the player saw, for the core's playback report (plans/telemetry-v2-2026-12-13.md 2.2): a ring of the last 24
 * closed events, each stamped with the attempt of the source it came from, sent with the commands that already cross
 * (`progress` at most every 30 s, `stalled`, `failOver`). Only words from the core's closed lists and buckets; the core
 * takes only the current attempt's events, and none from before the reports switch last turned.
 */
class PlayerTelemetry(
    private val clock: () -> Long = SystemClock::elapsedRealtime,
) {
    private class Event(
        val at: Long,
        val attempt: Long,
        val e: String,
        val n: Int?,
        val w: String?,
    )

    private val ring = ArrayDeque<Event>()
    private var sentAt: Long? = null

    /** For the attempt in [formattedAttempt]: the last `appFormat` word of each kind, and how many were said. */
    private val formatted = HashMap<String, String>()
    private val formattedCount = HashMap<String, Int>()
    private var formattedAttempt: Long? = null

    /**
     * One `appFormat` event, only when [word] differs from the last of its [kind] in this attempt, and at most
     * [MAX_FORMAT_WORDS] of a kind: an adaptive stream switches its height again and again, and would push the
     * failures out of the ring.
     */
    fun addFormat(
        attempt: Long?,
        kind: String,
        word: String,
    ) {
        if (attempt == null) return
        if (attempt != formattedAttempt) {
            formatted.clear()
            formattedCount.clear()
            formattedAttempt = attempt
        }
        val said = formattedCount.getOrDefault(kind, 0)
        if (said >= MAX_FORMAT_WORDS || formatted[kind] == word) return
        formatted[kind] = word
        formattedCount[kind] = said + 1
        add(attempt, "appFormat", w = word)
    }

    private var firstFrameAttempt: Long? = null

    /**
     * The `appFirstFrame` of [attempt], once: Media3 renders a first frame again after every seek and every stall, and
     * each would say a startup bucket counted from the open and push the failures out of the ring.
     */
    fun addFirstFrame(
        attempt: Long?,
        word: String,
    ) {
        if (attempt == null || attempt == firstFrameAttempt) return
        firstFrameAttempt = attempt
        add(attempt, "appFirstFrame", w = word)
    }

    /** One event from the source of [attempt] (none when the item carries no attempt). */
    fun add(
        attempt: Long?,
        e: String,
        n: Int? = null,
        w: String? = null,
    ) {
        if (attempt == null) return
        if (ring.size == MAX_EVENTS) ring.removeFirst()
        ring.addLast(Event(clock(), attempt, e, n?.coerceIn(0, MAX_N), w))
    }

    /** Whether a progress report carries telemetry: at most every [EVERY_MS]. */
    fun due(): Boolean = sentAt.let { it == null || clock() - it >= EVERY_MS }

    /**
     * The `telemetry` of a command for [attempt]: its events, oldest first, with their age, and [env]. The ring empties;
     * another attempt's events go with it. Null with nothing to say.
     */
    fun take(
        attempt: Long?,
        env: JsonObject?,
    ): JsonObject? {
        val now = clock()
        // Another attempt's events, and any too old to place, are not sent.
        val events = ring.filter { it.attempt == attempt && now - it.at <= MAX_AGE_MS }
        ring.clear()
        sentAt = now
        if (attempt == null || (events.isEmpty() && env == null)) return null
        return buildJsonObject {
            put("attempt", attempt)
            putJsonArray("events") {
                for (e in events) {
                    addJsonObject {
                        put("ageMs", (now - e.at).coerceAtLeast(0))
                        put("e", e.e)
                        e.n?.let { put("n", it) }
                        e.w?.let { put("w", it) }
                    }
                }
            }
            if (env != null) put("env", env)
        }
    }

    companion object {
        const val MAX_EVENTS = 24
        const val MAX_FORMAT_WORDS = 4
        const val EVERY_MS = 30_000L
        const val MAX_AGE_MS = 600_000L
        private const val MAX_N = 999
    }
}

/** The player's state as the core's word. */
fun stateWord(state: Int): String =
    when (state) {
        Player.STATE_BUFFERING -> "buffering"
        Player.STATE_READY -> "ready"
        Player.STATE_ENDED -> "ended"
        else -> "idleState"
    }

/** A Media3 error code's class as the core's word (its thousands), with the code within it. */
fun errorWord(code: Int): Pair<String, Int> =
    when (code / 1000) {
        2 -> "network"
        3 -> "parse"
        4 -> "decode"
        5 -> "audio"
        else -> "other"
    } to code % 1000

/** A load error as a closed word, with the HTTP status when there is one. */
fun loadErrorWord(error: IOException): Pair<String, Int?> =
    when {
        error is HttpDataSource.InvalidResponseCodeException -> "http" to error.responseCode
        error is SocketTimeoutException || error.cause is SocketTimeoutException -> "timeout" to null
        error is HttpDataSource.HttpDataSourceException -> "network" to null
        error is ParserException -> "parse" to null
        else -> "other" to null
    }

/** A picture's height as the core's word: sd, h720, h1080, h1440 or h2160. */
fun heightWord(height: Int): String =
    when {
        height < 720 -> "sd"
        height < 1080 -> "h720"
        height < 1440 -> "h1080"
        height < 2160 -> "h1440"
        else -> "h2160"
    }

/** The picture's bit depth as the core's word, or null when the format does not say (or says another). */
fun bitDepthWord(format: Format): String? =
    when (format.colorInfo?.lumaBitdepth) {
        8 -> "eightBit"
        10 -> "tenBit"
        else -> null
    }

/**
 * A video decoder's kind: what the platform says of it when it says (`platform`, API 29 and later), else by its
 * name: platform, FFmpeg and `.sw` decoders are software, others hardware (as DeviceCaps).
 */
fun decoderWord(
    name: String,
    platform: String? = null,
): String {
    if (platform != null) return platform
    val n = name.lowercase()
    val software =
        n.startsWith("omx.google.") ||
            n.startsWith("c2.android.") ||
            n.startsWith("omx.ffmpeg.") ||
            // Vendor software decoders, such as Samsung's `OMX.SEC.avc.sw.dec`.
            ".sw." in n ||
            n.endsWith(".sw")
    return if (software) "software" else "hardware"
}

/** A format's codec as the core's word, or `other`. */
fun codecWord(mime: String?): String =
    when (mime) {
        MimeTypes.VIDEO_H264 -> "h264"
        MimeTypes.VIDEO_H265, MimeTypes.VIDEO_DOLBY_VISION -> "hevc"
        MimeTypes.VIDEO_AV1 -> "av1"
        MimeTypes.VIDEO_VP9 -> "vp9"
        MimeTypes.VIDEO_MPEG2 -> "mpeg2"
        MimeTypes.AUDIO_AAC -> "aac"
        MimeTypes.AUDIO_AC3 -> "ac3"
        MimeTypes.AUDIO_E_AC3, MimeTypes.AUDIO_E_AC3_JOC -> "eac3"
        MimeTypes.AUDIO_DTS, MimeTypes.AUDIO_DTS_HD, MimeTypes.AUDIO_DTS_EXPRESS -> "dts"
        MimeTypes.AUDIO_TRUEHD -> "truehd"
        MimeTypes.AUDIO_OPUS -> "opus"
        MimeTypes.AUDIO_FLAC -> "flac"
        MimeTypes.AUDIO_MPEG -> "mp3"
        else -> "other"
    }

/** Time to the first frame as the core's startup bucket. */
fun startupWord(ms: Long): String =
    when {
        ms < 2_000 -> "under2s"
        ms < 5_000 -> "s2to5"
        ms < 15_000 -> "s5to15"
        else -> "over15s"
    }

/** The last memory trim level as the core's word; null for none. */
fun trimWord(level: Int?): String? =
    when {
        level == null -> null
        level >= ComponentCallbacks2.TRIM_MEMORY_COMPLETE -> "complete"
        level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND -> "background"
        level >= ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN -> "background"
        level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL -> "critical"
        level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW -> "low"
        else -> "moderate"
    }

/** The `env` of a command: buffer ahead, free memory, the last trim and the network, in what the core buckets. */
fun envOf(
    bufferMs: Long,
    memAvailMb: Long?,
    trim: Int?,
    network: String?,
): JsonObject =
    buildJsonObject {
        if (bufferMs != C.TIME_UNSET && bufferMs >= 0) put("bufferMs", bufferMs)
        memAvailMb?.let { put("memAvailMb", it) }
        trimWord(trim)?.let { put("trim", it) }
        network?.let { put("network", it) }
    }

/** The device's state an error report names: free memory in MB, the last trim level, the network as the core's word. */
data class DeviceEnv(
    val memAvailMb: Long? = null,
    val trim: Int? = null,
    /** [SystemClock.elapsedRealtime] when [trim] came. */
    val trimAtMs: Long = 0,
    val network: String? = null,
)

/** Reads [DeviceEnv] and keeps the last memory trim while a play is open; [close] with the play. */
class DeviceWatch(
    private val context: Context,
) : ComponentCallbacks2 {
    @Volatile private var trim: Pair<Int, Long>? = null

    init {
        context.registerComponentCallbacks(this)
    }

    fun read(): DeviceEnv {
        val memory =
            context.getSystemService(ActivityManager::class.java)?.let { manager ->
                ActivityManager.MemoryInfo().also { manager.getMemoryInfo(it) }.availMem / (1024 * 1024)
            }
        val last = trim
        return DeviceEnv(memory, last?.first, last?.second ?: 0, network())
    }

    private fun network(): String? {
        val manager = context.getSystemService(ConnectivityManager::class.java) ?: return null
        val caps = manager.getNetworkCapabilities(manager.activeNetwork) ?: return "none"
        return when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
            else -> "other"
        }
    }

    fun close() = context.unregisterComponentCallbacks(this)

    override fun onTrimMemory(level: Int) {
        trim = level to SystemClock.elapsedRealtime()
    }

    override fun onConfigurationChanged(newConfig: Configuration) = Unit

    @Deprecated("ComponentCallbacks2 still declares it")
    override fun onLowMemory() = Unit
}
