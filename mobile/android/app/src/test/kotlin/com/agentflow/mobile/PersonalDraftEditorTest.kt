package com.agentflow.mobile

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftPhase
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import com.agentflow.mobile.viewmodel.PersonalAuthority
import com.agentflow.mobile.viewmodel.PersonalGrant
import java.io.IOException
import kotlin.concurrent.thread
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PersonalDraftEditorTest {
    private val releases = mutableListOf<() -> Unit>()

    private fun <T> hold(released: T): CompletableDeferred<T> {
        val gate = CompletableDeferred<T>()
        releases.add { gate.complete(released) }
        return gate
    }

    private fun hold(): CompletableDeferred<Unit> = hold(Unit)

    private fun authorityTest(body: suspend TestScope.() -> Unit) = runTest {
        try {
            body()
        } finally {
            releases.forEach { it() }
            runCurrent()
        }
    }

    private inner class FakeSession(override val access: Any = "user:1/device:1") : ReplyStyleSession {
        override val count = 1
        val keys = mutableListOf<String>()
        var createPosts = 0
        var applied = 0
        var stylePosts = 0
        var saves = 0
        var revokes = 0
        var checks = 0
        var writeCheckGate: CompletableDeferred<Unit>? = null
        var createGate: CompletableDeferred<Unit>? = null
        var applyGate: CompletableDeferred<Unit>? = null
        var checkGate: CompletableDeferred<Unit>? = null
        var saveGate: CompletableDeferred<Unit>? = null
        var saved: ReplyStyleResult = ReplyStyleResult.Rejected
        var created: PersonalDraftOutcome<PersonalDraftSource> =
            PersonalDraftOutcome.Success(PersonalDraftSource("r:1", "감사합니다", access))
        var styled = hold<PersonalDraftOutcome<StyledPersonalDraft>>(PersonalDraftOutcome.Unconfirmed)
        var examples: PersonalDraftOutcome<List<String>> = PersonalDraftOutcome.Success(listOf("e1"))

        override suspend fun save(text: String, isCurrent: () -> Boolean): ReplyStyleResult {
            withContext(NonCancellable) { writeCheckGate?.await() }
            if (!isCurrent()) return ReplyStyleResult.Retry
            saves += 1
            withContext(NonCancellable) { saveGate?.await() }
            return saved
        }
        override suspend fun revoke(isCurrent: () -> Boolean): ReplyStyleResult {
            withContext(NonCancellable) { writeCheckGate?.await() }
            if (isCurrent()) revokes += 1
            return ReplyStyleResult.Retry
        }
        override suspend fun createDraft(
            key: String,
            input: String,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<PersonalDraftSource> {
            keys += key
            withContext(NonCancellable) { createGate?.await() }
            if (!isCurrent()) return PersonalDraftOutcome.Refused("draft_cancelled")
            createPosts += 1
            return created
        }
        override suspend fun applyStyle(
            draft: PersonalDraftSource,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<StyledPersonalDraft> {
            applied += 1
            withContext(NonCancellable) { applyGate?.await() }
            if (!isCurrent()) return PersonalDraftOutcome.Refused("style_changed")
            stylePosts += 1
            return withContext(NonCancellable) { styled.await() }
        }
        override suspend fun checkExamples(): PersonalDraftOutcome<List<String>> {
            checks += 1
            val outcome = examples
            withContext(NonCancellable) { checkGate?.await() }
            return outcome
        }
    }

    private class Server(var session: FakeSession) {
        var opens = 0
        var gate: CompletableDeferred<Unit>? = null
        var failure: Exception? = null
        var result: ReplyStyleResult? = null

        suspend fun open(): ReplyStyleResult {
            opens += 1
            val answer = result ?: ReplyStyleResult.Ready(session)
            val error = failure
            withContext(NonCancellable) { gate?.await() }
            if (error != null) throw error
            return answer
        }
    }

    private val success = PersonalDraftOutcome.Success(StyledPersonalDraft("고맙습니다", listOf("e1")))
    private val reconnected = DeskRealtimeEvent.Reconnected("ws_reconnected", 1L)
    private val resynced = DeskRealtimeEvent.Reconnected("resync", 1L, sameConnection = true)
    private val styleChanged = DeskRealtimeEvent.PersonalStyleChanged(1L)

    private val PersonalAuthority.held: PersonalGrant get() = requireNotNull(grant)

    private fun TestScope.ready(server: Server): PersonalAuthority {
        val authority = PersonalAuthority(this) { server.open() }
        authority.start()
        runCurrent()
        return authority
    }

    private fun TestScope.composing(server: Server): PersonalAuthority {
        val authority = ready(server)
        authority.reopen(authority.held, true)
        authority.type(authority.held, "감사 인사")
        return authority
    }

    private fun TestScope.drafted(server: Server): PersonalAuthority {
        val authority = composing(server)
        authority.create(authority.held)
        runCurrent()
        return authority
    }

    private fun TestScope.applying(server: Server): PersonalAuthority {
        val authority = drafted(server)
        authority.apply(authority.held, requireNotNull(authority.state).version)
        runCurrent()
        return authority
    }

    @Test
    fun onlyTheApplyActionRequestsAStyleAndUndoRestoresTheDraft() = authorityTest {
        val session = FakeSession()
        val authority = drafted(Server(session))
        assertEquals("감사합니다", authority.state?.body)
        assertEquals(0, session.applied)
        val at = requireNotNull(authority.state).version
        authority.apply(authority.held, at)
        authority.apply(authority.held, at)
        session.styled.complete(success)
        runCurrent()
        assertEquals(1, session.applied)
        assertEquals("고맙습니다", authority.state?.body)
        authority.undo(authority.held, requireNotNull(authority.state).version)
        assertEquals("감사합니다", authority.state?.body)
    }

    @Test
    fun theFirstGrantNeedsBothSettingsAndThePermissionCheck() = authorityTest {
        val check = hold()
        val session = FakeSession().apply { checkGate = check }
        val authority = ready(Server(session))
        assertEquals(1, session.checks)
        assertNull(authority.grant)
        check.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
    }

    @Test
    fun reconnectForegroundAndAccountChangeCoverAtOnceAndBlockEveryAction() = authorityTest {
        val covers = listOf<(PersonalAuthority) -> Unit>(
            { it.receive(reconnected) },
            { it.enterBackground(); it.enterForeground() },
            { it.enterBackground() },
            { it.invalidate() },
            { it.receive(DeskRealtimeEvent.PersonalAccessRevoked(1L)) },
        )
        for (cover in covers) {
            val session = FakeSession()
            val server = Server(session)
            val authority = drafted(server)
            val old = authority.held
            val at = requireNotNull(authority.state).version
            server.gate = hold()
            cover(authority)
            assertNull(authority.grant)
            authority.apply(old, at)
            authority.undo(old, at)
            authority.reopen(old, true)
            authority.create(old)
            authority.save(old)
            authority.revokeExamples(old)
            runCurrent()
            assertNull(authority.grant)
            assertEquals(0, session.applied)
            assertEquals(1, session.keys.size)
            assertEquals(0, session.saves)
            server.gate?.complete(Unit)
            runCurrent()
        }
    }

    @Test
    fun anUncreatedEditorIsCoveredAndKeepsItsInput() = authorityTest {
        val session = FakeSession()
        val server = Server(session)
        val authority = composing(server)
        val old = authority.held
        server.gate = hold()
        authority.receive(reconnected)
        authority.create(old)
        runCurrent()
        assertNull(authority.grant)
        assertTrue(session.keys.isEmpty())
        server.gate?.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
        assertEquals("감사 인사", authority.input)
        authority.create(old)
        runCurrent()
        assertTrue(session.keys.isEmpty())
        authority.create(authority.held)
        runCurrent()
        assertEquals(1, session.createPosts)
    }

    @Test
    fun aStalePermissionCheckCannotReopenTheContent() = authorityTest {
        val old = hold()
        val fresh = hold()
        val session = FakeSession()
        val server = Server(session)
        val authority = drafted(server)
        session.checkGate = old
        authority.receive(reconnected)
        runCurrent()
        session.checkGate = fresh
        authority.receive(reconnected)
        old.complete(Unit)
        runCurrent()
        assertNull(authority.grant)
        assertEquals(3, server.opens)
        fresh.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
        assertEquals("감사합니다", authority.state?.body)
    }

    @Test
    fun repeatedRefreshesDuringALoadRunExactlyOnceMore() = authorityTest {
        val gate = hold()
        val session = FakeSession()
        val server = Server(session).apply { this.gate = gate }
        val authority = ready(server)
        repeat(3) { authority.receive(reconnected) }
        authority.receive(styleChanged)
        authority.retry()
        runCurrent()
        assertEquals(1, server.opens)
        gate.complete(Unit)
        runCurrent()
        assertEquals(2, server.opens)
        assertEquals(1, session.checks)
        assertNotNull(authority.grant)
    }

    @Test
    fun aRefreshQueuedDuringCreationFencesTheRequestAndStillRuns() = authorityTest {
        val gate = hold()
        val session = FakeSession().apply { createGate = gate }
        val server = Server(session)
        val authority = drafted(server)
        repeat(2) { authority.receive(reconnected) }
        runCurrent()
        assertNull(authority.grant)
        assertEquals(1, server.opens)
        gate.complete(Unit)
        runCurrent()
        assertEquals(0, session.createPosts)
        assertEquals(1, session.keys.size)
        assertEquals(2, server.opens)
        assertNotNull(authority.grant)
        assertEquals("감사 인사", authority.input)
    }

    @Test
    fun aStyleAnswerFromBeforeAReconnectStaysCoveredUntilFreshProof() = authorityTest {
        val fresh = hold()
        val session = FakeSession()
        val server = Server(session)
        val authority = applying(server)
        repeat(2) { authority.receive(reconnected) }
        runCurrent()
        assertEquals(1, server.opens)
        server.gate = fresh
        session.styled.complete(success)
        runCurrent()
        assertEquals(2, server.opens)
        assertNull(authority.grant)
        fresh.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
        assertEquals("고맙습니다", authority.state?.body)
        assertEquals(1, session.stylePosts)
    }

    @Test
    fun anAppliedDraftIsRestoredWhenTheFreshCheckFindsOtherExamples() = authorityTest {
        val session = FakeSession()
        val authority = applying(Server(session))
        authority.receive(reconnected)
        session.examples = PersonalDraftOutcome.Success(listOf("e2"))
        session.styled.complete(success)
        runCurrent()
        assertNotNull(authority.grant)
        assertEquals("감사합니다", authority.state?.body)
    }

    @Test
    fun releasingAPendingApplyStartsTheQueuedRefresh() = authorityTest {
        lateinit var shown: PersonalGrant
        val releases = listOf<(PersonalAuthority) -> Unit>(
            { it.cancelApply(requireNotNull(it.pendingApply)) },
            { it.edit(shown, requireNotNull(it.state).version, "직접 고친 글") },
        )
        for (release in releases) {
            val session = FakeSession()
            val server = Server(session)
            val authority = applying(server)
            shown = authority.held
            authority.receive(reconnected)
            release(authority)
            val body = authority.state?.body
            runCurrent()
            assertEquals(2, server.opens)
            assertNotNull(authority.grant)
            session.styled.complete(success)
            runCurrent()
            assertEquals(body, authority.state?.body)
            assertEquals(PersonalDraftPhase.CLOSED, authority.state?.phase)
        }
    }

    @Test
    fun changesDuringTheOwnerCheckPreventTheStyleRequest() = authorityTest {
        val changes = listOf<(PersonalAuthority) -> Unit>(
            { it.edit(it.held, requireNotNull(it.state).version, "직접 고친 글") },
            { it.receive(styleChanged) },
            { it.receive(reconnected) },
            { it.cancelApply(requireNotNull(it.pendingApply)) },
            { it.enterBackground() },
            { it.invalidate() },
            { it.typeExample(it.held, "새 예문"); it.save(it.held) },
        )
        for (change in changes) {
            val gate = hold()
            val session = FakeSession().apply { applyGate = gate }
            val authority = applying(Server(session))
            assertEquals(1, session.applied)
            change(authority)
            gate.complete(Unit)
            session.styled.complete(success)
            runCurrent()
            assertEquals(0, session.stylePosts)
            authority.state?.let { assertEquals(PersonalDraftPhase.CLOSED, it.phase) }
            assertEquals(1, session.applied)
        }
    }

    @Test
    fun failedRefreshesStayCoveredWithoutRepeatingAndKeepTheDraft() = authorityTest {
        val failures = listOf<(Server) -> Unit>(
            { it.result = ReplyStyleResult.Retry },
            { it.failure = IOException() },
            { it.failure = CancellationException() },
            { it.session.examples = PersonalDraftOutcome.Unconfirmed },
            { it.session.examples = PersonalDraftOutcome.InvalidReply },
        )
        for (fail in failures) {
            val session = FakeSession()
            val server = Server(session)
            val authority = drafted(server)
            fail(server)
            authority.receive(reconnected)
            runCurrent()
            assertNull(authority.grant)
            assertNotNull(authority.loadFailure)
            assertEquals(2, server.opens)
            server.result = null
            server.failure = null
            session.examples = PersonalDraftOutcome.Success(listOf("e1"))
            authority.retry()
            runCurrent()
            assertNotNull(authority.grant)
            assertNull(authority.loadFailure)
            assertEquals("감사합니다", authority.state?.body)
            assertEquals(1, session.createPosts)
        }
    }

    @Test
    fun denialClearsEverythingFromEitherProof() = authorityTest {
        val denials = listOf<(Server) -> Unit>(
            { it.result = ReplyStyleResult.Denied },
            { it.session.examples = PersonalDraftOutcome.Denied },
        )
        for (deny in denials) {
            val server = Server(FakeSession())
            val authority = drafted(server)
            authority.typeExample(authority.held, "예문")
            deny(server)
            authority.receive(reconnected)
            runCurrent()
            assertNull(authority.grant)
            assertNull(authority.state)
            assertFalse(authority.opened)
            assertEquals("", authority.exampleText)
            assertTrue(authority.unavailable)
        }
    }

    @Test
    fun aDeniedApplyClearsTheDraft() = authorityTest {
        val session = FakeSession()
        val authority = applying(Server(session))
        session.styled.complete(PersonalDraftOutcome.Denied)
        runCurrent()
        assertNull(authority.grant)
        assertNull(authority.state)
    }

    @Test
    fun anotherIdentityNeverSeesTheOldContentAndOldGrantsCannotAct() = authorityTest {
        for (access in listOf("user:2/device:1", "user:1/device:2")) {
            val old = FakeSession()
            val next = FakeSession(access)
            val server = Server(old)
            val authority = applying(server)
            authority.typeExample(authority.held, "이전 예문")
            val stale = authority.held
            val version = requireNotNull(authority.state).version
            server.session = next
            authority.receive(reconnected)
            old.styled.complete(success)
            runCurrent()
            assertEquals(access, authority.held.session.access)
            assertNull(authority.state)
            assertFalse(authority.opened)
            authority.typeExample(stale, "늦은 예문")
            authority.edit(stale, version, "늦은 편집")
            authority.type(stale, "늦은 입력")
            assertEquals("", authority.exampleText)
            assertEquals("", authority.input)
            authority.reopen(authority.held, true)
            authority.type(stale, "늦은 입력")
            assertEquals("", authority.input)
            authority.type(authority.held, "다른 계정 입력")
            authority.type(stale, "늦은 입력")
            assertEquals("다른 계정 입력", authority.input)
            authority.create(stale)
            runCurrent()
            assertEquals(1, old.keys.size)
            authority.create(authority.held)
            runCurrent()
            assertEquals(1, next.createPosts)
            assertEquals("감사합니다", authority.state?.body)
        }
    }

    @Test
    fun invalidationDropsLateAnswersAndKeepsAnInterruptedLoadQueued() = authorityTest {
        val gate = hold()
        val old = FakeSession()
        val next = FakeSession("user:2/device:1")
        val server = Server(old).apply { this.gate = gate }
        val authority = ready(server)
        server.session = next
        server.gate = null
        authority.invalidate()
        runCurrent()
        gate.complete(Unit)
        runCurrent()
        assertEquals(2, server.opens)
        assertEquals("user:2/device:1", authority.held.session.access)
        assertEquals(0, old.checks)
    }

    @Test
    fun invalidationFromAnotherThreadTakesEffectBeforeItReturns() = authorityTest {
        val session = FakeSession()
        val authority = drafted(Server(session))
        val old = authority.held
        val at = requireNotNull(authority.state).version
        thread { authority.invalidate() }.join()
        assertNull(authority.grant)
        assertNull(authority.state)
        authority.apply(old, at)
        runCurrent()
        assertEquals(0, session.applied)
    }

    @Test
    fun aBackgroundedCreationIsRetriedOnlyByTheUserWithTheSameKey() = authorityTest {
        val gate = hold()
        val session = FakeSession().apply { createGate = gate }
        val authority = drafted(Server(session))
        authority.enterBackground()
        gate.complete(Unit)
        runCurrent()
        authority.enterForeground()
        runCurrent()
        assertEquals(1, session.keys.size)
        assertNull(authority.state)
        assertNotNull(authority.requestNotice)
        authority.create(authority.held)
        runCurrent()
        assertEquals(2, session.keys.size)
        assertEquals(1, session.keys.toSet().size)
        assertEquals("감사합니다", authority.state?.body)
    }

    @Test
    fun anUnconfirmedCreationKeepsItsKeyUntilTheInputChanges() = authorityTest {
        val session = FakeSession().apply { created = PersonalDraftOutcome.Unconfirmed }
        val authority = drafted(Server(session))
        authority.create(authority.held)
        runCurrent()
        assertEquals(2, session.keys.size)
        assertEquals(1, session.keys.toSet().size)
        authority.type(authority.held, "다른 요청")
        authority.create(authority.held)
        runCurrent()
        assertEquals(2, session.keys.toSet().size)
    }

    @Test
    fun aRejectedSaveKeepsItsReasonOnlyWhenTheQueuedOpenSucceeds() = authorityTest {
        for (fails in listOf(false, true)) {
            val gate = hold()
            val session = FakeSession().apply { saveGate = gate }
            val server = Server(session)
            val authority = ready(server)
            authority.typeExample(authority.held, "감사 예문")
            authority.save(authority.held)
            runCurrent()
            repeat(2) { authority.receive(reconnected) }
            if (fails) server.result = ReplyStyleResult.Retry
            gate.complete(Unit)
            runCurrent()
            assertEquals(2, server.opens)
            assertEquals(1, session.saves)
            assertEquals("감사 예문", authority.exampleText)
            if (fails) {
                assertNull(authority.grant)
                assertNull(authority.exampleNotice)
                assertEquals("예문 설정을 확인하지 못했어요.", authority.loadFailure)
            } else {
                assertNotNull(authority.grant)
                assertEquals("예문을 저장하지 못했어요. 입력 내용을 확인하세요.", authority.exampleNotice)
            }
        }
    }

    @Test
    fun aSuccessfulSaveFromBeforeAReconnectDoesNotReopen() = authorityTest {
        val gate = hold()
        val fresh = hold()
        val session = FakeSession().apply { saveGate = gate }
        session.saved = ReplyStyleResult.Ready(session)
        val server = Server(session)
        val authority = ready(server)
        authority.typeExample(authority.held, "감사 예문")
        authority.save(authority.held)
        runCurrent()
        authority.receive(reconnected)
        server.gate = fresh
        gate.complete(Unit)
        runCurrent()
        assertNull(authority.grant)
        assertEquals(2, server.opens)
        fresh.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
        assertEquals("", authority.exampleText)
        assertEquals(1, session.saves)
    }

    @Test
    fun anUnconfirmedSaveIsCoveredAndNeverRepeated() = authorityTest {
        val session = FakeSession().apply { saved = ReplyStyleResult.Retry }
        val server = Server(session)
        val authority = ready(server)
        authority.typeExample(authority.held, "감사 예문")
        authority.save(authority.held)
        runCurrent()
        assertNull(authority.grant)
        assertEquals("예문 저장 결과를 확인하지 못했어요.", authority.loadFailure)
        assertEquals(1, server.opens)
        authority.retry()
        runCurrent()
        assertNotNull(authority.grant)
        assertEquals("감사 예문", authority.exampleText)
        assertEquals(1, session.saves)
    }

    @Test
    fun delayedEditsCannotOverwriteUndoExampleChangesOrRevocation() = authorityTest {
        val restores = listOf<(PersonalAuthority) -> Unit>(
            { it.undo(it.held, requireNotNull(it.state).version) },
            { it.receive(styleChanged) },
        )
        for (restore in restores) {
            val session = FakeSession()
            val authority = drafted(Server(session))
            val first = requireNotNull(authority.state).version
            authority.apply(authority.held, first)
            session.styled.complete(success)
            runCurrent()
            val applied = requireNotNull(authority.state).version
            val shown = authority.held
            restore(authority)
            authority.edit(shown, first, "늦은 편집")
            authority.edit(shown, applied, "늦은 편집")
            assertEquals("감사합니다", authority.state?.body)
            authority.edit(shown, requireNotNull(authority.state).version, "새 편집")
            authority.edit(shown, applied, "늦은 편집")
            assertEquals("새 편집", authority.state?.body)
            authority.invalidate()
            authority.edit(shown, applied, "늦은 편집")
            authority.type(shown, "늦은 입력")
            assertNull(authority.state)
            assertEquals("", authority.input)
            runCurrent()
        }
    }

    @Test
    fun continuousTypingKeepsEveryEditBeforeAndAfterRecomposition() = authorityTest {
        val authority = drafted(Server(FakeSession()))
        var rendered = requireNotNull(authority.state).version
        var text = "감사합니다"
        repeat(30) { index ->
            text += index % 10
            authority.edit(authority.held, rendered, text)
            assertEquals(text, authority.state?.body)
            if (index % 3 == 2) rendered = requireNotNull(authority.state).version
        }
    }

    @Test
    fun anEditFromANewerRenderRejectsDelayedEditsFromOlderRenders() = authorityTest {
        val authority = drafted(Server(FakeSession()))
        val first = requireNotNull(authority.state).version
        authority.edit(authority.held, first, "첫 편집")
        val second = requireNotNull(authority.state).version
        authority.edit(authority.held, first, "첫 편집 계속")
        assertEquals("첫 편집 계속", authority.state?.body)
        authority.edit(authority.held, second, "둘째 편집")
        authority.edit(authority.held, first, "늦은 편집")
        assertEquals("둘째 편집", authority.state?.body)
        authority.edit(authority.held, second, "둘째 편집 계속")
        assertEquals("둘째 편집 계속", authority.state?.body)
    }

    @Test
    fun anUnchangedEditFromANewerRenderAlsoRejectsOlderRenders() = authorityTest {
        val authority = drafted(Server(FakeSession()))
        val first = requireNotNull(authority.state).version
        authority.edit(authority.held, first, "첫 편집")
        val second = requireNotNull(authority.state).version
        authority.edit(authority.held, second, "첫 편집")
        authority.edit(authority.held, first, "늦은 편집")
        assertEquals("첫 편집", authority.state?.body)
        authority.edit(authority.held, second, "새 편집")
        assertEquals("새 편집", authority.state?.body)
    }

    @Test
    fun aCallbackFromAClosedEditorCannotFillTheReopenedOne() = authorityTest {
        val authority = composing(Server(FakeSession()))
        val old = authority.held
        authority.reopen(old, false)
        authority.reopen(authority.held, true)
        authority.type(old, "늦은 입력")
        assertEquals("", authority.input)
        val shown = authority.held
        authority.type(shown, "새")
        authority.type(shown, "새 입력")
        authority.type(old, "늦은 입력")
        authority.reopen(old, true)
        assertEquals("새 입력", authority.input)
    }

    @Test
    fun hiddenTypingIsKeptUntilTheNewGrantStartsEditing() = authorityTest {
        val covers = listOf<(PersonalAuthority) -> Unit>(
            { it.receive(reconnected) },
            { it.enterBackground(); it.enterForeground() },
        )
        for (cover in covers) {
            val authority = composing(Server(FakeSession()))
            val old = authority.held
            cover(authority)
            authority.type(old, "숨은 입력")
            authority.typeExample(old, "숨은 예문")
            runCurrent()
            assertEquals("숨은 입력", authority.input)
            assertEquals("숨은 예문", authority.exampleText)
            authority.type(old, "이어 쓴 입력")
            authority.typeExample(old, "이어 쓴 예문")
            assertEquals("이어 쓴 입력", authority.input)
            assertEquals("이어 쓴 예문", authority.exampleText)
            authority.type(authority.held, "새 입력")
            authority.typeExample(authority.held, "새 예문")
            authority.type(old, "늦은 입력")
            authority.typeExample(old, "늦은 예문")
            assertEquals("새 입력", authority.input)
            assertEquals("새 예문", authority.exampleText)
        }
    }

    @Test
    fun aDraftEditFromBeforeARefreshCannotOverwriteNewerWork() = authorityTest {
        val session = FakeSession()
        val authority = drafted(Server(session))
        val old = authority.held
        val at = requireNotNull(authority.state).version
        authority.receive(reconnected)
        runCurrent()
        authority.apply(authority.held, at)
        runCurrent()
        authority.edit(old, at, "늦은 편집")
        assertEquals(PersonalDraftPhase.PENDING, authority.state?.phase)
        authority.edit(authority.held, at, "새 편집")
        authority.edit(old, at, "늦은 편집")
        assertEquals("새 편집", authority.state?.body)
        assertEquals(1, session.stylePosts)
        session.styled.complete(success)
        runCurrent()
        assertEquals("새 편집", authority.state?.body)
        assertEquals(PersonalDraftPhase.CLOSED, authority.state?.phase)
        assertNull(authority.pendingApply)
    }

    @Test
    fun aSavedExampleCannotBeRestoredByAnOldCallback() = authorityTest {
        val session = FakeSession()
        session.saved = ReplyStyleResult.Ready(session)
        val authority = ready(Server(session))
        val old = authority.held
        authority.typeExample(old, "감사 예문")
        authority.save(old)
        runCurrent()
        assertEquals("", authority.exampleText)
        authority.typeExample(old, "감사 예문")
        assertEquals("", authority.exampleText)
        authority.save(old)
        runCurrent()
        assertEquals(1, session.saves)
        authority.typeExample(authority.held, "새 예문")
        assertEquals("새 예문", authority.exampleText)
    }

    @Test
    fun aRefreshDuringTheOwnerCheckWithholdsExampleWrites() = authorityTest {
        val refreshes = listOf<(PersonalAuthority) -> Unit>(
            { it.receive(reconnected) },
            { it.receive(styleChanged) },
            { it.enterBackground(); it.enterForeground() },
        )
        val writes = listOf<(PersonalAuthority) -> Unit>(
            { it.save(it.held) },
            { it.revokeExamples(it.held) },
        )
        for (refresh in refreshes) {
            for (write in writes) {
                val gate = hold()
                val session = FakeSession().apply { writeCheckGate = gate }
                val server = Server(session)
                val authority = ready(server)
                authority.typeExample(authority.held, "감사 예문")
                write(authority)
                runCurrent()
                refresh(authority)
                gate.complete(Unit)
                runCurrent()
                assertEquals(0, session.saves)
                assertEquals(0, session.revokes)
                assertEquals(2, server.opens)
                assertNotNull(authority.grant)
                assertNull(authority.loadFailure)
                assertEquals("감사 예문", authority.exampleText)
                assertEquals(
                    "접근 권한을 다시 확인하느라 요청을 보내지 않았어요. 다시 시도해 주세요.",
                    authority.exampleNotice,
                )
            }
        }
    }

    @Test
    fun aStyleChangeDuringTheOwnerCheckWithholdsCreation() = authorityTest {
        val gate = hold()
        val session = FakeSession().apply { createGate = gate }
        val authority = drafted(Server(session))
        authority.receive(styleChanged)
        gate.complete(Unit)
        runCurrent()
        assertEquals(0, session.createPosts)
        assertEquals("감사 인사", authority.input)
        assertNotNull(authority.grant)
    }

    @Test
    fun aWithheldRetryKeepsTheKeyOfAnUnconfirmedCreation() = authorityTest {
        val gate = hold()
        val session = FakeSession().apply { created = PersonalDraftOutcome.Unconfirmed }
        val authority = drafted(Server(session))
        session.createGate = gate
        authority.create(authority.held)
        runCurrent()
        authority.receive(reconnected)
        gate.complete(Unit)
        runCurrent()
        assertEquals(1, session.createPosts)
        authority.create(authority.held)
        runCurrent()
        assertEquals(2, session.createPosts)
        assertEquals(3, session.keys.size)
        assertEquals(1, session.keys.toSet().size)
    }

    @Test
    fun aStaleCancelCannotStopALaterApply() = authorityTest {
        val session = FakeSession()
        val authority = applying(Server(session))
        val first = requireNotNull(authority.pendingApply)
        session.styled.complete(PersonalDraftOutcome.Unconfirmed)
        runCurrent()
        assertNull(authority.pendingApply)
        session.styled = hold(PersonalDraftOutcome.Unconfirmed)
        authority.apply(authority.held, requireNotNull(authority.state).version)
        runCurrent()
        authority.cancelApply(first)
        assertEquals(PersonalDraftPhase.PENDING, authority.state?.phase)
        val second = requireNotNull(authority.pendingApply)
        authority.reopen(authority.held, true)
        authority.type(authority.held, "다음 요청")
        authority.create(authority.held)
        runCurrent()
        authority.apply(authority.held, requireNotNull(authority.state).version)
        authority.cancelApply(second)
        assertEquals(PersonalDraftPhase.PENDING, authority.state?.phase)
        session.styled.complete(success)
        runCurrent()
        assertEquals("고맙습니다", authority.state?.body)
    }

    @Test
    fun capabilityChangedDiscardsImmediatelyBeforeSnapshotSettlesAndDropsLateResponses() = authorityTest {
        val session = FakeSession()
        val server = Server(session)
        val authority = applying(server)
        authority.typeExample(authority.held, "임시 예문")
        val oldGrant = authority.held
        val oldVersion = requireNotNull(authority.state).version
        val snapshotGate = hold()
        server.gate = snapshotGate
        server.result = ReplyStyleResult.Denied

        authority.receive(DeskRealtimeEvent.PersonalCapabilityChanged(1766000000000L))

        assertNull(authority.grant)
        assertNull(authority.state)
        assertNull(authority.pendingApply)
        assertFalse(authority.opened)
        assertEquals("", authority.input)
        assertEquals("", authority.exampleText)
        assertNull(authority.exampleNotice)
        assertNull(authority.loadFailure)

        session.styled.complete(success)
        authority.type(oldGrant, "늦은 입력")
        authority.typeExample(oldGrant, "늦은 예문")
        authority.edit(oldGrant, oldVersion, "늦은 편집")
        runCurrent()
        assertNull(authority.grant)
        assertNull(authority.state)
        assertEquals("", authority.input)
        assertEquals("", authority.exampleText)
        assertEquals(2, server.opens)

        snapshotGate.complete(Unit)
        runCurrent()
        assertNull(authority.grant)
        assertNull(authority.state)
        assertTrue(authority.unavailable)
    }

    @Test
    fun capabilityChangedStaysBlockedOnRefetchFailureAndReopensOnlyAfterContextRecheck() = authorityTest {
        val session = FakeSession()
        val server = Server(session)
        val authority = drafted(server)
        authority.typeExample(authority.held, "기존 예문")

        server.result = ReplyStyleResult.Retry
        authority.receive(DeskRealtimeEvent.PersonalCapabilityChanged(1L))
        runCurrent()
        assertNull(authority.grant)
        assertNull(authority.state)
        assertFalse(authority.opened)
        assertEquals("", authority.exampleText)
        assertNotNull(authority.loadFailure)

        val contextGate = hold()
        server.result = null
        session.checkGate = contextGate
        authority.receive(DeskRealtimeEvent.PersonalCapabilityChanged(2L))
        runCurrent()
        assertNull(authority.grant)
        assertNull(authority.state)
        assertEquals("", authority.exampleText)

        contextGate.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
        assertNull(authority.state)
        assertFalse(authority.opened)
        assertEquals("", authority.exampleText)
    }

    @Test
    fun disconnectDiscardsImmediatelyAndStaysBlockedUntilReconnectReverifies() = authorityTest {
        val session = FakeSession()
        val server = Server(session)
        val authority = applying(server)
        authority.typeExample(authority.held, "임시 예문")
        val opensBeforeDisconnect = server.opens

        authority.receive(DeskRealtimeEvent.Disconnected("ws_closed", 1L))
        assertNull(authority.grant)
        assertNull(authority.state)
        assertNull(authority.pendingApply)
        assertFalse(authority.opened)
        assertEquals("", authority.input)
        assertEquals("", authority.exampleText)
        assertTrue(authority.unavailable)
        assertEquals(opensBeforeDisconnect, server.opens)

        session.styled.complete(success)
        runCurrent()
        assertNull(authority.grant)
        assertNull(authority.state)
        assertEquals(opensBeforeDisconnect, server.opens)

        authority.enterBackground()
        authority.enterForeground()
        authority.retry()
        runCurrent()
        assertNull(authority.grant)
        assertTrue(authority.unavailable)
        assertEquals(opensBeforeDisconnect, server.opens)

        val checkGate = hold()
        session.checkGate = checkGate
        authority.receive(reconnected)
        runCurrent()
        assertNull(authority.grant)
        assertEquals(opensBeforeDisconnect + 1, server.opens)

        checkGate.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
        assertNull(authority.state)
        assertFalse(authority.opened)
        assertEquals("", authority.exampleText)
    }

    @Test
    fun aResyncOnTheSameConnectionKeepsTypingButBlocksActionsUntilTheNewGrant() = authorityTest {
        val session = FakeSession()
        val server = Server(session)
        val authority = drafted(server)
        val old = authority.held
        server.gate = hold()
        authority.receive(resynced)
        runCurrent()
        assertTrue(authority.grant === old)
        assertFalse(authority.writable)
        authority.typeExample(old, "이어 쓴 예문")
        authority.apply(old, requireNotNull(authority.state).version)
        authority.save(old)
        authority.revokeExamples(old)
        runCurrent()
        assertEquals("이어 쓴 예문", authority.exampleText)
        assertEquals(0, session.applied)
        assertEquals(0, session.saves)
        assertEquals(0, session.revokes)
        server.gate?.complete(Unit)
        runCurrent()
        assertFalse(authority.held === old)
        assertTrue(authority.writable)
        assertEquals("이어 쓴 예문", authority.exampleText)
    }

    @Test
    fun aResyncOnTheSameConnectionStillClosesOnDenialAndFailure() = authorityTest {
        val refusals = listOf<(Server) -> Unit>(
            { it.result = ReplyStyleResult.Denied },
            { it.session.examples = PersonalDraftOutcome.Denied },
        )
        for (refuse in refusals) {
            val server = Server(FakeSession())
            val authority = drafted(server)
            authority.typeExample(authority.held, "예문")
            refuse(server)
            authority.receive(resynced)
            runCurrent()
            assertNull(authority.grant)
            assertNull(authority.state)
            assertEquals("", authority.exampleText)
        }
        val server = Server(FakeSession())
        val authority = drafted(server)
        server.failure = IOException()
        authority.receive(resynced)
        runCurrent()
        assertNull(authority.grant)
        assertNotNull(authority.loadFailure)
    }

    @Test
    fun aResyncAfterALostConnectionStaysCoveredUntilReverified() = authorityTest {
        val server = Server(FakeSession())
        val authority = drafted(server)
        authority.receive(DeskRealtimeEvent.Disconnected("ws_closed", 1L))
        server.gate = hold()
        authority.receive(resynced)
        runCurrent()
        assertNull(authority.grant)
        server.gate?.complete(Unit)
        runCurrent()
        assertNotNull(authority.grant)
    }
}
