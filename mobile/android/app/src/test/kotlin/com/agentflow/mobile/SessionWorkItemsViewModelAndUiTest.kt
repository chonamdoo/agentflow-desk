package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertTextContains
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.CreateSessionWorkItemRequest
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.ReportedTodoEntry
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemConflictException
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemHistorySnapshot
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.SessionWorkItemsSnapshot
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.TransitionSessionWorkItemRequest
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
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
import java.io.IOException
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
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
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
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

    private class FakeRealtimeRepo : DeskRealtimeRepository {
        val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 16)
        override fun observeEvents(): Flow<DeskRealtimeEvent> = events
    }

    private class FakeSessionRepo : TestProjectSessionRepository {
        override suspend fun loadSession(sessionId: String): Result<ProjectSessionDetail> = Result.success(
            ProjectSessionDetail(
                session = ProjectSessionSummary(
                    sessionId = sessionId,
                    projectId = "proj-1",
                    title = "C52 세션 $sessionId",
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
        var failNextTransitionWithNetwork = false
        var failNextCreateWithNetwork = false
        var failNextListWith401 = false
        var failNextListWithIo = false
        var listCallCount = 0
        var historyCallCount = 0
        val capturedCreateKeys = mutableListOf<String?>()
        val capturedTransitions = mutableListOf<TransitionSessionWorkItemRequest>()
        val deferredListQueue = ArrayDeque<CompletableDeferred<Result<SessionWorkItemsSnapshot>>>()
        val deferredHistoryQueue = ArrayDeque<CompletableDeferred<Result<SessionWorkItemHistorySnapshot>>>()

        override suspend fun listWorkItems(sessionId: String): Result<SessionWorkItemsSnapshot> {
            listCallCount += 1
            if (deferredListQueue.isNotEmpty()) {
                return deferredListQueue.removeFirst().await()
            }
            if (failNextListWith401) {
                failNextListWith401 = false
                return Result.failure(UnauthorizedSessionException())
            }
            if (failNextListWithIo) {
                failNextListWithIo = false
                return Result.failure(IOException("network offline"))
            }
            return Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = sessionId,
                    workItems = currentItems.toList(),
                    completionAuthority = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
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
            val already = currentItems.firstOrNull { it.title == request.title && it.assignee == request.assignee }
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
                    completionAuthority = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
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
            if (failNextTransitionWithNetwork) {
                failNextTransitionWithNetwork = false
                return Result.failure(IllegalStateException("temporary error"))
            }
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
                    completionAuthority = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
                    isRunDoneTruth = false,
                ),
            )
        }

        override suspend fun listHistory(
            sessionId: String,
            itemId: String?,
        ): Result<SessionWorkItemHistorySnapshot> {
            historyCallCount += 1
            if (deferredHistoryQueue.isNotEmpty()) {
                return deferredHistoryQueue.removeFirst().await()
            }
            val filtered = if (itemId == null) currentHistory.toList() else currentHistory.filter { it.workItemId == itemId }
            return Result.success(
                SessionWorkItemHistorySnapshot(
                    sessionId = sessionId,
                    workItemId = itemId,
                    history = filtered,
                    completionAuthority = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
                    isRunDoneTruth = false,
                ),
            )
        }
    }

    @Test
    fun createIdempotencyEvidenceGuard409ResyncRealtimeAnd401WorkEndToEnd() = runTest(testDispatcher) {
        val host = testHost()
        val hostRepo = FakeHostRepo(host)
        val realtimeRepo = FakeRealtimeRepo()
        val expiry = SessionExpiry()
        val wiRepo = FakeWorkItemsRepo()
        val vm = ProjectSessionViewModel(
            repository = FakeSessionRepo(),
            realtimeRepository = realtimeRepo,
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
        vm.createWorkItem("a|b", "c", null)
        runCurrent()
        assertEquals(0L, vm.state.value.workItems.createSuccessSeq)
        assertNotNull(vm.state.value.workItems.errorMessage)

        vm.createWorkItem("a", "b|c", null)
        runCurrent()
        assertEquals(2, wiRepo.capturedCreateKeys.size)
        assertNotEquals(wiRepo.capturedCreateKeys[0], wiRepo.capturedCreateKeys[1])
        assertEquals(1L, vm.state.value.workItems.createSuccessSeq)

        wiRepo.failNextCreateWithNetwork = true
        vm.createWorkItem("배포 점검", "c3", "재시작 후 유지")
        runCurrent()
        assertEquals(1L, vm.state.value.workItems.createSuccessSeq)

        vm.createWorkItem("배포 점검", "c3", "재시작 후 유지")
        runCurrent()
        assertEquals(4, wiRepo.capturedCreateKeys.size)
        assertEquals(wiRepo.capturedCreateKeys[2], wiRepo.capturedCreateKeys[3])
        assertEquals(2L, vm.state.value.workItems.createSuccessSeq)

        val beforeBlankVerify = wiRepo.capturedTransitions.size
        vm.transitionWorkItem("wi-2", SessionWorkItemStatus.VERIFIED_DONE, null)
        vm.transitionWorkItem("wi-2", SessionWorkItemStatus.VERIFIED_DONE, "   ")
        runCurrent()
        assertEquals(beforeBlankVerify, wiRepo.capturedTransitions.size)
        assertTrue(vm.state.value.workItems.errorMessage.orEmpty().contains("종결 근거"))

        wiRepo.failNextTransitionWithNetwork = true
        vm.transitionWorkItem("wi-2", SessionWorkItemStatus.VERIFIED_DONE, "pr#1330-ev-1")
        runCurrent()
        wiRepo.failNextTransitionWith409 = true
        vm.transitionWorkItem("wi-2", SessionWorkItemStatus.VERIFIED_DONE, "pr#1330-ev-2")
        runCurrent()
        assertEquals(2, wiRepo.capturedTransitions.size)
        assertNotEquals(wiRepo.capturedTransitions[0].idempotencyKey, wiRepo.capturedTransitions[1].idempotencyKey)
        assertTrue(vm.state.value.workItems.errorMessage.orEmpty().contains("409"))
        assertEquals(2L, vm.state.value.workItems.items.first { it.id == "wi-2" }.revision)

        realtimeRepo.events.emit(DeskRealtimeEvent.SessionWorkItemsUpdated("sess-c52", 1_999L))
        runCurrent()
        assertTrue(vm.state.value.workItems.errorMessage.orEmpty().contains("409"))

        vm.transitionWorkItem("wi-2", SessionWorkItemStatus.VERIFIED_DONE, "pr#1330-ev-2")
        runCurrent()
        assertEquals(3L, vm.state.value.workItems.items.first { it.id == "wi-2" }.revision)
        assertEquals(SessionWorkItemStatus.VERIFIED_DONE, vm.state.value.workItems.items.first { it.id == "wi-2" }.status)
        assertEquals("pr#1330-ev-2", wiRepo.capturedTransitions.last().evidenceRef)
        assertEquals(1L, vm.state.value.workItems.transitionSuccessSeq)
        assertEquals("wi-2", vm.state.value.workItems.lastTransitionedItemId)

        vm.toggleWorkItemHistory(null)
        runCurrent()
        assertTrue(vm.state.value.workItems.showHistory)
        assertEquals(1, vm.state.value.workItems.history.size)

        val listBeforeEvent = wiRepo.listCallCount
        val historyBeforeEvent = wiRepo.historyCallCount
        realtimeRepo.events.emit(DeskRealtimeEvent.SessionWorkItemsUpdated("sess-other", 2_000L))
        runCurrent()
        assertEquals(listBeforeEvent, wiRepo.listCallCount)
        assertEquals(historyBeforeEvent, wiRepo.historyCallCount)

        realtimeRepo.events.emit(DeskRealtimeEvent.SessionWorkItemsUpdated("sess-c52", 2_001L))
        runCurrent()
        assertEquals(listBeforeEvent + 1, wiRepo.listCallCount)
        assertEquals(historyBeforeEvent + 1, wiRepo.historyCallCount)

        wiRepo.failNextListWith401 = true
        vm.refreshWorkItems()
        runCurrent()
        assertTrue(expiry.isExpired(host))

        vm.closeSession("sess-c52")
        advanceUntilIdle()
    }

    @Test
    fun sessionSwitchAtoBtoAAndMonotonicMergePreventStaleOverwriteAndClearHistoryOnFilterChange() = runTest(testDispatcher) {
        val host = testHost()
        val wiRepo = FakeWorkItemsRepo()
        val vm = ProjectSessionViewModel(
            repository = FakeSessionRepo(),
            realtimeRepository = null,
            workItemsRepository = wiRepo,
            hostRepository = FakeHostRepo(host),
            sessionExpiry = SessionExpiry(),
            idlePollIntervalMs = 60_000L,
        )

        val staleLoadA = CompletableDeferred<Result<SessionWorkItemsSnapshot>>()
        val loadB = CompletableDeferred<Result<SessionWorkItemsSnapshot>>()
        val freshLoadA = CompletableDeferred<Result<SessionWorkItemsSnapshot>>()
        wiRepo.deferredListQueue.addLast(staleLoadA)
        wiRepo.deferredListQueue.addLast(loadB)
        wiRepo.deferredListQueue.addLast(freshLoadA)

        vm.openSession("sess-A", "Project")
        runCurrent()
        vm.openSession("sess-B", "Project")
        runCurrent()
        vm.openSession("sess-A", "Project")
        runCurrent()

        freshLoadA.complete(
            Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = "sess-A",
                    workItems = listOf(
                        SessionWorkItem(id = "wi-1", sessionId = "sess-A", title = "신규 r3", status = SessionWorkItemStatus.IN_PROGRESS, revision = 3L),
                    ),
                ),
            ),
        )
        runCurrent()
        assertEquals(3L, vm.state.value.workItems.items.single().revision)

        staleLoadA.complete(
            Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = "sess-A",
                    workItems = listOf(
                        SessionWorkItem(id = "wi-1", sessionId = "sess-A", title = "구 r1", status = SessionWorkItemStatus.OPEN, revision = 1L),
                    ),
                ),
            ),
        )
        loadB.complete(
            Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = "sess-B",
                    workItems = listOf(
                        SessionWorkItem(id = "wi-b", sessionId = "sess-B", title = "B 항목", status = SessionWorkItemStatus.OPEN, revision = 1L),
                    ),
                ),
            ),
        )
        runCurrent()
        assertEquals("sess-A", vm.state.value.sessionId)
        assertEquals(1, vm.state.value.workItems.items.size)
        assertEquals(3L, vm.state.value.workItems.items.single().revision)
        assertEquals("신규 r3", vm.state.value.workItems.items.single().title)

        val regressiveLoad = CompletableDeferred<Result<SessionWorkItemsSnapshot>>()
        wiRepo.deferredListQueue.addLast(regressiveLoad)
        vm.refreshWorkItems()
        runCurrent()
        regressiveLoad.complete(
            Result.success(
                SessionWorkItemsSnapshot(
                    sessionId = "sess-A",
                    workItems = listOf(
                        SessionWorkItem(id = "wi-1", sessionId = "sess-A", title = "역행 r2", status = SessionWorkItemStatus.OPEN, revision = 2L),
                    ),
                ),
            ),
        )
        runCurrent()
        assertEquals(3L, vm.state.value.workItems.items.single().revision)

        wiRepo.currentHistory.add(
            SessionWorkItemHistoryEntry(
                id = 1L,
                sessionId = "sess-A",
                workItemId = "wi-1",
                revision = 3L,
                action = "transitioned",
                actor = "user_host",
                toStatus = SessionWorkItemStatus.IN_PROGRESS,
                title = "신규 r3",
            ),
        )
        vm.toggleWorkItemHistory("wi-1")
        runCurrent()
        assertEquals(1, vm.state.value.workItems.history.size)

        val pendingFilterHistory = CompletableDeferred<Result<SessionWorkItemHistorySnapshot>>()
        wiRepo.deferredHistoryQueue.addLast(pendingFilterHistory)
        vm.toggleWorkItemHistory("wi-2")
        assertTrue(vm.state.value.workItems.history.isEmpty())
        pendingFilterHistory.complete(Result.success(SessionWorkItemHistorySnapshot(sessionId = "sess-A", workItemId = "wi-2", history = emptyList())))
        runCurrent()
        assertEquals("wi-2", vm.state.value.workItems.historyFilterItemId)

        vm.closeSession("sess-A")
        advanceUntilIdle()
    }

    @Test
    fun offlineDisconnectBlocksWorkItemWritesAndRecoversOnReconnect() = runTest(testDispatcher) {
        val host = testHost()
        val realtimeRepo = FakeRealtimeRepo()
        val wiRepo = FakeWorkItemsRepo()
        wiRepo.currentItems += SessionWorkItem(
            id = "wi-off-1",
            sessionId = "sess-off",
            title = "오프라인 테스트 항목",
            status = SessionWorkItemStatus.OPEN,
            revision = 1L,
        )
        val vm = ProjectSessionViewModel(
            repository = FakeSessionRepo(),
            realtimeRepository = realtimeRepo,
            workItemsRepository = wiRepo,
            hostRepository = FakeHostRepo(host),
            sessionExpiry = SessionExpiry(),
            idlePollIntervalMs = 60_000L,
        )

        vm.openSession("sess-off", "Project")
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        wiRepo.failNextListWithIo = true
        vm.refreshWorkItems()
        runCurrent()
        assertTrue(vm.state.value.isConnectionLost)

        vm.createWorkItem("오프라인 차단 항목", null, null)
        vm.transitionWorkItem("wi-off-1", SessionWorkItemStatus.VERIFIED_DONE, "offline-evidence")
        runCurrent()
        assertEquals(0, wiRepo.capturedCreateKeys.size)
        assertEquals(0, wiRepo.capturedTransitions.size)
        assertTrue(vm.state.value.workItems.errorMessage.orEmpty().contains("오프라인"))

        realtimeRepo.events.emit(DeskRealtimeEvent.Reconnected("network_restored", 5_000L))
        runCurrent()
        assertFalse(vm.state.value.isConnectionLost)

        vm.createWorkItem("재연결 후 생성 항목", null, null)
        runCurrent()
        assertEquals(1, wiRepo.capturedCreateKeys.size)
        assertTrue(vm.state.value.workItems.items.any { it.title == "재연결 후 생성 항목" })

        vm.closeSession("sess-off")
        advanceUntilIdle()
    }

    @Test
    fun uiPreservesDraftOnFailedCreateRequiresUserEvidenceForVerifyAndShowsArchivedAndOfflineNotices() {
        val openItem = SessionWorkItem(
            id = "wi-ui-1",
            sessionId = "sess-ui",
            title = "근거 입력 확인 항목",
            status = SessionWorkItemStatus.OPEN,
            revision = 1L,
        )
        var capturedVerifyEvidence: String? = null
        var uiState by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "sess-ui",
                projectName = "Project UI",
                session = ProjectSessionSummary(
                    sessionId = "sess-ui",
                    projectId = "proj-ui",
                    title = "세션 UI",
                    status = "idle",
                    updatedAtEpochMs = 1_000L,
                ),
                workItems = SessionWorkItemsUiState(
                    items = persistentListOf(openItem),
                    isLoadedOnce = true,
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProjectSessionScreen(
                    state = uiState,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    workItemsActions = SessionWorkItemsActions(
                        onCreateItem = { _, _, _ ->
                            uiState = uiState.copy(
                                workItems = uiState.workItems.copy(errorMessage = "저장 실패"),
                            )
                        },
                        onTransitionItem = { _, status, evidence ->
                            if (status == SessionWorkItemStatus.VERIFIED_DONE) {
                                capturedVerifyEvidence = evidence
                            }
                        },
                    ),
                )
            }
        }

        composeRule.onNodeWithTag("work_item_verify_wi-ui-1").performScrollTo().assertIsNotEnabled()
        composeRule.onNodeWithTag("work_item_evidence_input_wi-ui-1").performScrollTo().performTextReplacement("pr#1330-direct-proof")
        composeRule.onNodeWithTag("work_item_verify_wi-ui-1").performScrollTo().assertIsEnabled().performClick()
        assertEquals("pr#1330-direct-proof", capturedVerifyEvidence)
        composeRule.onNodeWithTag("work_item_evidence_input_wi-ui-1").performScrollTo().assertTextContains("pr#1330-direct-proof")

        uiState = uiState.copy(
            workItems = uiState.workItems.copy(
                transitionSuccessSeq = 1L,
                lastTransitionedItemId = "wi-ui-1",
            ),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("work_item_evidence_input_wi-ui-1").performScrollTo().assertTextContains("")

        composeRule.onNodeWithTag("work_items_open_add_btn").performScrollTo().performClick()
        composeRule.onNodeWithTag("work_items_title_input").performScrollTo().performTextReplacement("실패 시 유지 초안")
        composeRule.onNodeWithTag("work_items_save_btn").performScrollTo().performClick()
        composeRule.onNodeWithTag("work_items_title_input").assertIsDisplayed().assertTextContains("실패 시 유지 초안")

        uiState = uiState.copy(
            workItems = uiState.workItems.copy(createSuccessSeq = 1L, errorMessage = null),
        )
        composeRule.waitForIdle()
        assertEquals(0, composeRule.onAllNodesWithTag("work_items_title_input").fetchSemanticsNodes().size)

        uiState = uiState.copy(
            session = uiState.session?.copy(status = "archived"),
        )
        composeRule.waitForIdle()
        composeRule.onNodeWithTag("work_items_lock_notice").performScrollTo().assertIsDisplayed()
        composeRule.onNodeWithText("보관된 세션에서는 작업 항목 조회와 이력 확인만 가능합니다.").assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithTag("work_items_open_add_btn").fetchSemanticsNodes().size)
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
                completionAuthority = SessionWorkItemsSnapshot.DEFAULT_COMPLETION_AUTHORITY,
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
        composeRule.onNodeWithText("할 일").assertIsDisplayed()
        composeRule.onNodeWithText("완료 판정(run.done) · 보고 TODO · 봇 B2 체크리스트와 분리됨").assertIsDisplayed()
        composeRule.onNodeWithText("읽기 전용 확인 항목").assertIsDisplayed()
        composeRule.onNodeWithTag("work_items_lock_notice").assertIsDisplayed()
        assertEquals(0, composeRule.onAllNodesWithTag("work_items_open_add_btn").fetchSemanticsNodes().size)
        assertEquals(0, composeRule.onAllNodesWithTag("work_item_verify_wi-ro-1").fetchSemanticsNodes().size)
    }

    @Test
    fun reopenTerminalWorkItemsSendsAllowReopenAndUpdatesState() = runTest(testDispatcher) {
        val host = testHost()
        val wiRepo = FakeWorkItemsRepo().apply {
            currentItems += listOf(
                SessionWorkItem(
                    id = "wi-done",
                    sessionId = "sess-reopen",
                    title = "끝난 항목",
                    status = SessionWorkItemStatus.VERIFIED_DONE,
                    evidenceRef = "proof-1",
                    revision = 2L,
                ),
                SessionWorkItem(
                    id = "wi-drop",
                    sessionId = "sess-reopen",
                    title = "뺀 항목",
                    status = SessionWorkItemStatus.DROPPED_BY_USER,
                    revision = 3L,
                ),
                SessionWorkItem(
                    id = "wi-open",
                    sessionId = "sess-reopen",
                    title = "열린 항목",
                    status = SessionWorkItemStatus.OPEN,
                    revision = 1L,
                ),
            )
        }
        val vm = ProjectSessionViewModel(
            repository = FakeSessionRepo(),
            realtimeRepository = null,
            workItemsRepository = wiRepo,
            hostRepository = FakeHostRepo(host),
            sessionExpiry = SessionExpiry(),
            idlePollIntervalMs = 60_000L,
        )

        vm.openSession("sess-reopen", "Project")
        runCurrent()

        vm.transitionWorkItem("wi-done", SessionWorkItemStatus.OPEN, null)
        runCurrent()
        val doneReq = wiRepo.capturedTransitions.last()
        assertEquals(SessionWorkItemStatus.OPEN, doneReq.status)
        assertEquals(2L, doneReq.expectedRevision)
        assertEquals(true, doneReq.allowReopen)
        assertNull(doneReq.evidenceRef)
        assertTrue(!doneReq.idempotencyKey.isNullOrBlank())
        val reopenedDone = vm.state.value.workItems.items.first { it.id == "wi-done" }
        assertEquals(SessionWorkItemStatus.OPEN, reopenedDone.status)
        assertEquals(3L, reopenedDone.revision)
        assertNull(reopenedDone.evidenceRef)

        vm.transitionWorkItem("wi-drop", SessionWorkItemStatus.OPEN, null)
        runCurrent()
        val dropReq = wiRepo.capturedTransitions.last()
        assertEquals(SessionWorkItemStatus.OPEN, dropReq.status)
        assertEquals(3L, dropReq.expectedRevision)
        assertEquals(true, dropReq.allowReopen)
        val reopenedDrop = vm.state.value.workItems.items.first { it.id == "wi-drop" }
        assertEquals(SessionWorkItemStatus.OPEN, reopenedDrop.status)
        assertEquals(4L, reopenedDrop.revision)

        vm.transitionWorkItem("wi-open", SessionWorkItemStatus.IN_PROGRESS, null)
        runCurrent()
        assertNull(wiRepo.capturedTransitions.last().allowReopen)

        vm.closeSession("sess-reopen")
        advanceUntilIdle()
    }

    @Test
    fun reopenButtonShowsOnlyWhenEditableAndSheetUsesSingleTodoTitle() {
        val doneItem = SessionWorkItem(
            id = "wi-done",
            sessionId = "sess-reopen-ui",
            title = "끝난 항목",
            status = SessionWorkItemStatus.VERIFIED_DONE,
            evidenceRef = "proof-1",
            revision = 2L,
        )
        val droppedItem = SessionWorkItem(
            id = "wi-drop",
            sessionId = "sess-reopen-ui",
            title = "뺀 항목",
            status = SessionWorkItemStatus.DROPPED_BY_USER,
            revision = 3L,
        )
        val reportedTodo = ReportedTodoList(
            itemId = "todo:r1",
            todos = persistentListOf(ReportedTodoEntry("AI 작업", ReportedTodoStatus.IN_PROGRESS)),
        )
        val recordedTransitions = mutableListOf<Triple<String, SessionWorkItemStatus, String?>>()
        var currentScope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        var uiState by mutableStateOf(
            ProjectSessionUiState(
                sessionId = "sess-reopen-ui",
                projectName = "Project UI",
                session = ProjectSessionSummary(
                    sessionId = "sess-reopen-ui",
                    projectId = "proj-ui",
                    title = "다시 열기 세션",
                    status = "idle",
                    updatedAtEpochMs = 1_000L,
                ),
                workItems = SessionWorkItemsUiState(
                    items = persistentListOf(doneItem, droppedItem),
                    isLoadedOnce = true,
                ),
                reportedTodo = reportedTodo,
            ),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                ProjectSessionScreen(
                    state = uiState,
                    scope = currentScope,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    workItemsActions = SessionWorkItemsActions(
                        onTransitionItem = { id, status, evidence ->
                            recordedTransitions += Triple(id, status, evidence)
                        },
                    ),
                )
            }
        }

        composeRule.onNodeWithTag("work_item_reopen_wi-done").performScrollTo().assertIsDisplayed().performClick()
        composeRule.onNodeWithTag("work_item_reopen_wi-drop").performScrollTo().assertIsDisplayed().performClick()

        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("reported_todo_card"))
        composeRule.onNodeWithTag("reported_todo_open_list").performScrollTo().performClick()
        composeRule.onNodeWithText("할 일").assertIsDisplayed()
        composeRule.onNodeWithText("1/1").assertIsDisplayed()
        composeRule.onAllNodesWithText("할 일 1/1").assertCountEquals(0)
        composeRule.onNodeWithTag("session_todo_source_note").performScrollTo()
            .assertTextEquals("직접 관리하는 목록이에요. 대화에 보이는 AI의 할 일과 따로 저장돼요.")

        composeRule.onNodeWithTag("session_todo_row_wi-done").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_reopen_wi-done").performScrollTo().assertIsDisplayed().performClick()
        composeRule.onNodeWithTag("session_todo_row_wi-drop").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_reopen_wi-drop").performScrollTo().assertIsDisplayed().performClick()

        assertEquals(
            listOf<Triple<String, SessionWorkItemStatus, String?>>(
                Triple("wi-done", SessionWorkItemStatus.OPEN, null),
                Triple("wi-drop", SessionWorkItemStatus.OPEN, null),
                Triple("wi-done", SessionWorkItemStatus.OPEN, null),
                Triple("wi-drop", SessionWorkItemStatus.OPEN, null),
            ),
            recordedTransitions,
        )

        composeRule.onNodeWithTag("session_todo_close").performClick()

        currentScope = MobileScope.MOBILE_READONLY.wire
        composeRule.waitForIdle()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("session_work_items_card"))
        composeRule.onAllNodesWithTag("work_item_reopen_wi-done").assertCountEquals(0)
        composeRule.onAllNodesWithTag("work_item_reopen_wi-drop").assertCountEquals(0)
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("reported_todo_card"))
        composeRule.onNodeWithTag("reported_todo_open_list").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_row_wi-done").performScrollTo().performClick()
        composeRule.onAllNodesWithTag("session_todo_reopen_wi-done").assertCountEquals(0)
        composeRule.onNodeWithTag("session_todo_row_wi-drop").performScrollTo().performClick()
        composeRule.onAllNodesWithTag("session_todo_reopen_wi-drop").assertCountEquals(0)
        composeRule.onNodeWithTag("session_todo_close").performClick()

        currentScope = MobileScope.MOBILE_STANDARD.wire
        uiState = uiState.copy(session = uiState.session?.copy(status = "archived"))
        composeRule.waitForIdle()
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("session_work_items_card"))
        composeRule.onAllNodesWithTag("work_item_reopen_wi-done").assertCountEquals(0)
        composeRule.onAllNodesWithTag("work_item_reopen_wi-drop").assertCountEquals(0)
        composeRule.onNode(hasScrollToNodeAction()).performScrollToNode(hasTestTag("reported_todo_card"))
        composeRule.onNodeWithTag("reported_todo_open_list").performScrollTo().performClick()
        composeRule.onNodeWithTag("session_todo_row_wi-done").performScrollTo().performClick()
        composeRule.onAllNodesWithTag("session_todo_reopen_wi-done").assertCountEquals(0)
        composeRule.onNodeWithTag("session_todo_row_wi-drop").performScrollTo().performClick()
        composeRule.onAllNodesWithTag("session_todo_reopen_wi-drop").assertCountEquals(0)
    }
}
