package app.marquee.design

import android.content.Context

/** How far the loud parts are pulled toward the quiet ones (plans/audio-leveling.md 2, 4). */
enum class Leveling(
    val wire: String,
    val words: String,
) {
    Off("off", "Off"),
    Balanced("balanced", "Balanced"),
    Night("night", "Night"),
    ;

    companion object {
        fun of(wire: String?): Leveling = entries.firstOrNull { it.wire == wire } ?: Off
    }
}

/** Which speaker layout the sound is made for (plans/audio-leveling.md 2, 3). */
enum class Speakers(
    val wire: String,
    val words: String,
) {
    Auto("auto", "Auto"),
    Stereo("stereo", "Stereo"),
    Mono("mono", "Mono"),
    Surround("surround", "Surround"),
    ;

    companion object {
        fun of(wire: String?): Speakers = entries.firstOrNull { it.wire == wire } ?: Auto
    }
}

/** The two choices as the player reads them when it starts a film. */
data class Sound(
    val speakers: Speakers = Speakers.Auto,
    val leveling: Leveling = Leveling.Off,
) {
    /** Anything but Auto speakers and Off leveling asks the player to decode the sound itself. */
    val processes: Boolean get() = speakers != Speakers.Auto || leveling != Leveling.Off
}

/** The device's own choices (never synced: a phone's headphones and a TV's soundbar differ); Settings > Playback. */
object SoundPrefs {
    private const val PREFS = "sound"

    fun read(context: Context): Sound {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return Sound(Speakers.of(prefs.getString("speakers", null)), Leveling.of(prefs.getString("leveling", null)))
    }

    fun setSpeakers(
        context: Context,
        speakers: Speakers,
    ) = context
        .getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        .edit()
        .putString("speakers", speakers.wire)
        .apply()

    fun setLeveling(
        context: Context,
        leveling: Leveling,
    ) = context
        .getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        .edit()
        .putString("leveling", leveling.wire)
        .apply()
}
