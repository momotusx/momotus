package app.marquee.player

import androidx.annotation.VisibleForTesting
import androidx.media3.common.C
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.ForwardingAudioSink
import app.marquee.core.client.CoreLog
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.LockSupport
import kotlin.io.encoding.Base64
import kotlin.math.abs

/** What the tap tells the core (`speech`, plans/2026-12-11-subtitle-timing-v2.md decision 11). */
sealed interface SpeechOp {
    val gen: Long
    val track: String

    /** A new epoch: sent before its first chunk. */
    data class Reset(
        override val gen: Long,
        override val track: String,
    ) : SpeechOp

    /** One second of 16 kHz mono from [atMs] of media time. */
    class Chunk(
        override val gen: Long,
        override val track: String,
        val atMs: Long,
        val pcm: ShortArray,
    ) : SpeechOp {
        /** The samples as s16le in base64, as the op carries them. */
        fun base64(): String {
            val bytes = ByteArray(pcm.size * 2)
            for (i in pcm.indices) {
                bytes[2 * i] = pcm[i].toInt().toByte()
                bytes[2 * i + 1] = (pcm[i].toInt() shr 8).toByte()
            }
            return Base64.encode(bytes)
        }
    }

    /** The played audio cannot be tapped: `passthrough` (not decoded) or `no tap`. */
    data class Unavailable(
        override val gen: Long,
        override val track: String,
        val why: String,
    ) : SpeechOp
}

/**
 * The played audio for subtitle timing, while the core listens (`listen`): [SpeechSink] copies each decoded buffer here
 * on the audio thread, into a ring that drops a buffer when full (no wait, no allocation, no lock there); [drain],
 * off that thread, mixes it to mono, resamples it to 16 kHz and sends 1 s chunks as [SpeechOp]s.
 *
 * An epoch (`gen`) is one stretch of continuous media time: [bump] starts a new one on every seek, track switch,
 * reload, rate change, pause, play, wait and stall, and the next drain says [SpeechOp.Reset] before its first chunk. A
 * chunk's `atMs` follows the samples from the epoch's first buffer; a buffer more than 100 ms off that count, or one
 * dropped for a full ring, starts a new epoch too. A failure on the worker stops the tap, never the app.
 */
