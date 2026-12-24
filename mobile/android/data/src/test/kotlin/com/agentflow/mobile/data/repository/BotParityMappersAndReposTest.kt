package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.ExternalConnectorState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.dto.BotApprovalDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffRequestDto
import com.agentflow.mobile.core.network.dto.CompleteWorkflowHandoffResponseDto
import com.agentflow.mobile.core.network.dto.ExternalConnectorStatusDto
import com.agentflow.mobile.core.network.dto.OutboundSendPreviewDto
import com.agentflow.mobile.core.network.dto.PatchBotRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotResponseDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineRequestDto
import com.agentflow.mobile.core.network.dto.PatchBotRoutineResponseDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallRequestDto
import com.agentflow.mobile.core.network.dto.ResolveBrowserWallResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class BotParityMappersAndReposTest {
    @Test
    fun mapsOutboundSendPreviewOnApprovalsAndBotDetailAndConnectorsAndTemplates() {
        val approval = DeskMappers.mapApproval(
            dto = BotApprovalDto(
                approvalId = "apr-send-1",
                status = "pending",
                botId = "bot-mail",
                botName = "메일 비서",
                runId = "run-send-1",
                actionId = "gmail.send",
                actionClass = "send",
                payloadSha256 = "a".repeat(64),
                policyEpoch = 2,
                sendPreview = OutboundSendPreviewDto(
                    connectorId = "conn-gmail",
                    kind = "gmail",
                    accountLabel = "work@example.com",
                    recipientsOrTarget = listOf("lead@example.com"),
                    subject = "릴리스 요약",
                    bodyPreview = "안녕하세요, 오늘 배포 요약입니다.",
                    attachmentCount = 1,
                    attachmentSha256s = listOf("b".repeat(64)),
                    payloadSha256 = "c".repeat(64),
                ),
            ),
            matchingCard = null,
        )
        assertNotNull(approval.sendPreview)
        assertEquals(ExternalConnectorKind.GMAIL, approval.sendPreview!!.kind)
        assertEquals("work@example.com", approval.sendPreview!!.accountLabel)
        assertEquals(listOf("lead@example.com"), approval.sendPreview!!.recipientsOrTarget)
        assertEquals("릴리스 요약", approval.sendPreview!!.subject)

        val connector = DeskMappers.mapConnectorHealth(
            ExternalConnectorStatusDto(
                id = "conn-slack",
                kind = "slack",
                label = "팀 슬랙",
                transportMode = "socket",
                state = "connected",
                hasCredentials = true,
                accountLabel = "workspace-a",
                boundBotCount = 2,
            ),
        )
        assertEquals(ExternalConnectorKind.SLACK, connector.kind)
        assertEquals(ExternalConnectorState.CONNECTED, connector.state)
        assertEquals("아웃바운드 소켓", connector.transportLabelKo)
    }

    @Test
    fun readonlyScopeBlocksBotRoutineWorkflowAndWallMutationsBeforeNetwork() = runTest {
        val hostRepo = FakeHostRepository()
        hostRepo.activeProfile.value = HostProfile(
            id = "pair-ro",
            displayName = "desk",
            baseUrl = "https://desk.tail9f.ts.net",
            scope = "mobile:readonly",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        var networkCalled = false
        val api = object : StubApiService() {
            override suspend fun patchBot(botId: String, request: PatchBotRequestDto): Response<PatchBotResponseDto> {
                networkCalled = true
                return Response.success(PatchBotResponseDto())
            }
            override suspend fun patchBotRoutine(botId: String, routineId: String, request: PatchBotRoutineRequestDto): Response<PatchBotRoutineResponseDto> {
                networkCalled = true
                return Response.success(PatchBotRoutineResponseDto())
            }
            override suspend fun completeWorkflowHandoff(runId: String, handoffId: String, request: CompleteWorkflowHandoffRequestDto, includeDelegation: Int): Response<CompleteWorkflowHandoffResponseDto> {
                networkCalled = true
                return Response.success(CompleteWorkflowHandoffResponseDto())
            }
            override suspend fun resolveBotBrowserWall(botId: String, request: ResolveBrowserWallRequestDto): Response<ResolveBrowserWallResponseDto> {
                networkCalled = true
                return Response.success(ResolveBrowserWallResponseDto())
            }
        }
        val ops = BotOperationsRepositoryImpl(hostRepo, api)
        val browser = BotBrowserRepositoryImpl(hostRepo, api)

        assertTrue(ops.toggleBotPaused("bot-1", true).isFailure)
        assertTrue(ops.toggleRoutinePaused("bot-1", "rt-1", true).isFailure)
        assertTrue(ops.completeWorkflowHandoff("wf-run-1", "ho-1", true).isFailure)
        assertTrue(browser.resolveWall("bot-1", "finish").isFailure)
        assertFalse(networkCalled)
    }
}
