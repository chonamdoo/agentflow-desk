package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.FileRestore
import com.agentflow.mobile.domain.repository.RestoreBlock
import com.agentflow.mobile.domain.repository.RestorePoint
import com.agentflow.mobile.domain.repository.RestoreResult
import com.agentflow.mobile.domain.repository.RestoreTimeline
import com.agentflow.mobile.ui.screens.FileRestoreSheet
import com.agentflow.mobile.ui.screens.SessionFileRestoreAction
import com.agentflow.mobile.ui.screens.restorePointTime
import com.agentflow.mobile.viewmodel.FileRestoreState
import com.agentflow.mobile.viewmodel.FileRestoreViewModel
import java.time.Instant
import java.time.ZoneOffset
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

private class FakeFileRestore : FileRestore {
    val sent = mutableListOf<String>()
    var timeline = Result.success(RestoreTimeline(emptyList(), null))
    var result: RestoreResult = RestoreResult.Done(restored = 3, deleted = 1)
    var gate: CompletableDeferred<Unit>? = null

    override suspend fun timeline(host: HostProfile, session: String) = timeline

    override suspend fun restore(host: HostProfile, session: String, turnId: String): RestoreResult {
        sent += "${host.id} $session $turnId"
        gate?.await()
        return result
    }
}

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w360dp-h1000dp-xhdpi")
class SessionFileRestoreTest {
    @get:Rule
    val compose = createComposeRule()

    private val now = Instant.parse("2026-12-03T10:30:00Z").toEpochMilli()
    private val latest = RestorePoint("t2", "마감일도 넣어 줘", now)
    private val earlier = RestorePoint("t1", "신청 날짜를 화면에 넣어 줘", now)
    private val files = FakeFileRestore().apply { timeline = Result.success(RestoreTimeline(listOf(latest, earlier), null)) }
    private val restores = FileRestoreViewModel(files)
    private val messages = mutableListOf<String>()
    private var shown by mutableStateOf(host("desk") to "s")

    private fun host(id: String, scope: MobileScope = MobileScope.MOBILE_STANDARD) = HostProfile(
        id = id,
        displayName = id,
        baseUrl = "https://$id.invalid",
        scope = scope.wire,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 1L,
    )

    private fun show() = compose.setContent {
        AgentFlowTheme {
            val (host, session) = shown
            SessionFileRestoreAction(restores.of(host, session), now, { messages += it })
        }
    }

    private fun assertNotCut(text: String, tag: String) {
        val layouts = mutableListOf<TextLayoutResult>()
        compose.onNode(hasText(text) and hasAnyAncestor(hasTestTag(tag)), useUnmergedTree = true)
            .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        assertFalse(text, layouts.single().hasVisualOverflow)
    }

    private fun open() {
        compose.onNodeWithTag("file-restore-open").performClick()
        compose.waitForIdle()
    }

    private fun askFor(point: RestorePoint) {
        open()
        compose.onNodeWithTag("file-restore-point-${point.turnId}").performClick().assertIsSelected()
        compose.onNodeWithTag("file-restore-ask").performClick()
        compose.waitForIdle()
    }

    private fun confirm() {
        compose.onNodeWithTag("file-restore-confirm").performClick()
        compose.waitForIdle()
    }

    @Test
    fun choosingAnAnswerClosesTheSheetThenAsksThenRestoresOnce() {
        files.gate = CompletableDeferred()
        show()
        open()
        compose.onNodeWithText("어느 답변 앞으로 되돌릴까요?").assertIsDisplayed()
        compose.onNodeWithText("파일만 되돌려요. 대화 내용은 그대로 남아요.").assertIsDisplayed()
        compose.onNodeWithTag("file-restore-ask").assertIsNotEnabled()
        compose.onNodeWithTag("file-restore-point-t2").performClick().assertIsSelected()
        compose.onNodeWithTag("file-restore-ask").assertIsEnabled().performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("file-restore-sheet").assertDoesNotExist()
        compose.onNodeWithText("파일을 되돌릴까요?").assertIsDisplayed()
        compose.onNodeWithText(
            "‘마감일도 넣어 줘’ 앞의 상태로 돌아가요. 그 뒤에 직접 고친 파일도 함께 되돌아가요. 새로 만든 파일은 지워져요.",
        ).assertIsDisplayed()
        assertEquals(emptyList<String>(), files.sent)
        val work = restores.of(shown.first, shown.second)
        compose.runOnIdle {
            work.confirm()
            work.confirm()
            work.open()
        }
        compose.waitForIdle()
        compose.onNodeWithTag("file-restore-open").assertIsNotEnabled()
        compose.onNodeWithText("파일을 되돌리는 중이에요").assertIsDisplayed()
        compose.onNodeWithTag("file-restore-sheet").assertDoesNotExist()
        files.gate?.complete(Unit)
        compose.waitForIdle()
        assertEquals(listOf("desk s t2"), files.sent)
        assertEquals(
            listOf("‘마감일도 넣어 줘’ 앞으로 되돌렸어요. 파일 3개를 되돌리고, 새로 만든 파일 1개를 지웠어요. 대화 내용은 그대로 남아 있어요."),
            messages,
        )
        compose.onNodeWithTag("file-restore-open").assertIsEnabled()
        compose.onNodeWithTag("file-restore-notice").assertDoesNotExist()
    }

