package app.marquee.core

import app.marquee.core.views.PlaybackView
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals

/** The played audio's commands (plans/2026-12-11-subtitle-timing-v2.md decision 11), with no subscription. */
class SpeechCommandTest {
    private val core = ScriptedCore()

    @AfterTest
    fun stop() = core.close()

    private fun types() = core.commands.map { (_, command) -> command.getValue("type").jsonPrimitive.content }

    /**
     * Code review r3 (apps 7): speech commands go stale at once and come about 43 KB a second, so before the
     * subscription is open they are dropped, not queued for the flush; other commands still wait and go out in order.
     * Code review r4 (G7): `unavailable` is said once per track and never again, so it waits like the others.
     */
    @Test
    fun `audio is dropped while there is no subscription, unavailable waits, and speech is sent once there is one`() =
        runBlocking {
            core.views["playback"] =
                { """{"phase":"resolving","attempt":0,"manifest":false,"subtitlesPending":false,"trakt":"off"}""" }
            val view = PlaybackView(core.client, core.scope, JsonObject(emptyMap()))
            view.speechReset(1, "a")
            view.speechChunk(1, "a", 0, "AAAA")
            view.speechUnavailable(1, "a", "no tap")
            view.progress(1_000, 60_000)
            view.open()
            withTimeout(5_000) { view.opened.await() }
            core.waitFor("the queued progress") { types().contains("progress") }
            view.speechChunk(2, "a", 1_000, "AAAA")
            core.waitFor("a chunk sent with a subscription") { types().count { it == "speech" } == 2 }
            assertEquals(listOf("speech", "progress", "speech"), types())
            assertEquals(
                "no tap",
                core.commands
                    .first()
                    .second
                    .getValue("unavailable")
                    .jsonPrimitive.content,
            )
            assertEquals(
                2L,
                core.commands
                    .last()
                    .second
                    .getValue("gen")
                    .jsonPrimitive.content
                    .toLong(),
            )
        }
}
