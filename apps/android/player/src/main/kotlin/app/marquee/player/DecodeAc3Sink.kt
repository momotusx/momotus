package app.marquee.player

import androidx.media3.common.Format
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.ForwardingAudioSink
import androidx.media3.exoplayer.mediacodec.MediaCodecUtil

/**
 * The sink for a viewer who asked for Stereo, Mono or Leveling (plans/audio-leveling.md 2.6): AC3 and E-AC3 are not
 * offered for passthrough, so the renderer decodes them here and the [LevelingAudioProcessor] sees the PCM. Only where
 * a decoder exists ([decodes]); without one the track would not play at all, so it keeps its passthrough. TrueHD and
 * DTS keep theirs.
 */
@OptIn(UnstableApi::class)
internal class DecodeAc3Sink(
    sink: AudioSink,
    private val decodes: (String) -> Boolean = ::hasDecoder,
) : ForwardingAudioSink(sink) {
    override fun supportsFormat(format: Format): Boolean = !decoded(format) && super.supportsFormat(format)

    override fun getFormatSupport(format: Format): Int =
        if (decoded(format)) AudioSink.SINK_FORMAT_UNSUPPORTED else super.getFormatSupport(format)

    private fun decoded(format: Format): Boolean {
        val mime = format.sampleMimeType ?: return false
        return mime in PASSTHROUGH_MIMES && decodes(mime)
    }

    companion object {
        val PASSTHROUGH_MIMES = setOf(MimeTypes.AUDIO_AC3, MimeTypes.AUDIO_E_AC3, MimeTypes.AUDIO_E_AC3_JOC)

        /** E-AC3 with Atmos (JOC) decodes as plain E-AC3: the bed plays, the objects do not. */
        fun hasDecoder(mime: String): Boolean =
            try {
                MediaCodecUtil.getDecoderInfo(
                    if (mime ==
                        MimeTypes.AUDIO_E_AC3_JOC
                    ) {
                        MimeTypes.AUDIO_E_AC3
                    } else {
                        mime
                    },
                    false,
                    false,
                ) !=
                    null
            } catch (e: MediaCodecUtil.DecoderQueryException) {
                false
            }
    }
}
