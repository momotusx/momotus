package app.marquee.android

import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.client.CoreTransport
import app.marquee.core.session.CoreOps
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Settings > Playback's "Facts while a title starts": what the row writes comes back as the profile's setting. */
class DeckSettingTest {
    private val executor = Executors.newSingleThreadExecutor { Thread(it, "test-state") }
    private val client = CoreClient(executor.asCoroutineDispatcher(), apply = null)
    private val sent = CopyOnWriteArrayList<JsonObject>()

    private val zero = """{"ready":0,"height":0,"hdr":0,"size":0,"picks":0,"epoch":0,"atMs":0}"""

    /** An older profile's prefs: written before the setting existed. */
    private var prefs =
        CoreJson
            .parseToJsonElement(
                """{"streams":{"quality":"balanced","minSeeders":50,"hdr":true,"preferReady":true,"learn":true},""" +
                    """"autoplayNext":true,"homeRows":{},"learned":{"uhd":$zero,"fhd":$zero,"hd":$zero,"sd":$zero},""" +
                    """"learnedEpoch":0}""",
            ).jsonObject

    @AfterTest
    fun stop() {
        client.close()
        executor.shutdownNow()
    }

    /** A core that merges each `setPrefs` patch into the profile and answers with all of it, as the bridge does. */
    private fun ops(): CoreOps {
        client.attach(
            CoreTransport { text ->
                val request = CoreJson.parseToJsonElement(text).jsonObject
                sent += request
                val id = request.getValue("id").jsonPrimitive.long
                request["patch"]?.jsonObject?.let { prefs = JsonObject(prefs + it) }
                client.onMessage("""{"id":$id,"ok":true,"result":$prefs}""")
            },
        )
        return CoreOps(client)
    }

    @Test
    fun `the row turns the facts off and on again, and an older profile has them on`() =
        runBlocking {
            val ops = ops()
            assertTrue(ops.setPrefs(JsonObject(emptyMap())).deckWhileLoading, "on by default")
            assertFalse(ops.setPrefs(deckPatch(false)).deckWhileLoading)
            assertTrue(ops.setPrefs(deckPatch(true)).deckWhileLoading)
            assertEquals(
                listOf("""{"deckWhileLoading":false}""", """{"deckWhileLoading":true}"""),
                sent.mapNotNull { it["patch"]?.toString() }.drop(1),
            )
        }
}