    @Test
    fun cancellingSendsNothing() {
        show()
        askFor(earlier)
        compose.onNodeWithText("취소").performClick()
        compose.waitForIdle()
        compose.onNodeWithText("파일을 되돌릴까요?").assertDoesNotExist()
        assertEquals(emptyList<String>(), files.sent)
    }

    @Test
    fun theResultSaysWhatReallyChanged() {
        show()
        listOf(
            RestoreResult.Done(2, 0) to "파일 2개를 되돌렸어요.",
            RestoreResult.Done(0, 4) to "새로 만든 파일 4개를 지웠어요.",
            RestoreResult.Done(0, 0) to "바뀐 파일은 없어요.",
        ).forEach { (result, words) ->
            files.result = result
            askFor(latest)
            confirm()
            assertTrue(messages.last(), words in messages.last())
        }
    }

    @Test
    fun aConversationThatCannotBeRestoredShowsTheReasonInsteadOfAList() {
        show()
        listOf(
            Triple(RestoreBlock.NOT_AVAILABLE, "이 대화에서는 되돌릴 수 없어요", "Git으로 관리하는 폴더에서 한 대화만 파일을 되돌릴 수 있어요."),
            Triple(RestoreBlock.BUSY, "지금은 되돌릴 수 없어요", "답변이 진행 중이에요. 끝나거나 멈춘 뒤에 되돌릴 수 있어요."),
            Triple(RestoreBlock.NO_ANSWER_YET, "아직 되돌릴 답변이 없어요", "답변이 끝나면 그 앞 시점으로 되돌릴 수 있어요."),
            Triple(RestoreBlock.ARCHIVED, "지금은 되돌릴 수 없어요", "보관한 대화예요. 보관을 푼 뒤에 되돌릴 수 있어요."),
            Triple(RestoreBlock.FOLDER_REMOVED, "이 대화에서는 되돌릴 수 없어요", "이 대화의 작업 폴더가 지워졌어요."),
        ).forEach { (block, title, reason) ->
            files.timeline = Result.success(RestoreTimeline(listOf(latest), block))
            open()
            compose.onNodeWithText(title).assertIsDisplayed()
            compose.onNodeWithText(reason).assertIsDisplayed()
            compose.onNodeWithTag("file-restore-ask").assertDoesNotExist()
            compose.onNodeWithTag("file-restore-point-t2").assertDoesNotExist()
            compose.runOnIdle { restores.of(shown.first, shown.second).close() }
            compose.waitForIdle()
        }
    }

    @Test
    fun aViewOnlyPhoneSeesThePointsAndTheReason() {
        shown = host("desk", MobileScope.MOBILE_READONLY) to "s"
        show()
        open()
        compose.onNodeWithTag("file-restore-point-t2").performClick().assertIsSelected()
        compose.onNodeWithTag("file-restore-ask").assertIsDisplayed().assertIsNotEnabled()
        compose.onNodeWithText("보기만 할 수 있는 연결이라 되돌릴 수 없어요.", substring = true).assertIsDisplayed()
        compose.runOnIdle {
            restores.of(shown.first, shown.second).run {
                ask()
                confirm()
            }
        }
        assertEquals(emptyList<String>(), files.sent)
    }