class SpeechTap(
    private val ringBytes: Int = RING_BYTES,
) {
    /** The core listens now (`PlaybackSnapshot.listen`); turning it on starts an epoch. */
    @Volatile
    var listen = false
        set(on) {
            if (on && !field) {
                if (ring == null) ring = PcmRing(ringBytes)
                fresh.incrementAndGet()
                bump()
            }
            field = on
            if (on) startWorker()
        }

    /** The audio track that plays; another one starts an epoch. */
    @Volatile
    var track = ""
        set(id) {
            synchronized(stamping) {
                if (id == field) return
                field = id
                fresh.incrementAndGet()
                bump()
            }
        }

    /** Where the ops go, while the core's view is open. */
    @Volatile
    var output: ((SpeechOp) -> Unit)? = null

    /** Why the audio cannot be tapped (`passthrough`, `no tap`), set by the sink; null while it can. */
    @Volatile
    internal var unavailable: String? = null

    private val gen = AtomicLong()

    /** Held while the track changes with its epoch, and while [stamp] reads the two as one. */
    private val stamping = Any()

    /** A listen or a track the core has not yet been told it cannot tap. */
    private val fresh = AtomicLong()

    /** The tap failed on its worker and stopped. */
    @Volatile
    internal var broken = false
        private set

    @Volatile
    private var ring: PcmRing? = null

    /** A discontinuity: a new epoch from the next buffer on. */
    fun bump() {
        gen.incrementAndGet()
    }

    /** Audio thread: [src]'s remaining bytes, decoded PCM at [mediaUs], unless the core is not listening. */
    internal fun offer(
        src: ByteBuffer,
        mediaUs: Long,
        encoding: Int,
        channels: Int,
        rate: Int,
    ) {
        if (!listen || broken) return
        // A dropped buffer is a hole in the samples: the epoch ends there.
        if (ring?.offer(src, mediaUs, gen.get(), encoding, channels, rate) == false) bump()
    }

    /** Buffers dropped for a full ring. */
    val dropped: Long get() = ring?.dropped?.get() ?: 0L

    // The worker's own state: touched by [drain] only.
    private val entry = PcmRing.Entry()
    private var sentGen = -1L
    private var toldAt = -1L
    private var epoch: Epoch? = null

    /** The epoch a stray buffer started ([strayTo]), and the stamp of the buffers queued after it ([strayFrom]). */
    private var strayFrom = -1L
    private var strayTo = -1L

    /** Off the audio thread: turns what the ring holds into ops for [output]. */
    @VisibleForTesting
    internal fun drain() {
        val ring = ring ?: return
        val out = output
        val on = listen && out != null && !broken
        while (ring.poll(entry)) {
            val (now, label) = stamp()
            // A buffer of an older epoch never counts (those after a stray buffer are of the epoch it started);
            // nothing is sent while the core does not listen.
            val stamped = if (entry.gen == strayFrom && now == strayTo) now else entry.gen
            if (!on || stamped != now) continue
            heard(out!!, now, label)
        }
        if (!on) return
        val (now, label) = stamp()
        val why = unavailable
        if (why != null) {
            val asked = fresh.get()
            if (toldAt != asked) {
                toldAt = asked
                out!!(SpeechOp.Unavailable(now, label, why))
            }
            return
        }
        // A change with no audio since (a pause) is said at once.
        begin(out!!, now, label)
    }

    /** The epoch and the track it plays, read as one: a track set since has a later epoch. */
    private fun stamp(): Pair<Long, String> = synchronized(stamping) { gen.get() to track }

    private fun heard(
        out: (SpeechOp) -> Unit,
        now: Long,
        label: String,
    ) {
        var current = now
        begin(out, current, label)
        val e = epoch
        val stray = e != null && (e.format != entry.format() || abs(entry.mediaUs - e.expectedUs()) > STRAY_US)
        if (e == null || stray) {
            if (stray) {
                strayFrom = entry.gen
                current = gen.incrementAndGet()
                strayTo = current
                begin(out, current, label)
            }
            epoch = Epoch(entry.format(), entry.mediaUs, entry.rate, entry.channels, entry.encoding)
        }
        epoch!!.feed(entry, current, label, out)
    }

    /** Says [SpeechOp.Reset] for an epoch not yet said, and starts counting it afresh. */
    private fun begin(
        out: (SpeechOp) -> Unit,
        now: Long,
        label: String,
    ) {
        if (now == sentGen) return
        sentGen = now
        epoch = null
        out(SpeechOp.Reset(now, label))
    }

    @Volatile
    private var worker: Thread? = null

    @Volatile
    private var released = false

    private fun startWorker() {
        if (worker != null || released) return
        synchronized(this) {
            if (worker != null) return
            worker =
                Thread({
                    try {
                        while (!released) {
                            drain()
                            LockSupport.parkNanos(DRAIN_NS)
                        }
                    } catch (e: Exception) {
                        // The subtitle timing does without the audio; the play goes on.
                        broken = true
                        CoreLog.w("speech tap stopped", e)
                        tellBroken()
                    }
                }, "speech-tap").apply {
                    isDaemon = true
                    start()
                }
        }
    }

    /** The core is told once that this tap is gone, so it does not wait out its listening time. */
    private fun tellBroken() {
        try {
            val (now, label) = stamp()
            output?.invoke(SpeechOp.Unavailable(now, label, SpeechSink.NO_TAP))
        } catch (e: Exception) {
            CoreLog.w("speech tap could not say it stopped", e)
        }
    }

    fun release() {
        released = true
        output = null
        worker?.let(LockSupport::unpark)
    }

    /** One epoch's stamping and conversion: media time from its first buffer on, by the samples counted. */
    private class Epoch(
        val format: Long,
        val startUs: Long,
        val rate: Int,
        val channels: Int,
        val encoding: Int,
    ) {
        private val weights = downmixWeights(channels)
        private val resampler = Resampler(rate)
        private var frames = 0L
        private var mono = FloatArray(4_096)
        private var resampled = FloatArray(4_096)
        private val chunk = ShortArray(SPEECH_RATE)
        private var filled = 0
        private var chunks = 0L

        fun expectedUs(): Long = startUs + frames * 1_000_000 / rate

        fun feed(
            e: PcmRing.Entry,
            gen: Long,
            track: String,
            out: (SpeechOp) -> Unit,
        ) {
            val size = bytesPerSample(encoding)
            val frameBytes = size * channels
            val n = e.length / frameBytes
            if (mono.size < n) mono = FloatArray(n)
            for (f in 0 until n) {
                var acc = 0f
                for (c in 0 until channels) acc += sampleAt(e.data, f * frameBytes + c * size, encoding) * weights[c]
                mono[f] = acc
            }
            frames += n
            val most = resampler.most(n)
            if (resampled.size < most) resampled = FloatArray(most)
            val got = resampler.push(mono, n, resampled)
            for (i in 0 until got) {
                chunk[filled++] = toS16(resampled[i])
                if (filled == chunk.size) {
                    val atMs = startUs / 1_000 + chunks * 1_000
                    // Before the media's start (an encoder's priming) there is nothing to time.
                    if (atMs >= 0) out(SpeechOp.Chunk(gen, track, atMs, chunk.copyOf()))
                    chunks++
                    filled = 0
                }
            }
        }
    }

    private companion object {
        /** About 5 s of 48 kHz stereo 16-bit, 0.7 s of 7.1 float: the worker drains every 100 ms. */
        const val RING_BYTES = 1 shl 20
        const val DRAIN_NS = 100_000_000L

        /** A buffer further than this from the epoch's sample count starts a new epoch (the core's 100 ms rule). */
        const val STRAY_US = 100_000L
    }
}

