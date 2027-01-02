package com.agentflow.mobile.core.designsystem

import com.agentflow.mobile.core.designsystem.components.nara.NaraUsageFooterKind
import com.agentflow.mobile.core.designsystem.components.nara.buildUnifiedApprovalWarningModel
import com.agentflow.mobile.core.designsystem.components.nara.partitionInlineReportBlocks
import com.agentflow.mobile.core.designsystem.components.nara.resolveNaraUsageFooterState
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.NaraInlineReportParser
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NaraInlineReportPartitionTest {
    private fun repoRoot(): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        while (dir != null) {
            if (File(dir, "design/fixtures/inline-reports/v1/README.md").isFile) return dir
            dir = dir.parentFile
        }
        error("inline-reports fixture directory not found")
    }

    @Test
    fun fixture07ReplayDeduplicatesByBlockId() {
        val file = File(repoRoot(), "design/fixtures/inline-reports/v1/07-replay.json")
        val fixture = Json.parseToJsonElement(file.readText()).jsonObject
        val persisted = fixture.getValue("persistedMessage").jsonObject
        val events = fixture.getValue("events").jsonArray
        val duplicateWire = buildList {
            addAll(persisted.getValue("genuiBlocks").jsonArray)
            events.forEach { ev ->
                addAll(ev.jsonObject.getValue("payload").jsonObject.getValue("item").jsonObject.getValue("genuiBlocks").jsonArray)
            }
        }
        val blocks = duplicateWire.mapIndexed { idx, el ->
            val obj = el.jsonObject
            val report = NaraInlineReportParser.parseReport(obj)
            assertNotNull(report)
            GenUiGateResult.Allowed(
                id = "genui:07:$idx",
                botDisplayName = "세션",
                kind = GenUiAllowedKind.DATA_TABLE,
                title = obj.getValue("block").jsonObject.getValue("title").jsonPrimitive.content,
                payload = GenUiPayload(),
                blockId = obj.getValue("blockId").jsonPrimitive.content,
                presentation = obj.getValue("presentation").jsonPrimitive.content,
                inlineReport = report,
            )
        }
        val (reportBlocks, otherBlocks) = partitionInlineReportBlocks(blocks)
        assertEquals(1, reportBlocks.size)
        assertTrue(otherBlocks.isEmpty())
        assertEquals("item-rep-007:0", (reportBlocks.single() as GenUiGateResult.Allowed).blockId)

        val closedPartsClass = Class.forName(
            "com.agentflow.mobile.core.designsystem.components.nara.NaraClosedSlotPartsKt",
        )
        val closedApiNames = setOf(
            "NaraApprovalWarning",
            "NaraPmTaskRow",
            "NaraConfirmDanger",
            "NaraThreadScheduleRow",
            "NaraAttentionToastSlot",
        )
        for (apiName in closedApiNames) {
            val matching = closedPartsClass.declaredMethods.filter { it.name == apiName }
            assertTrue("Missing closed-slot API $apiName", matching.isNotEmpty())
            matching.forEach { method ->
                val composableSlots = method.parameterTypes.filter { param ->
                    param.name == "kotlin.jvm.functions.Function2" ||
                        param.name == "kotlin.jvm.functions.Function3" ||
                        param.name == "kotlin.jvm.functions.Function4"
                }
                assertTrue(
                    "Closed-slot API $apiName must not expose free composable slots: ${composableSlots.map { it.name }}",
                    composableSlots.isEmpty(),
                )
            }
        }
        val visitedTypes = HashSet<Class<*>>()
        fun assertNoEscapeHatchInModelGraph(type: java.lang.reflect.Type, ownerPath: String) {
            when (type) {
                is java.lang.reflect.ParameterizedType -> {
                    assertNoEscapeHatchInModelGraph(type.rawType, ownerPath)
                    type.actualTypeArguments.forEach { arg ->
                        assertNoEscapeHatchInModelGraph(arg, ownerPath)
                    }
                }
                is java.lang.reflect.WildcardType -> {
                    type.upperBounds.forEach { assertNoEscapeHatchInModelGraph(it, ownerPath) }
                    type.lowerBounds.forEach { assertNoEscapeHatchInModelGraph(it, ownerPath) }
                }
                is Class<*> -> {
                    val name = type.name
                    assertFalse(
                        "Escape hatch function type $name inside $ownerPath",
                        name.startsWith("kotlin.jvm.functions.Function") ||
                            name == "kotlin.Function" ||
                            name == "androidx.compose.ui.Modifier" ||
                            name.startsWith("androidx.compose.runtime.Composer"),
                    )
                    if (name.startsWith("com.agentflow.mobile.core.designsystem.") && visitedTypes.add(type)) {
                        type.declaredFields.forEach { field ->
                            assertNoEscapeHatchInModelGraph(field.genericType, "$ownerPath.${field.name}")
                        }
                    }
                }
            }
        }
        listOf(
            "com.agentflow.mobile.core.designsystem.components.nara.NaraApprovalWarningModel",
            "com.agentflow.mobile.core.designsystem.components.nara.NaraPmTaskRowModel",
            "com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDangerModel",
            "com.agentflow.mobile.core.designsystem.components.nara.NaraThreadScheduleRowModel",
            "com.agentflow.mobile.core.designsystem.components.nara.NaraAttentionToastModel",
        ).forEach { modelClassName ->
            val modelClass = Class.forName(modelClassName)
            assertNoEscapeHatchInModelGraph(modelClass, modelClass.simpleName)
        }
        val exhausted = resolveNaraUsageFooterState(listOf(0, 48))
        assertEquals(NaraUsageFooterKind.EXHAUSTED, exhausted.kind)
        assertEquals("1개 소진", exhausted.label)
        assertFalse(resolveNaraUsageFooterState(listOf(72, 48)).isVisible)
        assertFalse(resolveNaraUsageFooterState(listOf(0, 12), alertsEnabled = false).isVisible)
        val mergedWarning = buildUnifiedApprovalWarningModel(
            requestId = "req-1",
            securityWarning = "위험 명령 확인",
            inspectedTexts = listOf("echo ok\u202Erm -rf /"),
        )
        assertNotNull(mergedWarning)
        assertEquals(2, mergedWarning!!.causes.size)
        assertNull(buildUnifiedApprovalWarningModel(requestId = "req-2", securityWarning = null))
    }
}
