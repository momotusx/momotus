package app.marquee.player

import android.media.AudioDeviceInfo
import kotlin.test.Test
import kotlin.test.assertEquals

class OutputLayoutTest {
    private fun out(
        type: Int,
        vararg counts: Int,
    ) = OutputLayout.Out(type, counts.toList())

    @Test
    fun `a speaker, headphones or Bluetooth are stereo whatever they list`() {
        assertEquals(2, OutputLayout.maxChannels(listOf(out(AudioDeviceInfo.TYPE_BUILTIN_SPEAKER, 1))))
        assertEquals(2, OutputLayout.maxChannels(listOf(out(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP))))
        assertEquals(2, OutputLayout.maxChannels(listOf(out(AudioDeviceInfo.TYPE_WIRED_HEADPHONES, 2))))
    }

    @Test
    fun `an HDMI sink says what it takes, and unknown is zero`() {
        assertEquals(8, OutputLayout.maxChannels(listOf(out(AudioDeviceInfo.TYPE_HDMI, 2, 6, 8))))
        assertEquals(2, OutputLayout.maxChannels(listOf(out(AudioDeviceInfo.TYPE_HDMI_ARC, 2))))
        assertEquals(0, OutputLayout.maxChannels(listOf(out(AudioDeviceInfo.TYPE_HDMI))))
        assertEquals(0, OutputLayout.maxChannels(emptyList()))
    }
}
