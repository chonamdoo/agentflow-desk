package com.agentflow.mobile

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.LifecycleRegistry
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.domain.repository.DeskRealtimeRepository
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.ReplyStyleRepository
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import com.agentflow.mobile.ui.screens.ReplyStyleSettings
import com.agentflow.mobile.viewmodel.ReplyStyleViewModel
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class ReplyStyleSettingsTest {
    @get:Rule
    val compose = createComposeRule()

    private class FakeSession : ReplyStyleSession {
        override val count = 1
        override val access: Any = "user:1/device:1"
        var posts = 0
        var checks = 0
        var examples: PersonalDraftOutcome<List<String>> = PersonalDraftOutcome.Success(listOf("e1"))

        var saved: ReplyStyleResult = ReplyStyleResult.Retry
        var saveGate: CompletableDeferred<Unit>? = null

        override suspend fun save(text: String, isCurrent: () -> Boolean): ReplyStyleResult {
            if (!isCurrent()) return ReplyStyleResult.Retry
            posts += 1
            saveGate?.await()
            return saved
        }
        override suspend fun revoke(isCurrent: () -> Boolean): ReplyStyleResult {
            if (!isCurrent()) return ReplyStyleResult.Retry
            posts += 1
            return ReplyStyleResult.Retry
        }
        override suspend fun createDraft(
            key: String,
            input: String,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<PersonalDraftSource> {
            posts += 1
            return PersonalDraftOutcome.Success(PersonalDraftSource("r:1", "감사합니다", access))
        }
        override suspend fun applyStyle(
            draft: PersonalDraftSource,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<StyledPersonalDraft> {
            posts += 1
            return PersonalDraftOutcome.Unconfirmed
        }
        override suspend fun checkExamples(): PersonalDraftOutcome<List<String>> {
            checks += 1
            return examples
        }
    }

    private class FakeRepository(var result: ReplyStyleResult) : ReplyStyleRepository {
        var opens = 0
        var gate: CompletableDeferred<Unit>? = null

        override fun onInvalidation(block: () -> Unit): () -> Unit = {}
        override suspend fun open(host: HostProfile): ReplyStyleResult {
            opens += 1
            val answer = result
            gate?.await()
            return answer
        }
    }

    private class FakeOwner : LifecycleOwner {
        val registry = LifecycleRegistry(this)
        override val lifecycle: Lifecycle get() = registry
    }

    private val events = MutableSharedFlow<DeskRealtimeEvent>(extraBufferCapacity = 8)
    private val session = FakeSession()
    private val ready = ReplyStyleResult.Ready(session)
    private var host by mutableStateOf(
        HostProfile(
            id = "host",
            displayName = "호스트",
            baseUrl = "https://host.example",
            transportKind = TailscaleTransportKind.entries.first(),
        ),
    )
    private var owner by mutableStateOf(FakeOwner())
    private var model by mutableStateOf(modelFor(FakeRepository(ready)))

    private fun modelFor(repository: FakeRepository) = ReplyStyleViewModel(
        repository,
        object : DeskRealtimeRepository {
            override fun observeEvents(): Flow<DeskRealtimeEvent> = events
        },
    )

    private fun launch(repository: FakeRepository) {
        compose.runOnUiThread {
            model = modelFor(repository)
            owner = FakeOwner()
            owner.registry.currentState = Lifecycle.State.CREATED
        }
        compose.setContent {
            CompositionLocalProvider(LocalLifecycleOwner provides owner) {
                AgentFlowTheme(darkTheme = false) {
                    Column(Modifier.verticalScroll(rememberScrollState())) { ReplyStyleSettings(host, model) }
                }
            }
        }
        compose.waitForIdle()
        move(Lifecycle.State.RESUMED)
    }

    private fun move(state: Lifecycle.State) {
        compose.runOnIdle { owner.registry.currentState = state }
        compose.waitForIdle()
    }

    private fun returnToForeground() {
        move(Lifecycle.State.CREATED)
        move(Lifecycle.State.RESUMED)
    }

    private fun reconnect() {
        compose.runOnIdle { assertTrue(events.tryEmit(DeskRealtimeEvent.Reconnected("ws_reconnected", 1L))) }
        compose.waitForIdle()
    }

    private fun openComposer() {
        compose.onNodeWithText("답장 초안 작성").performScrollTo().performClick()
        compose.onNodeWithText("답장에 담을 내용을 입력하세요").performScrollTo().performTextInput("감사 인사")
        compose.waitForIdle()
    }

    @Test
    fun aHostChangeAndReturnNeverRestoresThePreviousComposer() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        val first = host
        for ((index, next) in listOf(first.copy(id = "next"), first).withIndex()) {
            compose.runOnIdle { host = next }
            compose.onNodeWithText("개인 답장 예문").assertExists()
            compose.onNodeWithText("감사 인사").assertDoesNotExist()
            assertEquals(index + 2, repository.opens)
        }
        assertEquals(0, session.posts)
    }

    @Test
    fun aReplacedModelForTheSameHostDropsThePreviousLoad() {
        val gate = CompletableDeferred<Unit>()
        val previous = FakeRepository(ready).apply { this.gate = gate }
        launch(previous)
        val next = FakeRepository(ReplyStyleResult.Denied)
        compose.runOnIdle { model = modelFor(next) }
        compose.waitForIdle()
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithTag("reply-style-unavailable").assertExists()
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()
        assertEquals(1, previous.opens)
        assertEquals(1, next.opens)
    }

    @Test
    fun aReplacedLifecycleClearsTheComposerAndWaitsForItsForeground() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        compose.runOnIdle {
            owner = FakeOwner().apply { registry.currentState = Lifecycle.State.CREATED }
        }
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()
        assertEquals(1, repository.opens)
        move(Lifecycle.State.RESUMED)
        compose.onNodeWithText("개인 답장 예문").assertExists()
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        assertEquals(2, repository.opens)
        assertEquals(0, session.posts)
    }

    @Test
    fun firstLaunchLoadsOnce() {
        val repository = FakeRepository(ready)
        launch(repository)
        compose.onNodeWithText("개인 답장 예문").assertExists()
        assertEquals(1, repository.opens)
    }

    @Test
    fun firstStartDuringTheInitialLoadDoesNotQueueAnotherRequest() {
        val gate = CompletableDeferred<Unit>()
        val repository = FakeRepository(ReplyStyleResult.Retry).apply { this.gate = gate }
        launch(repository)
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("다시 확인").assertExists()
        assertEquals(1, repository.opens)
    }

    @Test
    fun reconnectAndForegroundResolveAccessWithoutASession() {
        val repository = FakeRepository(ReplyStyleResult.Denied)
        launch(repository)
        compose.onNodeWithTag("reply-style-unavailable").assertExists()
        repository.result = ReplyStyleResult.Retry
        reconnect()
        assertEquals(2, repository.opens)
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()
        compose.onNodeWithText("답장 초안 작성").assertDoesNotExist()
        repository.result = ready
        returnToForeground()
        assertEquals(3, repository.opens)
        compose.onNodeWithText("개인 답장 예문").assertExists()
        assertEquals(0, session.posts)
    }

    @Test
    fun reconnectAndForegroundRefreshAnOpenComposerWithoutADraft() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        reconnect()
        assertEquals(2, repository.opens)
        returnToForeground()
        assertEquals(3, repository.opens)
        compose.onNodeWithText("감사 인사").assertExists()
        repository.result = ReplyStyleResult.Denied
        reconnect()
        assertEquals(4, repository.opens)
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()
        assertEquals(0, session.posts)
    }

    @Test
    fun aHiddenComposerReturnsOnlyAfterASuccessfulReload() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        val gate = CompletableDeferred<Unit>()
        repository.gate = gate
        repository.result = ReplyStyleResult.Retry
        returnToForeground()
        assertEquals(2, repository.opens)
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("다시 확인").assertExists()
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        repository.result = ready
        compose.onNodeWithText("다시 확인").performScrollTo().performClick()
        compose.onNodeWithText("감사 인사").assertExists()
        assertEquals(3, repository.opens)
        assertEquals(2, session.checks)
        assertEquals(0, session.posts)
    }

    @Test
    fun aStaleAnswerInTheBackgroundDoesNotUncoverTheComposer() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        val old = CompletableDeferred<Unit>()
        val fresh = CompletableDeferred<Unit>()
        repository.gate = old
        reconnect()
        move(Lifecycle.State.CREATED)
        compose.runOnIdle { old.complete(Unit) }
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        repository.gate = fresh
        move(Lifecycle.State.RESUMED)
        assertEquals(3, repository.opens)
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        compose.runOnIdle { fresh.complete(Unit) }
        compose.onNodeWithText("감사 인사").assertExists()
        assertEquals(2, session.checks)
        assertEquals(0, session.posts)
    }

    @Test
    fun aReconnectCoversTheEditorAndButtonsUntilTheFreshAnswer() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        val gate = CompletableDeferred<Unit>()
        repository.gate = gate
        reconnect()
        for (text in listOf("감사 인사", "초안 만들기", "작성 닫기", "예문 저장", "개인 답장 예문")) {
            compose.onNodeWithText(text).assertDoesNotExist()
        }
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("감사 인사").assertExists()
        assertEquals(0, session.posts)
    }

    @Test
    fun aReconnectDuringAFailingLoadRetriesOnce() {
        val gate = CompletableDeferred<Unit>()
        val repository = FakeRepository(ReplyStyleResult.Retry).apply { this.gate = gate }
        launch(repository)
        repository.result = ready
        reconnect()
        reconnect()
        assertEquals(1, repository.opens)
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("개인 답장 예문").assertExists()
        assertEquals(2, repository.opens)
    }

    @Test
    fun aReconnectDuringALoadChecksAgainWithoutShowingTheOldReadyAnswer() {
        val old = CompletableDeferred<Unit>()
        val fresh = CompletableDeferred<Unit>()
        val repository = FakeRepository(ready).apply { gate = old }
        launch(repository)
        repository.result = ReplyStyleResult.Denied
        repository.gate = fresh
        reconnect()
        compose.runOnIdle { old.complete(Unit) }
        compose.waitForIdle()
        assertEquals(2, repository.opens)
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()
        compose.runOnIdle { fresh.complete(Unit) }
        compose.onNodeWithTag("reply-style-unavailable").assertExists()
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()
        assertEquals(2, repository.opens)
    }

    @Test
    fun aReconnectDuringALoadChecksAgainAfterAnOldDenial() {
        val gate = CompletableDeferred<Unit>()
        val repository = FakeRepository(ReplyStyleResult.Denied).apply { this.gate = gate }
        launch(repository)
        repository.result = ready
        reconnect()
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("개인 답장 예문").assertExists()
        assertEquals(2, repository.opens)
    }

    @Test
    fun anOldDenialStillClearsTheComposerBeforeTheQueuedCheck() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        val gate = CompletableDeferred<Unit>()
        repository.gate = gate
        repository.result = ReplyStyleResult.Denied
        reconnect()
        repository.result = ready
        reconnect()
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("개인 답장 예문").assertExists()
        compose.onNodeWithText("감사 인사").assertDoesNotExist()
        assertEquals(3, repository.opens)
    }

    @Test
    fun aReconnectDuringARejectedSaveChecksAgainAndKeepsTheReason() {
        val gate = CompletableDeferred<Unit>()
        session.saved = ReplyStyleResult.Rejected
        session.saveGate = gate
        val repository = FakeRepository(ready)
        launch(repository)
        compose.onNodeWithText("민감한 정보를 빼고 답장 예문을 입력하세요").performScrollTo().performTextInput("감사합니다 예문")
        compose.onNodeWithText("예문 저장").performScrollTo().performClick()
        compose.waitForIdle()
        reconnect()
        assertEquals(1, repository.opens)
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("예문을 저장하지 못했어요. 입력 내용을 확인하세요.").assertExists()
        compose.onNodeWithText("감사합니다 예문").assertExists()
        assertEquals(2, repository.opens)
        assertEquals(1, session.posts)
    }

    @Test
    fun aFailedQueuedCheckReplacesTheRejectedSaveReason() {
        val gate = CompletableDeferred<Unit>()
        session.saved = ReplyStyleResult.Rejected
        session.saveGate = gate
        val repository = FakeRepository(ready)
        launch(repository)
        compose.onNodeWithText("민감한 정보를 빼고 답장 예문을 입력하세요").performScrollTo().performTextInput("감사합니다 예문")
        compose.onNodeWithText("예문 저장").performScrollTo().performClick()
        compose.waitForIdle()
        repository.result = ReplyStyleResult.Retry
        reconnect()
        compose.runOnIdle { gate.complete(Unit) }
        compose.onNodeWithText("예문 설정을 확인하지 못했어요.").assertExists()
        compose.onNodeWithText("예문을 저장하지 못했어요. 입력 내용을 확인하세요.").assertDoesNotExist()
        repository.result = ready
        compose.onNodeWithText("다시 확인").performScrollTo().performClick()
        compose.onNodeWithText("감사합니다 예문").assertExists()
        compose.onNodeWithText("예문을 저장하지 못했어요. 입력 내용을 확인하세요.").assertDoesNotExist()
        assertEquals(1, session.posts)
    }

    @Test
    fun aQueuedCheckWaitsForTheForeground() {
        val gate = CompletableDeferred<Unit>()
        val repository = FakeRepository(ReplyStyleResult.Retry).apply { this.gate = gate }
        launch(repository)
        repository.result = ready
        reconnect()
        move(Lifecycle.State.CREATED)
        compose.runOnIdle { gate.complete(Unit) }
        compose.waitForIdle()
        assertEquals(1, repository.opens)
        move(Lifecycle.State.RESUMED)
        assertEquals(2, repository.opens)
        compose.onNodeWithText("개인 답장 예문").assertExists()
    }

    @Test
    fun aStaleAnswerInTheBackgroundDoesNotUncoverTheDraft() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        compose.onNodeWithText("초안 만들기").performScrollTo().performClick()
        compose.onNodeWithText("감사합니다").assertExists()
        val old = CompletableDeferred<Unit>()
        val fresh = CompletableDeferred<Unit>()
        repository.gate = old
        compose.runOnIdle { assertTrue(events.tryEmit(DeskRealtimeEvent.PersonalStyleChanged(1L))) }
        compose.waitForIdle()
        reconnect()
        val checks = session.checks
        move(Lifecycle.State.CREATED)
        compose.runOnIdle { old.complete(Unit) }
        compose.waitForIdle()
        assertEquals(2, repository.opens)
        compose.onNodeWithText("감사합니다").assertDoesNotExist()
        repository.gate = fresh
        move(Lifecycle.State.RESUMED)
        assertEquals(3, repository.opens)
        assertEquals(checks, session.checks)
        compose.onNodeWithText("감사합니다").assertDoesNotExist()
        compose.runOnIdle { fresh.complete(Unit) }
        compose.onNodeWithText("감사합니다").assertExists()
        assertEquals(checks + 1, session.checks)
        assertEquals(1, session.posts)
    }

    @Test
    fun aReconnectInTheBackgroundWaitsForTheForeground() {
        val repository = FakeRepository(ready)
        launch(repository)
        move(Lifecycle.State.CREATED)
        reconnect()
        assertEquals(1, repository.opens)
        move(Lifecycle.State.RESUMED)
        assertEquals(2, repository.opens)
    }

    @Test
    fun aHiddenDraftReturnsOnlyAfterASuccessfulCheckWithoutPosting() {
        val repository = FakeRepository(ready)
        launch(repository)
        openComposer()
        compose.onNodeWithText("초안 만들기").performScrollTo().performClick()
        compose.onNodeWithText("감사합니다").assertExists()
        assertEquals(1, session.posts)
        session.examples = PersonalDraftOutcome.Unconfirmed
        returnToForeground()
        compose.onNodeWithText("감사합니다").assertDoesNotExist()
        reconnect()
        compose.onNodeWithText("감사합니다").assertDoesNotExist()
        session.examples = PersonalDraftOutcome.Success(listOf("e1"))
        reconnect()
        compose.onNodeWithText("감사합니다").assertExists()
        assertEquals(4, session.checks)
        assertEquals(1, session.posts)
        assertEquals(4, repository.opens)
    }

    @Test
    fun capabilityChangedAndDisconnectDiscardUiImmediatelyAndKeepRetryAccessible() {
        val repository = FakeRepository(ready)
        launch(repository)
        compose.onNodeWithText("민감한 정보를 빼고 답장 예문을 입력하세요").performScrollTo().performTextInput("임시 예문")
        openComposer()
        compose.onNodeWithText("초안 만들기").performScrollTo().performClick()
        compose.onNodeWithText("감사합니다").assertExists()

        val gate = CompletableDeferred<Unit>()
        repository.gate = gate
        repository.result = ReplyStyleResult.Retry
        compose.runOnIdle {
            assertTrue(events.tryEmit(DeskRealtimeEvent.PersonalCapabilityChanged(1766000000000L)))
        }
        compose.waitForIdle()
        for (text in listOf("감사합니다", "임시 예문", "개인 답장 예문", "이번만 적용")) {
            compose.onNodeWithText(text).assertDoesNotExist()
        }
        compose.runOnIdle { gate.complete(Unit) }
        compose.waitForIdle()
        compose.onNodeWithText("다시 확인").assertExists().assertHeightIsAtLeast(48.dp)

        repository.gate = null
        repository.result = ready
        compose.onNodeWithText("다시 확인").performScrollTo().performClick()
        compose.onNodeWithText("개인 답장 예문").assertExists()
        compose.onNodeWithText("감사합니다").assertDoesNotExist()
        compose.onNodeWithText("임시 예문").assertDoesNotExist()

        compose.runOnIdle {
            assertTrue(events.tryEmit(DeskRealtimeEvent.Disconnected("ws_closed", 2L)))
        }
        compose.waitForIdle()
        compose.onNodeWithTag("reply-style-unavailable").assertExists()
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()

        returnToForeground()
        compose.onNodeWithTag("reply-style-unavailable").assertExists()
        compose.onNodeWithText("개인 답장 예문").assertDoesNotExist()

        reconnect()
        compose.onNodeWithText("개인 답장 예문").assertExists()
    }
}
