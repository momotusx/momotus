package app.marquee.core.client

import android.graphics.Bitmap
import java.io.File

/**
 * Writes [bitmap] to the module's build/reports/shots/android-[name].png, which CI keeps as the android-shots artifact,
 * so a screen drawn by a Robolectric test (graphics mode NATIVE) can be read by eye.
 */
fun saveShot(
    bitmap: Bitmap,
    name: String,
) {
    val dir = File("build/reports/shots").apply { mkdirs() }
    File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
}
