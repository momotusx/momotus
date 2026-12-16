package app.marquee.android

import android.annotation.SuppressLint
import android.content.Context
import android.hardware.display.DisplayManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Build
import android.view.Display
import app.marquee.core.client.CoreLog
import app.marquee.core.client.DeviceCapsParams
import app.marquee.core.model.Network
import java.util.Locale

/** What one decoder can decode, reduced to what the capability mapping needs (testable without a device). */
data class DecoderInfo(
    val mimes: List<String>,
    val hardware: Boolean,
    /** Takes ten-bit HEVC (Main 10, with or without HDR10 metadata). */
    val tenBitHevc: Boolean = false,
    /**
     * Takes ten-bit H.264 (High 10 or above), whether it decodes in hardware or in software. Null: it is an
     * H.264 decoder whose capability query threw, so what it takes is unknown.
     */
    val tenBitH264: Boolean? = false,
)

/** The codec list reduced to what the ranking asks about. A device's codecs never change. */
data class CodecScan(
    val video: List<String>,
    val audio: List<String>,
    val tenBitHevc: Boolean,
    /** Any decoder, in hardware or software, takes H.264 High 10; null when the codec list could not be read. */
    val tenBitH264: Boolean?,
    /** Any decoder for `video/dolby-vision`: without one a Dolby Vision file is not native here. */
    val dolbyVision: Boolean,
)

/**
 * What this device can play, for the `versions` view (plans/core-protocol.md): screen height and
 * HDR types, hardware video decoders, ten-bit HEVC and H.264, audio decoders, audio the receiver
 * takes as passthrough, container formats, and the device language. The ranking uses it to put releases
 * that play directly first and to hide ones that cannot play.
 *
 * Walking the codec list is slow, so [scanCodecs] runs once, off the main thread; [read] is cheap
 * and runs for every Versions view, because the display mode, the receiver and the language can
 * change while a TV process stays cached for days.
 */
object DeviceCaps {
    private val videoMimes =
        mapOf(
            "video/avc" to "h264",
            "video/hevc" to "h265",
            "video/av01" to "av1",
            "video/x-vnd.on2.vp9" to "vp9",
        )

    private val audioMimes =
        mapOf(
            "audio/mp4a-latm" to "aac",
            "audio/ac3" to "ac3",
            "audio/eac3" to "eac3",
            "audio/vnd.dts" to "dts",
            "audio/vnd.dts.hd" to "dts",
            "audio/true-hd" to "true_hd",
            "audio/opus" to "opus",
            "audio/flac" to "flac",
            "audio/mpeg" to "mp3",
            "audio/raw" to "pcm",
        )

    /**
     * Containers Media3's extractors read (MKV, MP4 and fragmented MP4, WebM, MPEG-TS, MOV), HLS
     * playlists (`m3u8`, through media3-exoplayer-hls) and DASH manifests (`mpd`, through
     * media3-exoplayer-dash), both rewritten by the core; anything else needs the fallback engine.
     */
    private val containers = listOf("mkv", "mp4", "m4v", "webm", "ts", "m2ts", "mov", "m3u8", "mpd")

    // Constants from newer releases are compiled in as numbers: an older system never reports them.
    @SuppressLint("InlinedApi")
    private val hdrTypes =
        mapOf(
            Display.HdrCapabilities.HDR_TYPE_DOLBY_VISION to "dolby_vision",
            Display.HdrCapabilities.HDR_TYPE_HDR10 to "hdr10",
            Display.HdrCapabilities.HDR_TYPE_HLG to "hlg",
            Display.HdrCapabilities.HDR_TYPE_HDR10_PLUS to "hdr10_plus",
        )

    @SuppressLint("InlinedApi")
    private val passthroughEncodings =
        mapOf(
            AudioFormat.ENCODING_AC3 to "ac3",
            AudioFormat.ENCODING_E_AC3 to "eac3",
            AudioFormat.ENCODING_DTS to "dts",
            AudioFormat.ENCODING_DTS_HD to "dts_hd",
            AudioFormat.ENCODING_DOLBY_TRUEHD to "true_hd",
            AudioFormat.ENCODING_E_AC3_JOC to "atmos",
        )

