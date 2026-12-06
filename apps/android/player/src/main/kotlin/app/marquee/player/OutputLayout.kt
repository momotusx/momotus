package app.marquee.player

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.os.Build

/**
 * How many channels the output plays as PCM (plans/audio-leveling.md 2, 3): the routed device on Android 13 and up,
 * else every connected output. A speaker, headphones or Bluetooth are stereo; an HDMI or USB sink says what it takes
 * (from its EDID). Unknown is 0, and then the platform keeps the channels.
 */
internal object OutputLayout {
    /** One output as the layout rule reads it. */
    class Out(
        val type: Int,
        val channelCounts: List<Int>,
    )

    fun pcmChannels(context: Context): Int {
        val audio = context.getSystemService(AudioManager::class.java) ?: return 0
        val devices =
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                val attributes =
                    AudioAttributes
                        .Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                        .build()
                audio.getAudioDevicesForAttributes(attributes)
            } else {
                audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).toList()
            }
        return maxChannels(devices.map { Out(it.type, it.channelCounts.toList()) })
    }

    fun maxChannels(outputs: List<Out>): Int = outputs.maxOfOrNull(::channels) ?: 0

    private fun channels(out: Out): Int =
        when (out.type) {
            AudioDeviceInfo.TYPE_HDMI,
            AudioDeviceInfo.TYPE_HDMI_ARC,
            AudioDeviceInfo.TYPE_HDMI_EARC,
            AudioDeviceInfo.TYPE_USB_DEVICE,
            AudioDeviceInfo.TYPE_LINE_DIGITAL,
            -> out.channelCounts.maxOrNull() ?: 0

            else -> 2
        }
}
