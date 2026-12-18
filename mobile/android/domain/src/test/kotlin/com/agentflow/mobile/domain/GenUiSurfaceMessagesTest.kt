package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiActivity
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.domain.usecase.A2UiSurfaceReader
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
            val sources = listOf(
                messages,
                """"a2ui":{$messages}""",
                """"content":{$messages}""",
                """"a2ui":[$history]""",
                """"content":[$history]""",
                """"content":{"a2ui":{$messages}}""",
                """"content":{"a2ui":[$history]}""",
            )
            for (body in sources) {
                assertEquals(expected, stored(body))
                val activity = AgUiActivity("genui:bot-form", "genui", block(body), 1L)
                assertEquals(expected, GenUiActivityMapper.evaluate("봇", listOf(activity)).single())
            }
        }
    }

    @Test
    fun mixedUpdatesChangeOnlyTheAddressedNodeAndValue() {
        val body = """"kind":"form","title":"이전 제목","content":{"messages":[$bundled,
            {"updateComponents":{"surfaceId":"bot-form","components":[{"id":"title","component":"Text","text":"회의 결과"}]}},
            {"updateDataModel":{"surfaceId":"bot-form","path":"/form/topic","value":"수정한 안건","components":[{"id":"root","component":"Modal"}]}}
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
            {"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":[null,{"id":"title","component":[]}]}}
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

    private fun assertBlocked(history: String) {
        val body = """"kind":"form",$flat,"messages":[$history]"""
        assertTrue(history, stored(body) is GenUiGateResult.DegradedToProse)
    }

    @Test
    fun malformedOperationOrMissingOrMixedIdInvalidatesTheWholeHistory() {
        for (bad in listOf(
            "null",
            """{"unknown":{"surfaceId":"bot-form"}}""",
            """{"updateDataModel":null}""",
            """{"updateDataModel":{"surfaceId":"bot-form","value":{}},"deleteSurface":{"surfaceId":"bot-form"}}""",
            """{"updateDataModel":{"surfaceId":"other","path":"/form/topic","value":"다른 카드"}}""",
            """{"deleteSurface":{}}""",
            """{"deleteSurface":{"surfaceId":" "}}""",
            """{"deleteSurface":{"surfaceId":17}}""",
        )) assertBlocked("$bundled,$bad")
        assertBlocked(bundled.replace(""""surfaceId":"bot-form",""", ""))
    }

    @Test
    fun onlyExplicitLegacyComponentUpdatesAllowBadNodesOrLastDuplicateWins() {
        val later = title.replace("회의 준비", "회의 결과")
        for (batch in listOf("[null]", "[$title,$later]", "[$title,null,$later]", "true")) {
            val bad = """{"updateComponents":{"surfaceId":"bot-form","components":$batch}}"""
            assertBlocked("$bundled,$bad")
            assertBlocked("""$bundled,{"version":"1.0","updateComponents":{"surfaceId":"bot-form","components":$batch}}""")
        }
        val legacy = """{"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":[$title,null,$later]}}"""
        assertEquals("회의 결과", allowed(""""messages":[$split,$legacy]""").title)
    }

    @Test
    fun malformedOrUnsafePathsCannotRetainOrOverwriteTheForm() {
        for (path in listOf("[]", "null", "7", "\"form/topic\"", "\"/form/~2\"", "\"/constructor/x\"", "\"/form/__proto__\"")) {
            assertBlocked("""$bundled,{"updateDataModel":{"surfaceId":"bot-form","path":$path,"value":$model}}""")
        }
        assertBlocked("""$bundled,{"updateDataModel":{"surfaceId":"bot-form","path":"/form/topic"}}""")
        assertBlocked("""$bundled,{"updateDataModel":{"surfaceId":"bot-form","value":[]}}""")
    }

    @Test
    fun updateBeforeCreationCannotManufactureAFormAndRecreationDropsOldState() {
        assertBlocked(update)
        assertBlocked("$update,$bundled")
        assertBlocked("""{"updateDataModel":{"surfaceId":"bot-form","value":$model}},$bundled""")
        assertBlocked("""$bundled,{"createSurface":{"surfaceId":"bot-form"}}""")
        val recreated = bundled.replace(""","dataModel":$model""", "")
        assertEquals("", allowed(""""messages":[$bundled,$recreated]""").payload.fields.single().value)
    }

    @Test
    fun multipleMessageSourcesCannotHideDeletion() {
        val deleted = """[{"deleteSurface":{"surfaceId":"bot-form"}}]"""
        for (other in listOf(
            """"a2ui":{"messages":$deleted}""",
            """"content":{"messages":$deleted}""",
            """"content":{"a2ui":$deleted}""",
            """"content":$deleted""",
            """"a2ui":{"messages":null}""",
        )) assertTrue(stored(""""messages":[$bundled],$other""") is GenUiGateResult.DegradedToProse)
    }

    @Test
    fun bothDeclaredKindsMustAgreeWithTheValidatedForm() {
        for (declarations in listOf(
            """"componentType":"form","kind":"table"""",
            """"componentType":"table","kind":"form"""",
            """"componentType":"form","kind":[]""",
        )) assertTrue(stored("""$declarations,"messages":[$bundled]""") is GenUiGateResult.DegradedToProse)
        assertEquals(allowed(flat), stored(""""componentType":"form","kind":" form ","messages":[$bundled]"""))
    }

    @Test
    fun replayUsesTrimmedSurfaceMetadataAndKeepsTheStoredBlockId() {
        val history = """{"createSurface":{
            "surfaceId":" wire-id ","root":" ","rootId":" root ","kindHint":" form ","kind":"table",$flat
        }}"""
        val body = """"messages":[$history]"""
        val surface = requireNotNull(A2UiSurfaceReader.read(block(body), "bot-form")).surface
        assertEquals("wire-id", surface.surfaceId)
        assertEquals("root", surface.root)
        assertEquals("form", surface.kindHint)
        assertEquals("bot-form", allowed(body).blockId)
    }
}
