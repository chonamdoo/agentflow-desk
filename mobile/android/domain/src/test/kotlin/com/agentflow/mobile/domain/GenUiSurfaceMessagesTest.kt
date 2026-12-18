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
            "surfaceId":" wire-id ","root":" ","rootId":" root ","kindHint":" form ","kind":"form",$flat
        }}"""
        val body = """"messages":[$history]"""
        val surface = requireNotNull(A2UiSurfaceReader.read(block(body), "bot-form")).surface
        assertEquals("wire-id", surface.surfaceId)
        assertEquals("root", surface.root)
        assertEquals("form", surface.kindHint)
        assertEquals("bot-form", allowed(body).blockId)
    }

    @Test
    fun nestedAndCreationHintsMustAllMatchTheFinalCard() {
        for (key in listOf("kind", "componentType", "kindHint")) {
            for (value in listOf(""""table"""", "0", "true", "{}", "[]")) {
                val bad = """"$key":$value"""
                val valid = """"messages":[$bundled]"""
                for (body in listOf(
                    """$bad,$valid""",
                    """"content":{$bad,$valid}""",
                    """"a2ui":{$bad,$valid}""",
                    """"content":{$bad,"a2ui":{$valid}}""",
                    """"content":{"a2ui":{$bad,$valid}}""",
                    """$valid,"content":{"a2ui":{$bad}}""",
                )) assertTrue(body, stored(body) is GenUiGateResult.DegradedToProse)
                assertBlocked(bundled.replace(flat, """$bad,$flat"""))
            }
        }
        assertBlocked(bundled.replace(flat, """"root":17,"rootId":"root",$flat"""))
        assertBlocked(bundled.replace(flat, """"root":"root","rootId":"old",$flat"""))
    }

    @Test
    fun malformedOrAmbiguousChildReferencesNeverDisappearDuringParsing() {
        val refs = """["title","topic","send"]"""
        val badRefs = """["title",null,"topic","send"]"""
        val children = """"children":$refs"""
        for (bad in listOf(
            """"children":$badRefs""",
            """"children":{"explicitList":$badRefs}""",
            """"props":{"children":$badRefs}""",
            """"children":["title","topic","send","missing"]""",
            """"children":["title","topic","send"," "]""",
            """"child":5,$children""",
            """"child":"title",$children""",
            """"props":[],$children""",
            """"props":{$children},$children""",
        )) assertBlocked(bundled.replace(children, bad))
        assertBlocked(bundled.replace(""""component":"Column",$children""",
            """"component":{"Column":{"children":{"explicitList":$badRefs}}}"""))
        assertBlocked(bundled.replace(title, """{"id":"title","component":"Text","text":"회의 준비","children":null}"""))
        val valid = bundled.replace(children, """"props":{"children":{"explicitList":$refs}}""")
        assertEquals(allowed(flat), stored(""""messages":[$valid]"""))
    }

    @Test
    fun ambiguousDataSourcesAreRejectedAtRootAndNestedPaths() {
        for (props in listOf(
            """"value":[],"contents":{}""",
            """"value":{},"contents":{}""",
            """"value":{},"contents":null""",
            """"path":"/form/topic","value":"새 안건","contents":{}""",
        )) assertBlocked("""$bundled,{"updateDataModel":{"surfaceId":"bot-form",$props}}""")
        val history = """$bundled,{"dataModelUpdate":{"surfaceId":"bot-form","contents":$model}}"""
        assertEquals(allowed(flat), stored(""""messages":[$history]"""))
    }

    @Test
    fun emptyLegacyNamesAndDamagedChildrenDoNotOverwriteExistingNodes() {
        for (bad in listOf(
            """{"id":"title","component":{"":{}}}""",
            """{"id":"title","component":{"   ":{}}}""",
            """{"id":"title","component":"Text","text":"변경","children":[true]}""",
        )) {
            val batch = """{"updateComponents":{"surfaceId":"bot-form","components":[$bad]}}"""
            assertBlocked("$bundled,$batch")
            assertBlocked("$bundled,$batch,$update")
            val legacy = """{"version":"0.9.1","updateComponents":{"surfaceId":"bot-form","components":[$bad]}}"""
            assertEquals(allowed(flat), stored(""""messages":[$split,$legacy]"""))
        }
    }

    @Test
    fun nestedFlatSurfacesUseOneUnambiguousSourceAndCannotReviveDeletion() {
        val expected = allowed(flat)
        for (nested in listOf(""""content":{$flat}""", """"a2ui":{$flat}""", """"content":{"a2ui":{$flat}}""")) {
            assertEquals(expected, stored(nested))
            assertTrue(stored("""$flat,$nested""") is GenUiGateResult.DegradedToProse)
            val deleted = """$nested,"messages":[$bundled,{"deleteSurface":{"surfaceId":"bot-form"}}]"""
            assertTrue(stored(deleted) is GenUiGateResult.DegradedToProse)
        }
    }

    @Test
    fun explicitBrokenWrappersAndCompetingComponentFieldsCannotRestorePayload() {
        for (invalid in listOf("null", "42", "{}", """{"kind":"form"}""")) {
            for (wrapper in listOf(""""a2ui":$invalid""", """"content":{"a2ui":$invalid}""")) {
                assertTrue(stored("""$wrapper,"messages":[$bundled]""") is GenUiGateResult.DegradedToProse)
                assertTrue(stored("""$wrapper,$flat""") is GenUiGateResult.DegradedToProse)
            }
        }
        for (fields in listOf(
            """"component":"Text","type":"Text","text":"회의 준비"""",
            """"component":{"Text":{"text":"회의 준비"}},"props":{}""",
            """"component":"Text","props":{"id":"other","text":"회의 준비"}""",
            """"component":"Text","props":{"text":"회의 준비"},"text":"회의 결과"""",
        )) assertBlocked(bundled.replace(title, """{"id":"title",$fields}"""))
        assertBlocked(bundled.replace(""""title","topic"""", """"title","title","topic""""))
        val old = """"kind":"form","title":"이전 제목","submitLabel":"이전 버튼","payload":{"fields":[]}"""
        assertEquals(allowed(flat), stored("""$old,"content":{"a2ui":{$flat}}"""))
    }

    @Test
    fun nullHintsAndPaddedWrappedNamesWorkForFlatAndReplayedCards() {
        val hints = """"kind":null,"kindHint":null,"componentType":null"""
        val wrapped = flat.replace(title, """{"id":"title","component":{" Text ":{"text":"회의 준비"}}}""")
            .replace(""""component":"Column","children":["title","topic","send"]""",
                """"component":{" Column ":{"children":{"explicitList":["title","topic","send"]}}}""")
        val creation = bundled.replace(flat, """$hints,$wrapped""")
        for (source in listOf(wrapped, """"messages":[$creation]""")) {
            val body = """$hints,"content":{$hints,"a2ui":{$hints,$source}}"""
            assertEquals(allowed(flat), stored(body))
            assertTrue(stored(""""kind":true,$source""") is GenUiGateResult.DegradedToProse)
        }
    }
}
