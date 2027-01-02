package com.agentflow.mobile.data

import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.NaraInlineReport
import com.agentflow.mobile.core.model.NaraInlineReportParser
import com.agentflow.mobile.core.model.NaraInlineReportRole
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NaraInlineReportFixturesTest {
    private fun repoRoot(): File {
        var dir: File? = File(System.getProperty("user.dir") ?: ".").canonicalFile
        while (dir != null) {
            if (File(dir, "design/fixtures/inline-reports/v1/README.md").isFile) return dir
            dir = dir.parentFile
        }
        error("inline-reports fixture directory not found")
    }

    private fun loadFixture(fileName: String): JsonObject {
        val file = File(repoRoot(), "design/fixtures/inline-reports/v1/$fileName")
        return Json.parseToJsonElement(file.readText()).jsonObject
    }

    private fun mapWireMessage(item: JsonObject) =
        DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                items = listOf(
                    SessionItemDto(
                        sessionId = "s-report",
                        turnId = "t-report",
                        position = 0,
                        item = item,
                    ),
                ),
            ),
            "s-report",
        ).messages.single()

    private fun baseWireEntry(
        title: String,
        columns: JsonArray,
        rows: JsonArray,
        report: JsonObject,
        extraEntryFields: Map<String, JsonElement> = emptyMap(),
    ): JsonObject = JsonObject(
        mapOf(
            "blockId" to JsonPrimitive("wire-test:0"),
            "fenceIndex" to JsonPrimitive(0),
            "presentation" to JsonPrimitive("report.v1"),
            "block" to JsonObject(
                mapOf(
                    "kind" to JsonPrimitive("table"),
                    "title" to JsonPrimitive(title),
                    "columns" to columns,
                    "rows" to rows,
                ),
            ),
            "a2ui" to JsonObject(
                mapOf(
                    "version" to JsonPrimitive("1.0"),
                    "surfaceId" to JsonPrimitive("wire-test:0"),
                    "catalogId" to JsonPrimitive("agentflow.a2ui.v1"),
                    "root" to JsonPrimitive("root"),
                    "components" to JsonArray(
                        listOf(
                            JsonObject(
                                mapOf(
                                    "id" to JsonPrimitive("root"),
                                    "component" to JsonPrimitive("Card"),
                                    "child" to JsonPrimitive("t"),
                                ),
                            ),
                            JsonObject(
                                mapOf(
                                    "id" to JsonPrimitive("t"),
                                    "component" to JsonPrimitive("Text"),
                                    "text" to JsonPrimitive(title),
                                ),
                            ),
                        ),
                    ),
                    "dataModel" to JsonObject(mapOf("report" to report)),
                ),
            ),
        ) + extraEntryFields,
    )

    private fun inputCaseToWireEntry(input: JsonObject): JsonObject {
        val title = input["title"]?.jsonPrimitive?.content ?: "제목"
        val source = input["source"]?.jsonPrimitive?.content ?: "출처"
        val forgedKeys = setOf("surfaceTrust", "trustLevel", "approvalId", "approvalToken", "action", "status")
        val extraEntry = input.filterKeys { it in forgedKeys }
        val unknownRootKeys = input.keys - setOf("version", "title", "source", "asOf", "kpis", "comparison", "progress", "table") - forgedKeys

        val tableObj = input["table"]?.jsonObject
        val kpis = input["kpis"]?.jsonArray
        val comparison = input["comparison"]?.jsonObject
        val progress = input["progress"]?.jsonArray

        if (kpis != null) {
            val items = JsonArray(
                kpis.map { raw ->
                    val obj = raw.jsonObject
                    JsonObject(
                        buildMap {
                            obj["label"]?.let { put("label", it) }
                            obj["value"]?.let { put("value", it) }
                            obj["unit"]?.let { put("unit", it) }
                            obj["baseline"]?.let { put("baseline", it) }
                        },
                    )
                },
            )
            val report = JsonObject(
                buildMap {
                    put("role", JsonPrimitive("kpi"))
                    put("source", JsonPrimitive(source))
                    put("items", items)
                    unknownRootKeys.forEach { k -> put(k, input.getValue(k)) }
                },
            )
            return baseWireEntry(title, JsonArray(listOf(JsonPrimitive("지표"), JsonPrimitive("값"))), JsonArray(emptyList()), report, extraEntry)
        }
        if (comparison != null) {
            val rawItems = comparison.getValue("items").jsonArray
            val bps = JsonArray(rawItems.map { JsonPrimitive(5000) })
            val items = JsonArray(
                rawItems.map { raw ->
                    val obj = raw.jsonObject
                    JsonObject(
                        mapOf(
                            "label" to obj.getValue("label"),
                            "value" to obj.getValue("value"),
                            "barBps" to JsonPrimitive(5000),
                        ),
                    )
                },
            )
            val report = JsonObject(
                buildMap {
                    put("role", JsonPrimitive("comparison"))
                    put("source", JsonPrimitive(source))
                    comparison["unit"]?.let { put("unit", it) }
                    put("items", items)
                    put("barBps", bps)
                    unknownRootKeys.forEach { k -> put(k, input.getValue(k)) }
                },
            )
            return baseWireEntry(title, JsonArray(listOf(JsonPrimitive("항목"), JsonPrimitive("값"))), JsonArray(emptyList()), report, extraEntry)
        }
        if (progress != null) {
            val bps = JsonArray(progress.map { JsonPrimitive(5000) })
            val items = JsonArray(
                progress.map { raw ->
                    val obj = raw.jsonObject
                    val cur = obj["current"]?.jsonPrimitive?.content ?: "0"
                    val tot = obj["total"]?.jsonPrimitive?.content ?: "1"
                    JsonObject(
                        buildMap {
                            put("label", obj.getValue("label"))
                            obj["current"]?.let { put("current", it) }
                            obj["total"]?.let { put("total", it) }
                            put("barBps", JsonPrimitive(5000))
                            put("display", JsonPrimitive("$cur/$tot · 50%"))
                            put("isComplete", JsonPrimitive(cur == tot))
                        },
                    )
                },
            )
            val report = JsonObject(
                buildMap {
                    put("role", JsonPrimitive("progress"))
                    put("source", JsonPrimitive(source))
                    put("items", items)
                    put("barBps", bps)
                    unknownRootKeys.forEach { k -> put(k, input.getValue(k)) }
                },
            )
            return baseWireEntry(title, JsonArray(listOf(JsonPrimitive("항목"), JsonPrimitive("진행"))), JsonArray(emptyList()), report, extraEntry)
        }
        val columns = tableObj?.get("columns")?.jsonArray ?: JsonArray(listOf(JsonPrimitive("열")))
        val rows = tableObj?.get("rows")?.jsonArray ?: JsonArray(emptyList())
        val report = JsonObject(
            buildMap {
                put("role", JsonPrimitive("table"))
                put("source", JsonPrimitive(source))
                unknownRootKeys.forEach { k -> put(k, input.getValue(k)) }
            },
        )
        return baseWireEntry(title, columns, rows, report, extraEntry)
    }

    @Test
    fun fixture01CompleteReportParsesAllFourRoles() {
        val fixture = loadFixture("01-complete-report.json")
        val message = mapWireMessage(fixture.getValue("wire").jsonObject)
        assertEquals(4, message.genuiBlocks.size)
        assertTrue(message.renderedFenceIndices.isEmpty())
        val roles = message.genuiBlocks.map { block ->
            val allowed = block as GenUiGateResult.Allowed
            assertEquals("report.v1", allowed.presentation)
            assertEquals(GenUiAllowedKind.DATA_TABLE, allowed.kind)
            requireNotNull(allowed.inlineReport).role
        }
        assertEquals(
            listOf(
                NaraInlineReportRole.KPI,
                NaraInlineReportRole.COMPARISON,
                NaraInlineReportRole.PROGRESS,
                NaraInlineReportRole.TABLE,
            ),
            roles,
        )
    }

    @Test
    fun fixture02ZeroValuesPreserveZerosAndOmitMissingComparisons() {
        val fixture = loadFixture("02-zero-values.json")
        val message = mapWireMessage(fixture.getValue("wire").jsonObject)
        assertEquals(2, message.genuiBlocks.size)
        val kpi = (message.genuiBlocks[0] as GenUiGateResult.Allowed).inlineReport as NaraInlineReport.Kpi
        assertNull(kpi.asOf)
        assertEquals(0.0, kpi.items[0].value, 0.0)
        assertEquals(0.0, kpi.items[0].baseline ?: -1.0, 0.0)
        assertEquals(0.0, kpi.items[0].delta ?: -1.0, 0.0)
        assertNull(kpi.items[0].deltaPct)
        assertNull(kpi.items[1].baseline)
        assertNull(kpi.items[1].delta)
        assertNull(kpi.items[1].deltaPct)

        val comparison = (message.genuiBlocks[1] as GenUiGateResult.Allowed).inlineReport as NaraInlineReport.Comparison
        assertEquals(listOf(0, 0), comparison.barBps)
        assertNull(comparison.asOf)
    }

    @Test
    fun fixture03ProgressBoundariesPreventEarlyHundredPercent() {
        val fixture = loadFixture("03-progress-boundaries.json")
        val message = mapWireMessage(fixture.getValue("wire").jsonObject)
        val progress = (message.genuiBlocks.single() as GenUiGateResult.Allowed).inlineReport as NaraInlineReport.Progress

        assertEquals(listOf(0, 10000, 9990, 9999), progress.barBps)
        assertEquals(
            listOf("0/10 · 0%", "10/10 · 100%", "999/1000 · 99.9%", "99999/100000 · 99.99%"),
            progress.items.map { it.display },
        )
        assertFalse(progress.items[0].isComplete)
        assertTrue(progress.items[1].isComplete)
        assertFalse(progress.items[2].isComplete)
        assertFalse(progress.items[3].isComplete)

        val progressEntry = fixture.getValue("wire").jsonObject.getValue("genuiBlocks").jsonArray.single().jsonObject
        val a2ui = progressEntry.getValue("a2ui").jsonObject
        val dataModel = a2ui.getValue("dataModel").jsonObject
        val report = dataModel.getValue("report").jsonObject
        val items = report.getValue("items").jsonArray
        val badDisplayItem = JsonObject(items[2].jsonObject + ("display" to JsonPrimitive("999/1000 · 100%")))
        val badItems = JsonArray(items.toMutableList().apply { set(2, badDisplayItem) })
        val badEntry = JsonObject(
            progressEntry + (
                "a2ui" to JsonObject(
                    a2ui + ("dataModel" to JsonObject(dataModel + ("report" to JsonObject(report + ("items" to badItems))))),
                )
                ),
        )
        assertNull("early 100% display string must be rejected when current < total", NaraInlineReportParser.parseReport(badEntry))
    }

    @Test
    fun fixture04TableLimitsRespectComponentAndByteCaps() {
        val fixture = loadFixture("04-table-limits.json")
        val wire = fixture.getValue("wire").jsonObject
        val expected = fixture.getValue("expected").jsonObject
        val entry = wire.getValue("genuiBlocks").jsonArray.single().jsonObject
        val componentCount = entry.getValue("a2ui").jsonObject.getValue("components").jsonArray.size
        assertEquals(expected.getValue("componentCount").jsonPrimitive.content.toInt(), componentCount)
        assertTrue(componentCount <= 128)
        assertTrue(wire.getValue("genuiBlocks").jsonArray.toString().encodeToByteArray().size <= NaraInlineReportParser.MAX_COMPILED_BLOCKS_BYTES)

        val message = mapWireMessage(wire)
        val allowed = message.genuiBlocks.single() as GenUiGateResult.Allowed
        assertEquals(6, allowed.payload.tableHeaders.size)
        assertEquals(12, allowed.payload.tableRows.size)
        assertTrue(allowed.inlineReport is NaraInlineReport.Table)
    }

    @Test
    fun fixture05HostileWireBlocksRejectedAndBenignConfirmCellAllowed() {
        val fixture = loadFixture("05-hostile-input.json")
        val cases = fixture.getValue("cases").jsonArray
        assertEquals(8, cases.size)
        cases.forEach { raw ->
            val testCase = raw.jsonObject
            val caseId = testCase.getValue("caseId").jsonPrimitive.content
            val expectedOk = testCase.getValue("expectedOk").jsonPrimitive.boolean
            val wireEntry = inputCaseToWireEntry(testCase.getValue("input").jsonObject)
            val parsed = NaraInlineReportParser.parseReport(wireEntry)
            assertEquals(caseId, expectedOk, parsed != null)
        }
    }

    @Test
    fun fixture06InvalidNumbersRejectedByWireParserAndBarBpsClamped() {
        val fixture = loadFixture("06-invalid-numbers.json")
        val cases = fixture.getValue("cases").jsonArray
        assertEquals(11, cases.size)
        cases.forEach { raw ->
            val testCase = raw.jsonObject
            val caseId = testCase.getValue("caseId").jsonPrimitive.content
            val wireEntry = inputCaseToWireEntry(testCase.getValue("input").jsonObject)
            assertNull(caseId, NaraInlineReportParser.parseReport(wireEntry))
        }

        val comparisonEntry = loadFixture("01-complete-report.json")
            .getValue("wire").jsonObject
            .getValue("genuiBlocks").jsonArray[1].jsonObject
        val a2ui = comparisonEntry.getValue("a2ui").jsonObject
        val dataModel = a2ui.getValue("dataModel").jsonObject
        val report = dataModel.getValue("report").jsonObject
        for (invalidBps in listOf(-1, 10001)) {
            val badReport = JsonObject(report + ("barBps" to JsonArray(listOf(JsonPrimitive(invalidBps), JsonPrimitive(5000)))))
            val badEntry = JsonObject(comparisonEntry + ("a2ui" to JsonObject(a2ui + ("dataModel" to JsonObject(dataModel + ("report" to badReport))))))
            assertNull("barBps=$invalidBps must be rejected", NaraInlineReportParser.parseReport(badEntry))
        }
        assertEquals(0, NaraInlineReportParser.clampBarBps(-50))
        assertEquals(10000, NaraInlineReportParser.clampBarBps(15000))
        assertEquals(0f, NaraInlineReportParser.barFraction(-50), 0f)
        assertEquals(1f, NaraInlineReportParser.barFraction(15000), 0f)
    }

    @Test
    fun fixture07ReplayMapsDuplicateBlocksWithStableBlockId() {
        val fixture = loadFixture("07-replay.json")
        val persisted = fixture.getValue("persistedMessage").jsonObject
        val events = fixture.getValue("events").jsonArray
        val duplicateBlocks = buildList {
            addAll(persisted.getValue("genuiBlocks").jsonArray)
            events.forEach { ev ->
                addAll(ev.jsonObject.getValue("payload").jsonObject.getValue("item").jsonObject.getValue("genuiBlocks").jsonArray)
            }
        }
        val mergedItem = JsonObject(persisted + ("genuiBlocks" to JsonArray(duplicateBlocks)))
        val message = mapWireMessage(mergedItem)
        val reports = message.genuiBlocks.filter { it is GenUiGateResult.Allowed && it.inlineReport != null }
        val others = message.genuiBlocks.filterNot { it is GenUiGateResult.Allowed && it.inlineReport != null }

        assertTrue(reports.size >= 2)
        assertTrue(others.isEmpty())
        assertEquals(
            setOf("item-rep-007:0"),
            reports.map { (it as GenUiGateResult.Allowed).blockId }.toSet(),
        )
    }

    @Test
    fun fixture08LegacyMixedHistoryPreservesSeparateTurns() {
        val fixture = loadFixture("08-legacy-mixed-history.json")
        val items = fixture.getValue("items").jsonArray
        val dto = SessionDetailResponseDto(
            items = items.mapIndexed { idx, el ->
                SessionItemDto(sessionId = "s-hist", turnId = "t-$idx", position = idx, item = el)
            },
        )
        val messages = DeskMappers.mapSessionDetail(dto, "s-hist").messages
        assertEquals(2, messages.size)

        val turn1 = messages[0]
        val turn1Reports = turn1.genuiBlocks.filter { it is GenUiGateResult.Allowed && it.inlineReport != null }
        val turn1Others = turn1.genuiBlocks.filterNot { it is GenUiGateResult.Allowed && it.inlineReport != null }
        assertTrue(turn1Reports.isEmpty())
        assertEquals(1, turn1Others.size)
        assertEquals(listOf(0), turn1.renderedFenceIndices)

        val turn2 = messages[1]
        val turn2Reports = turn2.genuiBlocks.filter { it is GenUiGateResult.Allowed && it.inlineReport != null }
        val turn2Others = turn2.genuiBlocks.filterNot { it is GenUiGateResult.Allowed && it.inlineReport != null }
        assertEquals(1, turn2Reports.size)
        assertTrue(turn2Others.isEmpty())
        assertTrue(turn2.renderedFenceIndices.isEmpty())
    }

    @Test
    fun fixture09UnknownVersionAndRoleFallBackWithoutInlineReport() {
        val fixture = loadFixture("09-unknown-version.json")
        val cases = fixture.getValue("cases").jsonArray
        assertEquals(2, cases.size)
        val messages = cases.map { mapWireMessage(it.jsonObject.getValue("wire").jsonObject) }
        messages.forEach { message ->
            val allowed = message.genuiBlocks.single() as GenUiGateResult.Allowed
            assertNull(allowed.inlineReport)
        }
    }
}