/**
 * A single-producer, single-consumer ring of PCM buffers: [offer] on the audio thread copies into preallocated arrays
 * or drops the buffer when there is no room; [poll] on the worker copies one out. No locks, no allocation per buffer.
 */
internal class PcmRing(
    private val capacity: Int,
    private val slots: Int = 512,
) {
    private val data = ByteArray(capacity)
    private val start = LongArray(slots)
    private val length = IntArray(slots)
    private val media = LongArray(slots)
    private val gens = LongArray(slots)
    private val encodings = IntArray(slots)
    private val channelCounts = IntArray(slots)
    private val rates = IntArray(slots)
    private val written = AtomicLong()
    private val read = AtomicLong()

    /** Bytes written so far: the producer's own. */
    private var bytesIn = 0L

    /** Bytes the consumer is done with. */
    @Volatile
    private var bytesOut = 0L

    val dropped = AtomicLong()

    fun offer(
        src: ByteBuffer,
        mediaUs: Long,
        gen: Long,
        encoding: Int,
        channels: Int,
        rate: Int,
    ): Boolean {
        val n = src.remaining()
        val w = written.get()
        if (w - read.get() >= slots || n > capacity - (bytesIn - bytesOut)) {
            dropped.incrementAndGet()
            return false
        }
        val s = (w % slots).toInt()
        val at = (bytesIn % capacity).toInt()
        val first = minOf(n, capacity - at)
        // Read and put back: the sink still has to play these bytes.
        val position = src.position()
        src.get(data, at, first)
        if (n > first) src.get(data, 0, n - first)
        src.position(position)
        start[s] = bytesIn
        length[s] = n
        media[s] = mediaUs
        gens[s] = gen
        encodings[s] = encoding
        channelCounts[s] = channels
        rates[s] = rate
        bytesIn += n
        written.set(w + 1)
        return true
    }

    fun poll(into: Entry): Boolean {
        val r = read.get()
        if (r == written.get()) return false
        val s = (r % slots).toInt()
        val n = length[s]
        if (into.data.size < n) into.data = ByteArray(n)
        val at = (start[s] % capacity).toInt()
        val first = minOf(n, capacity - at)
        data.copyInto(into.data, 0, at, at + first)
        if (n > first) data.copyInto(into.data, first, 0, n - first)
        into.length = n
        into.mediaUs = media[s]
        into.gen = gens[s]
        into.encoding = encodings[s]
        into.channels = channelCounts[s]
        into.rate = rates[s]
        bytesOut = start[s] + n
        read.set(r + 1)
        return true
    }

    /** One buffer as the consumer reads it, its array reused. */
    class Entry {
        var data = ByteArray(16_384)
        var length = 0
        var mediaUs = 0L
        var gen = 0L
        var encoding = 0
        var channels = 0
        var rate = 0

        /** The PCM layout in one number: another layout starts a new epoch. */
        fun format(): Long = (rate.toLong() shl 16) or (channels.toLong() shl 8) or encoding.toLong()
    }
}

