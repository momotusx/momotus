package app.marquee.core

import android.os.Looper
import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.client.StateThreadRule
import app.marquee.core.client.ViewBinding
import app.marquee.core.client.ViewSink
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * View state is written on the main thread, between frames: a batch the state thread applied while the main thread
 * measured tore a lazy list (its items shrank between its count and an item's key, `IndexOutOfBoundsException: Index
 * 1, size 1`, on CI and in a release crash report). The state thread still parses and decodes.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36])
class MainApplyTest {
    @get:Rule
    val stateThread = StateThreadRule()
    private val client = CoreClient(stateThread.dispatcher)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    @After
    fun stop() {
        scope.cancel()
        client.close()
    }

    @Test
    fun `a snapshot and its updates are written on the main thread, the reply after them`() {
        val written = CopyOnWriteArrayList<String>()
        val onMain = { what: String -> written += "$what ${Looper.myLooper() == Looper.getMainLooper()}" }
        client.attach { text ->
            val id =
                CoreJson
                    .parseToJsonElement(text)
                    .jsonObject["id"]
                    ?.jsonPrimitive
                    ?.longOrNull ?: return@attach
            client.onMessage("""{"id":$id,"ok":true,"result":{"sub":7,"snapshot":1}}""")
            client.onMessage("""{"sub":7,"updates":[2]}""")
        }
        val sink =
            object : ViewSink<Int, Int> {
                override fun onSnapshot(snapshot: Int) = onMain("snapshot")

                override fun onUpdates(updates: List<Int>) = onMain("updates")

                override fun onFailure(reason: String) = onMain("failure $reason")
            }
        // Never awaited on the main thread: the reply completes there.
        scope.launch {
            client.subscribe("home", JsonObject(emptyMap()), ViewBinding(Int.serializer(), Int.serializer(), sink))
            onMain("reply")
        }
        val deadline = System.currentTimeMillis() + 10_000
        while (written.size < 3 && System.currentTimeMillis() < deadline) {
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(5)
        }
        // The reply resumes its waiter on the waiter's dispatcher: before or after the update's batch.
        assertEquals(listOf("snapshot true", "updates true"), written.filter { it != "reply false" }, "$written")
        assertTrue("reply false" in written, "the awaiting coroutine resumes on its own dispatcher: $written")
    }

    @Test
    fun `a subscribe given up while its reply waits for the main thread is closed`() {
        val sent = CopyOnWriteArrayList<String>()
        client.attach { text ->
            sent += text
            val msg = CoreJson.parseToJsonElement(text).jsonObject
            val id = msg["id"]?.jsonPrimitive?.longOrNull ?: return@attach
            val result = if (msg["op"]?.jsonPrimitive?.content == "subscribe") """{"sub":7,"snapshot":1}""" else "{}"
            client.onMessage("""{"id":$id,"ok":true,"result":$result}""")
        }
        val sink =
            object : ViewSink<Int, Int> {
                override fun onSnapshot(snapshot: Int) = Unit

                override fun onUpdates(updates: List<Int>) = Unit

                override fun onFailure(reason: String) = Unit
            }
        val job =
            scope.launch {
                client.subscribe("home", JsonObject(emptyMap()), ViewBinding(Int.serializer(), Int.serializer(), sink))
            }
        // The reply is parsed and queued for the main thread, which has not run it yet; the waiter gives up.
        val asked = System.currentTimeMillis() + 10_000
        while (sent.none { "\"subscribe\"" in it } && System.currentTimeMillis() < asked) Thread.sleep(5)
        Thread.sleep(200)
        runBlocking {
            job.cancel()
            job.join()
        }
        val deadline = System.currentTimeMillis() + 10_000
        while (sent.none { "\"unsubscribe\"" in it } && System.currentTimeMillis() < deadline) {
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(5)
        }
        assertTrue(
            sent.any { "\"unsubscribe\"" in it && "\"sub\":7" in it },
            "the core keeps a view nobody took: $sent",
        )
    }
}
