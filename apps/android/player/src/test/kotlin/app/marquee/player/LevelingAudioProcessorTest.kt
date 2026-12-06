package app.marquee.player

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import androidx.media3.common.audio.AudioProcessor.StreamMetadata
import androidx.media3.common.util.UnstableApi
import app.marquee.design.Leveling
import app.marquee.design.Sound
import app.marquee.design.Speakers
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

@OptIn(UnstableApi::class)
class LevelingAudioProcessorTest {
    private fun pcm(
        channels: Int,
        frames: Int,
        value: (Int, Int) -> Short,
    ): ByteBuffer {
        val buffer = ByteBuffer.allocateDirect(frames * channels * 2).order(ByteOrder.nativeOrder())
        for (n in 0 until frames) for (c in 0 until channels) buffer.putShort(value(n, c))
        buffer.flip()
        return buffer
    }

    private fun drain(p: LevelingAudioProcessor): ShortArray {
        val out = p.output
        return ShortArray(out.remaining() / 2) { out.short }
    }

    private fun processor(
        sound: Sound,
        output: Int = 2,
    ) = LevelingAudioProcessor(sound) { output }

    @Test
    fun `it is inactive when the channels fit and Leveling is Off, and for anything but 16-bit`() {
        val p = processor(Sound())
        assertEquals(AudioFormat.NOT_SET, p.configure(AudioFormat(48000, 2, C.ENCODING_PCM_16BIT)))
        assertFalse(p.isActive)
        val q = processor(Sound(Speakers.Stereo, Leveling.Night))
        assertEquals(AudioFormat.NOT_SET, q.configure(AudioFormat(48000, 6, C.ENCODING_PCM_FLOAT)))
        assertEquals(AudioFormat.NOT_SET, q.configure(AudioFormat(48000, 6, C.ENCODING_AC3)))
    }

    @Test
    fun `5_1 on a stereo output leaves as stereo 16-bit at the same rate`() {
        val p = processor(Sound(), output = 2)
        assertEquals(
            AudioFormat(48000, 2, C.ENCODING_PCM_16BIT),
            p.configure(AudioFormat(48000, 6, C.ENCODING_PCM_16BIT)),
        )
        assertTrue(p.isActive)
    }

    @Test
    fun `an 8-channel output keeps 5_1 as it is`() {
        val p = processor(Sound(), output = 8)
        assertEquals(AudioFormat.NOT_SET, p.configure(AudioFormat(48000, 6, C.ENCODING_PCM_16BIT)))
    }

    @Test
    fun `the sound is exactly as long as it came, with the held tail flushed at the end`() {
        val p = processor(Sound(Speakers.Stereo, Leveling.Off))
        p.configure(AudioFormat(48000, 6, C.ENCODING_PCM_16BIT))
        p.flush(StreamMetadata.DEFAULT)
        val frames = 4800
        var total = 0
        // Three buffers, then the end: the first 240 output frames (the delay line's silence) are dropped.
        repeat(3) {
            p.queueInput(pcm(6, frames / 3) { _, _ -> 1000 })
            total += drain(p).size / 2
        }
        p.queueEndOfStream()
        total += drain(p).size / 2
        assertEquals(frames, total)
        assertTrue(p.isEnded)
    }

    @Test
    fun `a constant 5_1 frame mixes as the ITU matrix once the delay has passed`() {
        val p = processor(Sound(Speakers.Stereo, Leveling.Off))
        p.configure(AudioFormat(48000, 6, C.ENCODING_PCM_16BIT))
        p.flush(StreamMetadata.DEFAULT)
        val level = shortArrayOf(1000, 2000, 3000, 9000, 4000, 5000)
        p.queueInput(pcm(6, 2400) { _, c -> level[c] })
        val out = drain(p)
        val k = Math.sqrt(0.5)
        assertEquals(1000 + k * 3000 + k * 4000, out[out.size - 2].toDouble(), 2.0)
        assertEquals(2000 + k * 3000 + k * 5000, out[out.size - 1].toDouble(), 2.0)
    }
}
