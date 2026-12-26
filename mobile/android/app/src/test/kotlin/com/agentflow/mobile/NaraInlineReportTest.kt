package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.nara.NaraInlineReportGroup
import com.agentflow.mobile.core.designsystem.components.nara.partitionInlineReportBlocks
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NaraInlineReport
import com.agentflow.mobile.core.model.NaraInlineReportComparisonItem
import com.agentflow.mobile.core.model.NaraInlineReportParser
import com.agentflow.mobile.core.model.NaraInlineReportProgressItem
import com.agentflow.mobile.core.model.NaraInlineReportRole
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeChatMessage
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BriefingScreen
import com.agentflow.mobile.ui.screens.SessionMessageRow
import java.io.File
import java.io.FileOutputStream
import java.time.ZoneId
import java.util.Locale
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w320dp-h800dp-xhdpi")
class NaraInlineReportTest {

    @get:Rule
    val composeRule = createComposeRule()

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
        extraEntryFields: Map<String, kotlinx.serialization.json.JsonElement> = emptyMap(),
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
                mapOf(
                    "role" to JsonPrimitive("comparison"),
                    "source" to JsonPrimitive(source),
                    "unit" to comparison.getValue("unit"),
                    "barBps" to bps,
                    "items" to items,
                ),
            )
            return baseWireEntry(title, JsonArray(listOf(JsonPrimitive("항목"), JsonPrimitive("값"))), JsonArray(emptyList()), report, extraEntry)
        }
        if (progress != null) {
            val bps = JsonArray(progress.map { JsonPrimitive(5000) })
            val items = JsonArray(
                progress.map { raw ->
                    val obj = raw.jsonObject
                    val cur = obj.getValue("current").jsonPrimitive.longOrNull ?: 0L
                    val tot = obj.getValue("total").jsonPrimitive.longOrNull ?: 0L
                    JsonObject(
                        mapOf(
                            "label" to obj.getValue("label"),
                            "current" to obj.getValue("current"),
                            "total" to obj.getValue("total"),
                            "barBps" to JsonPrimitive(5000),
                            "display" to JsonPrimitive("$cur/$tot · 50%"),
                            "isComplete" to JsonPrimitive(cur == tot && tot > 0L),
                        ),
                    )
                },
            )
            val report = JsonObject(
                mapOf(
                    "role" to JsonPrimitive("progress"),
                    "source" to JsonPrimitive(source),
                    "barBps" to bps,
                    "items" to items,
                ),
            )
            return baseWireEntry(title, JsonArray(listOf(JsonPrimitive("항목"), JsonPrimitive("진행"))), JsonArray(emptyList()), report, extraEntry)
        }
        if (tableObj != null) {
            val report = JsonObject(
                buildMap {
                    put("role", JsonPrimitive("table"))
                    put("source", JsonPrimitive(source))
                    unknownRootKeys.forEach { k -> put(k, input.getValue(k)) }
                },
            )
            return baseWireEntry(title, tableObj.getValue("columns").jsonArray, tableObj.getValue("rows").jsonArray, report, extraEntry)
        }
        val emptyReport = JsonObject(
            buildMap {
                put("role", JsonPrimitive("unknown"))
                put("source", JsonPrimitive(source))
                unknownRootKeys.forEach { k -> put(k, input.getValue(k)) }
            },
        )
        return baseWireEntry(title, JsonArray(emptyList()), JsonArray(emptyList()), emptyReport, extraEntry)
    }

    private fun saveScreenshot(hostView: View, fileName: String) {
        val dirProp = System.getenv("AF_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val outDir = File(dirProp).apply { mkdirs() }
        val width = hostView.width.takeIf { it > 0 } ?: hostView.measuredWidth
        val height = hostView.height.takeIf { it > 0 } ?: hostView.measuredHeight
        if (width <= 0 || height <= 0) return
        if (hostView.isLayoutRequested) {
            hostView.measure(
                View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY),
                View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY),
            )
            hostView.layout(hostView.left, hostView.top, hostView.left + width, hostView.top + height)
        }
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        try {
            hostView.draw(Canvas(bitmap))
            FileOutputStream(File(outDir, fileName)).use { stream ->
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, stream))
            }
        } finally {
            bitmap.recycle()
        }
    }

    @Test
    fun fixture01CompleteReportParsesAllFourRolesAndRendersAboveProse() {
        val fixture = loadFixture("01-complete-report.json")
        val wire = fixture.getValue("wire").jsonObject
        val message = mapWireMessage(wire)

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

        var hostView: View? = null
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }

        val groupBounds = composeRule.onNodeWithTag("nara-inline-report-group").getUnclippedBoundsInRoot()
        val proseBounds = composeRule.onNodeWithText(wire.getValue("text").jsonPrimitive.content).getUnclippedBoundsInRoot()
        assertTrue("report group must appear above prose", groupBounds.top < proseBounds.top)
        assertTrue("no horizontal overflow at 320dp", groupBounds.right <= 321.dp)

        composeRule.onNodeWithTag("nara-inline-report-kpi").assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-comparison").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-progress").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-table").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-table-grid").assertExists()
        assertTrue(composeRule.onAllNodesWithText("80 ms", substring = true).fetchSemanticsNodes().size >= 3)
        assertTrue(composeRule.onAllNodesWithText("1500 건/초", substring = true).fetchSemanticsNodes().size >= 2)
        composeRule.onNodeWithText("6/8 · 75%").assertExists()
        composeRule.onAllNodesWithText("READY_TO_MERGE", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("서버 검증", substring = true).assertCountEquals(0)
        composeRule.runOnIdle { hostView?.let { saveScreenshot(it, "report-01-light-320.png") } }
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

        var hostView: View? = null
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).background(AgentFlowTokens.colors.bg).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }
        composeRule.onNodeWithTag("nara-inline-report-kpi").assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-comparison").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("기준 시각", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("0.0%", substring = true).assertCountEquals(0)
        composeRule.runOnIdle { hostView?.let { saveScreenshot(it, "report-02-dark-360.png") } }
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

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }
        composeRule.onNodeWithTag("nara-inline-report-progress").assertIsDisplayed()
        composeRule.onNodeWithText("999/1000 · 99.9%").assertIsDisplayed()
        composeRule.onNodeWithText("99999/100000 · 99.99%").assertIsDisplayed()
        composeRule.onAllNodesWithText("READY_TO_MERGE", substring = true).assertCountEquals(0)
    }

    @Test
    fun fixture04TableLimitsAndSharedColumnAlignmentAt320dp() {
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

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }
        val groupBounds = composeRule.onNodeWithTag("nara-inline-report-group").getUnclippedBoundsInRoot()
        assertTrue("group must not overflow 320dp body", groupBounds.right <= 321.dp)
        composeRule.onNodeWithTag("nara-inline-report-table").assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-table-grid").assertIsDisplayed()
        for (col in 0 until 6) {
            val headerLeft = composeRule.onNodeWithTag("nara-inline-report-col-header-$col").getUnclippedBoundsInRoot().left
            val cellLeft = composeRule.onNodeWithTag("nara-inline-report-cell-0-$col").getUnclippedBoundsInRoot().left
            assertEquals("header and row cell left must match for col $col", headerLeft.value, cellLeft.value, 0.5f)
        }
    }

    @Test
    fun variableLengthCellsOver92dpKeepSharedColumnLeftAlignmentAcrossRows() {
        val variableTable = GenUiGateResult.Allowed(
            id = "genui:var-table:0",
            botDisplayName = "세션",
            kind = GenUiAllowedKind.DATA_TABLE,
            title = "가변 폭 표",
            payload = GenUiPayload(
                tableHeaders = persistentListOf("항목", "측정", "설명"),
                tableRows = persistentListOf(
                    persistentListOf("짧음", "10 ms", "기준"),
                    persistentListOf(
                        "매우 긴 첫 번째 열 문구로 구십이 dp 폭을 훌쩍 넘는 정렬 검증 텍스트",
                        "123456789012 건/초",
                        "가변 길이 두 번째 행 설명",
                    ),
                    persistentListOf("중간 길이", "99.9%", "마지막 행"),
                ),
            ),
            blockId = "var-table:0",
            presentation = "report.v1",
            inlineReport = NaraInlineReport.Table(source = "정렬 변이 시험"),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg)) {
                    NaraInlineReportGroup(blocks = persistentListOf(variableTable))
                }
            }
        }
        for (col in 0 until 3) {
            val headerLeft = composeRule.onNodeWithTag("nara-inline-report-col-header-$col").getUnclippedBoundsInRoot().left
            for (row in 0 until 3) {
                val cellLeft = composeRule.onNodeWithTag("nara-inline-report-cell-$row-$col").getUnclippedBoundsInRoot().left
                assertEquals("col $col row $row left must match header", headerLeft.value, cellLeft.value, 0.5f)
            }
        }
    }

    @Test
    fun sixFullProgressItemsRenderAt320dpInLightAndDark() {
        val sixItems = (1..6).map { idx ->
            NaraInlineReportProgressItem(
                label = "단계 $idx",
                current = 10L,
                total = 10L,
                barBps = 10000,
                display = "10/10 · 100%",
                isComplete = true,
            )
        }.toImmutableList()
        val sixBlock = GenUiGateResult.Allowed(
            id = "genui:six-progress:0",
            botDisplayName = "세션",
            kind = GenUiAllowedKind.DATA_TABLE,
            title = "6개 항목 진행률",
            payload = GenUiPayload(),
            blockId = "six-progress:0",
            presentation = "report.v1",
            inlineReport = NaraInlineReport.Progress(
                source = "대비 검증",
                barBps = List(6) { 10000 }.toImmutableList(),
                items = sixItems,
            ),
        )
        var darkMode by mutableStateOf(false)
        var hostView: View? = null
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkMode) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg)) {
                    NaraInlineReportGroup(blocks = persistentListOf(sixBlock))
                }
            }
        }
        composeRule.onNodeWithText("단계 6").assertIsDisplayed()
        composeRule.runOnIdle { hostView?.let { saveScreenshot(it, "progress-6items-light-320.png") } }
        composeRule.runOnIdle { darkMode = true }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("단계 6").assertIsDisplayed()
        composeRule.runOnIdle { hostView?.let { saveScreenshot(it, "progress-6items-dark-320.png") } }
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
    fun fixture07ReplayDeduplicatesByBlockId() {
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
        val (reportBlocks, otherBlocks) = partitionInlineReportBlocks(message.genuiBlocks)

        assertEquals(1, reportBlocks.size)
        assertTrue(otherBlocks.isEmpty())
        assertEquals("item-rep-007:0", (reportBlocks.single() as GenUiGateResult.Allowed).blockId)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraInlineReportGroup(blocks = reportBlocks.toImmutableList())
            }
        }
        composeRule.onAllNodesWithTag("nara-inline-report-group").assertCountEquals(1)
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
        val (turn1Reports, turn1Others) = partitionInlineReportBlocks(turn1.genuiBlocks)
        assertTrue(turn1Reports.isEmpty())
        assertEquals(1, turn1Others.size)
        assertEquals(listOf(0), turn1.renderedFenceIndices)

        val turn2 = messages[1]
        val (turn2Reports, turn2Others) = partitionInlineReportBlocks(turn2.genuiBlocks)
        assertEquals(1, turn2Reports.size)
        assertTrue(turn2Others.isEmpty())
        assertTrue(turn2.renderedFenceIndices.isEmpty())
    }

    @Test
    fun fixture09UnknownVersionAndRoleFallBackToTableAboveProse() {
        val fixture = loadFixture("09-unknown-version.json")
        val cases = fixture.getValue("cases").jsonArray
        assertEquals(2, cases.size)
        val messages = cases.map { mapWireMessage(it.jsonObject.getValue("wire").jsonObject) }
        messages.forEach { message ->
            val allowed = message.genuiBlocks.single() as GenUiGateResult.Allowed
            assertNull(allowed.inlineReport)
            assertEquals(GenUiAllowedKind.DATA_TABLE, allowed.kind)
            assertTrue(allowed.payload.tableHeaders.isNotEmpty())
        }

        val firstText = cases[0].jsonObject.getValue("wire").jsonObject.getValue("text").jsonPrimitive.content
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = messages[0], onChoiceSubmit = null)
                }
            }
        }
        val fallbackBounds = composeRule.onNodeWithTag("nara-inline-report-fallback").getUnclippedBoundsInRoot()
        val proseBounds = composeRule.onNodeWithText(firstText).getUnclippedBoundsInRoot()
        assertTrue("fallback table must remain above prose", fallbackBounds.top < proseBounds.top)
        composeRule.onNodeWithTag("nara-inline-report-table-grid").assertIsDisplayed()
        composeRule.onAllNodesWithText("READY_TO_MERGE", substring = true).assertCountEquals(0)
    }

    @Test
    fun emptyFallbackBlockIsOmittedWithoutRenderingEmptyCard() {
        val emptyBlock = GenUiGateResult.Allowed(
            id = "genui:empty:0",
            botDisplayName = "세션",
            kind = GenUiAllowedKind.DATA_TABLE,
            title = "",
            payload = GenUiPayload(),
            blockId = "empty:0",
            presentation = "report.v2",
            inlineReport = null,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                NaraInlineReportGroup(blocks = persistentListOf(emptyBlock))
            }
        }
        composeRule.onAllNodesWithTag("nara-inline-report-group").assertCountEquals(0)
    }

    @Test
    fun asOfLocalizationFormatsIso8601AndFallsBackOnInvalidText() {
        val formatted = NaraInlineReportParser.formatAsOf(
            raw = "2026-12-26T10:00:00+09:00",
            zoneId = ZoneId.of("Asia/Seoul"),
            locale = Locale.KOREAN,
        )
        assertEquals("2026. 12. 26. 10:00", formatted)
        assertEquals("not-a-timestamp", NaraInlineReportParser.formatAsOf("not-a-timestamp"))
    }

    @Test
    fun codePointCountEnforcesEmojiLimitsAndLongUnitDoesNotCollapseLabelAt320dp() {
        val fortyEmoji = "\uD83D\uDE00".repeat(40)
        val fortyOneEmoji = "\uD83D\uDE00".repeat(41)
        assertEquals(40, NaraInlineReportParser.charCount(fortyEmoji))
        assertEquals(41, NaraInlineReportParser.charCount(fortyOneEmoji))

        val okEntry = baseWireEntry(
            title = "코드포인트 시험",
            columns = JsonArray(listOf(JsonPrimitive("항목"))),
            rows = JsonArray(emptyList()),
            report = JsonObject(
                mapOf(
                    "role" to JsonPrimitive("kpi"),
                    "source" to JsonPrimitive("시험"),
                    "items" to JsonArray(
                        listOf(
                            JsonObject(
                                mapOf(
                                    "label" to JsonPrimitive(fortyEmoji),
                                    "value" to JsonPrimitive(1),
                                    "unit" to JsonPrimitive("건"),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        )
        assertNotNull(NaraInlineReportParser.parseReport(okEntry))

        val tooLongEntry = baseWireEntry(
            title = "코드포인트 초과",
            columns = JsonArray(listOf(JsonPrimitive("항목"))),
            rows = JsonArray(emptyList()),
            report = JsonObject(
                mapOf(
                    "role" to JsonPrimitive("kpi"),
                    "source" to JsonPrimitive("시험"),
                    "items" to JsonArray(
                        listOf(
                            JsonObject(
                                mapOf(
                                    "label" to JsonPrimitive(fortyOneEmoji),
                                    "value" to JsonPrimitive(1),
                                    "unit" to JsonPrimitive("건"),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        )
        assertNull(NaraInlineReportParser.parseReport(tooLongEntry))

        val wideComparison = GenUiGateResult.Allowed(
            id = "genui:wide:0",
            botDisplayName = "세션",
            kind = GenUiAllowedKind.DATA_TABLE,
            title = "긴 단위 비교",
            payload = GenUiPayload(),
            blockId = "wide:0",
            presentation = "report.v1",
            inlineReport = NaraInlineReport.Comparison(
                source = "폭 회귀 시험",
                unit = "건/초 평균 처리량",
                barBps = persistentListOf(10000, 5000),
                items = persistentListOf(
                    NaraInlineReportComparisonItem("변경 전 평균값", 1_000_000_000_000.0, 10000),
                    NaraInlineReportComparisonItem("변경 후 평균값", 500_000_000_000.0, 5000),
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).background(AgentFlowTokens.colors.bg)) {
                    NaraInlineReportGroup(blocks = persistentListOf(wideComparison))
                }
            }
        }
        val labelBounds = composeRule.onNodeWithText("변경 전 평균값").getUnclippedBoundsInRoot()
        assertTrue("label width must not collapse at 320dp", (labelBounds.right - labelBounds.left) > 40.dp)
        assertTrue("label height must remain visible", (labelBounds.bottom - labelBounds.top) > 8.dp)
    }

    @Test
    fun briefingScreenRendersTiledBrandLogoAndReportAboveProseInLightAndDark() {
        val wire = loadFixture("01-complete-report.json").getValue("wire").jsonObject
        val mapped = mapWireMessage(wire)
        val host = HostProfile(
            id = "h-light",
            displayName = "Desk",
            baseUrl = "http://127.0.0.1:4141",
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        val briefingState = BriefingUiState(
            sessionId = "s-home-rep",
            isLoading = false,
            messages = listOf(
                HomeChatMessage(
                    id = mapped.messageId,
                    role = HomeChatRole.ASSISTANT,
                    text = mapped.content,
                    genuiBlocks = mapped.genuiBlocks,
                    displayText = mapped.displayContent,
                ),
            ),
        )
        var darkMode by mutableStateOf(false)
        var hostView: View? = null
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkMode) {
                BriefingScreen(
                    home = HomeUiState(activeHost = host),
                    state = briefingState,
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_765_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = MobileScope.MOBILE_STANDARD.wire,
                )
            }
        }
        val lightGroup = composeRule.onNodeWithTag("nara-inline-report-group").getUnclippedBoundsInRoot()
        val lightProse = composeRule.onNodeWithText(mapped.displayContent).getUnclippedBoundsInRoot()
        assertTrue("BriefingScreen light report group must render above prose", lightGroup.top < lightProse.top)
        composeRule.runOnIdle { hostView?.let { saveScreenshot(it, "briefing-report-light-320.png") } }
        composeRule.runOnIdle { darkMode = true }
        composeRule.waitForIdle()
        val darkGroup = composeRule.onNodeWithTag("nara-inline-report-group").getUnclippedBoundsInRoot()
        val darkProse = composeRule.onNodeWithText(mapped.displayContent).getUnclippedBoundsInRoot()
        assertTrue("BriefingScreen dark report group must render above prose", darkGroup.top < darkProse.top)
        composeRule.runOnIdle { hostView?.let { saveScreenshot(it, "briefing-report-dark-320.png") } }
    }

    private fun countPastelTilePixels(view: View): Int {
        val width = view.width.takeIf { it > 0 } ?: return 0
        val height = view.height.takeIf { it > 0 } ?: return 0
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        return try {
            view.draw(Canvas(bitmap))
            val xStart = width / 4
            val xEnd = (width * 3) / 4
            val yStart = height / 4
            val yEnd = (height * 3) / 4
            var chromatic = 0
            for (y in yStart until yEnd step 2) {
                for (x in xStart until xEnd step 2) {
                    val px = bitmap.getPixel(x, y)
                    val r = (px shr 16) and 0xFF
                    val g = (px shr 8) and 0xFF
                    val b = px and 0xFF
                    val spread = maxOf(r, g, b) - minOf(r, g, b)
                    if (spread >= 20) chromatic += 1
                }
            }
            chromatic
        } finally {
            bitmap.recycle()
        }
    }

    @Test
    fun briefingLoadingAndLogoRenderTiledBrandMarkInLightAndDark() {
        val host = HostProfile(
            id = "h-load",
            displayName = "Desk",
            baseUrl = "http://127.0.0.1:4141",
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        var darkMode by mutableStateOf(false)
        var hostView: View? = null
        composeRule.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = darkMode) {
                BriefingScreen(
                    home = HomeUiState(activeHost = host),
                    state = BriefingUiState(isLoading = true),
                    unreadCount = 0,
                    pendingConfirmCount = 0,
                    estopActive = false,
                    nowMs = 1_765_000_000_000L,
                    onEdit = {},
                    onSend = {},
                    onRetry = {},
                    onOpenSettings = {},
                    onOpenNotifications = {},
                    onOpenHalt = {},
                    onOpenPairing = {},
                    onOpenApprovals = {},
                    activeScope = MobileScope.MOBILE_STANDARD.wire,
                )
            }
        }
        composeRule.onNodeWithTag("home-loading-state").assertIsDisplayed()
        composeRule.runOnIdle {
            val view = requireNotNull(hostView)
            assertTrue("light loading BrandLogo must render colored tile pixels, not monochrome black", countPastelTilePixels(view) >= 40)
            saveScreenshot(view, "briefing-loading-light-320.png")
        }
        composeRule.runOnIdle { darkMode = true }
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("home-loading-state").assertIsDisplayed()
        composeRule.runOnIdle {
            val view = requireNotNull(hostView)
            assertTrue("dark loading BrandLogo must render colored tile pixels", countPastelTilePixels(view) >= 40)
            saveScreenshot(view, "briefing-loading-dark-320.png")
        }
    }
}
