package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.ThinkSessionRow
import com.agentflow.mobile.domain.repository.ProjectQuery
import com.agentflow.mobile.domain.repository.ProjectRecord
import com.agentflow.mobile.domain.repository.ThinkRepository
import com.agentflow.mobile.domain.repository.ThinkStart
import com.agentflow.mobile.domain.repository.TranscriptHit
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.domain.repository.WorkspaceEdit
import com.agentflow.mobile.domain.repository.WorkspacePage
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.WorkspaceScreen
import com.agentflow.mobile.viewmodel.NoteState
import com.agentflow.mobile.viewmodel.ProjectNoteEditor
import com.agentflow.mobile.viewmodel.ThinkMemoViewModel
import com.agentflow.mobile.viewmodel.ThinkSlot
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ThinkMemoScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private class Notes : Workspace {
        var stored = ""
        var writing: CompletableDeferred<Unit>? = null
        var refusal: String? = null

        private fun <T> unused(): Result<T> = Result.failure(IllegalStateException("unused"))
        override suspend fun record(host: HostProfile, project: String, query: ProjectQuery): Result<ProjectRecord> {
            val change = query as ProjectQuery.Note
            change.text?.let {
                writing?.await()
                refusal?.let { reason -> return Result.failure(IllegalStateException(reason)) }
                if (stored != change.expected) return Result.failure(IllegalStateException("메모가 바뀌었습니다."))
                stored = it
            }
            return Result.success(ProjectRecord.Note(stored))
        }
        override suspend fun edit(host: HostProfile, change: WorkspaceEdit) = unused<String>()
        override suspend fun catalog(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.CatalogTool>>()
        override suspend fun installs(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.InstalledTool>>()
        override suspend fun connectors(host: HostProfile) = unused<List<com.agentflow.mobile.core.model.ConnectorHealthSummary>>()
        override suspend fun tickets(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.ChannelTicket>>()
        override suspend fun flowRuns(host: HostProfile) = unused<List<com.agentflow.mobile.core.model.WorkflowRunSummary>>()
        override suspend fun flows(host: HostProfile, bot: String) = unused<List<com.agentflow.mobile.domain.repository.BotFlow>>()
        override suspend fun imageEngines(host: HostProfile) = unused<List<com.agentflow.mobile.domain.repository.ImageEngine>>()
        override suspend fun search(host: HostProfile, query: String, project: String?, cursor: String?) = unused<WorkspacePage<TranscriptHit>>()
        override suspend fun archive(host: HostProfile, project: String, cursor: String?) = unused<WorkspacePage<com.agentflow.mobile.core.model.ProjectSessionSummary>>()
        override suspend fun vision(host: HostProfile, project: String) = unused<String>()
    }

    private class Starts : ThinkRepository {
        val sent = mutableListOf<String>()
        var answer = CompletableDeferred<ThinkStart>()

        override suspend fun start(host: HostProfile, text: String): ThinkStart {
            sent += text
            return answer.await()
        }
    }

    private val notes = Notes()
    private val starts = Starts()
    private val opened = mutableListOf<String>()
    private var refreshed = 0
    private var recent by mutableStateOf(emptyList<ThinkSessionRow>())

    private fun computer(scope: MobileScope = MobileScope.MOBILE_STANDARD) = HostProfile(
        id = "h",
        displayName = "컴퓨터",
        baseUrl = "http://127.0.0.1:1",
        scope = scope.wire,
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
    )

    private fun loadedEditor() = ProjectNoteEditor(CoroutineScope(Dispatchers.Unconfined)) { change ->
        notes.record(computer(), "p", change)
    }.apply { load() }

    private fun send(editor: ProjectNoteEditor) {
        val slot = ThinkSlot(computer(), "p")
        val think = ThinkMemoViewModel(starts)
        think.memoShown(slot) { opened += it }
        think.start(slot, editor) { refreshed++ }
    }

    private fun show(scope: MobileScope = MobileScope.MOBILE_STANDARD) {
        val host = computer(scope)
        val workspace = WorkspaceViewModel(notes, DevicePrefs(RuntimeEnvironment.getApplication()))
        val think = ThinkMemoViewModel(starts)
        compose.setContent {
            AgentFlowTheme {
                WorkspaceScreen(
                    host = host,
                    snapshot = DeskSnapshot(
                        serverVersion = "1", generatedAt = "", estop = EstopState(false),
                        bots = emptyList(), approvals = emptyList(), rooms = emptyList(), boardCards = emptyList(),
                        notifications = emptyList(), evidence = emptyList(), orchestratorSessionId = null,
                        projects = listOf(RegisteredProject("p", "책방")),
                        thinkSessions = recent,
                    ),
                    splitProjects = false, selected = "p", onSelectProject = {},
                    online = true, scope = host.scope, workspace = workspace,
                    onRefresh = { refreshed++ },
                    onSearch = {}, onRequest = {}, onSession = { id, _ -> opened += id }, onEvidence = {},
                    onModels = { Result.success(emptyList()) }, onBack = {}, onOpenDrawer = {}, onAllWork = {},
                    think = think,
                )
            }
        }
        compose.onNodeWithText("프로젝트 관리").performClick()
        openMemo()
    }

    private fun openMemo() {
        compose.onNodeWithText("생각 정리").performScrollTo().performClick()
        compose.waitForIdle()
    }

    private fun write(text: String) = compose.onNodeWithTag("project-note").performTextInput(text)

    private fun startButton() = compose.onNodeWithTag("project-note-think")

    private fun press() {
        startButton().performScrollTo().performClick()
        compose.waitForIdle()
    }

    private fun answer(result: ThinkStart) {
        starts.answer.complete(result)
        compose.waitForIdle()
    }

    @Test
    fun aBlankMemoCannotBeSentAndSavingSendsNothing() {
        show()

        startButton().assertIsNotEnabled()
        write("   ")
        startButton().assertIsNotEnabled()
        write("할 일")
        startButton().assertIsEnabled()
        compose.onNodeWithText("저장").performClick()
        compose.onNodeWithTag("project-note-close").performClick()
        compose.waitForIdle()

        assertEquals("   할 일", notes.stored)
        assertEquals(emptyList<String>(), starts.sent)
    }

    @Test
    fun pressingTwiceOrReopeningStartsOneConversationThenClearsTheMemoAndOpensIt() {
        show()
        write("할 일")

        press()
        startButton().assertIsNotEnabled()
        compose.onNodeWithTag("project-note-close").performClick()
        openMemo()
        startButton().assertIsNotEnabled()
        compose.onNodeWithTag("project-note-erase").assertIsNotEnabled()
        answer(ThinkStart.Started("s1"))

        assertEquals(listOf("할 일"), starts.sent)
        assertEquals(listOf("s1"), opened)
        assertEquals("", notes.stored)
        assertEquals(1, refreshed)
    }

    @Test
    fun anAnswerThatArrivesAfterClosingTheMemoOpensNothing() {
        show()
        write("할 일")

        press()
        compose.onNodeWithTag("project-note-close").performClick()
        compose.waitForIdle()
        answer(ThinkStart.Started("s1"))

        assertEquals(emptyList<String>(), opened)
        assertEquals("", notes.stored)
        assertEquals(1, refreshed)
        openMemo()
        assertEquals(emptyList<String>(), opened)
    }

    @Test
    fun aRefusedStartKeepsTheMemoAndSaysWhy() {
        show()
        write("할 일")

        press()
        answer(ThinkStart.Refused("계정을 먼저 고르세요."))

        assertEquals("할 일", notes.stored)
        compose.onNodeWithText("계정을 먼저 고르세요.", substring = true).performScrollTo().assertIsDisplayed()
        assertEquals(emptyList<String>(), opened)
        startButton().assertIsEnabled()
    }

    @Test
    fun aLostAnswerSaysItMayHaveStartedAndDoesNotSendAgain() {
        show()
        write("할 일")

        press()
        answer(ThinkStart.NoAnswer)

        compose.onNodeWithText("대화가 시작됐을 수 있으니", substring = true).performScrollTo().assertIsDisplayed()
        assertEquals("할 일", notes.stored)
        assertEquals(listOf("할 일"), starts.sent)
        assertEquals(1, refreshed)
    }

    private fun lostAnswerMessage() = compose.onNodeWithText("대화가 시작됐을 수 있으니", substring = true)

    private fun loseTheAnswer() {
        write("할 일")
        press()
        answer(ThinkStart.NoAnswer)
        lostAnswerMessage().performScrollTo().assertIsDisplayed()
    }

    @Test
    fun savingTheMemoClearsTheEarlierFailure() {
        show()
        loseTheAnswer()

        write(" 더")
        compose.onNodeWithText("저장").performScrollTo().performClick()
        compose.waitForIdle()

        lostAnswerMessage().assertDoesNotExist()
    }

    @Test
    fun erasingTheMemoClearsTheEarlierFailureButCancelKeepsIt() {
        show()
        loseTheAnswer()

        compose.onNodeWithTag("project-note-erase").performScrollTo().performClick()
        compose.onNodeWithText("취소").performClick()
        compose.waitForIdle()
        lostAnswerMessage().performScrollTo().assertIsDisplayed()

        compose.onNodeWithTag("project-note-erase").performScrollTo().performClick()
        compose.onNodeWithTag("project-note-erase-confirm").performClick()
        compose.waitForIdle()

        lostAnswerMessage().assertDoesNotExist()
    }

    @Test
    fun savingTheDraftOnTheWayToAnEarlierConversationClearsTheEarlierFailure() {
        showWithAnEarlierConversation()
        loseTheAnswer()
        write(" 더")

        pressEarlierConversation()

        assertEquals(listOf("s2"), opened)
        lostAnswerMessage().assertDoesNotExist()
    }

    @Test
    fun aViewOnlyPhoneKeepsWritingAndErasingButCannotStart() {
        show(MobileScope.MOBILE_READONLY)

        write("읽기 전용 메모")
        compose.onNodeWithText("저장").performClick()
        compose.waitForIdle()

        assertEquals("읽기 전용 메모", notes.stored)
        startButton().assertIsNotEnabled()
        compose.onNodeWithText("보기 전용 기기에서는 생각 정리를 시작할 수 없어요.").performScrollTo().assertIsDisplayed()
        compose.onNodeWithTag("project-note-erase").performScrollTo().performClick()
        compose.onNodeWithTag("project-note-erase-confirm").performClick()
        compose.waitForIdle()
        assertEquals("", notes.stored)
    }

    @Test
    fun erasingAsksOnceAndCancelKeepsTheMemo() {
        notes.stored = "남길 글"
        show()

        compose.onNodeWithText("이 휴대폰에만 남아요. 누르기 전에는 보내지 않아요.").assertIsDisplayed()
        compose.onNodeWithTag("project-note-erase").performScrollTo().performClick()
        compose.onNodeWithText("취소").performClick()
        compose.waitForIdle()
        assertEquals("남길 글", notes.stored)

        compose.onNodeWithTag("project-note-erase").performScrollTo().performClick()
        compose.onNodeWithTag("project-note-erase-confirm").performClick()
        compose.waitForIdle()

        assertEquals("", notes.stored)
        compose.onNodeWithTag("project-note-erase").assertIsNotEnabled()
        assertEquals(emptyList<String>(), starts.sent)
    }

    @Test
    fun erasingWhileASaveIsRunningErasesAfterIt() {
        val editor = loadedEditor()
        editor.edit("지울 글")
        val writing = CompletableDeferred<Unit>()
        notes.writing = writing
        editor.save()
        editor.erase()
        assertEquals("", notes.stored)
        writing.complete(Unit)

        assertEquals("", notes.stored)
        assertEquals(NoteState(original = "", text = ""), editor.state.value)
    }

    @Test
    fun theSentMemoIsErasedWhileNewerWordsStay() {
        val editor = loadedEditor()
        editor.edit("보낸 글")
        send(editor)
        assertEquals("보낸 글", notes.stored)
        editor.edit("새로 쓴 글")
        starts.answer.complete(ThinkStart.Started("s1"))

        assertEquals(listOf("s1"), opened)
        assertEquals("", notes.stored)
        assertEquals(NoteState(original = "", text = "새로 쓴 글"), editor.state.value)
    }

    @Test
    fun aNewerSavedMemoIsNotErasedAfterSending() {
        val editor = loadedEditor()
        editor.edit("보낸 글")
        send(editor)
        editor.edit("새로 저장한 글")
        val writing = CompletableDeferred<Unit>()
        notes.writing = writing
        editor.save()
        starts.answer.complete(ThinkStart.Started("s1"))
        writing.complete(Unit)

        assertEquals("새로 저장한 글", notes.stored)
        assertEquals("새로 저장한 글", editor.state.value.text)
    }

    @Test
    fun anUnsavedDraftCanBeErasedToo() {
        show()
        write("저장 전 글")

        compose.onNodeWithTag("project-note-erase").performScrollTo().performClick()
        compose.onNodeWithTag("project-note-erase-confirm").performClick()
        compose.waitForIdle()

        startButton().assertIsNotEnabled()
        compose.onNodeWithTag("project-note-erase").assertIsNotEnabled()
        assertEquals("", notes.stored)
    }

    private fun showWithAnEarlierConversation(scope: MobileScope = MobileScope.MOBILE_STANDARD) {
        recent = listOf(ThinkSessionRow("s2", "다음 분기 생각", System.currentTimeMillis()))
        show(scope)
    }

    private fun pressEarlierConversation() {
        compose.onNodeWithText("다음 분기 생각").performScrollTo().performClick()
        compose.waitForIdle()
    }

    @Test
    fun openingAnEarlierConversationSavesTheDraftFirstEvenOnAViewOnlyPhone() {
        showWithAnEarlierConversation(MobileScope.MOBILE_READONLY)
        write("저장 전 글")

        pressEarlierConversation()

        assertEquals("저장 전 글", notes.stored)
        assertEquals(listOf("s2"), opened)
        assertEquals(emptyList<String>(), starts.sent)
    }

    @Test
    fun aDraftThatCannotBeSavedStaysWithTheReasonAndTheNextPressOpens() {
        showWithAnEarlierConversation()
        write("저장 전 글")
        notes.refusal = "저장할 공간이 없습니다."

        pressEarlierConversation()

        assertEquals(emptyList<String>(), opened)
        assertEquals("", notes.stored)
        compose.onNodeWithText("저장 전 글").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("저장할 공간이 없습니다.").performScrollTo().assertIsDisplayed()

        pressEarlierConversation()
        assertEquals(listOf("s2"), opened)
        openMemo()
        compose.onNodeWithText("저장 전 글").performScrollTo().assertIsDisplayed()
        assertEquals("", notes.stored)
    }

    @Test
    fun openingAnEarlierConversationRightAfterErasingDoesNotSaveTheErasedWords() {
        notes.stored = "저장한 글"
        val editor = loadedEditor()
        editor.edit("고친 글")
        val writing = CompletableDeferred<Unit>()
        notes.writing = writing
        editor.erase()
        editor.leave { opened += "s2" }
        assertEquals(emptyList<String>(), opened)
        writing.complete(Unit)

        assertEquals(listOf("s2"), opened)
        assertEquals("", notes.stored)
        assertEquals("", editor.state.value.text)
    }

    @Test
    fun earlierConversationsAreListedUnderTheMemoAndOpenOnTap() {
        show()

        compose.onNodeWithText("지난 생각 정리").assertDoesNotExist()
        compose.runOnIdle { recent = listOf(ThinkSessionRow("s2", "다음 분기 생각", System.currentTimeMillis() - 7_200_000L)) }

        compose.onNodeWithText("지난 생각 정리").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("2시간 전").assertIsDisplayed()
        compose.onNodeWithText("다음 분기 생각").performClick()
        compose.waitForIdle()

        assertEquals(listOf("s2"), opened)
        compose.onNodeWithTag("project-note").assertDoesNotExist()
    }
}
