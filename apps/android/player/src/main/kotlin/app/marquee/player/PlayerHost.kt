package app.marquee.player

import android.content.Context
import android.os.Looper
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.Renderer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.text.TextOutput
import androidx.media3.exoplayer.trackselection.DefaultTrackSelector
import androidx.media3.session.MediaSession
import app.marquee.design.Sound
import app.marquee.design.SoundPrefs

/**
 * One ExoPlayer and its media session, alive while the Player route is on the back stack.
 *
 * Choices that matter on a TV stick, each from reading the alternatives:
 * - platform decoders first, with decoder fallback on, so a broken hardware codec tries the next one;
 * - tunneling stays off (it is device specific and stalls on underruns);
 * - subtitles start off (the viewer picks, as on the web player), and the file's own draw with their
 *   track's delay ([DelayedTextRenderer]);
 * - audio focus and "becoming noisy" are handled, the screen and Wi-Fi stay awake while playing;
 * - playback starts after one second of buffer, a rebuffer waits three.
 *
 * Video goes to a SurfaceView (see [PlayerVideo]); a TextureView would tone-map HDR to SDR.
 */
class PlayerHost(
    context: Context,
    audioLanguage: String?,
) {
    val player: ExoPlayer

    /** The subtitle delay of the track that is on, which the file's own tracks read as they draw. */
    val subtitleDelay = SubtitleDelay()

    private val session: MediaSession

    /** The played audio for subtitle timing, while the core listens ([SpeechTap]). */
    val speech = SpeechTap()

    /** Debug walks only (`--ez walklog true`): the once-a-second playback line. */
    private val walkLog: WalkLog?

    init {
        // The viewer's Sound choices (Settings > Playback), read once per film: a change plays from the next one.
        val renderers =
            MarqueeRenderers(context, subtitleDelay, SoundPrefs.read(context), speech).apply {
                setEnableDecoderFallback(true)
            }
        val selector =
            DefaultTrackSelector(context).apply {
                setParameters(
                    buildUponParameters()
                        .setTunnelingEnabled(false)
                        .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
                        .apply { audioLanguage?.let(::setPreferredAudioLanguage) },
                )
            }
        val loadControl =
            DefaultLoadControl
                .Builder()
                .setBufferDurationsMs(
                    DefaultLoadControl.DEFAULT_MIN_BUFFER_MS,
                    DefaultLoadControl.DEFAULT_MAX_BUFFER_MS,
                    START_BUFFER_MS,
                    REBUFFER_MS,
                ).build()
        player =
            ExoPlayer
                .Builder(context, renderers)
                .setTrackSelector(selector)
                .setLoadControl(loadControl)
                .setAudioAttributes(
                    AudioAttributes
                        .Builder()
                        .setUsage(C.USAGE_MEDIA)
                        .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                        .build(),
                    true,
                ).setHandleAudioBecomingNoisy(true)
                .setWakeMode(C.WAKE_MODE_NETWORK)
                .build()
        // A delay step on the file's own track redraws at once, also while paused, when ExoPlayer renders only
        // once a second.
        subtitleDelay.onChange = {
            renderers.text?.let { player.createMessage(it).setType(DelayedTextRenderer.MSG_REDRAW).send() }
        }
        if (WalkMute.on) player.volume = 0f
        walkLog = WalkLog.attach(context, player)
        // Media keys and the system's now-playing card; no service, so nothing plays in the background.
        // The id is unique per host: a new player can start while the old one is still being cleared.
        session =
            try {
                MediaSession.Builder(context, player).setId("momotus-${ids.incrementAndGet()}").build()
            } catch (e: RuntimeException) {
                player.release()
                throw e
            }
        live.incrementAndGet()
    }

    fun release() {
        if (released) return
        released = true
        live.decrementAndGet()
        walkLog?.release()
        speech.release()
        session.release()
        player.release()
    }

    private var released = false

    companion object {
        private val ids =
            java.util.concurrent.atomic
                .AtomicInteger()

        /** Players alive now: the app updater installs nothing while one is (plans/auto-update.md). */
        val live =
            java.util.concurrent.atomic
                .AtomicInteger()
    }
}

/** Media3's renderers, with the file's own subtitles drawn by [DelayedTextRenderer] (Media3's still takes captions). */
internal class MarqueeRenderers(
    private val appContext: Context,
    private val delay: SubtitleDelay,
    private val sound: Sound = Sound(),
    private val speech: SpeechTap? = null,
) : DefaultRenderersFactory(appContext) {
    /** The renderer it built, which a delay change wakes ([DelayedTextRenderer.MSG_REDRAW]). */
    var text: DelayedTextRenderer? = null
        private set

    /**
     * The default sink plus the [LevelingAudioProcessor] (inactive while the channels fit and Leveling is Off), and, when
     * the viewer asked for Stereo, Mono or Leveling, [DecodeAc3Sink] so AC3 reaches the processor as PCM; outside both,
     * [SpeechSink] gives the decoded audio to subtitle timing.
     */
    override fun buildAudioSink(
        context: Context,
        enableFloatOutput: Boolean,
        enableAudioOutputPlaybackParams: Boolean,
    ): AudioSink {
        val processor = LevelingAudioProcessor(sound) { OutputLayout.pcmChannels(appContext) }
        val base =
            DefaultAudioSink
                .Builder(context)
                .setEnableFloatOutput(enableFloatOutput)
                .setEnableAudioOutputPlaybackParameters(enableAudioOutputPlaybackParams)
                .setAudioProcessors(arrayOf<AudioProcessor>(processor))
                .build()
        val sink = if (sound.processes) DecodeAc3Sink(base) else base
        return speech?.let { SpeechSink(sink, it) } ?: sink
    }

    override fun buildTextRenderers(
        context: Context,
        output: TextOutput,
        outputLooper: Looper,
        extensionRendererMode: Int,
        out: ArrayList<Renderer>,
    ) {
        out += DelayedTextRenderer(output, outputLooper, delay).also { text = it }
        super.buildTextRenderers(context, output, outputLooper, extensionRendererMode, out)
    }
}

/** Media held before the first frame plays, and before play goes on after a stall; the loading screen fills to them. */
internal const val START_BUFFER_MS = 1_000
internal const val REBUFFER_MS = 3_000
