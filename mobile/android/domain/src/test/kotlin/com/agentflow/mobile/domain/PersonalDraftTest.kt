package com.agentflow.mobile.domain

import com.agentflow.mobile.domain.repository.PersonalDraftNotice
import com.agentflow.mobile.domain.repository.PersonalDraftOutcome
import com.agentflow.mobile.domain.repository.PersonalDraftPhase
import com.agentflow.mobile.domain.repository.PersonalDraftRequest
import com.agentflow.mobile.domain.repository.PersonalDraftSource
import com.agentflow.mobile.domain.repository.PersonalDraftState
import com.agentflow.mobile.domain.repository.StyledPersonalDraft
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertSame
import org.junit.Test

class PersonalDraftTest {
    private val original = "목요일 오후 2시에 뵙겠습니다\r\n"
    private val styled = PersonalDraftOutcome.Success(StyledPersonalDraft("좋아요, 목요일 오후 2시에 뵐게요!", listOf("e1")))

    private fun ready() = PersonalDraftState(PersonalDraftSource("r:1", original, Unit))
    private fun pending() = ready().let { it.start(it.version) }
    private fun applied() = pending().let { it.finish(it.version, styled) }

    @Test
    fun applyRunsOnceAndUndoRestoresTheOriginalBytes() {
        val applied = applied()
        assertEquals(styled.value.body, applied.body)
        val restored = applied.undo(applied.version)
        assertEquals(original, restored.body)
        assertEquals(PersonalDraftPhase.CLOSED, restored.phase)
        assertSame(restored, restored.start(restored.version))
        assertSame(restored, restored.finish(restored.version, styled))
    }

    @Test
    fun editsSurviveLateRepliesUndoAndExampleChanges() {
        val pending = pending()
        val edited = pending.edit(pending.version, "직접 고친 글")
        assertSame(edited, edited.finish(pending.version, styled))
        val applied = applied()
        val changed = applied.edit(applied.version, "적용 뒤 고친 글")
        assertSame(changed, changed.undo(applied.version))
        assertSame(changed, changed.undo(changed.version))
        assertSame(changed, changed.examplesChanged())
        assertSame(changed, changed.edit(applied.version, "늦은 편집"))
    }

    @Test
    fun anotherDraftWithTheSameRequestIdRejectsTheOldReply() {
        val current = pending()
        assertSame(current, current.finish(pending().version, styled))
    }

    @Test
    fun cancellationAndExampleChangesRejectPendingReplies() {
        for (closed in listOf(pending().cancel(), pending().examplesChanged())) {
            assertEquals(original, closed.body)
            assertSame(closed, closed.finish(closed.version, styled))
            assertSame(closed, closed.start(closed.version))
        }
        assertEquals(original, applied().examplesChanged().body)
    }

    @Test
    fun recheckKeepsOnlyAResultMadeFromTheSameExamples() {
        val applied = applied()
        assertSame(applied, applied.rechecked(applied.version, PersonalDraftOutcome.Success(listOf("e1"))))
        assertEquals(
            PersonalDraftNotice.EXAMPLES_CHANGED,
            applied.rechecked(applied.version, PersonalDraftOutcome.Success(listOf("e2"))).notice,
        )
        val failed = applied.rechecked(applied.version, PersonalDraftOutcome.Unconfirmed)
        assertEquals(original, failed.body)
        assertEquals(PersonalDraftNotice.RECHECK_FAILED, failed.notice)
    }

    @Test
    fun onlyUnconfirmedOrPrereservationFailuresAllowRetry() {
        val cases = mapOf(
            PersonalDraftOutcome.Unconfirmed to PersonalDraftPhase.READY,
            PersonalDraftOutcome.Refused("style_pending") to PersonalDraftPhase.READY,
            PersonalDraftOutcome.Refused("style_unavailable") to PersonalDraftPhase.READY,
            PersonalDraftOutcome.Refused("style_changed") to PersonalDraftPhase.CLOSED,
            PersonalDraftOutcome.Refused("style_facts_unverified") to PersonalDraftPhase.CLOSED,
            PersonalDraftOutcome.Refused("draft_expired") to PersonalDraftPhase.CLOSED,
            PersonalDraftOutcome.InvalidReply to PersonalDraftPhase.CLOSED,
        )
        for ((outcome, phase) in cases) {
            val state = pending().let { it.finish(it.version, outcome) }
            assertEquals(phase, state.phase)
            assertEquals(original, state.body)
        }
    }

    @Test
    fun unconfirmedRequestsReuseTheirKeyUntilInputChanges() {
        var next = 0
        val request = PersonalDraftRequest { "key-${next++}" }
        val key = request.keyFor("감사 인사")
        request.settled(PersonalDraftOutcome.Unconfirmed)
        assertEquals(key, request.keyFor("감사 인사"))
        val changed = request.keyFor("다른 요청")
        assertNotEquals(key, changed)
        request.settled(PersonalDraftOutcome.Refused("draft_failed"))
        assertNotEquals(changed, request.keyFor("다른 요청"))
    }
}
