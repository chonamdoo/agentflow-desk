package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotDashboardStateKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.DashboardConfirmReceiptDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewResponseDto
import com.agentflow.mobile.core.network.dto.DashboardResponseDto
import com.agentflow.mobile.core.network.dto.MemoryListResponseDto
import com.agentflow.mobile.core.network.dto.ProjectAddReceiptDto
import com.agentflow.mobile.data.mapper.AndroidParityMappers
import com.agentflow.mobile.domain.repository.ParityFailureException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DashboardMemoryMapperTest {
    private val json = NetworkModule.provideJson()

    @Test
    fun mapsDeletedDashboardWithoutActiveFields() {
        val raw = """
            {"botId":"b1","state":"deleted","starterQuestions":[],"confirmedVersion":2,
             "codingComplete":false,"deletedAt":1700000000000,"canRestore":true}
        """.trimIndent()
        val dto = json.decodeFromString<DashboardResponseDto>(raw)
        val mapped = AndroidParityMappers.mapDashboard(dto, "b1")
        assertTrue(mapped is BotDashboardSnapshot.Deleted)
        val deleted = mapped as BotDashboardSnapshot.Deleted
        assertEquals(1700000000000L, deleted.deletedAt)
        assertTrue(deleted.canRestore)
        assertFalse(deleted.codingComplete)
    }

    @Test
    fun distinguishesNullMetricFromKnownZero() {
        val raw = """
            {"botId":"b1","state":"confirmed","starterQuestions":[],"confirmedVersion":1,
             "codingComplete":false,"goal":"ship","milestones":[],"preview":null,"confirmed":null,
             "metrics":[
               {"metricId":"m1","label":"Errors","value":0,"valueState":"known","isZero":true,"unit":"cnt",
                "updatedAt":10,"staleAfterSec":60,"freshness":"fresh","stale":false},
               {"metricId":"m2","label":"Latency","value":null,"valueState":"unknown","isZero":false,"unit":"ms",
                "updatedAt":null,"staleAfterSec":60,"freshness":"unknown","stale":true}
             ],
             "decisionItems":[],"decisionsVersion":"v-1","pendingApprovalsCount":0,"staleAfterSec":60,
             "freshness":"fresh","stale":false,"completionTruth":"bot_milestone"}
        """.trimIndent()
        val dto = json.decodeFromString<DashboardResponseDto>(raw)
        val active = AndroidParityMappers.mapDashboard(dto, "b1") as BotDashboardSnapshot.Active
        assertEquals("v-1", active.decisionsVersion)
        assertEquals(BotDashboardStateKind.CONFIRMED, active.state)
        assertTrue(active.metrics[0].isKnownZero)
        assertEquals(0.0, active.metrics[0].value)
        assertFalse(active.metrics[1].isKnownZero)
        assertNull(active.metrics[1].value)
    }

    @Test(expected = ParityFailureException::class)
    fun failsClosedWhenDashboardCanRestoreMissingOnDeleted() {
        val raw = """
            {"botId":"b1","state":"deleted","starterQuestions":[],"confirmedVersion":1,
             "codingComplete":false,"deletedAt":10}
        """.trimIndent()
        val dto = json.decodeFromString<DashboardResponseDto>(raw)
        AndroidParityMappers.mapDashboard(dto, "b1")
    }

    @Test
    fun mapsMemoryNotesWithRevAndSha256AndRejectsBotMismatch() {
        val raw = """
            {"botId":"b1","notes":[
              {"botId":"b1","noteId":"n1","rev":3,"title":"Rule","body":"Be brief","bodySha256":"abc123",
               "provenance":"owner","status":"active","sourceRunId":null,"sourceTaint":0,
               "sourceRef":null,"scopeRef":null,"pinned":true,"priority":5,"expiresAt":null,
               "createdAt":100,"updatedAt":200,"expiryNoticeEmitted":false}
            ]}
        """.trimIndent()
        val dto = json.decodeFromString<MemoryListResponseDto>(raw)
        val notes = AndroidParityMappers.mapMemoryList(dto, "b1")
        assertEquals(1, notes.size)
        assertEquals(3L, notes[0].rev)
        assertEquals("abc123", notes[0].bodySha256)
        assertTrue(notes[0].pinned)

        val failed = runCatching { AndroidParityMappers.mapMemoryList(dto, "other-bot") }
        assertTrue(failed.isFailure)
        assertEquals("bot_id_mismatch", (failed.exceptionOrNull() as ParityFailureException).code)
    }

    @Test(expected = ParityFailureException::class)
    fun failsClosedWhenProjectAddCodeMissing() {
        val dto = ProjectAddReceiptDto(code = null, stdout = "", stderr = "", timedOut = false)
        AndroidParityMappers.mapProjectAddReceipt(dto, "/repo")
    }

    @Test
    fun mapsLiveDashboardPreviewAndConfirmObjectReceipts() {
        val previewRaw = """
            {"botId":"b1","preview":{
              "goal":"ship android","milestones":[
                {"milestoneId":"m1","title":"Wire API","status":"in_progress","evidenceLinks":[],
                 "codingComplete":false,"completionTruth":"bot_milestone"}
              ],"widgets":["approvals"],"staleAfterSec":300,"starterQuestions":[],
              "previewSha256":"deadbeef","generatedAt":1700000000000,
              "previewOnly":true,"confirmed":false,"countsAsApproval":false
            },"confirmedVersion":0,"requiresExplicitConfirm":true,"runCreated":false}
        """.trimIndent()
        val previewDto = json.decodeFromString<DashboardPreviewResponseDto>(previewRaw)
        val previewReceipt = AndroidParityMappers.mapDashboardPreviewReceipt(previewDto, "b1")
        assertEquals("deadbeef", previewReceipt.preview.previewSha256)
        assertTrue(previewReceipt.requiresExplicitConfirm)
        assertFalse(previewReceipt.runCreated)

        val confirmRaw = """
            {"botId":"b1","confirmed":{
              "goal":"ship android","milestones":[],
              "widgets":["approvals"],"staleAfterSec":300,"starterQuestions":[],
              "layoutSha256":"deadbeef","version":1,"confirmedAt":1700000001000,
              "confirmedBy":"mobile:standard","requestId":"req-1",
              "codingComplete":false,"completionTruth":"bot_milestone"
            },"confirmedVersion":1,"confirmedAt":1700000001000,"requestId":"req-1",
              "idempotentReplay":false,"codingComplete":false,"completionTruth":"bot_milestone"}
        """.trimIndent()
        val confirmDto = json.decodeFromString<DashboardConfirmReceiptDto>(confirmRaw)
        val confirmReceipt = AndroidParityMappers.mapDashboardConfirmReceipt(confirmDto, "b1")
        assertEquals("deadbeef", confirmReceipt.confirmed.layoutSha256)
        assertEquals(1L, confirmReceipt.confirmedVersion)
        assertFalse(confirmReceipt.codingComplete)
    }

    @Test(expected = ParityFailureException::class)
    fun failsClosedWhenPreviewClaimsRunCreated() {
        val previewRaw = """
            {"botId":"b1","preview":{
              "goal":"g","milestones":[],"widgets":[],"staleAfterSec":60,"starterQuestions":[],
              "previewSha256":"abc","generatedAt":1,"previewOnly":true,"confirmed":false,"countsAsApproval":false
            },"confirmedVersion":0,"requiresExplicitConfirm":true,"runCreated":true}
        """.trimIndent()
        val dto = json.decodeFromString<DashboardPreviewResponseDto>(previewRaw)
        AndroidParityMappers.mapDashboardPreviewReceipt(dto, "b1")
    }

    @Test(expected = ParityFailureException::class)
    fun failsClosedWhenProjectAddRegistrationPathMismatches() {
        val raw = """
            {"code":0,"stdout":"{}","stderr":"","timedOut":false,
             "registration":{"project":{"id":"p1","path":"/other/path"}}}
        """.trimIndent()
        val dto = json.decodeFromString<ProjectAddReceiptDto>(raw)
        AndroidParityMappers.mapProjectAddReceipt(dto, "/requested/path")
    }
}