    /** Walks the codec list once. A platform that throws on it leaves the baseline: H.264 and PCM. */
    fun scanCodecs(): CodecScan {
        val decoders =
            runCatching { decoders() }
                .onFailure { CoreLog.w("the codec list could not be read: ${CoreLog.describe(it)}") }
                .getOrNull()
        return scan(decoders)
    }

    /**
     * [decoders] null: the list could not be read. The ten-bit H.264 answer is then left out (null), so the core
     * keeps its default; a readable list with no High 10 decoder at all says false. Software decoding of High 10
     * plays on a phone, so a software decoder counts for it, as hardware only does for the video codec list.
     */
    internal fun scan(decoders: List<DecoderInfo>?): CodecScan {
        val all = decoders.orEmpty()
        return CodecScan(
            video = videoDecoders(all),
            audio = audioDecoders(all),
            tenBitHevc = all.any { it.hardware && it.tenBitHevc },
            tenBitH264 = decoders?.let(::anyHigh10),
            dolbyVision = all.any { "video/dolby-vision" in it.mimes },
        )
    }

    /** True when any decoder says High 10, else null when an H.264 query failed, false when every one answered no. */
    internal fun anyHigh10(decoders: List<DecoderInfo>): Boolean? =
        when {
            decoders.any { it.tenBitH264 == true } -> true
            decoders.any { it.tenBitH264 == null } -> null
            else -> false
        }

