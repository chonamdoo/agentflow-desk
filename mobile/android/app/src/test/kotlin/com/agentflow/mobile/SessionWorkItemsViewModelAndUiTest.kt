package com.agentflow.mobile

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemHistorySnapshot
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ProjectSessionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionWorkItemsRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.ProjectSessionViewModel
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class SessionWorkItemsViewModelAndUiTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val testDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(testDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun testHost(scope: String = MobileScope.MOBILE_STANDARD.wire) = HostProfile(
        id = "host-c52",
        displayName = "Host C52",
        baseUrl = "http://127.0.0.1:19390",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        environmentId = "env-c52",
        scope = scope,
        isActive = true,
        pairedAtEpochMs = 500L,
    )

    private class FakeHostRepo(host: HostProfile) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOf(host))
        override val activeProfile = MutableStateFlow<HostProfile?>(host)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = requireNotNull(activeProfile.value)
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(requireNotNull(activeProfile.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }

    private class FakeSessionRepo : ProjectSessionRepository {
        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(
                    sessionId = sessionId,
                    projectId = "proj-1",
                    title = "C52 세션",
                    status = "idle",
                    updatedAtEpochMs = 1_000L,
                ),
                messages = persistentListOf(),
            ),
        )

        override suspend fun loadModels(sessionId: String) = Result.success(emptyList<ChatModelOption>())
        override suspend fun sendMessage(sessionId: String, text: String, selection: ChatModelOption?) = Result.success("ok")
        override suspend fun sendMessage(
            sessionId: String,
            text: String,
            selection: ChatModelOption?,
            attachments: List<ChatAttachmentDraft>,
        ) = Result.success("ok")

        override suspend fun interruptSession(sessionId: String) = Result.success("ok")
    }

    private class FakeWorkItemsRepo : SessionWorkItemsRepository {
        var currentItems = mutableListOf<SessionWorkItem>()
        var currentHistory = mutableListOf<SessionWorkItemHistoryEntry>()
        var failNextTransitionWith409 = false
        var failNextCreateWithNetwork = false
        var failNextListWith401 = false
        val capturedCreateKeys = mutableListOf<String?>()
        val capturedTransitions = mutableListOf<TransitionSessionWorkItemRequest>()

        override suspend fun listWorkItems(sessionId: String): Result<SessionWorkItemsSnapshot> {
            if (failNextListWith401) {
                failNextListWith401 = false
                return Result.failure(UnauthorizedSessionException())
            }
            return Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = sessionId,
                    workItems = currentItems.toList(),
                    completionAuthority = "run.done",
                    isRunDoneTruth = false,
                ),
            )
        }

        override suspend fun createWorkItem(
            sessionId: String,
            request: CreateSessionWorkItemRequest,
        ): Result<SessionWorkItemsSnapshot> {
            capturedCreateKeys += request.idempotencyKey
            if (failNextCreateWithNetwork) {
                failNextCreateWithNetwork = false
                return Result.failure(IllegalStateException("timeout"))
            }
            val already = currentItems.firstOrNull { it.title == request.title }
            val deduplicated = already != null
            if (already == null) {
                currentItems += SessionWorkItem(
                    id = "wi-${currentItems.size + 1}",
                    sessionId = sessionId,
                    title = request.title,
                    assignee = request.assignee,
                    verbatimConstraint = request.verbatimConstraint,
                    status = SessionWorkItemStatus.OPEN,
                    revision = 1L,
                )
            }
            return Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = sessionId,
                    workItems = currentItems.toList(),
                    completionAuthority = "run.done",
                    isRunDoneTruth = false,
                    deduplicated = deduplicated,
                ),
            )
        }

        override suspend fun transitionWorkItem(
            sessionId: String,
            itemId: String,
            request: TransitionSessionWorkItemRequest,
        ): Result<SessionWorkItemsSnapshot> {
            capturedTransitions += request
            if (failNextTransitionWith409) {
                failNextTransitionWith409 = false
                val idx = currentItems.indexOfFirst { it.id == itemId }
                if (idx >= 0) {
                    currentItems[idx] = currentItems[idx].copy(
                        status = SessionWorkItemStatus.IN_PROGRESS,
                        revision = currentItems[idx].revision + 1L,
                    )
                }
                return Result.failure(
                    SessionWorkItemConflictException(
                        errorCode = "work_item_revision_conflict",
                        message = "다른 기기에서 먼저 변경된 항목입니다. 최신 상태로 다시 동기화합니다 (HTTP 409)",
                    ),
                )
            }
            val idx = currentItems.indexOfFirst { it.id == itemId }
            if (idx >= 0) {
                val prev = currentItems[idx]
                val next = prev.copy(
                    status = request.status,
                    evidenceRef = request.evidenceRef,
                    revision = prev.revision + 1L,
                )
                currentItems[idx] = next
                currentHistory += SessionWorkItemHistoryEntry(
                    id = currentHistory.size + 1L,
                    sessionId = sessionId,
                    workItemId = itemId,
                    revision = next.revision,
                    action = "transitioned",
                    actor = "user_host",
                    fromStatus = prev.status,
                    toStatus = next.status,
                    title = next.title,
                    evidenceRef = next.evidenceRef,
                )
            }
            return Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = sessionId,
                    workItems = currentItems.toList(),
                    completionAuthority = "run.done",
                    isRunDoneTruth = false,
                ),
            )
        }

        override suspend fun listHistory(
            sessionId: String,
            itemId: String?,
        ): Result<SessionWorkItemHistorySnapshot> {
            val filtered = if (itemId == null) currentHistory.toList() else currentHistory.filter { it.workItemId == itemId }
            return Result.success(
                SessionWorkItemHistorySnapshot(
                    sessionId = sessionId,
                    workItemId = itemId,
                    history = filtered,
                    completionAuthority = "run.done",
                    isRunDoneTruth = false,
                ),
            )
        }
    }

    @Test
    fun createIdempotency409ConflictResyncHistoryAnd401RevocationWorkEndToEnd() = runTest(testDispatcher) {
        val host = testHost()
        val hostRepo = FakeHostRepo(host)
        val expiry = SessionExpiry()
        val wiRepo = FakeWorkItemsRepo()
        val vm = ProjectSessionViewModel(
            repository = FakeSessionRepo(),
            realtimeRepository = null,
            workItemsRepository = wiRepo,
            hostRepository = hostRepo,
            sessionExpiry = expiry,
            idlePollIntervalMs = 60_000L,
        )

        vm.openSession("sess-c52", "Project C52")
        runCurrent()
        assertTrue(vm.state.value.workItems.isLoadedOnce)
        assertFalse(vm.state.value.workItems.isRunDoneTruth)

        wiRepo.failNextCreateWithNetwork = true
        vm.createWorkItem("배포 점검", "c3", "재시작 후 유지")
        runCurrent()
        assertNotNull(vm.state.value.workItems.errorMessage)

        vm.createWorkItem("배포 점검", "c3", "재시작 후 유지")
        runCurrent()
        assertEquals(2, wiRepo.capturedCreateKeys.size)
        assertEquals(wiRepo.capturedCreateKeys[0], wiRepo.capturedCreateKeys[1])
        assertEquals(1, vm.state.value.workItems.items.size)
        assertEquals(1L, vm.state.value.workItems.items.first().revision)

        wiRepo.failNextTransitionWith409 = true
        vm.transitionWorkItem("wi-1", SessionWorkItemStatus.VERIFIED_DONE, "android:check")
        runCurrent()
        assertTrue(vm.state.value.workItems.errorMessage.orEmpty().contains("409"))
        assertEquals(2L, vm.state.value.workItems.items.first().revision)
        assertEquals(SessionWorkItemStatus.IN_PROGRESS, vm.state.value.workItems.items.first().status)

        vm.transitionWorkItem("wi-1", SessionWorkItemStatus.VERIFIED_DONE, "android:check-r2")
        runCurrent()
        assertEquals(3L, vm.state.value.workItems.items.first().revision)
        assertEquals(SessionWorkItemStatus.VERIFIED_DONE, vm.state.value.workItems.items.first().status)
        assertEquals(2L, wiRepo.capturedTransitions.last().expectedRevision)

        vm.toggleWorkItemHistory(null)
        runCurrent()
        assertTrue(vm.state.value.workItems.showHistory)
        assertEquals(1, vm.state.value.workItems.history.size)
        assertEquals("android:check-r2", vm.state.value.workItems.history.first().evidenceRef)

        wiRepo.failNextListWith401 = true
        vm.refreshWorkItems()
        runCurrent()
        assertTrue(expiry.isExpired(host))

        vm.closeSession("sess-c52")
        advanceUntilIdle()
    }

    @Test
    fun readonlyModeDisablesWritesWhileShowingSeparationAndHistoryInUi() {
        val sampleItem = SessionWorkItem(
            id = "wi-ro-1",
            sessionId = "sess-ro",
            title = "읽기 전용 확인 항목",
            assignee = "c3",
            verbatimConstraint = "run.done과 분리",
            status = SessionWorkItemStatus.OPEN,
            revision = 2L,
        )
        val sampleHistory = SessionWorkItemHistoryEntry(
            id = 1L,
            sessionId = "sess-ro",
            workItemId = "wi-ro-1",
            revision = 2L,
            action = "transitioned",
            actor = "user_host",
            fromStatus = SessionWorkItemStatus.OPEN,
            toStatus = SessionWorkItemStatus.IN_PROGRESS,
            title = "읽기 전용 확인 항목",
            evidenceRef = "evidence:c52",
        )
        val uiState = ProjectSessionUiState(
            sessionId = "sess-ro",
            projectName = "Project RO",
            session = ProjectSessionSummary(
                sessionId = "sess-ro",
                projectId = "proj-ro",
                title = "세션 RO",
                status = "idle",
                updatedAtEpochMs = 1_000L,
            ),
            workItems = SessionWorkItemsUiState(
                items = persistentListOf(sampleItem),
                history = persistentListOf(sampleHistory),
                showHistory = true,
                isLoadedOnce = true,
                completionAuthority = "run.done",
                isRunDoneTruth = false,
            ),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProjectSessionScreen(
                    state = uiState,
                    scope = MobileScope.MOBILE_READONLY.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    workItemsActions = SessionWorkItemsActions(),
                )
            }
        }
        composeRule.onNodeWithText("세션 작업 체크리스트").assertIsDisplayed()
        composeRule.onNodeWithText("완료 판정(run.done) · 보고 TODO · 봇 B2 체크리스트와 분리됨").assertIsDisplayed()
        composeRule.onNodeWithText("읽기 전용 확인 항목").assertIsDisplayed()
        composeRule.onNodeWithTag("work_items_lock_notice").assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithTag("work_items_open_add_btn").fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithTag("work_item_verify_wi-ro-1").fetchSemanticsNodes().size)
    }
}