/**
 * The player's sink, wrapped outside [DecodeAc3Sink] (decision 14): each decoded buffer is offered to [tap] once,
 * before the sink's own processing, so it is media time at every speed and sound while muted. A buffer the sink takes
 * in parts comes again with the same time; it is copied the first time only. Undecoded audio (passthrough) has no
 * PCM to give and says so.
 */
@OptIn(UnstableApi::class)
internal class SpeechSink(
    sink: AudioSink,
    private val tap: SpeechTap,
) : ForwardingAudioSink(sink) {
    private var encoding = C.ENCODING_INVALID
    private var channels = 0
    private var rate = 0
    private var offsetUs = 0L
    private var lastBuffer: ByteBuffer? = null
    private var lastUs = C.TIME_UNSET

    override fun configure(config: AudioSink.AudioSinkConfig) {
        val format = config.format
        val pcm = format.sampleMimeType == MimeTypes.AUDIO_RAW
        encoding = if (pcm && bytesPerSample(format.pcmEncoding) > 0) format.pcmEncoding else C.ENCODING_INVALID
        channels = format.channelCount
        rate = format.sampleRate
        tap.unavailable =
            when {
                !pcm -> PASSTHROUGH
                encoding == C.ENCODING_INVALID -> NO_TAP
                else -> null
            }
        tap.bump()
        super.configure(config)
    }

    override fun setOutputStreamOffsetUs(outputStreamOffsetUs: Long) {
        offsetUs = outputStreamOffsetUs
        super.setOutputStreamOffsetUs(outputStreamOffsetUs)
    }

    override fun handleBuffer(
        buffer: ByteBuffer,
        presentationTimeUs: Long,
        encodedAccessUnitCount: Int,
    ): Boolean {
        if (encoding != C.ENCODING_INVALID && (buffer !== lastBuffer || presentationTimeUs != lastUs)) {
            lastBuffer = buffer
            lastUs = presentationTimeUs
            if (buffer.hasRemaining()) tap.offer(buffer, presentationTimeUs - offsetUs, encoding, channels, rate)
        }
        return super.handleBuffer(buffer, presentationTimeUs, encodedAccessUnitCount)
    }

    /** A track switch resets the sink before the new one is configured: its old reason goes with the old track. */
    override fun reset() {
        tap.unavailable = null
        super.reset()
    }

    override fun flush() {
        lastBuffer = null
        lastUs = C.TIME_UNSET
        tap.bump()
        super.flush()
    }

    companion object {
        const val PASSTHROUGH = "passthrough"
        const val NO_TAP = "no tap"
    }
}