    @Test
    fun aRefusalOrALostAnswerStaysOnScreenAndIsNotSentAgain() {
        files.result = RestoreResult.Refused("답변이 진행 중이라 되돌리지 않았어요.")
        show()
        askFor(latest)
        confirm()
        compose.onNodeWithText("되돌리지 못했어요").assertIsDisplayed()
        compose.onNodeWithText("답변이 진행 중이라 되돌리지 않았어요.").assertIsDisplayed()
        files.result = RestoreResult.Unknown
        askFor(latest)
        confirm()
        compose.onNodeWithText("되돌아갔는지 알 수 없어요").assertIsDisplayed()
        compose.onNodeWithText("되돌리지 못했어요").assertDoesNotExist()
        assertEquals(2, files.sent.size)
        assertEquals(emptyList<String>(), messages)
    }

    @Test
    fun aFailedReadCanBeTriedAgain() {
        files.timeline = Result.failure(IllegalStateException("연결이 끊겨 시점을 불러오지 못했어요."))
        show()
        open()
        compose.onNodeWithText("연결이 끊겨 시점을 불러오지 못했어요.").assertIsDisplayed()
        files.timeline = Result.success(RestoreTimeline(listOf(latest), null))
        compose.onNodeWithText("다시 불러오기").performClick()
        compose.waitForIdle()
        compose.onNodeWithTag("file-restore-point-t2").assertIsDisplayed()
    }

    @Test
    fun aResultStaysWithItsOwnConversationAndComputer() {
        files.gate = CompletableDeferred()
        files.result = RestoreResult.Refused("보관한 대화라 되돌리지 않았어요.")
        val first = shown
        show()
        askFor(latest)
        confirm()
        listOf(first.first to "other", host("second") to "s").forEach { next ->
            compose.runOnIdle { shown = next }
            compose.waitForIdle()
            compose.onNodeWithTag("file-restore-open").assertIsEnabled()
        }
        files.gate?.complete(Unit)
        compose.waitForIdle()
        compose.onNodeWithTag("file-restore-notice").assertDoesNotExist()
        compose.runOnIdle { shown = first }
        compose.waitForIdle()
        compose.onNodeWithText("보관한 대화라 되돌리지 않았어요.").assertIsDisplayed()
        assertEquals(listOf("desk s t2"), files.sent)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h640dp-xhdpi")
    fun largeTextOnANarrowPhoneIsWrappedAndStillReachable() {
        val points = (12 downTo 1).map { RestorePoint("t$it", "신청 날짜를 화면에 넣어 줘 $it", now) }
        var chosen by mutableStateOf<RestorePoint?>(null)
        var asked = 0
        compose.setContent {
            CompositionLocalProvider(LocalDensity provides Density(LocalDensity.current.density, 2f)) {
                AgentFlowTheme {
                    Column {
                        SessionFileRestoreAction(restores.of(shown.first, shown.second), now, { messages += it })
                        val state = FileRestoreState(open = true, timeline = Loadable.Loaded(RestoreTimeline(points, null)), chosen = chosen)
                        FileRestoreSheet(state, viewOnly = false, nowMs = now, onRetry = {}, onChoose = { chosen = it }, onAsk = { asked++ })
                    }
                }
            }
        }
        assertNotCut("앞 시점으로 파일 되돌리기", tag = "file-restore-open")
        compose.onNodeWithTag("file-restore-points").performScrollToNode(hasTestTag("file-restore-point-t1"))
        compose.onNodeWithTag("file-restore-point-t1").assertHeightIsAtLeast(48.dp).performClick().assertIsSelected()
        assertNotCut("신청 날짜를 화면에 넣어 줘 1", tag = "file-restore-point-t1")
        assertNotCut("이 답변 앞으로 되돌리기", tag = "file-restore-ask")
        compose.onNodeWithTag("file-restore-ask").assertIsDisplayed().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(1, asked)
    }

    @Test
    fun theTimeNamesTheDay() {
        fun label(at: String) = restorePointTime(Instant.parse(at).toEpochMilli(), now, ZoneOffset.UTC)
        assertEquals("오늘 10:24", label("2026-12-03T10:24:00Z"))
        assertEquals("어제 23:05", label("2026-12-02T23:05:00Z"))
        assertEquals("11월 30일 09:00", label("2026-11-30T09:00:00Z"))
        assertEquals("시각 모름", restorePointTime(null, now, ZoneOffset.UTC))
    }
}
