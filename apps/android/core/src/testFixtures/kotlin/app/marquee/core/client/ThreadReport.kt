package app.marquee.core.client

import android.os.HandlerThread
import android.util.StringBuilderPrinter

/**
 * The JVM's threads as a wait that ran out sees them: first every core client's state thread with what its Looper
 * holds (a barrier, a message due later, or nothing at all), then how many threads of each kind, and the top frames
 * of every one that is running or blocked on a lock, and of every state thread whatever it does. A test that waits
 * on work done by another thread says with it whether that thread was busy, blocked, idle in its Looper with work
 * it would not run, idle with nothing queued, or gone.
 */
fun threadReport(frames: Int = 4): String {
    val all = Thread.getAllStackTraces()
    val queues =
        all.keys
            .filterIsInstance<HandlerThread>()
            .filter { it.name.endsWith("-state") && it.isAlive }
            .joinToString("; ") { t ->
                val out = StringBuilder()
                runCatching { t.looper?.dump(StringBuilderPrinter(out), "") }.onFailure { out.append(it) }
                "${t.name} queue: ${out.toString().replace('\n', ' ')}"
            }
    val kinds =
        all.keys
            .groupingBy { it.name.replace(Regex("[-#_ ]?\\d+$"), "") }
            .eachCount()
            .entries
            .sortedByDescending { it.value }
            .joinToString(", ") { "${it.key} x${it.value}" }
    val running =
        all
            .filter { (t, stack) ->
                val busy = t.state == Thread.State.RUNNABLE || t.state == Thread.State.BLOCKED
                t != Thread.currentThread() && (busy || t.name.endsWith("-state")) && stack.isNotEmpty()
            }.entries
            .joinToString("; ") { (t, stack) -> "${t.name} ${t.state}: ${stack.take(frames).joinToString(" < ")}" }
    return "$queues; threads ${all.size} ($kinds); running: $running"
}
