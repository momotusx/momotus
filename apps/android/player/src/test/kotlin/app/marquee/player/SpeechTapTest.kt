package app.marquee.player

import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MimeTypes
import androidx.media3.exoplayer.audio.AudioSink
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.float
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Test
import java.io.File
import java.lang.reflect.Proxy
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.sin
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** The audio tap for subtitle timing (plans/2026-12-11-subtitle-timing-v2.md decisions 11, 14 and 17). */
class SpeechTapTest {
    @Test
    fun `the downmix is ffmpeg's mono mix for 16-bit output`() {
        assertContentEquals(floatArrayOf(0.5f, 0.5f), downmixWeights(2))
        val surround = downmixWeights(6)
        val h = 0.70710677f
        val sum = 2 * h + 1 + 1
        listOf(h, h, 1f, 0f, 0.5f, 0.5f).forEachIndexed { c, w -> assertEquals(w / sum, surround[c], 1e-6f) }
        assertEquals(1f, downmixWeights(8).sum(), 1e-6f)
        assertContentEquals(floatArrayOf(1f), downmixWeights(1))
    }

    @Test
    fun `every PCM encoding reads as a sample from -1 to 1`() {
        fun le(vararg b: Int) = ByteArray(b.size) { b[it].toByte() }
        assertEquals(-0.5f, sampleAt(le(0x00, 0xc0), 0, C.ENCODING_PCM_16BIT))
        assertEquals(0.5f, sampleAt(le(0x00, 0x00, 0x40), 0, C.ENCODING_PCM_24BIT))
        assertEquals(-1f, sampleAt(le(0, 0, 0, 0x80), 0, C.ENCODING_PCM_32BIT))
        assertEquals(0.25f, sampleAt(le(0xa0), 0, C.ENCODING_PCM_8BIT))
        val float =
            ByteBuffer
                .allocate(4)
                .order(ByteOrder.LITTLE_ENDIAN)
                .putFloat(-0.75f)
                .array()
        assertEquals(-0.75f, sampleAt(float, 0, C.ENCODING_PCM_FLOAT))
        assertEquals(0, bytesPerSample(C.ENCODING_PCM_16BIT_BIG_ENDIAN), "big-endian PCM is not tapped")
    }

    /** The shared resampler vector: ffmpeg's output, made by apps/android/scripts/speech-vectors.ts. */
    private val vector =
        Json
            .parseToJsonElement(
                File("../../shared/fixtures/speech-resample.json").readText(),
            ).jsonObject

    private fun JsonElement.floats() = jsonArray.map { it.jsonPrimitive.float }.toFloatArray()

    private fun JsonElement.shorts() = jsonArray.map { it.jsonPrimitive.int.toShort() }.toShortArray()

    @Test
    fun `the resampler matches ffmpeg's vector`() {
        for (rate in listOf(48_000, 44_100)) {
            val case = vector["$rate"]!!.jsonObject
            val input = case["input"]!!.floats()
            val want = case["output"]!!.shorts()
            // In uneven pieces, as buffers come.
            val resampler = Resampler(rate)
            val got = ArrayList<Short>()
            var at = 0
            for (piece in generateSequence(1) { it * 3 % 997 + 1 }) {
                if (at >= input.size) break
                val n = minOf(piece, input.size - at)
                val out = FloatArray(resampler.most(n))
                val k = resampler.push(input.copyOfRange(at, at + n), n, out)
                for (i in 0 until k) got += toS16(out[i])
                at += n
            }
            assertTrue(got.size >= want.size - 40, "$rate: ${got.size} of ${want.size}")
            // ffmpeg mirrors the input before its start; a tap counts silence there, which differs over 1 ms.
            val worst = (16 until got.size).maxOf { abs(got[it] - want[it]) }
            assertTrue(worst <= 2, "$rate: off by $worst")
        }
    }

    @Test
    fun `the downmix matches ffmpeg's mono mix`() {
        for (case in vector["downmix"]!!.jsonArray.map { it.jsonObject }) {
            val channels = case["channels"]!!.jsonPrimitive.int
            val input = case["input"]!!.shorts()
            val want = case["output"]!!.shorts()
            val weights = downmixWeights(channels)
            val got =
                ShortArray(input.size / channels) { f ->
                    toS16((0 until channels).sumOf { c -> input[f * channels + c] / 32_768.0 * weights[c] }.toFloat())
                }
            val worst = got.indices.maxOf { abs(got[it] - want[it]) }
            assertTrue(worst <= 1, "${case["layout"]}: off by $worst")
        }
    }

