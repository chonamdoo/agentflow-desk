package com.agentflow.mobile

import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.KeptFolder
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.SessionArchive
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.ui.screens.keptFolderNotice
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.toImmutableList
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class KeptFolderNoticeTest {
    @get:Rule
    val compose = createComposeRule()

    private val external = "외부 작업 폴더 보존됨\n외부에서 등록한 폴더를 보존했습니다."

    @Test
    fun everyKnownReasonIsWrittenInKoreanInsteadOfTheServerText() {
        listOf(
            "external_origin", "unknown_origin", "unapproved_repository", "identity_unavailable", "identity_mismatch",
            "active_session", "open_terminal", "dirty_files", "ignored_files", "git_locked",
            "missing", "session_unarchived", "path_changed",
            "already_removed",
        ).forEach { reason ->
            val notice = requireNotNull(keptFolderNotice(KeptFolder("kept_changes", reason, "server text")))
            val lines = notice.lines()
            assertEquals(reason, "변경된 작업 폴더 보존됨", lines.first())
            assertTrue(reason, lines.last().endsWith("."))
            assertTrue(reason, "server text" !in notice && reason !in notice)
        }
    }

    @Test
    fun aReasonThatCoversSeveralCausesAlsoShowsWhichOneItWas() {
        listOf(
            "unsafe_worktree" to "Pull request acme/demo#7 is still open, so the worktree was kept",
            "unsafe_worktree" to "The worktree has commits that were not pushed, so it was kept",
            "inspection_failed" to "Could not confirm the pull request state (github CLI binary not found), so the worktree was kept",
            "open_handles" to "Could not confirm open file handles before removal: lsof failed, so it was kept",
            "cleanup_busy" to "Could not stop the worktree's language servers, so it was kept",
        ).forEach { (reason, message) ->
            val lines = requireNotNull(keptFolderNotice(KeptFolder("kept_changes", reason, message))).lines()
            assertEquals(message, 3, lines.size)
            assertEquals(message, "변경된 작업 폴더 보존됨", lines[0])
            assertTrue(message, lines[1].endsWith("보존했습니다."))
            assertEquals(message, message, lines[2])
        }
        assertEquals("변경된 작업 폴더 보존됨\n안전상 워크트리 폴더를 보존했습니다.", keptFolderNotice(KeptFolder("kept_changes", "unsafe_worktree", null)))
    }

    @Test
    fun anUnknownCodeNeverLeavesAnEmptyNotice() {
        assertEquals("변경된 작업 폴더 보존됨\nThe folder was kept.", keptFolderNotice(KeptFolder("kept_changes", "new_reason", "The folder was kept.")))
        assertEquals("작업 폴더 상태 확인 필요\n까닭 코드: new_reason", keptFolderNotice(KeptFolder("held", "new_reason", " ")))
        assertEquals("작업 폴더 정리 실패\nWorktree cleanup task stopped", keptFolderNotice(KeptFolder("failed", null, "Worktree cleanup task stopped")))
    }

    @Test
    fun nothingKeptSaysNothing() {
        assertNull(keptFolderNotice(KeptFolder("none", null, null)))
        assertNull(keptFolderNotice(KeptFolder("none", "missing", null)))
        assertNull(keptFolderNotice(KeptFolder("removed", null, null)))
    }

    @Test
    fun aKeptFolderWithoutAReasonStillSaysItWasKept() {
        assertEquals(
            "변경된 작업 폴더 보존됨\n커밋되지 않은 변경이나 추적되지 않은 파일이 있어 폴더를 보존했습니다.",
            keptFolderNotice(KeptFolder("kept_changes", null, null)),
        )
        assertEquals(external, keptFolderNotice(KeptFolder("skipped_external", " ", "")))
        assertEquals("작업 폴더 정리 실패", keptFolderNotice(KeptFolder("failed", null, null)))
        assertEquals("작업 폴더 상태 확인 필요", keptFolderNotice(KeptFolder("held", null, null)))
    }

    @Test
    fun archivingShowsWhyTheFolderWasKept() {
        show(KeptFolder("skipped_external", "external_origin", "This worktree was registered externally and was kept."))
        archiveLastConversation()
        compose.onNodeWithText("보관 결과").assertIsDisplayed()
        compose.onNodeWithText(external).assertIsDisplayed()
    }

    @Test
    fun archivingFarDownTheListStillBringsTheNoticeIntoView() {
        show(KeptFolder("skipped_external", "external_origin", null), conversations = 30)
        archiveLastConversation()
        compose.onNodeWithText(external).assertIsDisplayed()
    }

    @Test
    fun archivingARemovedFolderLooksAsBefore() {
        val desk = show(KeptFolder("removed", null, null))
        archiveLastConversation()
        assertEquals(listOf("s1"), desk.archived)
        compose.onNodeWithText("보관 결과").assertDoesNotExist()
    }

    private fun archiveLastConversation() {
        compose.onNodeWithText("이슈 · PR").performClick()
        compose.onNodeWithTag("project-detail-list").performScrollToNode(hasText("등록된 변경 증거가 없습니다"))
        compose.onAllNodes(androidx.compose.ui.test.SemanticsMatcher.keyIsDefined(SemanticsActions.OnLongClick)).onLast().performSemanticsAction(SemanticsActions.OnLongClick)
        compose.waitForIdle()
        compose.onNodeWithText("보관").performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        compose.waitUntil(5_000L) {
            compose.onAllNodesWithText("대화 보관").fetchSemanticsNodes().isNotEmpty()
        }
        compose.onNode(hasText("보관") and hasAnyAncestor(isDialog())).performClick()
        compose.waitForIdle()
    }

    private fun show(folder: KeptFolder, conversations: Int = 1): Desk {
        val host = HostProfile(
            id = "host-1",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = "mobile:standard",
            isActive = true,
            pairedAtEpochMs = 100L,
        )
        val sessions = (1..conversations).map { ProjectSessionSummary("s$it", "one", "대화 $it", "idle", provider = "local-llm") }
        val snapshot = DeskSnapshot(
            serverVersion = "1", generatedAt = "", estop = EstopState(false),
            bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
            notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
            projects = listOf(RegisteredProject("one", "책방", sessions = sessions.toImmutableList())),
        )
        val desk = Desk(folder)
        val workspace = WorkspaceViewModel(desk, DevicePrefs(RuntimeEnvironment.getApplication()))
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                WorkspaceScreen(
                    host = host, snapshot = snapshot, splitProjects = false, selected = "one", onSelectProject = {},
                    online = true, scope = host.scope, workspace = workspace, onRefresh = {}, onSearch = {},
                    onRequest = {}, onSession = { _, _ -> }, onEvidence = {}, onModels = { Result.success(emptyList()) },
                    onBack = {}, onOpenDrawer = {}, onAllWork = {}, lastReadEpochMs = 0L,
                )
            }
        }
        return desk
    }

    private class Desk(private val folder: KeptFolder) : Workspace {
        val archived = mutableListOf<String>()
        override suspend fun archiveSession(host: HostProfile, session: String): Result<SessionArchive> {
            archived += session
            return Result.success(SessionArchive(session, folder))
        }
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> =
            Result.success(ProjectRecord.Note(""))
        override suspend fun catalog(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.CatalogTool>())
        override suspend fun installs(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.InstalledTool>())
        override suspend fun connectors(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.ConnectorHealthSummary>())
        override suspend fun tickets(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.domain.repository.ChannelTicket>())
        override suspend fun flowRuns(host: HostProfile) = Result.success(emptyList<com.agentflow.mobile.core.model.WorkflowRunSummary>())
        override suspend fun flows(host: HostProfile, bot: String) = Result.success(emptyList<com.agentflow.mobile.domain.repository.BotFlow>())
        override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = Result.success(emptyList())
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
            Result.success(WorkspacePage(emptyList(), null))
        override suspend fun vision(host: HostProfile, project: String): Result<String> = Result.success("")
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = Result.success("ok")
    }
}
