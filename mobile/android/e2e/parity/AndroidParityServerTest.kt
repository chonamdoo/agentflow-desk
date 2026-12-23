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
import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.BotMemoryNote
import com.agentflow.mobile.core.model.BotPageSummary
import com.agentflow.mobile.core.model.BotToneSnapshot
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.ReviewConfigMapper
import com.agentflow.mobile.data.repository.AfParityRepositoryImpl
import com.agentflow.mobile.data.repository.BotParityRepositoryImpl
import com.agentflow.mobile.data.repository.SessionParityRepositoryImpl
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.BotParitySection
import com.agentflow.mobile.ui.screens.SessionToolApprovalsSection
import com.agentflow.mobile.viewmodel.BotParityUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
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

    private class SingleHostRepo(initial: HostProfile, private val token: String) : HostConnectionRepository {
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(initial))
        override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(initial)
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(
            VpnTransportState(
                vpnInterfaceActive = true,
                hasValidatedInternet = true,
                activeTransportLabel = "LAN",
            ),
        )
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String): HostProfile? = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> = error("unused")
        override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult = error("unused")
        override suspend fun activeBearerToken(): String? = token
        override suspend fun signOutActiveDevice(): Result<Unit> = error("unused")
        override suspend fun previewHost(baseUrl: String): HostPreview = error("unused")
    }

    private data class FetchedParity(
        val tone: BotToneSnapshot,
        val pages: List<BotPageSummary>,
        val dashboard: BotDashboardSnapshot,
        val memory: List<BotMemoryNote>,
        val toolApprovals: List<SessionToolApproval>,
    )

    private fun requiredEnv(name: String): String =
        requireNotNull(System.getenv(name)?.trim()?.takeIf { it.isNotEmpty() }) {
            "Missing required live E2E env var: $name"
        }

    @Test
    fun realServerParityRepositoriesDecodeMutateAndRenderBotAndSessionUi() {
        val port = requiredEnv("AF_PARITY_PORT").toInt()
        require(port in 1..65535)
        val key = requiredEnv("AF_PARITY_TEST_KEY")
        val botId = requiredEnv("AF_PARITY_BOT_ID")
        val pageId = requiredEnv("AF_PARITY_PAGE_ID")
        val proposedNoteId = requiredEnv("AF_PARITY_PROPOSED_NOTE_ID")
        val sessionId = requiredEnv("AF_PARITY_SESSION_ID")
        val projectId = requiredEnv("AF_PARITY_PROJECT_ID")
        val projectAddPath = requiredEnv("AF_PARITY_PROJECT_ADD_PATH")
        val baseUrl = "http://127.0.0.1:$port"

        val host = HostProfile(
            id = "parity-host",
            displayName = "Parity Host",
            baseUrl = baseUrl,
            scope = MobileScope.MOBILE_STANDARD.wire,
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        val hostRepo = SingleHostRepo(host, key)
        val registry = ActiveHostRegistry()
        registry.update(baseUrl, key, host.id, host.pairedAtEpochMs)
        val binding = requireNotNull(registry.snapshot()).binding
        val expiry = SessionExpiry()
        val json = NetworkModule.provideJson()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val api = NetworkModule.provideRetrofit(client, json).newBuilder().baseUrl("$baseUrl/").build()
            .create(BotParityApi::class.java)
        val botRepo = BotParityRepositoryImpl(hostRepo, registry, api, expiry, json)
        val sessionRepo = SessionParityRepositoryImpl(hostRepo, registry, api, expiry, json)
        val afRepo = AfParityRepositoryImpl(hostRepo, registry, api, expiry, json)

        val fetched = runBlocking(Dispatchers.IO) {
            val tone = botRepo.loadTone(host, botId).getOrThrow()
            assertFalse(tone.canMutateOnMobile)

            val putToneErr = botRepo.updateTone(host, botId, "tone.md", "hello").exceptionOrNull() as ParityFailureException
            assertEquals("owner_approval_required", putToneErr.code)
            assertEquals(403, putToneErr.httpStatus)

            val delToneErr = botRepo.deleteTone(host, botId).exceptionOrNull() as ParityFailureException
            assertEquals("owner_approval_required", delToneErr.code)
            assertEquals(403, delToneErr.httpStatus)

            val pages = botRepo.loadPages(host, botId).getOrThrow()
            val bundle = botRepo.loadPageBundle(host, botId, pageId).getOrThrow()
            assertEquals(pageId, bundle.page.pageId)
            val revoked = botRepo.revokePage(host, botId, pageId).getOrThrow()
            assertTrue(revoked.isRevoked)
            val afterRevoke = botRepo.loadPageBundle(host, botId, pageId).exceptionOrNull() as ParityFailureException
            assertTrue(afterRevoke.isGone)

            val previewed = botRepo.previewDashboard(
                host,
                botId,
                "Android parity verification",
                listOf(BotDashboardMilestoneDraft("m1", "Wire API", "in_progress")),
                null,
                null,
            ).getOrThrow() as BotDashboardSnapshot.Active
            val preview = requireNotNull(previewed.preview)

            val confirmReceipt = botRepo.confirmDashboard(
                host,
                botId,
                preview.previewSha256,
                "parity-confirm-1",
                null,
            ).getOrThrow()
            assertEquals(preview.previewSha256, confirmReceipt.confirmed.layoutSha256)
            assertFalse(confirmReceipt.codingComplete)

            val decisions = botRepo.updateDecisions(
                host,
                botId,
                listOf(BotDashboardDecisionDraft(title = "Verify Android parity", reason = "G4", status = "open")),
            ).getOrThrow().items
            assertTrue(decisions.isNotEmpty())
            val confirmedDecisions = botRepo.updateDecisions(
                host,
                botId,
                decisions.map {
                    BotDashboardDecisionDraft(it.itemId, it.title, it.reason, "resolved", it.evidenceLinks)
                },
            ).getOrThrow().items
            assertEquals(listOf("resolved"), confirmedDecisions.map { it.status })

            val dashboard = botRepo.loadDashboard(host, botId).getOrThrow() as BotDashboardSnapshot.Active

            val created = botRepo.createMemory(
                host,
                botId,
                BotMemoryDraft(title = "Parity note", body = "Initial body", pinned = false, priority = 1L),
            ).getOrThrow()
            val updated = botRepo.updateMemory(
                host,
                botId,
                created.note.noteId,
                BotMemoryDraft(
                    noteId = created.note.noteId,
                    title = "Parity note updated",
                    body = "Updated body",
                    pinned = true,
                    priority = 2L,
                    expectedRev = created.note.rev,
                ),
            ).getOrThrow()
            val memory = botRepo.loadMemory(host, botId, includeInactive = true).getOrThrow()
            assertTrue(memory.any { it.noteId == updated.note.noteId && it.rev == updated.note.rev })
            botRepo.forgetMemory(host, botId, updated.note.noteId, updated.note.rev).getOrThrow()

            val proposal = memory.first { it.noteId == proposedNoteId }
            val approved = botRepo.approveMemory(
                host,
                botId,
                proposal.noteId,
                BotMemoryDraft(
                    noteId = proposal.noteId,
                    title = proposal.title,
                    body = proposal.body,
                    pinned = proposal.pinned,
                    priority = proposal.priority,
                    scopeRef = proposal.scopeRef,
                    expectedRev = proposal.rev,
                    expectedBodySha256 = proposal.bodySha256,
                ),
            ).getOrThrow()
            assertEquals("verified", approved.note.provenance)
            assertNotNull(approved.note.expiresAt)

            val snapshotRes = api.snapshot(binding)
            assertEquals(200, snapshotRes.code())
            val caps = requireNotNull(snapshotRes.body()).capabilities
            val checklistCapState = caps?.items?.get(ParityPermissionPolicy.CAPABILITY_RESULT_CHECKLISTS)?.state
            val checklistAvailable = ParityPermissionPolicy.isChecklistAvailable(caps?.schema, checklistCapState)
            val blockId = "parity-checklist-block"
            if (checklistAvailable) {
                val loaded = botRepo.loadChecklist(host, botId, blockId).getOrThrow()
                assertEquals(blockId, loaded.blockId)
                val patched = botRepo.setChecklistItem(host, botId, blockId, "item-1", true, null).getOrThrow()
                assertTrue(patched.items.any { it.itemId == "item-1" && it.checked })
            } else {
                val err = botRepo.loadChecklist(host, botId, blockId).exceptionOrNull() as ParityFailureException
                assertTrue(err.isCapabilityUnavailable)
            }

            val toolApprovals = sessionRepo.listToolApprovals(host, sessionId, "pending").getOrThrow()
            val missingDecisionErr = sessionRepo.decideToolApproval(
                host = host,
                sessionId = sessionId,
                approvalId = "missing-approval-id",
                decision = "deny",
                actionHash = "a".repeat(64),
                reason = "live-e2e-check",
                nowEpochMs = System.currentTimeMillis(),
            ).exceptionOrNull() as ParityFailureException
            assertEquals("tool_approval_not_found", missingDecisionErr.code)
            assertEquals(404, missingDecisionErr.httpStatus)

            val compact = sessionRepo.compactSession(host, sessionId).getOrThrow()
            assertEquals(sessionId, compact.sessionId)

            val reviewStatusRes = api.reviewStatus(binding, projectId, null)
            assertEquals(200, reviewStatusRes.code())
            val reviewStatus = ReviewConfigMapper.parseStatus(requireNotNull(reviewStatusRes.body()), projectId)
            val floorOutcome = afRepo.setReviewFloor(
                host,
                projectId,
                ReviewFloorValue.CROSS_PROVIDER,
                confirm = true,
            ).getOrThrow()
            if (ParityPermissionPolicy.hasSupportedReviewFloorKit(reviewStatus.kitCapabilities)) {
                assertTrue(floorOutcome is ReviewFloorOutcome.Saved || floorOutcome is ReviewFloorOutcome.Rejected)
            } else {
                assertTrue(floorOutcome is ReviewFloorOutcome.Rejected)
                assertEquals("kit_too_old", (floorOutcome as ReviewFloorOutcome.Rejected).code)
            }

            val addResult = afRepo.addProject(host, projectAddPath)
            assertTrue(addResult.isFailure)
            val addErr = addResult.exceptionOrNull() as ParityFailureException
            assertTrue(addErr.code.isNotBlank())

            FetchedParity(
                tone = tone,
                pages = pages,
                dashboard = dashboard,
                memory = memory,
                toolApprovals = toolApprovals,
            )
        }

        val state = BotParityUiState(
            hostId = host.id,
            botId = botId,
            writable = true,
            tone = fetched.tone,
            pages = fetched.pages.toImmutableList(),
            dashboard = fetched.dashboard,
            memoryNotes = fetched.memory.toImmutableList(),
            availableChecklistBlockIds = listOf("parity-checklist-block").toImmutableList(),
        )
        val sessionState = SessionParityUiState(
            hostId = host.id,
            sessionId = sessionId,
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
                        onConfirmDecision = {},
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