    @Test
    fun `an epoch is said before its chunks, which follow the samples`() {
        val (tap, ops) = listening()
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(pcm(48_000, 2))
        // The renderer's times carry the stream offset; media time does not.
        sink.setOutputStreamOffsetUs(OFFSET)
        play(sink, 48_000, 2, fromUs = 60_000_000, seconds = 2.5, offsetUs = OFFSET)
        tap.drain()
        assertTrue(ops.first() is SpeechOp.Reset, "the reset comes first")
        val first = ops.first().gen
        assertEquals(listOf(60_000L, 61_000L), chunks(ops).map { it.atMs })
        assertTrue(chunks(ops).all { it.gen == first && it.pcm.size == SPEECH_RATE && it.track == "1:0" })

        // A seek: a new epoch, said at once, its chunks stamped from the new place.
        ops.clear()
        sink.flush()
        tap.bump()
        tap.drain()
        val second = (ops.single() as SpeechOp.Reset).gen
        assertTrue(second > first)
        play(sink, 48_000, 2, fromUs = 600_000_000, seconds = 1.2, offsetUs = OFFSET)
        tap.drain()
        assertEquals(listOf(600_000L), chunks(ops).map { it.atMs })
        assertTrue(chunks(ops).all { it.gen == second })
    }

    @Test
    fun `buffers queued before a change never count, and a jump within an epoch starts another`() {
        val (tap, ops) = listening()
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(pcm(44_100, 2))
        play(sink, 44_100, 2, fromUs = 0, seconds = 1.5)
        // Paused before the worker drained: what was queued is of the old epoch.
        tap.bump()
        tap.drain()
        assertEquals(1, ops.size)
        assertEquals(SpeechOp.Reset::class, ops.single()::class)
        ops.clear()
        play(sink, 44_100, 2, fromUs = 10_000_000, seconds = 0.5)
        // 400 ms further than the samples say, with no change told.
        play(sink, 44_100, 2, fromUs = 10_900_000, seconds = 1.2)
        tap.drain()
        val resets = ops.filterIsInstance<SpeechOp.Reset>()
        assertEquals(1, resets.size, "$ops")
        assertEquals(listOf(10_900L), chunks(ops).map { it.atMs })
        assertEquals(resets.last().gen, chunks(ops).single().gen)
    }

    @Test
    fun `nothing is copied or sent while the core does not listen`() {
        val (tap, ops) = listening()
        tap.listen = false
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(pcm(48_000, 2))
        play(sink, 48_000, 2, fromUs = 0, seconds = 1.5)
        tap.drain()
        assertTrue(ops.isEmpty())
        tap.listen = true
        tap.drain()
        assertEquals(SpeechOp.Reset::class, ops.single()::class, "listening again starts an epoch")
    }

    @Test
    fun `a full ring drops buffers and leaves the sink's bytes in place`() {
        val (tap, ops) = listening(ringBytes = 16_384)
        val seen = mutableListOf<Int>()
        val sink = SpeechSink(sinkThatTakesAll(seen), tap)
        sink.configure(pcm(48_000, 2))
        val buffer = tone(1_024, 48_000, 2, 0)
        repeat(4) { i -> sink.handleBuffer(buffer.also { it.position(0) }, i * 21_333L, 1) }
        assertEquals(0L, tap.dropped, "four 4 KiB buffers fill 16 KiB")
        sink.handleBuffer(buffer.also { it.position(0) }, 4 * 21_333L, 1)
        assertEquals(1L, tap.dropped, "a fifth has no room")
        tap.drain()
        sink.handleBuffer(buffer.also { it.position(0) }, 5 * 21_333L, 1)
        assertEquals(1L, tap.dropped, "room again once drained")
        val held = tone(1_024, 48_000, 2, 0).apply { position(256) }
        sink.handleBuffer(held, 6 * 21_333L, 1)
        assertEquals(256, seen.last(), "the sink plays from where it was")
        assertTrue(ops.isNotEmpty())
    }

    @Test
    fun `a buffer the sink takes in parts is copied once`() {
        val (tap, ops) = listening()
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(pcm(16_000, 1))
        val buffer = tone(16_000, 16_000, 1, 0)
        sink.handleBuffer(buffer, 0, 1)
        buffer.position(8_000)
        sink.handleBuffer(buffer, 0, 1)
        sink.handleBuffer(tone(16_000, 16_000, 1, 16_000), 1_000_000, 1)
        sink.handleBuffer(tone(8_000, 16_000, 1, 32_000), 2_000_000, 1)
        tap.drain()
        // Copied twice, the second buffer would come 500 ms after the samples counted and start an epoch.
        assertEquals(1, ops.filterIsInstance<SpeechOp.Reset>().size, "$ops")
        assertEquals(listOf(0L, 1_000L), chunks(ops).map { it.atMs })
    }

