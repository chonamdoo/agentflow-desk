package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionCheckpoint
import com.agentflow.mobile.core.model.SessionDerivedCapabilities
import com.agentflow.mobile.core.model.SessionDerivedContext
import com.agentflow.mobile.core.model.SessionPromoteOutcome
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionPromoteTarget
import com.agentflow.mobile.core.model.SessionRestoreOutcome
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.CheckpointRestoreSection
import com.agentflow.mobile.ui.screens.WorkspaceNote
import com.agentflow.mobile.ui.screens.WorkspacePromoteSection
import com.agentflow.mobile.viewmodel.ProjectNoteEditor
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "ko-w360dp-h1200dp-xhdpi")
class CheckpointRestoreAndNotesTest {
    @get:Rule val compose = createComposeRule()

    private val ownerHost = HostProfile(
        id = "h1",
        displayName = "Desk",
        baseUrl = "https://desk.example",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        isActive = true,
        pairedAtEpochMs = 1L,
    )

    private class FakeWorkspace(
        var contextProvider: suspend (HostProfile) -> Result<SessionDerivedContext> = {
            Result.success(SessionDerivedContext())
        },
        var checkpointsProvider: suspend (HostProfile, String) -> Result<List<SessionCheckpoint>> = { _, _ ->
            Result.success(emptyList())
        },
        var restoreHandler: suspend (HostProfile, String, SessionRestoreRequest) -> Result<SessionRestoreOutcome> = { _, _, req ->
            Result.success(SessionRestoreOutcome(req.cleanIndex ?: 0, listOf("a.kt")))
        },
        var promoteHandler: suspend (HostProfile, String, SessionPromoteRequest) -> Result<SessionPromoteOutcome> = { _, _, req ->
            Result.success(SessionPromoteOutcome(req.target, fileName = "note.md", path = "/notes/note.md"))
        },
    ) : Workspace {
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery) =
            Result.success(ProjectRecord.Note(""))
        override suspend fun catalog(host: HostProfile) = Result.success(emptyList<CatalogTool>())
        override suspend fun installs(host: HostProfile) = Result.success(emptyList<InstalledTool>())
        override suspend fun connectors(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.ConnectorHealthSummary>())
        override suspend fun tickets(host: HostProfile) = Result.success(emptyList<ChannelTicket>())
        override suspend fun flowRuns(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.WorkflowRunSummary>())
        override suspend fun flows(host: HostProfile, bot: String) = Result.success(emptyList<BotFlow>())
        override suspend fun imageEngines(host: HostProfile) = Result.success(emptyList<ImageEngine>())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) =
            Result.success(WorkspacePage(emptyList<TranscriptHit>(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?) =
            Result.success(WorkspacePage(emptyList<ProjectSessionSummary>(), null))
        override suspend fun vision(host: HostProfile, project: String) = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit) = Result.success("ok")
        override suspend fun sessionDerivedContext(host: HostProfile) = contextProvider(host)
        override suspend fun sessionCheckpoints(host: HostProfile, sessionId: String) = checkpointsProvider(host, sessionId)
        override suspend fun restoreSessionFiles(host: HostProfile, sessionId: String, request: SessionRestoreRequest) =
            restoreHandler(host, sessionId, request)
        override suspend fun promoteSession(host: HostProfile, sessionId: String, request: SessionPromoteRequest) =
            promoteHandler(host, sessionId, request)
    }

    private fun vm(fake: FakeWorkspace) =
        WorkspaceViewModel(fake, DevicePrefs(RuntimeEnvironment.getApplication()))

    @Test
    fun checkpointRestoreRequiresConfirmWarnsFileOnlyAndIgnoresStaleSessionResult() {
        val gate = CompletableDeferred<Result<SessionRestoreOutcome>>()
        val calls = mutableListOf<Pair<String, Int?>>()
        val fake = FakeWorkspace(
            checkpointsProvider = { _, sid ->
                Result.success(
                    listOf(
                        SessionCheckpoint(sid, 0, "refs/0", "1111111aaaaaaa"),
                        SessionCheckpoint(sid, 1, "refs/1", "2222222bbbbbbb"),
                        SessionCheckpoint("other", 9, "refs/9", "9999999ccccccc"),
                    ),
                )
            },
            restoreHandler = { _, sid, req ->
                calls += sid to req.cleanIndex
                if (sid == "s1") gate.await() else Result.success(SessionRestoreOutcome(req.cleanIndex ?: 0, listOf("b.kt")))
            },
        )
        var activeSession by mutableStateOf(
            ProjectSessionSummary("s1", "p1", "첫 대화", "idle", autonomy = "supervised", effectiveAutonomy = "supervised"),
        )
        val viewModel = vm(fake)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    key(activeSession.sessionId) {
                        CheckpointRestoreSection(
                            host = ownerHost,
                            workspace = viewModel,
                            session = activeSession,
                            checkpointsAvailable = true,
                        )
                    }
                }
            }
        }

        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("checkpoint-item-1")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("checkpoint-item-9").assertDoesNotExist()
        compose.onNodeWithTag("checkpoint-restore-button-1").performClick()
        compose.onNodeWithTag("checkpoint-restore-dialog").assertExists()
        compose.onNodeWithText("대화 메시지는 되돌리지 않아요.", substring = true).assertExists()
        compose.onNodeWithText("취소").performClick()
        assertTrue(calls.isEmpty())

        compose.onNodeWithTag("checkpoint-restore-button-1").performClick()
        compose.onNode(hasText("되돌리기") and hasAnyAncestor(isDialog())).performClick()
        compose.waitUntil(5_000) { calls.size == 1 }
        assertEquals("s1" to 1, calls.single())

        activeSession = activeSession.copy(sessionId = "s2", title = "둘째 대화")
        compose.waitForIdle()
        gate.complete(Result.failure(IllegalStateException("stale-error")))
        compose.waitForIdle()
        compose.onNodeWithText("stale-error", substring = true).assertDoesNotExist()
        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("checkpoint-item-1")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("checkpoint-restore-button-1").performClick()
        compose.onNode(hasText("되돌리기") and hasAnyAncestor(isDialog())).performClick()
        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("checkpoint-restore-notice")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("파일 1개를 되돌렸어요", substring = true).assertExists()
    }

    @Test
    fun checkpointRestoreBlocksActiveAndReadOnlyAndNoteDeleteConfirms() {
        val fake = FakeWorkspace(
            checkpointsProvider = { _, _ -> throw AssertionError("must not fetch checkpoints when blocked") },
        )
        val viewModel = vm(fake)
        var saved = "초안 메모"
        val editor = ProjectNoteEditor(CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)) { query ->
            if (query.text != null) saved = query.text!!
            Result.success(ProjectRecord.Note(saved))
        }
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    CheckpointRestoreSection(
                        host = ownerHost,
                        workspace = viewModel,
                        session = ProjectSessionSummary("s1", "p1", "진행", "running"),
                        checkpointsAvailable = true,
                    )
                    WorkspaceNote(editor = editor, writable = true)
                }
            }
        }
        compose.onNodeWithTag("checkpoint-restore-blocked-note").assertExists()
        compose.onNodeWithText("답변이 진행 중이에요", substring = true).assertExists()

        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-note-delete")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("project-note-delete").performClick()
        compose.onNodeWithTag("project-note-delete-dialog").assertExists()
        compose.onNodeWithText("취소").performClick()
        assertEquals("초안 메모", saved)

        compose.onNodeWithTag("project-note-delete").performClick()
        compose.onNodeWithText("삭제").performClick()
        compose.waitUntil(5_000) { saved.isEmpty() }
        compose.onNodeWithText("메모를 지웠습니다").assertExists()
        compose.onNodeWithText("저장했습니다").assertDoesNotExist()
        compose.onNodeWithTag("project-note-delete").assertIsNotEnabled()
    }

    @Test
    fun checkpointRestoreRefetchesWhenTurnEndsOrRefreshKeyChanges() {
        var fetchCount = 0
        val fake = FakeWorkspace(
            checkpointsProvider = { _, sid ->
                fetchCount += 1
                Result.success(listOf(SessionCheckpoint(sid, 1, "refs/1", "2222222bbbbbbb")))
            },
        )
        var session by mutableStateOf(
            ProjectSessionSummary("s1", "p1", "작업", "running", autonomy = "supervised", effectiveAutonomy = "supervised"),
        )
        var refreshKey by mutableStateOf(0)
        val viewModel = vm(fake)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                CheckpointRestoreSection(
                    host = ownerHost,
                    workspace = viewModel,
                    session = session,
                    checkpointsAvailable = true,
                    refreshKey = refreshKey,
                )
            }
        }
        compose.onNodeWithTag("checkpoint-restore-blocked-note").assertExists()
        assertEquals(0, fetchCount)

        session = session.copy(status = "idle", updatedAt = "2026-12-28T01:00:00Z")
        compose.waitUntil(5_000) {
            compose.onAllNodes(androidx.compose.ui.test.hasTestTag("checkpoint-item-1")).fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals(1, fetchCount)

        refreshKey += 1
        compose.waitForIdle()
        compose.waitUntil(5_000) {
            compose.waitForIdle()
            fetchCount == 2
        }
    }

    @Test
    fun promoteSectionShowsSingleTitleRetriesFailureSkipsDuplicateSnapshotAndFailsClosed() {
        var contextCalls = 0
        val everyday = ProjectSessionSummary("e1", "", "아이디어 메모", "idle", sessionMode = "ideation")
        val fake = FakeWorkspace(
            contextProvider = {
                contextCalls += 1
                if (contextCalls == 1) {
                    Result.failure(IllegalStateException("임시 오류"))
                } else {
                    Result.success(
                        SessionDerivedContext(
                            capabilities = SessionDerivedCapabilities(supportsCheckpoints = true, supportsPromote = true),
                            everydaySessions = listOf(everyday),
                        ),
                    )
                }
            },
        )
        val viewModel = vm(fake)
        var useSnapshot by mutableStateOf(false)
        var currentHost by mutableStateOf(ownerHost)
        var uiScope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspacePromoteSection(
                    host = currentHost,
                    workspace = viewModel,
                    scope = uiScope,
                    online = true,
                    promoteAvailable = if (useSnapshot) true else null,
                    everydaySessions = if (useSnapshot) listOf(everyday) else null,
                )
            }
        }
        compose.waitUntil(5_000) {
            compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-load-failed")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("다시 시도").performClick()
        compose.waitUntil(5_000) {
            compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-target-title")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("대상 대화: 아이디어 메모").assertExists()
        assertEquals(2, contextCalls)

        useSnapshot = true
        currentHost = ownerHost.copy(pairedAtEpochMs = 2L)
        compose.waitUntil(5_000) {
            compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-target-title")).fetchSemanticsNodes().isNotEmpty()
        }
        assertEquals(2, contextCalls)

        currentHost = ownerHost.copy(scope = MobileScope.MOBILE_READONLY.wire, pairedAtEpochMs = 3L)
        uiScope = MobileScope.MOBILE_STANDARD.wire
        compose.waitUntil(5_000) {
            compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-blocked-note")).fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNodeWithText("보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요.", substring = true).assertExists()
        assertEquals(2, contextCalls)
    }

    @Test
    fun promoteSectionPromotesEverydaySessionAndBlocksReadOnly() {
        val promoted = mutableListOf<Pair<String, SessionPromoteTarget>>()
        val fake = FakeWorkspace(
            contextProvider = {
                Result.success(
                    SessionDerivedContext(
                        capabilities = SessionDerivedCapabilities(supportsCheckpoints = true, supportsPromote = true),
                        everydaySessions = listOf(
                            ProjectSessionSummary("e1", "", "아이디어", "idle", sessionMode = "ideation"),
                        ),
                    ),
                )
            },
            promoteHandler = { _, sid, req ->
                promoted += sid to req.target
                Result.success(SessionPromoteOutcome(req.target, fileName = "idea.md", path = "/data/notes/idea.md"))
            },
        )
        var currentHost by mutableStateOf(ownerHost)
        val viewModel = vm(fake)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspacePromoteSection(
                    host = currentHost,
                    workspace = viewModel,
                    scope = currentHost.scope,
                    online = true,
                )
            }
        }
        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-note-button")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithTag("project-promote-note-button").performClick()
        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-notice")).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(listOf("e1" to SessionPromoteTarget.NOTE), promoted)
        compose.onNodeWithText("노트를 저장했어요: idea.md", substring = true).assertExists()

        currentHost = ownerHost.copy(scope = MobileScope.MOBILE_READONLY.wire, pairedAtEpochMs = 2L)
        compose.waitUntil(5_000) { compose.onAllNodes(androidx.compose.ui.test.hasTestTag("project-promote-blocked-note")).fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요.", substring = true).assertExists()
    }
}
