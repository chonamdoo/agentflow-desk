package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.A2UiRawJson
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiRawFrameTest {
    private val open = snapshot("""{"blockId":"gen_1","kind":"choice_list","options":[{"id":"a"}]}""")

    private fun snapshot(content: String, activityType: String = "genui", timestamp: Int = 1): String =
        """{"type":"ACTIVITY_SNAPSHOT","messageId":"genui:saved","activityType":"$activityType","content":$content,"timestamp":$timestamp}"""

    private fun delta(patch: String, activityType: String = "genui"): String =
        """{"type":"ACTIVITY_DELTA","messageId":"genui:saved","activityType":"$activityType","patch":$patch,"timestamp":2}"""

    private fun reduce(vararg frames: String): AgUiStreamState =
        frames.fold(AgUiStreamState()) { state, frame -> AgUiStateReducer.reduce(state, AgUiEventParser.parse(frame)) }

    private fun content(state: AgUiStreamState): JsonObject = state.activities.getValue("genui:saved").content

    @Test
    fun malformedUpdatesCloseTheOpenBlockAndKeepItsIdentity() {
        val deep = "[".repeat(100_000) + "]".repeat(100_000)
        val frames = listOf(
            snapshot("""{"blockId":"gen_1","block\u0049d":"gen_1","kind":"choice_list"}"""),
            snapshot("""{"blockId":"gen_1","kind":"choice_list","note":01}"""),
            snapshot("""{"blockId":"gen_1","kind":"choice_list","note":"\ud83d"}"""),
            snapshot("""{"blockId":"gen_1","kind":"choice_list","note":$deep}"""),
            snapshot("""{"blockId":"gen_1","kind":"choice_list","options":[,]}"""),
            snapshot("""{"blockId":"gen_2","kind":"choice_list"}"""),
            snapshot("""{"blockId":null,"kind":"choice_list"}"""),
            snapshot("""[]"""),
            snapshot("""{"blockId":"gen_1","kind":""").dropLast(16),
            delta("""[{"op":"replace","path":"/kind","value":oops}]"""),
            delta("""[{"op":"replace","path":"/missing","value":1}]"""),
            delta("""[{"op":"unknown","path":"/kind","value":1}]"""),
        )
        assertFalse(A2UiRawJson.isRejected(content(reduce(open))))
        frames.forEachIndexed { index, frame ->
            val closed = content(reduce(open, frame))
            assertTrue("frame $index", A2UiRawJson.isRejected(closed))
            assertEquals("frame $index", "gen_1", closed.getValue("blockId").jsonPrimitive.content)
        }
    }

    @Test
    fun onlyAFullReplacementReopensARejectedBlock() {
        val broken = snapshot("""{"blockId":"gen_1","note":01}""")
        val patched = reduce(open, broken, delta("""[{"op":"add","path":"/kind","value":"choice_list"}]"""))
        assertTrue(A2UiRawJson.isRejected(content(patched)))
        assertFalse(A2UiRawJson.isRejected(content(reduce(open, broken, open))))
    }

    @Test
    fun repeatedDeltasCannotGrowPastTheDepthLimit() {
        var state = reduce(open)
        var path = "/n"
        repeat(A2UiRawJson.MAX_DEPTH + 1) {
            state = AgUiStateReducer.reduce(state, AgUiEventParser.parse(delta("""[{"op":"add","path":"$path","value":{}}]""")))
            path += "/n"
        }
        assertTrue(A2UiRawJson.isRejected(content(state)))
    }

    @Test
    fun updatesNeverCrossTheGenUiBoundary() {
        val patch = """[{"op":"add","path":"/title","value":"x"}]"""
        val genui = content(reduce(open))
        assertEquals(genui, content(reduce(open, snapshot("""{"a":1}""", "PROGRESS"))))
        assertEquals(genui, content(reduce(open, delta(patch, "PROGRESS"))))

        val progress = snapshot("""{"a":1}""", "PROGRESS")
        for (frame in listOf(open, delta(patch))) {
            val activity = reduce(progress, frame).activities.getValue("genui:saved")
            assertEquals("PROGRESS", activity.activityType)
            assertEquals(setOf("a"), activity.content.keys)
        }
        assertEquals("x", content(reduce(open, delta(patch, "GENUI"))).getValue("title").jsonPrimitive.content)
    }

    @Test
    fun ordinaryEventsKeepTheirExistingTolerance() {
        val state = reduce(snapshot("""{"a":1,"a":2}""", "PROGRESS"))
        assertEquals("2", content(state).getValue("a").jsonPrimitive.content)
        assertNotNull(AgUiEventParser.parse("""{"type":"CUSTOM","name":"x","name":"y","value":{"a":01},"timestamp":1}"""))
        assertThrows(AgUiParseException::class.java) { AgUiEventParser.parse("""{"type":"CUSTOM","name":""") }
    }
}