    @Test
    fun `passthrough audio is said unavailable once and never copied`() {
        val (tap, ops) = listening()
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(ac3())
        sink.handleBuffer(ByteBuffer.allocate(1_536), 0, 1)
        tap.drain()
        tap.drain()
        val told = ops.filterIsInstance<SpeechOp.Unavailable>()
        assertEquals(listOf(SpeechSink.PASSTHROUGH), told.map { it.why })
        assertTrue(chunks(ops).isEmpty())
    }

    /** App review r2: unavailable is said once per track and per listen, not once for the tap's life. */
    @Test
    fun `unavailable is said again for another track and a new listen`() {
        val (tap, ops) = listening()
        SpeechSink(sinkThatTakesAll(), tap).configure(ac3())
        tap.drain()
        tap.drain()
        tap.track = "2:0"
        tap.drain()
        tap.listen = false
        tap.listen = true
        tap.drain()
        assertEquals(listOf("1:0", "2:0", "2:0"), ops.filterIsInstance<SpeechOp.Unavailable>().map { it.track })
    }

    /** App review r2: a buffer dropped for a full ring ends the epoch, so the samples never count across the hole. */
    @Test
    fun `a dropped buffer ends the epoch`() {
        val (tap, ops) = listening(ringBytes = 16_384)
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(pcm(48_000, 2))
        repeat(5) { i -> sink.handleBuffer(tone(1_024, 48_000, 2, i * 1_024), i * 21_333L, 1) }
        assertEquals(1L, tap.dropped)
        tap.drain()
        // Then the play goes on from the dropped buffer's end, drained as it comes.
        for (i in 5 until 65) {
            sink.handleBuffer(tone(1_024, 48_000, 2, i * 1_024), i * 1_024 * 1_000_000L / 48_000, 1)
            tap.drain()
        }
        val reset = ops.filterIsInstance<SpeechOp.Reset>().last()
        assertEquals(listOf(106L), chunks(ops).map { it.atMs }, "$ops")
        assertEquals(reset.gen, chunks(ops).single().gen)
    }

    /**
     * App review r2: a failure on the worker stops the tap; it never reaches the app as an uncaught exception. A tap
     * that stopped says `no tap` once (code review r3), so a core that is gone gets that one try as well, and no more.
     */
    @Test
    fun `a failure in the worker stops the tap without crashing the app`() {
        val crashed = AtomicReference<Throwable?>()
        val before = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { _, e -> crashed.set(e) }
        val tap = SpeechTap()
        val calls = AtomicInteger()
        try {
            tap.track = "1:0"
            tap.output = {
                calls.incrementAndGet()
                throw IllegalStateException("the core is gone")
            }
            tap.listen = true
            Thread.sleep(500)
            assertNull(crashed.get())
            assertEquals(2, calls.get(), "the failure, then the one `no tap` try")
        } finally {
            tap.release()
            Thread.setDefaultUncaughtExceptionHandler(before)
        }
    }

    /**
     * Code review r3 (apps 3): the renderer resets the sink on a track switch, before the new sink is configured. The
     * old track's `passthrough` must not go out under the new track's name in that gap, which stopped the core's
     * audio on a PCM track.
     */
    @Test
    fun `a track switch forgets the old track's reason until the new sink says its own`() {
        val (tap, ops) = listening()
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(ac3())
        tap.drain()
        assertEquals(listOf(SpeechSink.PASSTHROUGH), ops.filterIsInstance<SpeechOp.Unavailable>().map { it.why })
        ops.clear()
        sink.reset()
        tap.track = "2:0"
        tap.drain()
        assertTrue(ops.filterIsInstance<SpeechOp.Unavailable>().isEmpty(), "$ops")
        sink.configure(pcm(48_000, 2))
        play(sink, 48_000, 2, fromUs = 0, seconds = 1.2)
        tap.drain()
        assertTrue(ops.filterIsInstance<SpeechOp.Unavailable>().isEmpty(), "$ops")
        assertEquals(1, chunks(ops).size)
    }

    /** Code review r3 (apps 9): a tap that stopped on a failure says `no tap`, so the core need not wait it out. */
    @Test
    fun `a tap that failed tells the core there is no tap`() {
        val told = java.util.concurrent.CopyOnWriteArrayList<SpeechOp>()
        val calls = AtomicInteger()
        val tap = SpeechTap()
        try {
            tap.track = "1:0"
            tap.output = { op ->
                told += op
                // The first op fails; the one that says why goes through.
                if (calls.incrementAndGet() == 1) throw IllegalStateException("the core is gone")
            }
            tap.listen = true
            Thread.sleep(500)
            val last = told.last() as SpeechOp.Unavailable
            assertEquals(SpeechSink.NO_TAP, last.why)
            assertEquals("1:0", last.track)
        } finally {
            tap.release()
        }
    }

