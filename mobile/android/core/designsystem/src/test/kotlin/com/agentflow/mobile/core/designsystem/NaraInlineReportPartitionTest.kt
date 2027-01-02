package com.agentflow.mobile.core.designsystem

import com.agentflow.mobile.core.designsystem.components.nara.partitionInlineReportBlocks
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
import org.junit.Assert.assertNotNull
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
    }
}
