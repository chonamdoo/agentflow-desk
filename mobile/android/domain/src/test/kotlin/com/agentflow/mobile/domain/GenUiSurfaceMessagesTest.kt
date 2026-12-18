package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.GenUiActivityMapper
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class GenUiSurfaceMessagesTest {
    private val root = """{"id":"root","component":"Card","child":"column"}"""
    private val title = """{"id":"title","component":"Text","text":"회의 준비"}"""
    private val nodes = """[$root,
        {"id":"column","component":"Column","children":["title","topic","send"]},
        $title,
        {"id":"topic","component":"TextField","label":"안건","value":{"@path":"/form/topic"}},
        {"id":"send","component":"Button","label":"보내기","action":{"event":{"name":"form.submit"}}}
    ]"""
    private val model = """{"form":{"topic":"전시 일정"}}"""
    private val flat = """"components":$nodes,"dataModel":$model"""
    private val bundled = """{"version":"1.0","createSurface":{"surfaceId":"bot-form",$flat}}"""
    private val update = """{"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":$nodes}}"""
    private val split = """{"version":"0.9.1","createSurface":{"surfaceId":"bot-form"}},$update,
        {"version":"0.9.1","updateDataModel":{"surfaceId":"bot-form","value":$model}}"""

    private fun block(body: String): JsonObject =
        Json.parseToJsonElement("""{"blockId":"bot-form",$body}""").jsonObject

    private fun stored(body: String) = GenUiActivityMapper.evaluateStoredBlocks("봇", listOf(block(body))).singleOrNull()

    private fun allowed(body: String) = stored(body) as GenUiGateResult.Allowed

    @Test
    fun bundledAndSplitMessagesRestoreSameBotFormAcrossStoredAndLiveBlocks() {
        val expected = allowed(flat)
        assertEquals(GenUiAllowedKind.FORM, expected.kind)
        assertEquals("회의 준비", expected.title)
        assertEquals("전시 일정", expected.payload.fields.single().value)
        for (history in listOf(bundled, split)) {
            val messages = """"messages":[$history]"""
            for (body in listOf(messages, """"a2ui":{$messages}""", """"content":{$messages}""", """"a2ui":[$history]""", """"content":[$history]""")) {
                assertEquals(expected, stored(body))
                val activity = AgUiActivity("genui:bot-form", "genui", block(body), 1L)
                assertEquals(expected, GenUiActivityMapper.evaluate("봇", listOf(activity)).single())
            }
        }
    }

    @Test
    fun mixedUpdatesChangeOnlyTheAddressedNodeAndValue() {
        val body = """"kind":"form","title":"이전 제목","content":{"messages":[$bundled,
            {"updateComponents":{"surfaceId":"bot-form","components":[null,$title,{"id":"title","component":"Text","text":"회의 결과"}]}},
            {"updateDataModel":{"surfaceId":"bot-form","path":"/form/topic","value":"수정한 안건","components":[{"id":"root","component":"Modal"}]}},
            {"updateDataModel":{"surfaceId":"other","path":"/form/topic","value":"다른 카드"}}
        ]}"""
        val result = allowed(body)
        assertEquals("회의 결과", result.title)
        assertEquals("수정한 안건", result.payload.fields.single().value)
        assertEquals("전시 일정", allowed(""""messages":[$bundled]""").payload.fields.single().value)
    }

    @Test
    fun deletedUnsupportedAndMalformedSurfacesCannotReviveFromUpdatesOrFlatFallback() {
        for (bad in listOf(
            """{"deleteSurface":{"surfaceId":"bot-form"}}""",
            bundled.replace("1.0", "2.0"),
            bundled.replace(nodes, "[$root,$root]"),
            bundled.replace(nodes, "[$root,null]"),
            bundled.replace(nodes, "true"),
            bundled.replace(model, "[]"),
            bundled.replace(title, """{"id":{},"component":"Text"}"""),
        )) {
            val history = "$bundled,$bad,$update"
            val body = """"kind":"form",$flat,"content":{"messages":[$history]}"""
            assertTrue(stored(body) is GenUiGateResult.DegradedToProse)
            assertEquals(allowed(flat), stored(""""messages":[$history,$bundled]"""))
        }
    }

    @Test
    fun legacyMalformedUpdatesDoNotDamageEarlierNodesOrSubmittedStatus() {
        val body = """"status":"submitted","approvalId":"decision","messages":[$split,
            {"updateComponents":{"surfaceId":"bot-form","components":[null,{"id":"title","component":[]}]}}
        ]"""
        val result = allowed(body)
        assertTrue(result.isSubmitted)
        assertEquals("decision", result.approvalId)
        assertEquals("회의 준비", result.title)
        assertEquals("전시 일정", result.payload.fields.single().value)
    }

    @Test
    fun malformedEnvelopesAndConflictingKindDoNotRestoreOldFields() {
        for (messages in listOf("null", "{}", "[null]", "[]", """[{"updateDataModel":{},"createSurface":{}}]""")) {
            assertTrue(stored("""$flat,"messages":$messages""") is GenUiGateResult.DegradedToProse)
        }
        assertTrue(stored(""""kind":"table",$flat,"messages":[$bundled]""") is GenUiGateResult.DegradedToProse)
        val stale = """"a2ui":{$flat},"messages":[$bundled,{"deleteSurface":{"surfaceId":"bot-form"}}]"""
        assertTrue(stored(stale) is GenUiGateResult.DegradedToProse)
    }

    @Test
    fun legacyAliasesAndEscapedPointerPreserveSiblingValues() {
        val history = split.replace("createSurface", "beginRendering")
            .replace("updateComponents", "surfaceUpdate")
            .replace("updateDataModel", "dataModelUpdate")
            .replace("/form/topic", "/form/to~1pic~0")
        val body = """"messages":[$history,
            {"updateDataModel":{"surfaceId":"bot-form","path":"/form/to~1pic~0","value":"새 안건"}},
            {"updateDataModel":{"surfaceId":"bot-form","path":"/form/other","value":"다른 값"}}
        ]"""
        assertEquals("새 안건", allowed(body).payload.fields.single().value)
    }
}
