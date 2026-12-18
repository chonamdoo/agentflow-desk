package com.agentflow.mobile.core.agui

import com.agentflow.mobile.core.model.A2UiRawJson
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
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

    private fun activity(state: AgUiStreamState): AgUiActivity = state.activities.getValue("genui:saved")

    private fun assertClosed(expectedId: String?, state: AgUiStreamState) {
        assertTrue(A2UiRawJson.isRejected(content(state)))
        assertEquals(AgUiRejection(expectedId), activity(state).rejection)
    }

    @Test
    fun escapedActivityTypeIsCheckedLikeThePlainOne() {
        for (type in listOf("genu\\u0069", "\\u0047ENUI")) {
            assertClosed("gen_1", reduce(open, snapshot("""{"blockId":"gen_1","note":01}""", type)))
            assertClosed("gen_1", reduce(open, snapshot("""{"blockId":"gen_1","note":1,"note":2}""", type)))
            assertEquals(null, activity(reduce(snapshot("""{"blockId":"gen_1"}""", type))).rejection)

            val unprefixed = snapshot("""{"blockId":"gen_1","note":1e400}""", type).replace("genui:saved", "m1")
            assertEquals(AgUiRejection(null), reduce(unprefixed).activities.getValue("m1").rejection)
        }
    }

    @Test
    fun onlyAsciiLettersAreFoldedInTheActivityType() {
        for (type in listOf("genu\u0131", "genu\\u0131", "GENU\u0130", "genui ", "genu")) {
            assertFalse(A2UiRawJson.isGenUiActivity(type))
            assertEquals(content(reduce(open)), content(reduce(open, snapshot("""{"a":1}""", type))))
        }
        assertTrue(A2UiRawJson.isGenUiActivity("GeNuI"))
    }

    @Test
    fun submittedIdentityIsNeverRemovedOrReplaced() {
        val patches = listOf(
            """[{"op":"remove","path":"/blockId"}]""",
            """[{"op":"replace","path":"/blockId","value":"saved"}]""",
            """[{"op":"replace","path":"/blockId","value":null}]""",
            """[{"op":"replace","path":"/blockId","value":17}]""",
            """[{"op":"replace","path":"","value":{"kind":"choice_list","options":[{"id":"a"}]}}]""",
        )
        for (patch in patches) assertClosed("gen_1", reduce(open, delta(patch)))

        val partial = snapshot("""{"blockId":"saved"}""").replace("\"timestamp\"", "\"replace\":false,\"timestamp\"")
        assertClosed("gen_1", reduce(open, partial))
        assertClosed("gen_1", reduce(open, snapshot("""{"kind":"choice_list"}""")))

        val implicit = snapshot("""{"kind":"choice_list"}""")
        assertClosed("saved", reduce(implicit, delta("""[{"op":"add","path":"/blockId","value":"gen_2"}]""")))
        assertEquals(null, activity(reduce(implicit, delta("""[{"op":"add","path":"/blockId","value":"saved"}]"""))).rejection)
    }

    @Test
    fun rejectionOnlyEndsWithAValidFullSnapshotOfTheSameBlock() {
        val broken = snapshot("""{"blockId":"gen_1","note":01}""")
        val body = """{"blockId":"gen_1","kind":"choice_list","options":[{"id":"a"}]}"""
        val partial = snapshot(body).replace("\"timestamp\"", "\"replace\":false,\"timestamp\"")
        val attempts = listOf(
            delta("""[{"op":"remove","path":"/a2uiRejected"}]"""),
            delta("""[{"op":"remove","path":"/a2uiRejected"},{"op":"add","path":"/kind","value":"choice_list"}]"""),
            delta("""[{"op":"replace","path":"","value":$body}]"""),
            partial,
            snapshot("""{"blockId":"gen_2","kind":"choice_list"}"""),
            snapshot("""{"kind":"choice_list"}"""),
            snapshot("""{"blockId":"gen_1","botId":17}"""),
        )
        for (attempt in attempts) assertClosed("gen_1", reduce(open, broken, attempt))

        val afterAll = reduce(open, broken, *attempts.toTypedArray())
        assertClosed("gen_1", afterAll)
        assertEquals(null, activity(AgUiStateReducer.reduce(afterAll, AgUiEventParser.parse(open))).rejection)
    }

    @Test
    fun deltaWithoutASnapshotNeverCreatesACard() {
        val state = reduce(delta("""[{"op":"replace","path":"","value":{"blockId":"gen_1","kind":"choice_list"}}]"""))
        assertTrue(state.activities.isEmpty())
    }

    @Test
    fun rawInvalidDeltaOnlyClosesAnExistingCard() {
        val deep = "[".repeat(A2UiRawJson.MAX_DEPTH + 2) + "]".repeat(A2UiRawJson.MAX_DEPTH + 2)
        val duplicated = delta("""[{"op":"add","path":"/title","value":"x","value":"y"}]""")
        val invalid = listOf(
            duplicated,
            duplicated.replace("ACTIVITY_DELTA", "ACTIVITY\\u005fDELTA"),
            delta("""[{"op":"add","path":"/meta","value":$deep}]"""),
            delta("""[{"op":"unknown","path":"/title"}]"""),
            delta("[]").replace("\"activityType\":\"genui\",", ""),
        )
        for (frame in invalid) {
            val rejected = AgUiEventParser.parse(frame) as AgUiEvent.GenUiRejected
            assertEquals(frame, "genui:saved", rejected.messageId)
            assertFalse(frame, rejected.isTrustedSnapshot)
            assertTrue(frame, reduce(frame).activities.isEmpty())
            assertEquals(frame, null, activity(reduce(frame, open)).rejection)
            assertClosed("gen_1", reduce(open, frame))
            assertEquals(frame, null, reduce(open, frame).lastError)
            assertClosed("gen_1", reduce(open, frame, delta("""[{"op":"add","path":"/title","value":"x"}]""")))
            assertEquals(frame, null, activity(reduce(open, frame, open)).rejection)
        }
    }

    @Test
    fun rejectedFrameOfUncertainTypeNeverCreatesACard() {
        val body = """"activityType":"genui","messageId":"genui:saved","content":{}"""
        val uncertain = listOf(
            """{"type":ACTIVITY_SNAPSHOT,$body}""",
            """{"type":ACTIVITY_DELTA,$body}""",
            """{"type":"ACTIVITY_SNAPSHOT","type":"ACTIVITY_DELTA",$body}""",
            """{"type":"CUSTOM","type":"ACTIVITY_SNAPSHOT",$body}""",
            """{$body,"type":"ACTIVITY_SNAP""",
        )
        for (frame in uncertain) {
            assertTrue(frame, reduce(frame).activities.isEmpty())
            assertClosed("gen_1", reduce(open, frame))
        }
        assertClosed(null, reduce(snapshot("""{"blockId":"gen_1","note":01}""")))
    }

    @Test
    fun numbersMustBeFiniteInSnapshotsAndPatches() {
        for (number in listOf("1e400", "-1e400", "1" + "0".repeat(400))) {
            assertClosed("gen_1", reduce(open, snapshot("""{"blockId":"gen_1","meta":{"n":[$number]}}""")))
            assertClosed("gen_1", reduce(open, delta("""[{"op":"add","path":"/meta","value":$number}]""")))
        }
        assertEquals(null, activity(reduce(snapshot("""{"blockId":"gen_1","n":[0e400,1e308]}"""))).rejection)
    }

    @Test
    fun limitsAreCountedFromTheContentRoot() {
        fun nested(depth: Int) = "[".repeat(depth) + "]".repeat(depth)
        fun wide(count: Int) = "[" + List(count) { "1" }.joinToString(",") + "]"
        val depth = A2UiRawJson.MAX_DEPTH
        assertEquals(null, activity(reduce(snapshot("""{"meta":${nested(depth)}}"""))).rejection)
        assertClosed(null, reduce(snapshot("""{"meta":${nested(depth + 1)}}""")))

        val add = """[{"op":"add","path":"/meta","value":"""
        assertEquals(null, activity(reduce(open, delta("$add${nested(depth)}}]"))).rejection)
        assertClosed("gen_1", reduce(open, delta("$add${nested(depth + 1)}}]")))

        val nodes = A2UiRawJson.MAX_NODES
        assertEquals(null, activity(reduce(snapshot("""{"meta":${wide(nodes - 2)}}"""))).rejection)
        assertClosed(null, reduce(snapshot("""{"meta":${wide(nodes - 1)}}""")))
        assertClosed("gen_1", reduce(open, delta("$add${wide(nodes - 5)}}]")))
    }

    @Test
    fun unsafeIdentifiersNeverReplaceAnOpenCard() {
        val longest = "a".repeat(A2UiRawJson.IDENTIFIER_BYTES)
        assertEquals(null, activity(reduce(snapshot("""{"blockId":"$longest"}"""))).rejection)
        for (id in listOf("\"${longest}a\"", "\"bot-\\u212a\"", "\" \"", "null", "17", "{}")) {
            assertClosed("gen_1", reduce(open, snapshot("""{"blockId":$id,"kind":"choice_list"}""")))
        }
        val foreign = open.replace("genui:saved", "genui:bot-\\u212a")
        val state = reduce(open, foreign)
        assertEquals(null, activity(state).rejection)
        assertEquals(AgUiRejection(null), state.activities.getValue("genui:bot-\u212a").rejection)
        assertFalse("blockId" in state.activities.getValue("genui:bot-\u212a").content)

        val numeric = open.replace("\"genui:saved\"", "17")
        assertThrows(AgUiParseException::class.java) { AgUiEventParser.parse(numeric) }
    }

    private fun assertNotDispatched(frame: String) {
        assertThrows(frame.take(200), AgUiParseException::class.java) { AgUiEventParser.parse(frame) }
    }

    @Test
    fun repeatedTypesCannotHideAGenUiFrame() {
        val body = """"messageId":"genui:saved","content":{"blockId":"gen_1","kind":"form"},"patch":[],"timestamp":2"""
        val headers = listOf(
            """"type":"CUSTOM","type":"ACTIVITY_SNAPSHOT","activityType":"genui"""",
            """"type":"CUSTOM","ty\u0070e":"ACTIVITY\u005fDELTA","activityType":"genu\u0069"""",
            """"type":"ACTIVITY_SNAPSHOT","type":"CUSTOM","activityType":"genui"""",
            """"type":"ACTIVITY_SNAPSHOT","activityType":"genui","activityType":"PROGRESS"""",
            """"type":"ACTIVITY_SNAPSHOT","activityType":"PROGRESS","activity\u0054ype":"GENUI"""",
            """"type":"ACTIVITY_SNAPSHOT","activityType":genui""",
            """"type":ACTIVITY_SNAPSHOT,"activityType":"genui"""",
        )
        for (header in headers) {
            assertClosed("gen_1", reduce(open, "{$header,$body}"))
            assertClosed("gen_1", reduce(open, "{$body,$header}"))
        }
    }

    @Test
    fun untypedFrameOfAGenUiMessageClosesItsCard() {
        val typed = "\"activityType\":\"genui\","
        for (frame in listOf(snapshot("""{"blockId":"gen_1"}"""), delta("[]"))) {
            for (type in listOf("", "\"activityType\":null,", "\"activityType\":\"\",", "\"activityType\":17,", "\"activityType\":{},")) {
                val untyped = frame.replace(typed, type)
                assertClosed("gen_1", reduce(open, untyped))
                assertClosed("gen_1", reduce(open, untyped.replace("genui:saved", "\\u0067enui:saved")))
            }
        }
        assertNotDispatched(snapshot("{}").replace(typed, "").replace("genui:saved", "m1"))
    }

    @Test
    fun ambiguousMessageIdIsNeverDispatched() {
        val id = "\"messageId\":\"genui:saved\""
        val second = listOf(id, "\"messageId\":\"genui:other\"", "\"message\\u0049d\":\"genui:saved\"", "\"messageId\":17")
        for (extra in second) {
            assertNotDispatched(open.replace(id, "$id,$extra"))
            assertNotDispatched(open.replace(id, "$extra,$id"))
            assertNotDispatched(open.replace(id, "$id,$extra").replace("\"activityType\":\"genui\",", ""))
        }
        for (value in listOf("17", "null", "\"\"", "{}", "\"genui:\\ud83d\"")) {
            assertNotDispatched(open.replace(id, "\"messageId\":$value"))
        }
    }

    @Test
    fun identityAfterAMismatchedContainerIsNotTrusted() {
        val type = """"type":"ACTIVITY_SNAPSHOT","activityType":"genui""""
        val id = """"messageId":"genui:saved""""
        for (broken in listOf("""{"a":[}]""", """{"a":1]""", "[{]}", "[}")) {
            assertNotDispatched("""{$type,"content":$broken,$id,"timestamp":2}""")
            assertNotDispatched("""{"content":$broken,$type,$id,"timestamp":2}""")
            assertClosed("gen_1", reduce(open, """{$type,$id,"content":$broken,"timestamp":2}"""))
        }
    }

    @Test
    fun frameCutBeforeItsTypeClosesTheKnownCard() {
        val id = """"messageId":"genui:saved""""
        val header = """$id,"activityType":"genui""""
        val type = """"type":"ACTIVITY_SNAPSHOT""""
        for (broken in listOf("""{"a":[1}}""", """{"a":1]""", "[}")) {
            assertClosed("gen_1", reduce(open, """{$header,"content":$broken,$type}"""))
            assertNotDispatched("""{$id,"content":$broken,$type}""")
            assertNotDispatched("""{$id,"activityType":"PROGRESS","content":$broken,$type}""")
            assertNotDispatched("""{$header,$id,"content":$broken,$type}""")
            assertNotDispatched("""{"type":"CUSTOM",$header,"value":$broken}""")
        }
        assertClosed("gen_1", reduce(open, """{$header,"type":"ACTIVITY_SNAP"""))
        assertNotDispatched("""{$header,"content":{}}""")
    }

    @Test
    fun repeatedKeyWithAMalformedValueStillMakesTheMessageIdAmbiguous() {
        val type = """"type":"ACTIVITY_SNAPSHOT","activityType":"genui""""
        val id = """"messageId":"genui:saved""""
        for (key in listOf("messageId", "message\\u0049d")) {
            for (value in listOf("[", "[}", "{\"a\":[1}}", "\"genui:other", "")) {
                assertNotDispatched("""{$type,$id,"$key":$value""")
                assertNotDispatched("""{$id,"$key":$value,$type}""")
                assertNotDispatched("""{"activityType":"genui",$id,"$key":$value,"type":"ACTIVITY_SNAPSHOT"}""")
            }
        }
    }

    @Test
    fun partlyUntypedDuplicatesCloseTheCardOfAGenUiMessage() {
        val typed = "\"activityType\":\"genui\""
        val progress = "\"activityType\":\"PROGRESS\""
        for (value in listOf("null", "\"\"", "17", "{}", "[]")) {
            val untyped = "\"activity\\u0054ype\":$value"
            for (types in listOf("$untyped,$progress", "$progress,$untyped")) {
                for (frame in listOf(open, delta("[]"))) {
                    assertClosed("gen_1", reduce(open, frame.replace(typed, types)))
                }
            }
        }
        assertEquals("PROGRESS", activity(reduce(open.replace(typed, progress))).activityType)
    }

    @Test
    fun liveBotIdMustBeExactWhenPresent() {
        fun withBot(botId: String) = snapshot("""{"blockId":"gen_1","botId":$botId}""")
        val longest = "a".repeat(A2UiRawJson.IDENTIFIER_BYTES)
        for (botId in listOf("\"bot-K\"", "\"$longest\"")) {
            assertEquals(botId, null, activity(reduce(open, withBot(botId))).rejection)
        }
        val invalid = listOf("\"bot-\\u212a\"", "\"a b\"", "\" bot-K\"", "\"bot-K \"", "\"-bot\"", "\" \"", "\"\"", "null", "17", "\"${longest}a\"")
        for (botId in invalid) {
            assertClosed("gen_1", reduce(open, withBot(botId)))
            assertClosed("gen_1", reduce(open, delta("""[{"op":"add","path":"/botId","value":$botId}]""")))
        }
    }

    @Test
    fun unknownEnvelopeFieldsAreValidatedAndBounded() {
        fun extended(extra: String) = open.dropLast(1) + ",$extra}"
        fun nested(depth: Int) = "[".repeat(depth) + "]".repeat(depth)
        fun wide(count: Int) = "[" + List(count) { "1" }.joinToString(",") + "]"
        val half = wide(A2UiRawJson.MAX_NODES / 2)
        val rejected = listOf(
            "\"meta\":1,\"meta\":1",
            "\"meta\":1,\"met\\u0061\":1",
            """"meta":{"x":[{"y":1,"y":2}]}""",
            """"meta":01""",
            "\"meta\":${nested(A2UiRawJson.MAX_DEPTH + 2)}",
            "\"meta\":${nested(100_000)}",
            "\"meta\":${wide(A2UiRawJson.MAX_NODES)}",
            "\"meta\":$half,\"more\":$half,\"last\":${wide(100)}",
        )
        for (extra in rejected) assertClosed("gen_1", reduce(open, extended(extra)))
        for (extra in listOf("\"meta\":{\"x\":[{\"y\":1},{\"y\":2}]}", "\"meta\":${nested(A2UiRawJson.MAX_DEPTH)}")) {
            assertEquals(null, activity(reduce(open, extended(extra))).rejection)
        }
    }

    @Test
    fun everySessionFollowsTheSharedTransitions() {
        val file = generateSequence(File(System.getProperty("user.dir")).canonicalFile) { it.parentFile }
            .map { File(it, "design/fixtures/a2ui-replay/session-transitions.json") }
            .first { it.isFile }
        val rows = Json.parseToJsonElement(file.readText()).jsonArray.map { it.jsonObject }
        val seen = mutableSetOf<String>()
        for (row in rows) {
            val name = row.getValue("name").jsonPrimitive.content
            val frames = row.getValue("frames").jsonArray.map { it.jsonPrimitive.content }
            val expected = row.getValue("expected").jsonArray.map { it.jsonPrimitive.content }
            assertEquals(name, frames.size, expected.size)
            var state = AgUiStreamState()
            frames.zip(expected).forEachIndexed { index, (frame, status) ->
                val label = "$name[$index] $status"
                val event = try {
                    AgUiEventParser.parse(frame)
                } catch (refused: AgUiParseException) {
                    null
                }
                val next = if (event == null) state else AgUiStateReducer.reduce(state, event)
                when (status) {
                    "empty" -> assertTrue(label, next.activities.isEmpty())
                    "unchanged" -> assertEquals(label, state.activities, next.activities)
                    "open", "closed" -> {
                        assertNotNull(label, event)
                        assertEquals(label, setOf("genui:saved"), next.activities.keys)
                        val isClosed = status == "closed"
                        assertEquals(label, if (isClosed) AgUiRejection("gen_1") else null, activity(next).rejection)
                        assertEquals(label, isClosed, A2UiRawJson.isRejected(content(next)))
                        assertEquals(label, "gen_1", content(next).getValue("blockId").jsonPrimitive.content)
                    }
                    "rejected" -> {
                        assertEquals(label, setOf("genui:saved"), next.activities.keys)
                        assertEquals(label, AgUiRejection(null), activity(next).rejection)
                        assertTrue(label, A2UiRawJson.isRejected(content(next)))
                    }
                    else -> throw AssertionError("unknown state $label")
                }
                seen += status
                state = next
            }
        }
        assertEquals(setOf("empty", "open", "closed", "unchanged", "rejected"), seen)
    }

    @Test
    fun malformedEnvelopeNeverCreatesACardButClosesTheKnownOne() {
        val type = "\"type\":\"ACTIVITY_SNAPSHOT\""
        val malformed = listOf(
            open.replace(type, "\"type\":ACTIVITY_SNAPSHOT"),
            open.replace(type, "$type,$type"),
            open.replace("\"genui\"", "genui"),
            open.replace("\"activityType\":\"genui\",", ""),
            open.replace("\"activityType\":\"genui\"", "\"activityType\":\"\""),
            open.replace("\"activityType\":\"genui\"", "\"activityType\":\"genui\",\"activityType\":\"PROGRESS\""),
            open.replace("\"timestamp\":1", "\"timestamp\":1,\"timestamp\":1"),
            open.replace("\"timestamp\":1", "\"timestamp\":1,\"replace\":\"true\""),
            open.replace("\"timestamp\":1", "\"timestamp\":1,\"replace\":null"),
            open.replace("\"timestamp\":1", "\"timestamp\":1,\"meta\":01"),
            open.replace("\"timestamp\":1", "\"timestamp\":1,\"meta\":1,\"meta\":1"),
            open.replace("\"content\":", "\"content\":{},\"content\":"),
            open.replace("\"content\":", "\"contents\":"),
            open.dropLast(1),
            "$open x",
        ) + listOf("\"1\"", "null", "true", "{}", "1.5", "1e400", "01", "9223372036854775808", "1." + "0".repeat(63)).map {
            open.replace("\"timestamp\":1", "\"timestamp\":$it")
        }
        for (frame in malformed) {
            assertTrue(frame, reduce(frame).activities.isEmpty())
            assertClosed("gen_1", reduce(open, frame))
            assertEquals(frame, null, activity(reduce(open, frame, open)).rejection)
        }
        for (payload in listOf("""{"note":01}""", """{"a":1,"a":2}""", "oops", "[]", "null")) {
            assertClosed(null, reduce(snapshot(payload)))
        }
    }

    @Test
    fun onlyGenUiFramesMayOmitTheTimestamp() {
        val stamp = "\"timestamp\":1"
        val undated = open.replace(",$stamp", "")
        assertEquals(null, activity(reduce(undated)).rejection)
        assertTrue(activity(reduce(undated)).updatedAt > 1L)
        val patched = reduce(open, delta("""[{"op":"add","path":"/title","value":"x"}]""").replace(",\"timestamp\":2", ""))
        assertEquals("x", content(patched).getValue("title").jsonPrimitive.content)
        assertClosed(null, reduce(snapshot("""{"note":01}""").replace(",$stamp", "")))
        for ((number, expected) in listOf("7" to 7L, "7.0" to 7L, "7e0" to 7L, "-9223372036854775808" to Long.MIN_VALUE)) {
            val state = reduce(open.replace(stamp, "\"timestamp\":$number"))
            assertEquals(number, null, activity(state).rejection)
            assertEquals(number, expected, activity(state).updatedAt)
        }
        for (invalid in listOf("", ",\"timestamp\":null")) {
            assertNotDispatched(snapshot("""{"a":1}""", "PROGRESS").replace(",$stamp", invalid))
        }
    }

    private fun String.from(botId: String): String = replace("\"messageId\"", "\"botId\":$botId,\"messageId\"")

    @Test
    fun topLevelBotIdMustBeSingleAndExact() {
        val longest = "a".repeat(A2UiRawJson.IDENTIFIER_BYTES)
        for (botId in listOf("\"bot-K\"", "\"a._:/-9\"", "\"$longest\"")) {
            assertEquals(botId, null, activity(reduce(open.from(botId))).rejection)
        }
        val invalid = listOf(
            "\"bot-\\u212a\"", "\"a b\"", "\" bot-K\"", "\"bot-K \"", "\"-bot\"", "\" \"", "\"\"", "null", "17", "{}", "[\"bot-K\"]",
            "bot-K", "\"${longest}a\"", "\"bot-K\",\"botId\":\"bot-K\"", "\"bot-K\",\"bot\\u0049d\":\"bot-B\"",
        )
        val broken = snapshot("""{"blockId":"gen_1","note":01}""")
        val unquoted = open.replace("\"ACTIVITY_SNAPSHOT\"", "ACTIVITY_SNAPSHOT")
        for (botId in invalid) {
            for (frame in listOf(open, delta("[]"), broken, unquoted)) assertNotDispatched(frame.from(botId))
        }
        assertEquals("PROGRESS", activity(reduce(snapshot("""{"a":1}""", "PROGRESS").from("17"))).activityType)
    }

    @Test
    fun aCardBelongsToTheFirstBotThatNamedIt() {
        val fromA = open.from("\"bot-a\"")
        val brokenA = snapshot("""{"blockId":"gen_1","note":01}""").from("\"bot-a\"")
        val nestedB = snapshot("""{"blockId":"gen_1","botId":"bot-b","kind":"choice_list"}""")
        val foreign = listOf(
            open.from("\"bot-b\""),
            snapshot("""{"blockId":"gen_2","kind":"choice_list"}""").from("\"bot-b\""),
            brokenA.replace("bot-a", "bot-b"),
            fromA.replace("bot-a", "bot-b").replace("\"ACTIVITY_SNAPSHOT\"", "ACTIVITY_SNAPSHOT"),
            delta("""[{"op":"add","path":"/title","value":"x"}]""").from("\"bot-b\""),
            delta("""[{"op":"unknown","path":"/title"}]""").from("\"bot-b\""),
            nestedB,
            nestedB.from("\"bot-a\""),
        )
        val bound = listOf(reduce(fromA), reduce(open, fromA), reduce(fromA, open), reduce(fromA, brokenA))
        for (state in bound) {
            assertEquals("bot-a", activity(state).botId)
            for (frame in foreign) {
                assertEquals(frame, state.activities, AgUiStateReducer.reduce(state, AgUiEventParser.parse(frame)).activities)
            }
        }
        assertTrue(reduce(nestedB.from("\"bot-a\"")).activities.isEmpty())

        assertClosed("gen_1", reduce(fromA, brokenA, open))
        assertEquals(null, activity(reduce(fromA, brokenA, *foreign.toTypedArray(), fromA)).rejection)
        assertEquals("bot-a", activity(reduce(brokenA)).botId)
        assertEquals(reduce(brokenA).activities, reduce(brokenA, open.from("\"bot-b\"")).activities)
    }

    @Test
    fun streamBotIsTheOwnerOfEveryGenUiFrame() {
        fun onStream(state: AgUiStreamState, frame: String) =
            AgUiStateReducer.reduce(state, AgUiEventParser.parse(frame, streamBotId = "bot-a"))

        val owned = onStream(AgUiStreamState(), open)
        assertEquals("bot-a", activity(owned).botId)
        assertEquals(owned.activities, onStream(AgUiStreamState(), open.from("\"bot-a\"")).activities)
        for (frame in listOf(open, delta("[]"), open.replace("\"ACTIVITY_SNAPSHOT\"", "ACTIVITY_SNAPSHOT"))) {
            assertThrows(AgUiParseException::class.java) {
                AgUiEventParser.parse(frame.from("\"bot-b\""), streamBotId = "bot-a")
            }
        }
        val nested = snapshot("""{"blockId":"gen_1","botId":"bot-b"}""")
        assertTrue(onStream(AgUiStreamState(), nested).activities.isEmpty())
        assertEquals(owned.activities, onStream(owned, nested).activities)

        val renamed = onStream(owned, delta("""[{"op":"add","path":"/botId","value":"bot-b"}]"""))
        assertClosed("gen_1", renamed)
        assertEquals("bot-a", activity(renamed).botId)

        val closed = onStream(owned, snapshot("""{"blockId":"gen_1","note":01}"""))
        assertClosed("gen_1", closed)
        assertEquals(null, activity(onStream(closed, open)).rejection)
    }

    private fun partial(content: String): String =
        snapshot(content).replace("\"timestamp\"", "\"replace\":false,\"timestamp\"")

    @Test
    fun partialSnapshotNeverCreatesACard() {
        val body = """{"blockId":"gen_1","kind":"choice_list","options":[{"id":"a"}]}"""
        for (frame in listOf(partial(body), partial("""{"blockId":"gen_1","note":01}"""), partial("""{"messages":[]}"""), partial("[]"))) {
            assertTrue(frame, reduce(frame, frame).activities.isEmpty())
            assertEquals(frame, null, activity(reduce(frame, open)).rejection)
        }
        val updated = reduce(open, partial("""{"title":"x"}"""))
        assertEquals(null, activity(updated).rejection)
        assertEquals(setOf("blockId", "kind", "options", "title"), content(updated).keys)
        val ordinary = reduce(partial("""{"a":1}""").replace("\"genui\"", "\"PROGRESS\""))
        assertEquals(setOf("a"), content(ordinary).keys)
    }

    @Test
    fun anInvalidSurfaceStaysClosedAfterItIsRemoved() {
        val surfaces = listOf(
            "messages" to "[]",
            "messages" to "{}",
            "messages" to """[{"deleteSurface":{"surfaceId":"s"}}]""",
            "components" to "[1]",
            "components" to """[{"id":"root","component":"Unknown"}]""",
            "a2ui" to "{}",
        )
        for ((key, value) in surfaces) {
            val label = "$key $value"
            val remove = delta("""[{"op":"remove","path":"/$key"}]""")
            val additions = listOf(
                delta("""[{"op":"add","path":"/$key","value":$value}]"""),
                partial("""{"$key":$value}"""),
                snapshot("""{"blockId":"gen_1","kind":"choice_list","options":[{"id":"a"}],"$key":$value}"""),
            )
            for (add in additions) {
                assertClosed("gen_1", reduce(open, add))
                assertClosed("gen_1", reduce(open, add, remove, partial("""{"kind":"choice_list"}""")))
                assertClosed("gen_1", reduce(open, add, open.replace("gen_1", "gen_2")))
                assertEquals(label, null, activity(reduce(open, add, remove, open)).rejection)
            }
            assertNotNull(label, activity(reduce(open, additions.first())).rejectedSurface)

            val created = reduce(additions.last())
            assertClosed(null, created)
            assertEquals(label, "gen_1", content(created).getValue("blockId").jsonPrimitive.content)
            assertClosed(null, reduce(additions.last(), remove))
            assertEquals(label, null, activity(reduce(additions.last(), remove, open)).rejection)
        }
        assertEquals(null, activity(reduce(open, snapshot("""{"blockId":"gen_1","note":01}"""), open)).rejectedSurface)
    }

    @Test
    fun contentBotIsCheckedEvenWhenTheFrameIsMalformed() {
        val fromA = open.from("\"bot-a\"")
        val named = snapshot("""{"blockId":"gen_1","botId":"bot-b"}""").from("\"bot-a\"")
        val malformed = listOf(
            named.replace("\"timestamp\":1", "\"timestamp\":null"),
            named.replace("\"timestamp\":1", "\"timestamp\":1.5"),
            named.replace("\"timestamp\":1", "\"meta\":a\\b"),
            named.replace("\"timestamp\":1", "\"timestamp\":1,\"meta\":01"),
            named.replace("\"ACTIVITY_SNAPSHOT\"", "ACTIVITY_SNAPSHOT"),
            named.replace("\"activityType\":\"genui\",", ""),
            named.replace("\"content\":", "\"content\":{},\"content\":"),
            named.replace("\"botId\":\"bot-b\"", "\"bot\\u0049d\":\"bot-b\",\"note\":01"),
            named.replace("\"botId\":\"bot-b\"", "\"note\":a\\b,\"botId\":\"bot-b\""),
            named.replace("\"botId\":\"bot-b\"", "\"botId\":\"bot-a\",\"botId\":\"bot-b\""),
            named.substringBefore("},\"timestamp\"") + ",\"options\":[",
            named.dropLast(1),
        )
        val owned = reduce(fromA)
        for (frame in malformed) {
            assertTrue(frame, reduce(frame).activities.isEmpty())
            assertEquals(frame, owned.activities, reduce(fromA, frame).activities)
            assertClosed("gen_1", reduce(fromA, frame.replace("bot-b", "bot-a")))
            val unnamed = AgUiEventParser.parse(frame.replace("\"botId\":\"bot-a\",\"messageId\"", "\"messageId\""), streamBotId = "bot-a")
            assertEquals(frame, owned.activities, AgUiStateReducer.reduce(owned, unnamed).activities)
        }
        for (botId in listOf("17", "null", "{}", "\"bot-\\u212a\"", "bot-a")) {
            for (stamp in listOf("2", "null")) {
                val unknown = snapshot("""{"blockId":"gen_1","botId":$botId}""").replace("\"timestamp\":1", "\"timestamp\":$stamp")
                assertEquals(unknown, owned.activities, reduce(fromA, unknown).activities)
                assertClosed("gen_1", reduce(fromA, unknown.from("\"bot-a\"")))
            }
        }
    }

    @Test
    fun identityBehindABrokenValueIsNeverHidden() {
        val header = """"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{}"""
        val botHeader = header.replace("\"messageId\"", "\"botId\":\"bot-a\",\"messageId\"")
        for (broken in listOf("a\\b", "1 2", "\"x\" \"y\"", "\"abc", "{", "[", "[}", "{\"a\":1]", "")) {
            for (second in listOf("\"messageId\":\"genui:other\"", "\"message\\u0049d\" : 17", "\"messageId\":", "\"messageId\";\"genui:other\"")) {
                assertNotDispatched("""{$header,"meta":$broken,$second,"timestamp":2}""")
                assertNotDispatched("""{$header,"timestamp":2,"meta":$broken,$second""")
            }
            for (second in listOf("\"botId\":\"bot-b\"", "\"bot\\u0049d\":17", "\"botId\":a\\b")) {
                assertNotDispatched("""{$header,"meta":$broken,$second,"timestamp":2}""")
                assertNotDispatched("""{$botHeader,"meta":$broken,$second,"timestamp":2}""")
            }
            assertClosed("gen_1", reduce(open, """{$header,"meta":$broken,"timestamp":2}"""))
        }
        assertNotDispatched("""{$header,"timestamp":2},"messageId":"genui:other"}""")
        assertNotDispatched("""{$header,"timestamp":2}{"botId":"bot-b"}""")
    }

    @Test
    fun aRoutingNameUsedAsAValueNeverHidesTheFrame() {
        val fromA = open.from("\"bot-a\"")
        for (name in listOf("messageId", "botId", "message\\u0049d")) {
            for (content in listOf("""{"title":"$name"}""", """{"tags":["$name","x"]}""", """{"tags":["x","$name"]}""")) {
                val frame = snapshot(content)
                for (cut in listOf(frame.dropLast(1), frame.substringBefore("},\"timestamp\""))) {
                    assertTrue(cut, reduce(cut).activities.isEmpty())
                    assertClosed("gen_1", reduce(open, cut))
                    val owned = reduce(fromA, cut)
                    assertClosed("gen_1", owned)
                    assertEquals(cut, "bot-a", activity(owned).botId)
                }
            }
        }
    }

    @Test
    fun timestampIsReadExactlyFromItsToken() {
        val stamp = "\"timestamp\":1"
        val exact = listOf(
            "0" to 0L, "-0.0" to 0L, "0e999999999999" to 0L, "1.50e1" to 15L, "100e-2" to 1L, "0.0010e+3" to 1L, "1e18" to 1_000_000_000_000_000_000L,
            "9007199254740993" to 9_007_199_254_740_993L, "9007199254740993.0" to 9_007_199_254_740_993L,
            "9223372036854775807.0" to Long.MAX_VALUE, "922337203685477580.7e1" to Long.MAX_VALUE,
            "-9223372036854775808.0" to Long.MIN_VALUE,
        )
        for ((token, expected) in exact) {
            val state = reduce(open.replace(stamp, "\"timestamp\":$token"))
            assertEquals(token, null, activity(state).rejection)
            assertEquals(token, expected, activity(state).updatedAt)
        }
        val inexact = listOf(
            "1.0000000000000001", "9007199254740992.5", "1e-1", "1e-400", "1e19", "1e999999999", "1e99999999999", "1e-99999999999",
            "9223372036854775808", "9223372036854775807.5", "-9223372036854775809", "-9223372036854775808.1",
        )
        for (token in inexact) {
            val frame = open.replace(stamp, "\"timestamp\":$token")
            assertTrue(token, reduce(frame).activities.isEmpty())
            assertClosed("gen_1", reduce(open, frame))
            assertClosed("gen_1", reduce(open, frame, frame))
        }
    }

    @Test
    fun aLookalikeMessageIdNeverBlocksTheRealOne() {
        val real = open.replace("genui:saved", "genui:bot-K")
        val lookalike = open.replace("genui:saved", "genui:bot-\u212a")
        for (frames in listOf(arrayOf(lookalike, real), arrayOf(real, lookalike))) {
            val activities = reduce(*frames).activities
            assertEquals(setOf("genui:bot-K", "genui:bot-\u212a"), activities.keys)
            assertEquals(null, activities.getValue("genui:bot-K").rejection)
            assertEquals(AgUiRejection(null), activities.getValue("genui:bot-\u212a").rejection)
        }
    }

    @Test
    fun customPayloadsMentioningGenUiStayOrdinary() {
        val frame = """{"type":"CUSTOM","name":"note","messageId":"genui:saved","activityType":"genui","value":{"type":"ACTIVITY_SNAPSHOT","a":1,"a":2},"timestamp":3}"""
        assertTrue(AgUiEventParser.parse(frame) is AgUiEvent.Custom)
        assertEquals(content(reduce(open)), content(reduce(open, frame)))
        val nested = snapshot("""{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","a":1,"a":2}""", "PROGRESS")
        assertEquals("PROGRESS", activity(reduce(nested)).activityType)
    }

    @Test
    fun ordinaryEventsKeepTheirExistingTolerance() {
        val deep = "[".repeat(40) + "]".repeat(40)
        val loose = reduce(snapshot("""{"n":1e400,"meta":$deep,"blockId":17}""", "PROGRESS"))
        assertEquals(setOf("n", "meta", "blockId"), content(loose).keys)
        assertEquals(null, activity(loose).rejection)
        val state = reduce(snapshot("""{"a":1,"a":2}""", "PROGRESS"))
        assertEquals("2", content(state).getValue("a").jsonPrimitive.content)
        assertNotNull(AgUiEventParser.parse("""{"type":"CUSTOM","name":"x","name":"y","value":{"a":01},"timestamp":1}"""))
        assertThrows(AgUiParseException::class.java) { AgUiEventParser.parse("""{"type":"CUSTOM","name":""") }
    }

    @Test
    fun truncatedKeysNestedObjectsAndMixedOwnersPreserveContext() {
        val fromA = open.from("\"bot-a\"")
        val owned = reduce(fromA)
        val truncatedKeys = listOf(
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"botId"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"messageId"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"bot\u0049d"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":"abc,"botId"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 "botId"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 "botId" "bot-b","timestamp":2}""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 "messageId";"genui:other"}""",
            """{"messageId":"genui:saved","meta":1 2,"type":"ACTIVITY_SNAPSHOT","activityType":"genui","content":{}}""",
            """{"type":"ACTIVITY_SNAPSHOT","messageId":"m1","meta":1 2,"activityType":"genui","content":{}}""",
        )
        for (frame in truncatedKeys) assertNotDispatched(frame)

        val truncatedContentOwner = """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"title":"hi","botId""""
        assertEquals(owned.activities, reduce(fromA, truncatedContentOwner).activities)
        assertClosed("gen_1", reduce(open, truncatedContentOwner))

        val nestedTruncations = listOf(
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}}""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"messageId":"genui:other"}""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"meta":{"botId":"bot-b"}}""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":1 2,"title":"botId"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":["botId"""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":{"a":1],"title":"say \"botId\": x"}""",
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{},"meta":{"a":1],"tags":["botId"""",
        )
        for (frame in nestedTruncations) {
            assertTrue(frame, reduce(frame).activities.isEmpty())
            assertClosed("gen_1", reduce(fromA, frame))
            assertClosed("gen_1", reduce(open, frame))
        }

        val invalidEscapedEnvelope = listOf(
            open.replace("\"timestamp\":1", "\"timestamp\":\"\\ud83d\""),
            open.replace("\"timestamp\":1", "\"replace\":\"\\q\",\"timestamp\":1"),
            open.replace("\"timestamp\":1", "\"patch\":\"\\ud83d\",\"timestamp\":1"),
        )
        for (frame in invalidEscapedEnvelope) {
            assertTrue(frame, reduce(frame).activities.isEmpty())
            assertClosed("gen_1", reduce(fromA, frame))
        }
        assertClosed(null, reduce(snapshot("\"\\ud83d\"")))

        val nestedBalancedOwned = listOf(
            snapshot("""{"options":[{"id":"a",}],"botId":"bot-a"}""", timestamp = 2),
            snapshot("""{"options":[,],"botId":"bot-a"}""", timestamp = 2),
            snapshot("""{"options":[1:2],"botId":"bot-a"}""", timestamp = 2),
            snapshot("""{"meta":{"a":1,,"b":2},"botId":"bot-a"}""", timestamp = 2),
            snapshot("""{"title":,"botId":"bot-a"}""", timestamp = 2),
            snapshot("""{"a":\x,"botId":"bot-a"}""", timestamp = 2),
            """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","meta":1 "x" 2,"content":{"botId":"bot-a"},"timestamp":2}""",
        )
        for (frame in nestedBalancedOwned) {
            assertClosed("gen_1", reduce(fromA, frame))
            assertEquals(frame, owned.activities, reduce(fromA, frame.replace("bot-a", "bot-b")).activities)
        }
        assertClosed(null, reduce(snapshot("""{"options":[1:2]}""", timestamp = 2)))

        val mixedSnapshot = """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","messageId":"genui:saved","content":{"botId":"bot-a","botId":null},"timestamp":1}"""
        val marker = reduce(mixedSnapshot)
        assertClosed(null, marker)
        assertEquals(null, activity(marker).botId)
        val validBotB = open.from("\"bot-b\"")
        val reopenedByB = AgUiStateReducer.reduce(marker, AgUiEventParser.parse(validBotB))
        assertEquals(null, activity(reopenedByB).rejection)
        assertEquals("bot-b", activity(reopenedByB).botId)
        assertEquals(owned.activities, reduce(fromA, mixedSnapshot).activities)
        assertClosed("gen_1", reduce(open, mixedSnapshot))

        val conflictingMixed = """{"type":"ACTIVITY_SNAPSHOT","activityType":"genui","botId":"bot-a","messageId":"genui:saved","content":{"botId":"bot-b","botId":null},"timestamp":1}"""
        assertTrue(reduce(conflictingMixed).activities.isEmpty())
        assertEquals(owned.activities, reduce(fromA, conflictingMixed).activities)
    }
}