    fun read(
        context: Context,
        scan: CodecScan,
    ): DeviceCapsParams {
        val display =
            runCatching {
                context.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY)
            }.getOrNull()
        val mode = display?.mode
        return DeviceCapsParams(
            // The shorter side: a phone held upright reports its long edge as the "height".
            displayHeight = mode?.let { minOf(it.physicalWidth, it.physicalHeight) } ?: 1080,
            hdr = withDolbyVision(runCatching { hdrNames(display) }.getOrDefault(emptyList()), scan.dolbyVision),
            decoders = scan.video,
            tenBitHevc = scan.tenBitHevc,
            tenBitH264 = scan.tenBitH264,
            passthrough = runCatching { passthrough(context) }.getOrNull(),
            audioDecoders = scan.audio,
            containers = containers,
            language = deviceLanguage(Locale.getDefault()),
            hasFallbackEngine = false,
            network = network(context),
        )
    }

    /** The default network's type, as the core names it; none, or one it cannot read, is `other`. */
    fun network(context: Context): Network {
        val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return Network.Other
        val caps =
            runCatching { connectivity.getNetworkCapabilities(connectivity.activeNetwork) }.getOrNull()
                ?: return Network.Other
        return networkType(caps::hasTransport)
    }

    /** A network's transports to its type: a VPN reads as the network it runs over. */
    internal fun networkType(has: (Int) -> Boolean): Network =
        when {
            has(NetworkCapabilities.TRANSPORT_ETHERNET) -> Network.Ethernet
            has(NetworkCapabilities.TRANSPORT_WIFI) -> Network.Wifi
            has(NetworkCapabilities.TRANSPORT_CELLULAR) -> Network.Cellular
            else -> Network.Other
        }

    /** When even the scan failed: a 1080p SDR screen, H.264 and PCM, no fallback engine. */
    fun baseline() =
        DeviceCapsParams(
            displayHeight = 1080,
            hdr = emptyList(),
            decoders = listOf("h264"),
            audioDecoders = listOf("aac", "pcm"),
            containers = containers,
            hasFallbackEngine = false,
        )

    /**
     * Video codecs with a hardware decoder: software decoding of 4K on a stick is not playing.
     * H.264 is always listed, because every device plays it and an empty list would hide everything.
     */
    internal fun videoDecoders(all: List<DecoderInfo>): List<String> =
        (videoMimes.filterKeys { mime -> all.any { it.hardware && mime in it.mimes } }.values + "h264").distinct()

    /** Audio codecs with any decoder: software audio decoding is cheap. PCM always plays. */
    internal fun audioDecoders(all: List<DecoderInfo>): List<String> =
        (audioMimes.filterKeys { mime -> all.any { mime in it.mimes } }.values + "pcm").distinct()

    /** A two letter ISO 639-1 code; `iw`, `in` and `ji` (the old Java codes) are mapped to what the core reads. */
    internal fun deviceLanguage(locale: Locale): String? = languageCode(locale)?.takeIf { it.length == 2 }

    /**
     * The locale's language as the core's tags begin, three letters too ("yue"; "fil" the core reads as Tagalog): for
     * the subtitle pickers, which offer it only when the core lists it.
     */
    internal fun languageCode(locale: Locale): String? =
        locale
            .toLanguageTag()
            .substringBefore('-')
            .takeIf { it.length in 2..3 && it != "und" }

    internal fun hdrNames(types: IntArray): List<String> = types.toList().mapNotNull { hdrTypes[it] }.distinct()

    /** The display's HDR types, with Dolby Vision only when a decoder for it exists too. */
    internal fun withDolbyVision(
        names: List<String>,
        dolbyVisionDecoder: Boolean,
    ): List<String> = if (dolbyVisionDecoder) names else names - "dolby_vision"

    internal fun passthroughNames(encodings: Collection<Int>): List<String> =
        encodings.mapNotNull { passthroughEncodings[it] }.distinct()

    @Suppress("DEPRECATION")
    private fun hdrNames(display: Display?): List<String> {
        display ?: return emptyList()
        val types =
            if (Build.VERSION.SDK_INT >= 34) {
                display.mode.supportedHdrTypes
            } else {
                display.hdrCapabilities?.supportedHdrTypes ?: IntArray(0)
            }
        return hdrNames(types)
    }

    private fun decoders(): List<DecoderInfo> =
        MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filterNot { it.isEncoder }.map { info ->
            val mimes = info.supportedTypes.map(String::lowercase)
            DecoderInfo(
                mimes,
                isHardware(info),
                tenBitHevc = "video/hevc" in mimes && takesTenBit(info),
                tenBitH264 = if ("video/avc" in mimes) takesHigh10(info) else false,
            )
        }

    private fun isHardware(info: MediaCodecInfo): Boolean =
        if (Build.VERSION.SDK_INT >= 29) {
            info.isHardwareAccelerated && !info.isSoftwareOnly
        } else {
            val name = info.name.lowercase()
            !name.startsWith("omx.google.") &&
                !name.startsWith("c2.android.") &&
                !name.startsWith("omx.ffmpeg.") &&
                ".sw." !in name &&
                !name.endsWith(".sw")
        }

    @SuppressLint("InlinedApi")
    private fun takesTenBit(info: MediaCodecInfo): Boolean =
        runCatching {
            info.getCapabilitiesForType("video/hevc").profileLevels.any {
                it.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10 ||
                    it.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10 ||
                    it.profile == MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10Plus
            }
        }.getOrDefault(false)

    private fun takesHigh10(info: MediaCodecInfo): Boolean? =
        runCatching {
            info.getCapabilitiesForType("video/avc").profileLevels.any {
                it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh10 ||
                    it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh422 ||
                    it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh444
            }
        }.getOrNull()

    private fun passthrough(context: Context): List<String> {
        val audio = context.getSystemService(AudioManager::class.java) ?: return emptyList()
        if (Build.VERSION.SDK_INT >= 29) {
            val attributes = AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build()
            return passthroughNames(
                passthroughEncodings.keys.filter { encoding ->
                    val format =
                        AudioFormat
                            .Builder()
                            .setEncoding(encoding)
                            .setSampleRate(48_000)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_5POINT1)
                            .build()
                    AudioTrack.isDirectPlaybackSupported(format, attributes)
                },
            )
        }
        // Before Android 10: what the connected outputs list (an HDMI receiver lists its encodings).
        return passthroughNames(audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).flatMap { it.encodings.toList() })
    }
}
