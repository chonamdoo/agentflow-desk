package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DiffLineKind
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.RunDiffFile
import com.agentflow.mobile.core.model.RunDiffLine
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WorkflowRunSummary
import com.agentflow.mobile.domain.repository.BotFlow
import com.agentflow.mobile.domain.repository.CatalogTool
import com.agentflow.mobile.domain.repository.ChannelTicket
import com.agentflow.mobile.domain.repository.GitChange
import com.agentflow.mobile.domain.repository.GitPushed
import com.agentflow.mobile.domain.repository.GitWork
import com.agentflow.mobile.domain.repository.ImageEngine
import com.agentflow.mobile.domain.repository.InstalledTool
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.PullChecks
import com.agentflow.mobile.domain.repository.PullFile
import com.agentflow.mobile.domain.repository.PullRequest
import com.agentflow.mobile.domain.repository.SessionPull
import com.agentflow.mobile.domain.repository.SubfolderCommitException
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.SessionGitPanel
import com.agentflow.mobile.ui.screens.SessionRecords
import com.agentflow.mobile.viewmodel.GitWorkViewModel
import com.agentflow.mobile.viewmodel.SessionGitWork
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

internal class FakeGitWork : GitWork {
    val sent = mutableListOf<String>()
    var gate: CompletableDeferred<Unit>? = null
    var failure: String? = null
    var refusal: Throwable? = null
    var pullAfterSync: SessionPull? = null
    var diff = emptyList<RunDiffFile>()
    var linked = SessionPull(null, null)

    private suspend fun <T> write(request: String, value: T): Result<T> {
        sent += request
        gate?.await()
        val error = refusal ?: failure?.let { IllegalStateException(it) }
        return error?.let { Result.failure<T>(it) } ?: Result.success(value)
    }

    override suspend fun diff(host: HostProfile, session: String) = Result.success(diff)
    override suspend fun pull(host: HostProfile, session: String) = Result.success(linked)
    override suspend fun sync(host: HostProfile, project: String) =
        write("sync $project", Unit).onSuccess { pullAfterSync?.let { linked = it } }
    override suspend fun commit(host: HostProfile, session: String, message: String, paths: List<String>) =
        write("commit $message $paths", "3f2a91c0000")
    override suspend fun push(host: HostProfile, session: String, branch: String, target: String) =
        write("push $branch $target", GitPushed("origin", target))
    override suspend fun merge(host: HostProfile, pull: PullRequest) = write("merge ${pull.number} ${pull.headSha}", true)
}

