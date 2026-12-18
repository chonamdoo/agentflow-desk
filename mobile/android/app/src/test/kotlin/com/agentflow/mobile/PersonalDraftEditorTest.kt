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
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PersonalDraftEditorTest {
    private class FakeSession : ReplyStyleSession {
        override val count = 1
        val keys = mutableListOf<String>()
        var applied = 0
        var created: PersonalDraftOutcome<PersonalDraftSource> =
            PersonalDraftOutcome.Success(PersonalDraftSource("r:1", "감사합니다", Unit))
        var styled = CompletableDeferred<PersonalDraftOutcome<StyledPersonalDraft>>()
        var examples: PersonalDraftOutcome<List<String>> = PersonalDraftOutcome.Success(listOf("e1"))

        override suspend fun save(text: String) = ReplyStyleResult.Retry
        override suspend fun revoke() = ReplyStyleResult.Retry
        override suspend fun createDraft(key: String, input: String): PersonalDraftOutcome<PersonalDraftSource> {
            keys += key
            return created
        }
        override suspend fun applyStyle(draft: PersonalDraftSource): PersonalDraftOutcome<StyledPersonalDraft> {
            applied += 1
            return styled.await()
        }
        override suspend fun checkExamples() = examples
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
        editor.edit(at.source, "직접")
        editor.edit(at.source, "직접 고친 글")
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
