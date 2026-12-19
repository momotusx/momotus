package app.marquee.android

import android.app.Application
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import app.marquee.core.StreamChoiceCopy
import app.marquee.core.StreamChoiceSettings
import app.marquee.core.client.CoreClient
import app.marquee.core.client.CoreJson
import app.marquee.core.client.CoreTransport
import app.marquee.core.model.Prefs
import app.marquee.core.session.CoreOps
import app.marquee.design.Form
import app.marquee.design.MarqueeTheme
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.After
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executors
import kotlin.test.assertTrue

/** Settings > Stream choice's rows: what File size and the switch under it write (2.4.7). */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class, qualifiers = "w412dp-h915dp")
class StreamChoiceRowsTest {
    @get:Rule
    val compose = createComposeRule()

    private val executor = Executors.newSingleThreadExecutor { Thread(it, "test-state") }
    private val client = CoreClient(executor.asCoroutineDispatcher(), apply = null)
    private val main = Executors.newSingleThreadExecutor { Thread(it, "test-main") }
    private val scope = CoroutineScope(SupervisorJob() + main.asCoroutineDispatcher())

    /** Every setPrefs patch sent, as JSON text. */
    private val patches = CopyOnWriteArrayList<String>()

    @After
    fun stop() {
        scope.cancel()
        main.shutdownNow()
        client.close()
        executor.shutdownNow()
    }

    private val gib = 1L shl 30

    private fun prefs(cap: Long?): String {
        val zero = """{"ready":0,"height":0,"hdr":0,"size":0,"picks":0,"epoch":0,"atMs":0}"""
        return """{"streams":{"quality":"balanced","minSeeders":50,"hdr":true,"preferReady":true,"learn":true,""" +
            """"sizeLimitBytes":${cap ?: "null"},"hideLarger":true,"hideOverBytes":${cap ?: "null"}},""" +
            """"autoplayNext":true,"homeRows":{},"learned":{"uhd":$zero,"fhd":$zero,"hd":$zero,"sd":$zero},""" +
            """"learnedEpoch":0}"""
    }

    private fun show(cap: Long?) {
        val json = prefs(cap)
        client.attach(
            CoreTransport { text ->
                val request = CoreJson.parseToJsonElement(text).jsonObject
                val id = request.getValue("id").jsonPrimitive.long
                if (request.getValue("op").jsonPrimitive.content == "setPrefs") {
                    patches += request.getValue("patch").toString()
                }
                client.onMessage("""{"id":$id,"ok":true,"result":$json}""")
            },
        )
        val page = StreamChoiceSettings(CoreOps(client), scope)
        val prefs = CoreJson.decodeFromString(Prefs.serializer(), json)
        compose.setContent {
            MarqueeTheme(Form.Phone) {
                Column(Modifier.verticalScroll(rememberScrollState())) { StreamChoiceRows(prefs, page, false) }
            }
        }
        compose.waitForIdle()
    }

    @Test
    fun `File size writes the size and that Settings chose it, the switch under it writes hideLarger`() {
        show(10 * gib)
        compose.onNodeWithText("Up to 5 GB").performScrollTo().performClick()
        compose.waitUntil(5_000) { """{"streams":{"sizeLimitBytes":${5 * gib},"sizeChosen":true}}""" in patches }
        compose.onNodeWithText(StreamChoiceCopy.HideLarger.LABEL).performScrollTo().performClick()
        compose.waitUntil(5_000) { """{"streams":{"hideLarger":false}}""" in patches }
    }

    @Test
    fun `at Any size the switch is off for real, said as unavailable, and a press writes nothing`() {
        show(null)
        val switch = compose.onNodeWithText(StreamChoiceCopy.HideLarger.LABEL).performScrollTo()
        switch.assertIsNotEnabled()
        switch.performClick()
        compose.waitForIdle()
        Thread.sleep(200)
        assertTrue(patches.none { "hideLarger" in it }, "the dimmed switch wrote $patches")
    }
}
