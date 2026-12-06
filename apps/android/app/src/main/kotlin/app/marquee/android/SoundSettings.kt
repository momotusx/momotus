package app.marquee.android

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import app.marquee.design.Chip
import app.marquee.design.Leveling
import app.marquee.design.Marquee
import app.marquee.design.MqText
import app.marquee.design.SoundPrefs
import app.marquee.design.Speakers
import app.marquee.design.TextRole

/** The words Settings > Playback > Sound shows (plans/audio-leveling.md 2); the web and Apple say the same. */
internal object SoundCopy {
    const val SPEAKERS = "Speakers"
    const val SPEAKERS_HELP =
        "Auto follows what this device plays. Stereo and Mono mix surround films down for you. Surround never mixes."
    const val LEVELING = "Sound leveling"
    const val LEVELING_HELP =
        "Balanced and Night make speech easier to hear and loud scenes softer. Night is the strongest."
    const val NOTE = "Applies from the next film. Sound sent untouched to a receiver keeps the receiver's own settings."
}

/**
 * Settings > Playback > Sound: this device's own choices, never synced (a phone's headphones and a TV's soundbar differ).
 * Read by the player when a film starts.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SoundRows() {
    val context = LocalContext.current
    var sound by remember { mutableStateOf(SoundPrefs.read(context)) }
    Column(verticalArrangement = Arrangement.spacedBy(Marquee.space.s)) {
        MqText(SoundCopy.SPEAKERS, role = TextRole.Headline, weight = FontWeight.Bold)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(Marquee.space.xs),
            verticalArrangement = Arrangement.spacedBy(Marquee.space.xs),
        ) {
            for (speakers in Speakers.entries) {
                Chip(speakers.words, selected = sound.speakers == speakers, onClick = {
                    SoundPrefs.setSpeakers(context, speakers)
                    sound = sound.copy(speakers = speakers)
                })
            }
        }
        MqText(SoundCopy.SPEAKERS_HELP, role = TextRole.Caption, color = Marquee.colors.muted)
        MqText(SoundCopy.LEVELING, role = TextRole.Headline, weight = FontWeight.Bold)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(Marquee.space.xs),
            verticalArrangement = Arrangement.spacedBy(Marquee.space.xs),
        ) {
            for (leveling in Leveling.entries) {
                Chip(leveling.words, selected = sound.leveling == leveling, onClick = {
                    SoundPrefs.setLeveling(context, leveling)
                    sound = sound.copy(leveling = leveling)
                })
            }
        }
        MqText(SoundCopy.LEVELING_HELP, role = TextRole.Caption, color = Marquee.colors.muted)
        MqText(SoundCopy.NOTE, role = TextRole.Caption, color = Marquee.colors.muted)
    }
}
