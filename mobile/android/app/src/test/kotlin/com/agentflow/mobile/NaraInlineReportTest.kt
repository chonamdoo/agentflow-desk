package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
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
import com.agentflow.mobile.core.designsystem.components.nara.NaraInlineReportGroup
import com.agentflow.mobile.core.designsystem.components.nara.partitionInlineReportBlocks
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.NaraInlineReport
import com.agentflow.mobile.core.model.NaraInlineReportParser
import com.agentflow.mobile.core.model.NaraInlineReportRole
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionGenUiBlockDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.ui.screens.SessionMessageRow
import java.io.File
import kotlinx.collections.immutable.toImmutableList
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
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

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h800dp-xhdpi")
class NaraInlineReportTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val json = Json { ignoreUnknownKeys = true }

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

    private fun mapWireMessage(item: JsonObject): ProjectSessionMessage {
        val dto = SessionDetailResponseDto(
            items = listOf(
                SessionItemDto(
                    sessionId = "s-report",
                    turnId = "t-report",
                    position = 0,
                    item = item,
                ),
            ),
        )
        return DeskMappers.mapSessionDetail(dto, "s-report").messages.single()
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

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).verticalScroll(rememberScrollState())) {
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

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }
        composeRule.onNodeWithTag("nara-inline-report-kpi").assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-comparison").performScrollTo().assertIsDisplayed()
        composeRule.onAllNodesWithText("기준 시각", substring = true).assertCountEquals(0)
        composeRule.onAllNodesWithText("0.0%", substring = true).assertCountEquals(0)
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

        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }
        composeRule.onNodeWithTag("nara-inline-report-progress-segments").assertIsDisplayed()
        composeRule.onNodeWithText("999/1000 · 99.9%").assertIsDisplayed()
        composeRule.onNodeWithText("99999/100000 · 99.99%").assertIsDisplayed()
        composeRule.onAllNodesWithText("READY_TO_MERGE", substring = true).assertCountEquals(0)
    }

    @Test
    fun fixture04TableLimitsRenderWithoutBodyOverflowAt320dp() {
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
                Box(Modifier.width(320.dp).verticalScroll(rememberScrollState())) {
                    SessionMessageRow(message = message, onChoiceSubmit = null)
                }
            }
        }
        val groupBounds = composeRule.onNodeWithTag("nara-inline-report-group").getUnclippedBoundsInRoot()
        assertTrue("group must not overflow 320dp body", groupBounds.right <= 321.dp)
        composeRule.onNodeWithTag("nara-inline-report-table").assertIsDisplayed()
        composeRule.onNodeWithTag("nara-inline-report-table-grid").assertIsDisplayed()
    }

    @Test
    fun fixture05HostileInputsRejectedAndBenignConfirmCellAllowed() {
        val fixture = loadFixture("05-hostile-input.json")
        val cases = fixture.getValue("cases").jsonArray
        assertEquals(8, cases.size)
        cases.forEach { raw ->
            val testCase = raw.jsonObject
            val caseId = testCase.getValue("caseId").jsonPrimitive.content
            val expectedOk = testCase.getValue("expectedOk").jsonPrimitive.boolean
            val input = testCase.getValue("input").jsonObject
            assertEquals(caseId, expectedOk, NaraInlineReportParser.isSafeInputCandidate(input))
        }

        val completeEntry = loadFixture("01-complete-report.json")
            .getValue("wire").jsonObject
            .getValue("genuiBlocks").jsonArray.first().jsonObject
        val forgedEntry = JsonObject(completeEntry + ("surfaceTrust" to JsonPrimitive("host_trusted")))
        assertNull(NaraInlineReportParser.parseReport(forgedEntry))
    }

    @Test
    fun fixture06InvalidNumbersRejectedAndBarBpsClamped() {
        val fixture = loadFixture("06-invalid-numbers.json")
        val cases = fixture.getValue("cases").jsonArray
        assertEquals(11, cases.size)
        cases.forEach { raw ->
            val testCase = raw.jsonObject
            val caseId = testCase.getValue("caseId").jsonPrimitive.content
            val input = testCase.getValue("input").jsonObject
            assertFalse(caseId, NaraInlineReportParser.isSafeInputCandidate(input))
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
                Box(Modifier.width(320.dp).verticalScroll(rememberScrollState())) {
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
    fun sessionGenUiBlockDtoSupportsOptionalPresentationField() {
        val withPres = json.decodeFromString(
            SessionGenUiBlockDto.serializer(),
            """{"blockId":"i1:0","fenceIndex":0,"presentation":"report.v1"}""",
        )
        assertEquals("report.v1", withPres.presentation)

        val legacy = json.decodeFromString(
            SessionGenUiBlockDto.serializer(),
            """{"blockId":"i1:0","fenceIndex":0}""",
        )
        assertNull(legacy.presentation)
    }

    @Test
    fun briefingScreenUsesTiledBrandLogoWithoutDarkTint() {
        val briefingFile = File(
            repoRoot(),
            "mobile/android/app/src/main/kotlin/com/agentflow/mobile/ui/screens/BriefingScreen.kt",
        )
        val source = briefingFile.readText()
        assertFalse(
            "BriefingScreen must not disable tile background on BrandLogo",
            source.contains("withTileBackground = false"),
        )
        assertFalse(
            "BriefingScreen must not pass tokens.ember tint to BrandLogo",
            Regex("BrandLogo\\s*\\([^)]*tint\\s*=\\s*tokens\\.ember", setOf(RegexOption.DOT_MATCHES_ALL))
                .containsMatchIn(source),
        )
    }
}