private class GitOnlyWorkspace(private val status: () -> Result<ProjectRecord>) : Workspace {
    override suspend fun record(host: HostProfile, project: String, query: ProjectQuery) = status()
    override suspend fun catalog(host: HostProfile): Result<List<CatalogTool>> = error("unused")
    override suspend fun installs(host: HostProfile): Result<List<InstalledTool>> = error("unused")
    override suspend fun connectors(host: HostProfile): Result<List<ConnectorHealthSummary>> = error("unused")
    override suspend fun tickets(host: HostProfile): Result<List<ChannelTicket>> = error("unused")
    override suspend fun flowRuns(host: HostProfile): Result<List<WorkflowRunSummary>> = error("unused")
    override suspend fun flows(host: HostProfile, bot: String): Result<List<BotFlow>> = error("unused")
    override suspend fun imageEngines(host: HostProfile): Result<List<ImageEngine>> = error("unused")
    override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?): Result<WorkspacePage<TranscriptHit>> =
        error("unused")
    override suspend fun archive(host: HostProfile, project: String, cursor: String?): Result<WorkspacePage<ProjectSessionSummary>> =
        error("unused")
    override suspend fun vision(host: HostProfile, project: String): Result<String> = error("unused")
    override suspend fun edit(host: HostProfile, change: WorkspaceEdit): Result<String> = error("unused")
}

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class SessionGitPanelTest {
    @get:Rule
    val compose = createComposeRule()

    private val host = HostProfile(
        id = "host-1",
        displayName = "Desk",
        baseUrl = "https://desk.invalid",
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1L,
    )
    private val git = FakeGitWork().apply { linked = SessionPull(pull(), null) }
    private var status: Result<ProjectRecord> = Result.success(record())
    private val work = SessionGitWork(CoroutineScope(Dispatchers.Unconfined), git, host, "p", "s") { status }

    private fun record(
        branch: String? = "feat/apply",
        files: List<GitChange> = listOf(GitChange("??", "new.txt"), GitChange(" M", "skip.txt"), GitChange("M ", "staged.txt")),
        truncated: Boolean = false,
    ) = ProjectRecord.Git(branch, 2, 0, files, truncated, "main")

    private fun pull(state: String = "open", mergeable: String = "mergeable", checks: String = "success") = PullRequest(
        id = "p:42", number = 42, title = "신청 마감일 표시", state = state, headBranch = "feat/apply", baseBranch = "main",
        headSha = "abc1234567", checks = PullChecks(checks, 4, 4, 0, 0), reviewDecision = "approved", approvals = 2,
        mergeable = mergeable, linkedIssues = listOf(38), additions = 38, deletions = 12, changedFiles = 3,
        files = listOf(PullFile("ApplyForm.kt", 38, 12)),
    )

    private fun show(writable: Boolean = true, online: Boolean = true, fontScale: Float = 1f, base: String? = "main") {
        compose.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, fontScale)) {
                AgentFlowTheme(darkTheme = false) {
                    Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                        SessionGitPanel(work, writable, online, base)
                    }
                }
            }
        }
        compose.waitForIdle()
    }

    private fun tag(name: String) = compose.onNodeWithTag(name).performScrollTo()

    private fun sees(text: String) = compose.onNodeWithText(text, substring = true).performScrollTo().assertIsDisplayed()

    @Test
    fun eachActionIsSentOnceWithWhatTheScreenShowed() {
        show()
        tag("git-commit").assertIsNotEnabled()
        tag("git-file-staged.txt").assertIsNotEnabled()
        tag("git-file-skip.txt").performClick()
        sees("커밋할 파일 2/3")
        tag("git-message").performTextInput("마감일 표시")
        sees("feat/apply에 파일 2개를 커밋해요.")
        val commit = CompletableDeferred<Unit>().also { git.gate = it }
        tag("git-commit").performClick().performClick()
        work.commit()
        work.push("main")
        work.merge()
        tag("git-commit").assertIsNotEnabled()
        tag("git-push").assertIsNotEnabled()
        tag("git-merge").assertIsNotEnabled()
        commit.complete(Unit)
        compose.waitForIdle()
        sees("커밋했어요")
        assertEquals("", work.state.value.message)

        val push = CompletableDeferred<Unit>().also { git.gate = it }
        sees("origin/feat/apply 또는 origin/main")
        tag("git-push-base").performClick().performClick()
        push.complete(Unit)
        compose.waitForIdle()
        sees("origin/main에 올렸어요.")

        val merge = CompletableDeferred<Unit>().also { git.gate = it }
        sees("PR #42 · feat/apply → main")
        sees("3개 · +38 −12")
        tag("git-merge").performClick().performClick()
        git.linked = SessionPull(pull(state = "merged"), null)
        merge.complete(Unit)
        compose.waitForIdle()
        sees("PR #42의 변경을 main에 병합했어요.")
        tag("git-merge").assertIsNotEnabled()
        sees("이미 병합된 PR이에요.")
        assertEquals(
            listOf("commit 마감일 표시 [new.txt]", "push feat/apply main", "merge 42 abc1234567"),
            git.sent,
        )
    }

    @Test
    fun theReasonOfAFailureStaysOnScreenAndTheMessageIsKept() {
        git.failure = "Git이 커밋을 거절했어요.\nhook: missing ticket"
        show()
        tag("git-message").performTextInput("m")
        val commit = CompletableDeferred<Unit>().also { git.gate = it }
        tag("git-commit").performClick()
        compose.waitForIdle()
        assertEquals(listOf("commit m [new.txt, skip.txt]"), git.sent)
        status = Result.failure(IllegalStateException("서버가 쉬고 있어요"))
        commit.complete(Unit)
        compose.waitForIdle()
        sees("커밋하지 못했어요")
        sees("hook: missing ticket")
        sees("서버가 쉬고 있어요")
        tag("git-commit").assertIsNotEnabled()
        assertEquals("m", work.state.value.message)
    }

    @Test
    fun anUnreadableFileListIsNotCalledAChangedOneAndNothingIsSent() {
        show()
        tag("git-message").performTextInput("m")
        status = Result.failure(IllegalStateException("서버가 쉬고 있어요"))
        tag("git-commit").performClick()
        compose.waitForIdle()
        sees("바뀐 파일을 다시 읽지 못해 보내지 않았어요.")
        assertTrue(git.sent.isEmpty())
        assertEquals("m", work.state.value.message)
    }

    @Test
    fun mergeStaysVisibleButClosedWhenItCannotRun() {
        assertNull(pull().mergeBlock())
        assertNull(pull(mergeable = "unknown", checks = "none").mergeBlock())
        listOf(
            pull(state = "draft"), pull(state = "closed"), pull(state = "merged"), pull(state = "someday"),
            pull(mergeable = "conflicting"), pull(checks = "failure"), pull(checks = "pending"),
        ).forEach { assertFalse(it.mergeBlock().isNullOrBlank()) }
        git.linked = SessionPull(pull(mergeable = "conflicting"), null)
        show()
        tag("git-merge").assertIsNotEnabled().performClick()
        work.merge()
        sees("main 브랜치와 충돌이 있어요.")
        assertTrue(git.sent.isEmpty())
    }

    @Test
    fun aReadOnlyPhoneSeesEveryButtonAndWhyItIsClosed() {
        show(writable = false)
        listOf("git-commit", "git-push", "git-push-base", "git-merge").forEach { tag(it).assertIsNotEnabled() }
        sees("보기만 권한으로 연결돼 있어")
        sees("PR #42 · feat/apply → main")
    }

    @Test
    fun aLostConnectionKeepsTheButtonsWithoutAskingTheServer() {
        status = Result.failure(IllegalStateException("must not be read"))
        show(online = false)
        listOf("git-commit", "git-push", "git-merge").forEach { tag(it).assertIsNotEnabled() }
        compose.onNodeWithText("must not be read").assertDoesNotExist()
    }

    @Test
    fun aProviderWithoutBranchPullOrGithubLeavesNothingBlank() {
        status = Result.success(ProjectRecord.Git("HEAD (no branch)", 0, 0, emptyList(), false, null))
        git.linked = SessionPull(null, "gh를 찾을 수 없습니다")
        show(base = null)
        sees("변경한 파일이 없습니다")
        sees("커밋할 파일이 없어요.")
        sees("브랜치가 없는 상태라 푸시할 수 없어요.")
        sees("연결된 PR이 없어요")
        sees("gh를 찾을 수 없습니다")
        listOf("git-commit", "git-push", "git-push-base", "git-merge").forEach { tag(it).assertIsNotEnabled() }
    }

    @Test
    fun choosingEverythingStillSendsOnlyThePathsThatWereShown() {
        status = Result.success(record(files = listOf(GitChange("D ", "gone.txt"), GitChange(" M", "a.txt"))))
        show()
        work.write("m")
        work.commit()
        status = Result.success(record(files = listOf(GitChange(" M", "a.txt")), truncated = true))
        work.refresh(syncPulls = false)
        work.write("m")
        work.commit()
        assertEquals(listOf("commit m [a.txt]", "commit m [a.txt]"), git.sent)
        sees("이미 담긴 파일은 여기 안 보여도 함께 커밋돼요.")
    }

    @Test
    fun aPartlyStagedFileIsNeverAddedAgain() {
        status = Result.success(record(files = listOf(GitChange("MM", "half.txt"), GitChange(" M", "a.txt"))))
        show()
        tag("git-file-half.txt").assertIsNotEnabled()
        sees("담은 부분만 커밋돼요. 담지 않은 변경은 남아요.")
        work.write("m")
        work.commit()
        tag("git-file-a.txt").performClick()
        work.write("m")
        work.commit()
        assertEquals(listOf("commit m [a.txt]", "commit m []"), git.sent)
    }

    @Test
    fun aSubfolderConversationStopsBeforeAnotherFileIsCommitted() {
        git.refusal = SubfolderCommitException()
        show()
        tag("git-message").performTextInput("m")
        tag("git-commit").performClick()
        compose.waitForIdle()
        sees("아무것도 커밋하지 않았어요.")
        sees("이미 담긴 파일만 커밋할 수 있어요.")
        tag("git-commit").assertIsNotEnabled()
        work.commit()
        assertEquals(listOf("commit m [new.txt, skip.txt]"), git.sent)
        git.refusal = null
        tag("git-file-new.txt").performClick()
        tag("git-file-skip.txt").performClick()
        tag("git-commit").performClick()
        compose.waitForIdle()
        sees("커밋했어요")
        assertEquals(listOf("commit m [new.txt, skip.txt]", "commit m []"), git.sent)
    }

    @Test
    fun refreshBringsANewPullAndAFailedOneOnlySaysWhy() {
        git.linked = SessionPull(null, null)
        git.pullAfterSync = SessionPull(pull(), null)
        show()
        sees("연결된 PR이 없어요")
        assertTrue(git.sent.isEmpty())
        compose.onNodeWithText("새로 고침").performScrollTo().performClick()
        compose.waitForIdle()
        sees("PR #42 · feat/apply → main")
        compose.onNodeWithTag("git-sync-notice").assertDoesNotExist()
        git.failure = "이 프로젝트에 GitHub 저장소가 연결되지 않았어요."
        compose.onNodeWithText("새로 고침").performScrollTo().performClick()
        compose.waitForIdle()
        sees("이 프로젝트에 GitHub 저장소가 연결되지 않았어요.")
        tag("git-merge").assertIsEnabled()
        assertEquals(listOf("sync p", "sync p"), git.sent)
    }

    @Test
    fun aReadOnlyRefreshNeverAsksForASync() {
        show(writable = false)
        compose.onNodeWithText("새로 고침").performScrollTo().performClick()
        compose.waitForIdle()
        sees("PR #42 · feat/apply → main")
        assertTrue(git.sent.isEmpty())
    }

    @Test
    fun mergeStopsWhenTheFreshPullIsNoLongerReady() {
        show()
        listOf(
            SessionPull(pull(), "gh 로그인이 필요해요") to "gh 로그인이 필요해요",
            SessionPull(pull(), null, connected = false) to "컴퓨터의 GitHub 연결을 확인해 주세요.",
            SessionPull(pull(mergeable = "conflicting"), null) to "main 브랜치와 충돌이 있어요.",
            SessionPull(pull(checks = "failure"), null) to "실패한 검사가 있어요.",
            SessionPull(pull(checks = "pending"), null) to "검사가 아직 끝나지 않았어요.",
            SessionPull(pull().copy(headSha = "def5678"), null) to "그사이 PR이 바뀌어 병합하지 않았어요.",
            SessionPull(null, null) to "그사이 PR이 바뀌어 병합하지 않았어요.",
        ).forEach { (latest, reason) ->
            git.linked = SessionPull(pull(), null)
            work.refresh(syncPulls = false)
            compose.waitForIdle()
            assertTrue(reason, work.state.value.canMerge)
            git.linked = latest
            work.merge()
            compose.waitForIdle()
            val outcome = requireNotNull(work.state.value.outcome)
            assertFalse(outcome.succeeded)
            assertTrue(outcome.detail, outcome.detail.startsWith(reason))
        }
        assertTrue(git.sent.isEmpty())
    }

    @Test
    fun unknownAndLocalProvidersCommitPushAndMergeTheSameWay() {
        val providers = listOf(null, "처음-보는-프로바이더", "local-llm")
        val sessions = providers.mapIndexed { index, provider ->
            ProjectSessionSummary("s$index", "p", "대화 $index", "idle", provider = provider)
        }
        val project = RegisteredProject("p", "desk", sessions = sessions.toImmutableList(), defaultBranch = "main")
        val source = GitOnlyWorkspace { status }
        val workspace = WorkspaceViewModel(source, DevicePrefs(RuntimeEnvironment.getApplication()))
        val gitWork = GitWorkViewModel(source, git)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                    SessionRecords(host, project, workspace, gitWork, writable = true, online = true)
                }
            }
        }
        sessions.forEach { session ->
            compose.onNodeWithText(session.title).performScrollTo().performClick()
            compose.waitForIdle()
            tag("git-message").performTextReplacement("고침")
            tag("git-commit").performClick()
            compose.waitForIdle()
            sees("커밋했어요")
            tag("git-push").performClick()
            compose.waitForIdle()
            sees("origin/feat/apply에 올렸어요.")
            tag("git-merge").performClick()
            compose.waitForIdle()
            sees("PR #42의 변경을 main에 병합했어요.")
        }
        val once = listOf("commit 고침 [new.txt, skip.txt]", "push feat/apply feat/apply", "merge 42 abc1234567")
        assertEquals(sessions.flatMap { once }, git.sent)
    }

    @Test
    fun aPartialChoiceSendsOnlyThosePathsAndNeverAddsARemovedFileAgain() {
        status = Result.success(record(files = listOf(GitChange("D ", "gone.txt"), GitChange(" M", "a.txt"), GitChange("??", "b.txt"))))
        show()
        tag("git-file-b.txt").performClick()
        work.write("m")
        work.commit()
        assertEquals(listOf("commit m [a.txt]"), git.sent)
    }

    @Test
    fun choosingEverythingIsNotSentWhenTheFilesChangedAfterTheyWereShown() {
        show()
        tag("git-message").performTextInput("m")
        status = Result.success(record(files = listOf(GitChange("??", "surprise.txt"))))
        tag("git-commit").performClick()
        compose.waitForIdle()
        sees("그사이 바뀐 파일이 달라져 보내지 않았어요.")
        sees("커밋할 파일 1/1")
        assertTrue(git.sent.isEmpty())
        assertEquals("m", work.state.value.message)
    }

    @Test
    fun changedLinesOpenInPlace() {
        git.diff = listOf(RunDiffFile("new.txt", 1, 0, listOf(RunDiffLine(1, DiffLineKind.ADD, "모집 기간"))))
        show()
        compose.onNodeWithText("+ 모집 기간").assertDoesNotExist()
        tag("git-diff-toggle").performClick()
        sees("+ 모집 기간")
    }

    @Test
    fun narrowScreenWithLargeTextKeepsButtonsWholeAndTall() {
        show(fontScale = 2f)
        listOf("커밋", "작업 브랜치에 푸시", "main에 바로 푸시", "병합하기", "바뀐 파일 3개 보기").forEach { label ->
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(label, useUnmergedTree = true).performScrollTo()
                .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            assertFalse(label, layouts.single().isLineEllipsized(0))
        }
        listOf("git-commit", "git-push", "git-push-base", "git-merge", "git-pull-files", "git-file-new.txt").forEach {
            tag(it).assertHeightIsAtLeast(48.dp)
        }
        tag("git-merge").assertIsEnabled()
    }

    @Test
    @Config(qualifiers = "w320dp-h1400dp-xhdpi")
    fun theNarrowestPhoneWithLargeTextWrapsButtonLabelsBetweenWords() {
        show(fontScale = 2f)
        listOf("작업 브랜치에 푸시", "main에 바로 푸시", "바뀐 파일 3개 보기").forEach { assertWholeWords(it) }
        listOf("git-push", "git-push-base", "git-pull-files").forEach { tag(it).assertHeightIsAtLeast(48.dp) }
    }

    @Test
    @Config(qualifiers = "w320dp-h1400dp-xhdpi")
    fun theNarrowestPhoneWithLargeTextKeepsValuesWhole() {
        show(fontScale = 2f)
        listOf("abc1234", "4개 모두 통과", "3개 · +38 −12").forEach { value ->
            val layout = layoutOf(value)
            assertEquals(value, 1, layout.lineCount)
            assertFalse("$value w=${layout.size.width}/${layout.multiParagraph.width}/${layout.didOverflowWidth} h=${layout.size.height}/${layout.multiParagraph.height}/${layout.didOverflowHeight} lines=${layout.lineCount} max=${layout.layoutInput.maxLines} c=${layout.layoutInput.constraints}", layout.hasVisualOverflow)
        }
    }

    private fun layoutOf(text: String): TextLayoutResult {
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNodeWithText(text, useUnmergedTree = true).performScrollTo()
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        return layouts.single()
    }

    private fun assertWholeWords(label: String) {
        val layout = layoutOf(label)
        assertFalse(label, layout.hasVisualOverflow)
        repeat(layout.lineCount) { line ->
            assertFalse(label, layout.isLineEllipsized(line))
            val end = layout.getLineEnd(line)
            assertTrue(label, end == label.length || label[end - 1] == ' ')
        }
    }
}
