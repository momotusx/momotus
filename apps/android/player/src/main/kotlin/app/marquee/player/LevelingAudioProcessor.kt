package app.marquee.player

import android.util.Log
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import androidx.media3.common.audio.AudioProcessor.StreamMetadata
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.util.UnstableApi
import app.marquee.design.Sound
import java.nio.ByteBuffer
import kotlin.math.roundToInt

/**
 * Media3's audio chain stage for the viewer's Sound choices (plans/audio-leveling.md): mixes 5.1 and 7.1 down to what
 * the output plays (or to what Speakers says) and levels it. Takes 16-bit PCM only, which is all the default sink hands
 * a processor; it is inactive (the sound passes untouched, bit for bit) when the channels already fit and Leveling is
 * Off, and for any other encoding.
 *
 * The limiter holds the last [Leveler.latency] frames back. The first of that many output frames are dropped and the
 * held tail is flushed at the end of the stream, so the sound is exactly as long as it came and is not shifted.
 */
@OptIn(UnstableApi::class)
internal class LevelingAudioProcessor(
    private val sound: Sound,
    /** The channels the output plays as PCM, 0 when unknown ([OutputLayout.pcmChannels]). */
    private val outputChannels: () -> Int,
) : BaseAudioProcessor() {
    private var leveler: Leveler? = null
    private var inFrame = DoubleArray(0)
    private var outFrame = DoubleArray(0)

    /** Output frames still to drop: the delay line's first, silent ones. */
    private var toDrop = 0

    override fun onConfigure(inputAudioFormat: AudioFormat): AudioFormat {
        leveler = null
        if (inputAudioFormat.encoding != C.ENCODING_PCM_16BIT) return AudioFormat.NOT_SET
        val out = LevelerSpec.outputChannels(inputAudioFormat.channelCount, sound.speakers, outputChannels())
        val made = Leveler(inputAudioFormat.sampleRate, inputAudioFormat.channelCount, out, sound.leveling)
        if (made.outChannels == inputAudioFormat.channelCount && made.latency == 0) return AudioFormat.NOT_SET
        leveler = made
        // The walk reads this line: what was asked, what arrived, what the output plays, what leaves.
        Log.i(
            "MarqueeSound",
            "speakers=${sound.speakers.wire} leveling=${sound.leveling.wire} in=${inputAudioFormat.channelCount} " +
                "output=${outputChannels()} out=${made.outChannels}",
        )
        inFrame = DoubleArray(inputAudioFormat.channelCount)
        outFrame = DoubleArray(made.outChannels)
        return AudioFormat(inputAudioFormat.sampleRate, made.outChannels, C.ENCODING_PCM_16BIT)
    }

    override fun onFlush(streamMetadata: StreamMetadata) {
        leveler?.let {
            it.reset()
            toDrop = it.latency
        }
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        val l = leveler ?: return
        val inCh = inputAudioFormat.channelCount
        val frames = inputBuffer.remaining() / (2 * inCh)
        val out = replaceOutputBuffer((frames * l.outChannels * 2))
        repeat(frames) {
            for (c in 0 until inCh) inFrame[c] = inputBuffer.short.toDouble() / 32768.0
            emit(l, out)
        }
        out.flip()
    }

    override fun onQueueEndOfStream() {
        val l = leveler ?: return
        // Feed silence through the delay line to bring the held tail out.
        val out = replaceOutputBuffer(l.latency * l.outChannels * 2)
        inFrame.fill(0.0)
        repeat(l.latency) { emit(l, out) }
        out.flip()
    }

    override fun onReset() {
        leveler = null
        toDrop = 0
    }

    private fun emit(
        l: Leveler,
        out: ByteBuffer,
    ) {
        l.frame(inFrame, outFrame)
        if (toDrop > 0) {
            toDrop--
            return
        }
        for (c in 0 until l.outChannels) {
            out.putShort(
                (outFrame[c] * 32768.0).roundToInt().coerceIn(-32768, 32767).toShort(),
            )
        }
    }
}
