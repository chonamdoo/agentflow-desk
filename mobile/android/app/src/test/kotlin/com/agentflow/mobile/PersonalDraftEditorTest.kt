package com.agentflow.mobile

import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftPhase
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.ReplyStyleResult
import com.agentflow.mobile.domain.repository.ReplyStyleSession
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import com.agentflow.mobile.ui.screens.PersonalDraftEditor
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PersonalDraftEditorTest {
    private class FakeSession(override val access: Any = "user:1/device:1") : ReplyStyleSession {
        override val count = 1
        val keys = mutableListOf<String>()
        var applied = 0
        var posts = 0
        var accessCheck: CompletableDeferred<Unit>? = null
        var examplesCheck: CompletableDeferred<Unit>? = null
        var created: PersonalDraftOutcome<PersonalDraftSource> =
            PersonalDraftOutcome.Success(PersonalDraftSource("r:1", "감사합니다", access))
        var styled = CompletableDeferred<PersonalDraftOutcome<StyledPersonalDraft>>()
        var examples: PersonalDraftOutcome<List<String>> = PersonalDraftOutcome.Success(listOf("e1"))

        override suspend fun save(text: String) = ReplyStyleResult.Retry
        override suspend fun revoke() = ReplyStyleResult.Retry
        override suspend fun createDraft(key: String, input: String): PersonalDraftOutcome<PersonalDraftSource> {
            keys += key
            return created
        }
        override suspend fun applyStyle(
            draft: PersonalDraftSource,
            isCurrent: () -> Boolean,
        ): PersonalDraftOutcome<StyledPersonalDraft> {
            applied += 1
            withContext(NonCancellable) { accessCheck?.await() }
            if (!isCurrent()) return PersonalDraftOutcome.Refused("style_changed")
            posts += 1
            return styled.await()
        }
        override suspend fun checkExamples(): PersonalDraftOutcome<List<String>> {
            val outcome = examples
            withContext(NonCancellable) { examplesCheck?.await() }
            return outcome
        }
    }

    private val success = PersonalDraftOutcome.Success(StyledPersonalDraft("고맙습니다", listOf("e1")))

    private fun TestScope.opened(session: FakeSession, onDenied: () -> Unit = {}): PersonalDraftEditor {
        val editor = PersonalDraftEditor(this, onDenied)
        editor.reopen(true)
        editor.type("감사 인사")
        assertTrue(session.keys.isEmpty())
        editor.create(session)
        runCurrent()
        return editor
    }

    @Test
    fun onlyTheApplyActionRequestsAStyleAndUndoRestoresTheDraft() = runTest {
        val session = FakeSession()
        val editor = opened(session)
        assertEquals("감사합니다", editor.state?.body)
        assertEquals(0, session.applied)
        val at = requireNotNull(editor.state).version
        editor.apply(session, at)
        editor.apply(session, at)
        session.styled.complete(success)
        runCurrent()
        assertEquals(1, session.applied)
        assertEquals("고맙습니다", editor.state?.body)
        editor.undo(requireNotNull(editor.state).version)
        assertEquals("감사합니다", editor.state?.body)
    }

    @Test
    fun consecutiveEditsAreKeptAndLateRepliesAreIgnored() = runTest {
        val session = FakeSession()
        val editor = opened(session)
        val at = requireNotNull(editor.state).version
        editor.apply(session, at)
        runCurrent()
        editor.edit(at, "직접")
        editor.edit(at, "직접 고친 글")
        session.styled.complete(success)
        runCurrent()
        assertEquals("직접 고친 글", editor.state?.body)
        assertEquals(PersonalDraftPhase.CLOSED, editor.state?.phase)
    }

    @Test
    fun leavingTheAppCancelsApplyAndHidesTheDraftUntilAccessIsChecked() = runTest {
        val session = FakeSession()
        val editor = opened(session)
        editor.apply(session, requireNotNull(editor.state).version)
        runCurrent()
        editor.hide()
        session.styled.complete(success)
        runCurrent()
        assertFalse(editor.confirmed)
        assertEquals("감사합니다", editor.state?.body)
        editor.recheck(session)
        runCurrent()
        assertTrue(editor.confirmed)
    }

    @Test
    fun deniedAccessClearsTheDraftAndUndoCopy() = runTest {
        val session = FakeSession()
        var denied = 0
        val editor = opened(session) { denied += 1 }
        editor.apply(session, requireNotNull(editor.state).version)
        session.styled.complete(success)
        runCurrent()
        session.examples = PersonalDraftOutcome.Denied
        editor.recheck(session)
        runCurrent()
        assertNull(editor.state)
        assertFalse(editor.opened)
        assertEquals(1, denied)
    }

    @Test
    fun aHiddenDraftStaysHiddenUntilARecheckSucceeds() = runTest {
        val session = FakeSession()
        val editor = opened(session)
        editor.hide()
        for (failure in listOf(PersonalDraftOutcome.Unconfirmed, PersonalDraftOutcome.InvalidReply)) {
            session.examples = failure
            editor.recheck(session)
            runCurrent()
            assertFalse(editor.confirmed)
            assertTrue(editor.recheckFailed)
        }
        session.examples = PersonalDraftOutcome.Success(listOf("e1"))
        editor.recheck(session)
        runCurrent()
        assertTrue(editor.confirmed)
        assertFalse(editor.recheckFailed)
    }

    @Test
    fun hidingInvalidatesRechecksAndTheBackgroundCannotStartOne() = runTest {
        val session = FakeSession()
        val editor = opened(session)
        val late = CompletableDeferred<Unit>()
        session.examplesCheck = late
        editor.hide()
        editor.recheck(session)
        runCurrent()
        editor.enterBackground()
        late.complete(Unit)
        runCurrent()
        assertFalse(editor.confirmed)
        editor.recheck(session)
        runCurrent()
        assertFalse(editor.confirmed)
        editor.enterForeground()
        editor.recheck(session)
        runCurrent()
        assertTrue(editor.confirmed)
    }

    @Test
    fun aHiddenComposerKeepsItsInputUntilARecheckSucceeds() = runTest {
        val session = FakeSession()
        val editor = PersonalDraftEditor(this) {}
        editor.reopen(true)
        editor.type("감사 인사")
        editor.hide()
        assertFalse(editor.confirmed)
        editor.create(session)
        runCurrent()
        assertTrue(session.keys.isEmpty())
        session.examples = PersonalDraftOutcome.Unconfirmed
        editor.recheck(session)
        runCurrent()
        assertFalse(editor.confirmed)
        assertTrue(editor.recheckFailed)
        session.examples = PersonalDraftOutcome.Success(listOf("e1"))
        editor.recheck(session)
        runCurrent()
        assertTrue(editor.confirmed)
        assertFalse(editor.recheckFailed)
        assertEquals("감사 인사", editor.input)
    }

    @Test
    fun aReloadUncoversTheComposerOnlyInTheForegroundAndForTheSameIdentity() = runTest {
        val session = FakeSession()
        val editor = PersonalDraftEditor(this) {}
        editor.bind(session)
        editor.reopen(true)
        editor.type("감사 인사")
        editor.enterBackground()
        editor.reloaded(session)
        assertFalse(editor.confirmed)
        editor.enterForeground()
        assertFalse(editor.confirmed)
        editor.reloaded(FakeSession("user:2/device:1"))
        assertFalse(editor.confirmed)
        editor.reloaded(session)
        assertTrue(editor.confirmed)
        assertEquals("감사 인사", editor.input)
    }

    @Test
    fun deniedAccessClearsAHiddenComposer() = runTest {
        val session = FakeSession().apply { examples = PersonalDraftOutcome.Denied }
        var denied = 0
        val editor = PersonalDraftEditor(this) { denied += 1 }
        editor.reopen(true)
        editor.type("감사 인사")
        editor.hide()
        editor.recheck(session)
        runCurrent()
        assertFalse(editor.opened)
        assertEquals("", editor.input)
        assertEquals(1, denied)
    }

    @Test
    fun hidingInvalidatesALateComposerRecheck() = runTest {
        val late = CompletableDeferred<Unit>()
        val session = FakeSession().apply { examplesCheck = late }
        val editor = PersonalDraftEditor(this) {}
        editor.reopen(true)
        editor.hide()
        editor.recheck(session)
        runCurrent()
        editor.hide()
        late.complete(Unit)
        runCurrent()
        assertFalse(editor.confirmed)
    }

    @Test
    fun anotherIdentityClearsTheEditorAndOldSessionsCannotAct() = runTest {
        for (access in listOf("user:2/device:1", "user:1/device:2")) {
            val old = FakeSession()
            val next = FakeSession(access)
            val editor = opened(old)
            val at = requireNotNull(editor.state).version
            editor.apply(next, at)
            runCurrent()
            assertEquals(0, next.posts)
            editor.bind(FakeSession())
            assertEquals("감사합니다", editor.state?.body)
            editor.apply(old, at)
            runCurrent()
            editor.bind(next)
            old.styled.complete(success)
            runCurrent()
            assertNull(editor.state)
            assertFalse(editor.opened)
            editor.reopen(true)
            editor.type("다른 계정 입력")
            editor.create(old)
            runCurrent()
            assertEquals(1, old.keys.size)
            assertNull(editor.state)
            editor.create(next)
            runCurrent()
            assertEquals(1, next.keys.size)
            assertEquals("감사합니다", editor.state?.body)
        }
    }

    @Test
    fun changesDuringTheAccessCheckPreventTheStyleRequest() = runTest {
        val changes = listOf<(PersonalDraftEditor) -> Unit>(
            { it.edit(requireNotNull(it.state).version, "직접 고친 글") },
            { it.examplesChanged() },
            { it.beginExamplesChange() },
            { it.cancelApply() },
            { it.enterBackground() },
            { it.revoke() },
        )
        for (change in changes) {
            val session = FakeSession().apply { accessCheck = CompletableDeferred() }
            val editor = opened(session)
            editor.apply(session, requireNotNull(editor.state).version)
            runCurrent()
            assertEquals(1, session.applied)
            change(editor)
            session.accessCheck?.complete(Unit)
            session.styled.complete(success)
            runCurrent()
            assertEquals(0, session.posts)
            editor.state?.let {
                assertEquals(PersonalDraftPhase.CLOSED, it.phase)
                editor.apply(session, it.version)
            }
            runCurrent()
            assertEquals(1, session.applied)
        }
    }

    @Test
    fun applyWaitsForAnExampleChangeToFinish() = runTest {
        val session = FakeSession()
        val editor = opened(session)
        val at = requireNotNull(editor.state).version
        editor.beginExamplesChange()
        editor.apply(session, at)
        runCurrent()
        assertEquals(0, session.applied)
        editor.endExamplesChange()
        editor.apply(session, at)
        session.styled.complete(success)
        runCurrent()
        assertEquals(1, session.posts)
        assertEquals("고맙습니다", editor.state?.body)
    }

    @Test
    fun delayedEditsCannotOverwriteUndoExampleChangesOrRevocation() = runTest {
        val restores = listOf<(PersonalDraftEditor) -> Unit>(
            { it.undo(requireNotNull(it.state).version) },
            { it.examplesChanged() },
        )
        for (restore in restores) {
            val session = FakeSession()
            val editor = opened(session)
            val first = requireNotNull(editor.state).version
            editor.apply(session, first)
            session.styled.complete(success)
            runCurrent()
            val applied = requireNotNull(editor.state).version
            restore(editor)
            editor.edit(first, "늦은 편집")
            editor.edit(applied, "늦은 편집")
            assertEquals("감사합니다", editor.state?.body)
            editor.edit(requireNotNull(editor.state).version, "새 편집")
            editor.edit(applied, "늦은 편집")
            assertEquals("새 편집", editor.state?.body)
            editor.revoke()
            editor.edit(applied, "늦은 편집")
            editor.type("늦은 입력")
            assertNull(editor.state)
            assertEquals("", editor.input)
        }
    }

    @Test
    fun continuousTypingKeepsEveryEditBeforeAndAfterRecomposition() = runTest {
        val editor = opened(FakeSession())
        var rendered = requireNotNull(editor.state).version
        var text = "감사합니다"
        repeat(30) { index ->
            text += index % 10
            editor.edit(rendered, text)
            assertEquals(text, editor.state?.body)
            if (index % 3 == 2) rendered = requireNotNull(editor.state).version
        }
    }

    @Test
    fun anEditFromANewerRenderRejectsDelayedEditsFromOlderRenders() = runTest {
        val editor = opened(FakeSession())
        val first = requireNotNull(editor.state).version
        editor.edit(first, "첫 편집")
        val second = requireNotNull(editor.state).version
        editor.edit(first, "첫 편집 계속")
        assertEquals("첫 편집 계속", editor.state?.body)
        editor.edit(second, "둘째 편집")
        editor.edit(first, "늦은 편집")
        assertEquals("둘째 편집", editor.state?.body)
        editor.edit(second, "둘째 편집 계속")
        assertEquals("둘째 편집 계속", editor.state?.body)
    }

    @Test
    fun anUnchangedEditFromANewerRenderAlsoRejectsOlderRenders() = runTest {
        val editor = opened(FakeSession())
        val first = requireNotNull(editor.state).version
        editor.edit(first, "첫 편집")
        val second = requireNotNull(editor.state).version
        editor.edit(second, "첫 편집")
        editor.edit(first, "늦은 편집")
        assertEquals("첫 편집", editor.state?.body)
        editor.edit(second, "새 편집")
        assertEquals("새 편집", editor.state?.body)
    }

    @Test
    fun anUnconfirmedCreationRetriesWithTheSameKey() = runTest {
        val session = FakeSession().apply { created = PersonalDraftOutcome.Unconfirmed }
        val editor = opened(session)
        assertEquals("감사 인사", editor.input)
        editor.create(session)
        runCurrent()
        assertEquals(2, session.keys.size)
        assertEquals(1, session.keys.toSet().size)
        editor.type("다른 요청")
        editor.create(session)
        runCurrent()
        assertEquals(2, session.keys.toSet().size)
    }
}
