package com.agentflow.mobile.e2e

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.DashboardConfirmRequestDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionInputDto
import com.agentflow.mobile.core.network.dto.DashboardDecisionsRequestDto
import com.agentflow.mobile.core.network.dto.DashboardMilestoneInputDto
import com.agentflow.mobile.core.network.dto.DashboardPreviewRequestDto
import com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto
import com.agentflow.mobile.core.network.dto.MemoryCreateRequestDto
import com.agentflow.mobile.core.network.dto.MemoryUpdateRequestDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.AndroidParityMappers
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.viewmodel.BotParityUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h880dp-xhdpi")
class AndroidParityServerTest {
    @get:Rule val compose = createComposeRule()

    private data class FetchedParity(
        val tone: BotToneSnapshot,
        val pages: List<BotPageSummary>,
        val dashboard: BotDashboardSnapshot,
        val memory: List<BotMemoryNote>,
        val toolApprovals: List<SessionToolApproval>,
    )

    @Test
    fun realServerParityEndpointsDecodeAndRenderBotAndSessionParityUi() {
        val port = requireNotNull(System.getenv("AF_PARITY_PORT")).toInt()
        require(port in 1..65535)
        val key = requireNotNull(System.getenv("AF_PARITY_TEST_KEY"))
        val botId = requireNotNull(System.getenv("AF_PARITY_BOT_ID"))
        val sessionId = System.getenv("AF_PARITY_SESSION_ID")?.trim()?.takeIf { it.isNotEmpty() }
        val projectId = System.getenv("AF_PARITY_PROJECT_ID")?.trim()?.takeIf { it.isNotEmpty() }
        val baseUrl = "http://127.0.0.1:$port"

        val registry = ActiveHostRegistry()
        registry.update(baseUrl, key, "parity-host", 1L)
        val binding = requireNotNull(registry.snapshot()).binding
        val json = NetworkModule.provideJson()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(client, json).newBuilder().baseUrl("$baseUrl/").build()
        val api = retrofit.create(BotParityApi::class.java)

        val fetched = runBlocking(Dispatchers.IO) {
            val toneRes = api.tone(binding, botId)
            assertEquals(200, toneRes.code())
            val tone = AndroidParityMappers.mapTone(requireNotNull(toneRes.body()), botId)
            assertFalse(tone.canMutateOnMobile)

            val tonePutRes = api.putTone(
                binding,
                botId,
                buildJsonObject {
                    put("fileName", JsonPrimitive("tone.md"))
                    put("content", JsonPrimitive("hello"))
                },
            )
            assertEquals(403, tonePutRes.code())

            val toneDelRes = api.deleteTone(binding, botId)
            assertEquals(403, toneDelRes.code())

            val pagesRes = api.pages(binding, botId)
            assertEquals(200, pagesRes.code())
            val pages = AndroidParityMappers.mapPages(requireNotNull(pagesRes.body()), botId)

            val previewRes = api.previewDashboard(
                binding,
                botId,
                DashboardPreviewRequestDto(
                    goal = "Android parity verification",
                    milestones = listOf(DashboardMilestoneInputDto("m1", "Wire API", "in_progress")),
                ),
            )
            assertEquals(200, previewRes.code())
            val previewReceipt = AndroidParityMappers.mapDashboardPreviewReceipt(requireNotNull(previewRes.body()), botId)
            assertTrue(previewReceipt.requiresExplicitConfirm)
            assertFalse(previewReceipt.runCreated)

            val confirmRes = api.confirmDashboard(
                binding,
                botId,
                DashboardConfirmRequestDto(
                    confirm = true,
                    previewSha256 = previewReceipt.preview.previewSha256,
                    requestId = "parity-confirm-1",
                ),
            )
            assertEquals(200, confirmRes.code())
            val confirmReceipt = AndroidParityMappers.mapDashboardConfirmReceipt(requireNotNull(confirmRes.body()), botId)
            assertEquals(previewReceipt.preview.previewSha256, confirmReceipt.confirmed.layoutSha256)
            assertFalse(confirmReceipt.codingComplete)

            val decisionsRes = api.updateDecisions(
                binding,
                botId,
                DashboardDecisionsRequestDto(
                    listOf(DashboardDecisionInputDto(title = "Verify Android parity", reason = "G4", status = "open")),
                ),
            )
            assertEquals(200, decisionsRes.code())

            val dashRes = api.dashboard(binding, botId)
            assertEquals(200, dashRes.code())
            val dashboard = AndroidParityMappers.mapDashboard(requireNotNull(dashRes.body()), botId)
            assertTrue(dashboard is BotDashboardSnapshot.Active)

            val createdMemRes = api.createMemory(
                binding,
                botId,
                MemoryCreateRequestDto(
                    title = "Parity note",
                    body = "Initial body",
                    pinned = false,
                    priority = 1L,
                ),
            )
            assertEquals(201, createdMemRes.code())
            val createdMem = AndroidParityMappers.mapMemoryReceipt(requireNotNull(createdMemRes.body()), botId)

            val updatedMemRes = api.updateMemory(
                binding,
                botId,
                createdMem.note.noteId,
                MemoryUpdateRequestDto(
                    expectedRev = createdMem.note.rev,
                    title = "Parity note updated",
                    body = "Updated body",
                    pinned = true,
                    priority = 2L,
                ),
            )
            assertEquals(200, updatedMemRes.code())
            val updatedMem = AndroidParityMappers.mapMemoryReceipt(requireNotNull(updatedMemRes.body()), botId)

            val memRes = api.memory(binding, botId, includeInactive = true)
            assertEquals(200, memRes.code())
            val memory = AndroidParityMappers.mapMemoryList(requireNotNull(memRes.body()), botId)
            assertTrue(memory.any { it.noteId == updatedMem.note.noteId && it.rev == updatedMem.note.rev })

            val forgetRes = api.forgetMemory(binding, botId, updatedMem.note.noteId, updatedMem.note.rev)
            assertEquals(200, forgetRes.code())
            AndroidParityMappers.mapMemoryForgetReceipt(requireNotNull(forgetRes.body()), botId, updatedMem.note.noteId)

            val checklistRes = api.checklist(binding, botId, "result-block-1")
            if (checklistRes.code() == 200) {
                AndroidParityMappers.mapChecklist(requireNotNull(checklistRes.body()), botId, "result-block-1")
            }

            val toolApprovals = if (sessionId != null) {
                val approvalsRes = api.toolApprovals(binding, sessionId, "pending")
                assertEquals(200, approvalsRes.code())
                val compactRes = api.compactSession(binding, sessionId, EmptyJsonBodyDto())
                assertEquals(200, compactRes.code())
                AndroidParityMappers.mapCompactReceipt(requireNotNull(compactRes.body()), sessionId)
                AndroidParityMappers.mapToolApprovals(requireNotNull(approvalsRes.body()), sessionId)
            } else {
                emptyList()
            }

            if (projectId != null) {
                val statusRes = api.reviewStatus(binding, projectId, null)
                assertEquals(200, statusRes.code())
            }

            FetchedParity(
                tone = tone,
                pages = pages,
                dashboard = dashboard,
                memory = memory,
                toolApprovals = toolApprovals,
            )
        }

        val state = BotParityUiState(
            hostId = "parity-host",
            botId = botId,
            writable = true,
            tone = fetched.tone,
            pages = fetched.pages.toImmutableList(),
            dashboard = fetched.dashboard,
            memoryNotes = fetched.memory.toImmutableList(),
            availableChecklistBlockIds = listOf("result-block-1").toImmutableList(),
        )
        val sessionState = SessionParityUiState(
            hostId = "parity-host",
            sessionId = sessionId ?: "parity-session",
            writable = true,
            toolApprovals = fetched.toolApprovals.toImmutableList(),
        )

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    BotParitySection(
                        state = state,
                        onRefresh = {},
                        onOpenPage = {},
                        onClosePage = {},
                        onRevokePage = {},
                        onConfirmDashboard = {},
                        onEditMemoryDraft = {},
                        onSaveMemoryDraft = {},
                        onApproveMemory = {},
                        onForgetMemory = {},
                        onToggleChecklistItem = { _, _, _ -> },
                        onSelectChecklistBlock = {},
                    )
                    SessionToolApprovalsSection(
                        state = sessionState,
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        nowMs = System.currentTimeMillis(),
                        onRefresh = {},
                        onDecide = { _, _ -> },
                    )
                }
            }
        }
        compose.onNodeWithTag("bot-parity-section").assertIsDisplayed()
        compose.onNodeWithText("말투").performClick()
        compose.onNodeWithTag("bot-tone-card").assertIsDisplayed()
        compose.onNodeWithText("자료").performClick()
        compose.onNodeWithTag("bot-pages-card").assertIsDisplayed()
        compose.onNodeWithText("기억").performClick()
        compose.onNodeWithTag("bot-memory-card").assertIsDisplayed()
        compose.onNodeWithText("체크리스트").performClick()
        compose.onNodeWithTag("bot-checklist-card").assertIsDisplayed()
        compose.onNodeWithTag("bot-checklist-block-input").assertIsDisplayed()
        compose.onNodeWithText("대시보드").performClick()
        compose.onNodeWithTag("bot-dashboard-card").assertIsDisplayed()
        compose.onNodeWithTag("session-tool-approvals-section").performScrollTo().assertIsDisplayed()
    }
}
