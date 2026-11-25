package com.agentflow.mobile.core.agui

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class JsonPatchApplierTest {

    @Test
    fun appliesAddReplaceRemoveOnNestedObjectsAndArrays() {
        val initial = JsonObject(
            mapOf(
                "bot" to JsonObject(
                    mapOf(
                        "state" to JsonPrimitive("IDLE"),
                        "pending" to JsonPrimitive(0),
                    ),
                ),
                "steps" to JsonArray(listOf(JsonPrimitive("init"))),
                "legacy" to JsonPrimitive("drop-me"),
            ),
        )

        val ops = listOf(
            JsonPatchOp.Replace("/bot/state", JsonPrimitive("WORKING")),
            JsonPatchOp.Replace("/bot/pending", JsonPrimitive(2)),
            JsonPatchOp.Add("/bot/activeRun", JsonPrimitive("run_1")),
            JsonPatchOp.Add("/steps/-", JsonPrimitive("verify")),
            JsonPatchOp.Remove("/legacy"),
        )

        val result = JsonPatchApplier.apply(initial, ops)
        assertEquals("WORKING", result["bot"]!!.jsonObject["state"]!!.jsonPrimitive.content)
        assertEquals(2, result["bot"]!!.jsonObject["pending"]!!.jsonPrimitive.int)
        assertEquals("run_1", result["bot"]!!.jsonObject["activeRun"]!!.jsonPrimitive.content)
        assertEquals(2, result["steps"]!!.jsonArray.size)
        assertEquals("verify", result["steps"]!!.jsonArray[1].jsonPrimitive.content)
        assertFalse(result.containsKey("legacy"))
    }

    @Test
    fun unescapesRfc6901PointerTokens() {
        val initial = JsonObject(mapOf("a/b" to JsonObject(mapOf("m~n" to JsonPrimitive(1)))))
        val patched = JsonPatchApplier.apply(
            initial,
            listOf(JsonPatchOp.Replace("/a~1b/m~0n", JsonPrimitive(42))),
        )
        assertEquals(42, patched["a/b"]!!.jsonObject["m~n"]!!.jsonPrimitive.int)
    }

    @Test(expected = JsonPatchException::class)
    fun failsFastWhenReplacingMissingKey() {
        JsonPatchApplier.apply(
            JsonObject(emptyMap()),
            listOf(JsonPatchOp.Replace("/doesNotExist", JsonPrimitive(true))),
        )
    }

    @Test(expected = JsonPatchException::class)
    fun rejectsPrototypePollutingPointerSegments() {
        JsonPatchApplier.apply(
            JsonObject(emptyMap()),
            listOf(JsonPatchOp.Add("/__proto__/polluted", JsonPrimitive(true))),
        )
    }
}