    /**
     * Code review r2 #10: a buffer's epoch and track are read as one, so a track switched while a buffer is turned
     * into ops never labels the old track's samples with the new one.
     */
    @Test
    fun `an epoch keeps the track it began with`() {
        val (tap, ops) = listening()
        tap.output = { op ->
            ops += op
            if (op is SpeechOp.Reset && tap.track == "1:0") tap.track = "2:0"
        }
        val sink = SpeechSink(sinkThatTakesAll(), tap)
        sink.configure(pcm(48_000, 2))
        sink.handleBuffer(tone(57_600, 48_000, 2, 0), 0, 1)
        tap.drain()
        val tracks = ops.groupBy { it.gen }.mapValues { (_, o) -> o.map { it.track }.toSet() }
        assertTrue(tracks.values.all { it.size == 1 }, "$ops")
        assertEquals(1, chunks(ops).size)
    }

    @Test
    fun `a chunk goes as little-endian 16-bit in base64`() {
        val chunk = SpeechOp.Chunk(1, "a", 0, shortArrayOf(1, -1))
        assertEquals("AQD//w==", chunk.base64())
    }

    private fun listening(ringBytes: Int = 1 shl 20): Pair<SpeechTap, MutableList<SpeechOp>> {
        val ops = mutableListOf<SpeechOp>()
        val tap = SpeechTap(ringBytes)
        // Released first, so no worker starts: the test drains.
        tap.release()
        tap.track = "1:0"
        tap.output = { ops += it }
        tap.listen = true
        return tap to ops
    }

    private fun ac3() =
        AudioSink.AudioSinkConfig
            .Builder(
                Format
                    .Builder()
                    .setSampleMimeType(MimeTypes.AUDIO_AC3)
                    .setChannelCount(6)
                    .setSampleRate(48_000)
                    .build(),
            ).build()

    private fun chunks(ops: List<SpeechOp>) = ops.filterIsInstance<SpeechOp.Chunk>()

    private fun pcm(
        rate: Int,
        channels: Int,
    ) = AudioSink.AudioSinkConfig
        .Builder(
            Format
                .Builder()
                .setSampleMimeType(MimeTypes.AUDIO_RAW)
                .setPcmEncoding(C.ENCODING_PCM_16BIT)
                .setChannelCount(channels)
                .setSampleRate(rate)
                .build(),
        ).build()

    /** [seconds] of a tone in 1,024-frame buffers from [fromUs] of media time, as the renderer hands them over. */
    private fun play(
        sink: SpeechSink,
        rate: Int,
        channels: Int,
        fromUs: Long,
        seconds: Double,
        offsetUs: Long = 0,
    ) {
        val total = (seconds * rate).roundToInt()
        var frame = 0
        while (frame < total) {
            val n = minOf(1_024, total - frame)
            val us = fromUs + frame * 1_000_000L / rate
            sink.handleBuffer(tone(n, rate, channels, frame), offsetUs + us, 1)
            frame += n
        }
    }

    private fun tone(
        frames: Int,
        rate: Int,
        channels: Int,
        from: Int,
    ): ByteBuffer {
        val b = ByteBuffer.allocate(frames * channels * 2).order(ByteOrder.LITTLE_ENDIAN)
        for (f in 0 until frames) {
            val v = (sin(2 * PI * 440 * (from + f) / rate) * 8_000).toInt().toShort()
            repeat(channels) { b.putShort(v) }
        }
        b.flip()
        return b
    }

    /** A sink that takes every buffer whole (noting where each began, [seen]) and answers every query plainly. */
    private fun sinkThatTakesAll(seen: MutableList<Int> = mutableListOf()): AudioSink =
        Proxy.newProxyInstance(AudioSink::class.java.classLoader, arrayOf(AudioSink::class.java)) { _, method, args ->
            when (method.name) {
                "handleBuffer" -> {
                    val buffer = args[0] as ByteBuffer
                    seen += buffer.position()
                    buffer.position(buffer.limit())
                    true
                }

                else -> {
                    when (method.returnType) {
                        java.lang.Boolean.TYPE -> false
                        Integer.TYPE -> 0
                        java.lang.Long.TYPE -> 0L
                        java.lang.Float.TYPE -> 0f
                        else -> null
                    }
                }
            }
        } as AudioSink

    private companion object {
        const val OFFSET = 1_000_000_000_000L
    }
}
