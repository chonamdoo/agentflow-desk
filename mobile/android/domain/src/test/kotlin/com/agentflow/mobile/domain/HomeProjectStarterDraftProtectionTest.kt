package com.agentflow.mobile.domain

import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ChatAttachmentDraft
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult
import com.agentflow.mobile.core.model.GenUiPayload
import com.agentflow.mobile.core.model.GenUiSelectOption
import com.agentflow.mobile.core.model.ProjectSessionDetail
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.ComposerDraftProtection
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.mvi.HomeDraftTargetKey
import com.agentflow.mobile.domain.mvi.StarterDraftApplyMode
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeProjectStarterDraftProtectionTest {

    private fun sampleAttachment(id: String = "att-1", name: String = "memo.txt") = ChatAttachmentDraft(
        id = id,
        name = name,
        mimeType = "text/plain",
        dataBase64 = "aGVsbG8=",
        sizeBytes = 5L,
    )

    @Test
    fun appendPreservesLeadingTrailingWhitespaceAndLineBreaksWithSingleNewlineAndCursorAtEnd() {
        val existing = "  첫 줄 초안\n둘째 줄 초안  "
        val prompt = "해야 할 일을 정리해 주세요."
        val attachment = sampleAttachment()

        val result = ComposerDraftProtection.applyStarter(
            existingText = existing,
            existingAttachments = listOf(attachment),
            prompt = prompt,
            mode = StarterDraftApplyMode.APPEND,
        )

        val expected = "  첫 줄 초안\n둘째 줄 초안  \n해야 할 일을 정리해 주세요."
        assertEquals(expected, result.text)
        assertEquals(expected.length, result.cursorPosition)
        assertEquals(listOf(attachment), result.attachments)
        assertEquals(existing, result.previousSnapshot.text)
        assertEquals(listOf(attachment), result.previousSnapshot.attachments)
    }

    @Test
    fun appendWithOnlyAttachmentsInsertsPromptWithoutLeadingNewlineAndPreservesAttachments() {
        val attachment = sampleAttachment("att-2", "photo.png")

        val result = ComposerDraftProtection.applyStarter(
            existingText = "",
            existingAttachments = listOf(attachment),
            prompt = "사진 내용을 요약해 주세요.",
            mode = StarterDraftApplyMode.APPEND,
        )

        assertEquals("사진 내용을 요약해 주세요.", result.text)
        assertEquals("사진 내용을 요약해 주세요.".length, result.cursorPosition)
        assertEquals(listOf(attachment), result.attachments)
        assertEquals("", result.previousSnapshot.text)
        assertEquals(listOf(attachment), result.previousSnapshot.attachments)
    }

    @Test
    fun overwriteReplacesTextPreservesAttachmentsAndSupportsUndoRestoringBoth() {
        val att1 = sampleAttachment("att-1", "a.txt")
        val att2 = sampleAttachment("att-2", "b.md")
        val initial = BriefingReducer.addAttachment(
            BriefingReducer.addAttachment(
                BriefingReducer.edit(BriefingUiState(sessionId = "sess-home"), "  기존 메모\n계속  "),
                att1,
            ),
            att2,
        )

        val overwritten = BriefingReducer.applyStarter(
            state = initial,
            prompt = "새 예시 문장입니다.",
            mode = StarterDraftApplyMode.OVERWRITE,
        )
        assertEquals("새 예시 문장입니다.", overwritten.input)
        assertEquals(listOf(att1, att2), overwritten.attachments)
        assertNotNull(overwritten.activeUndoSnapshot)
        assertEquals(initial.cursorToEndRevision + 1, overwritten.cursorToEndRevision)

        val restored = BriefingReducer.undoStarter(overwritten)
        assertEquals("  기존 메모\n계속  ", restored.input)
        assertEquals(listOf(att1, att2), restored.attachments)
        assertNull(restored.activeUndoSnapshot)
        assertEquals(overwritten.cursorToEndRevision + 1, restored.cursorToEndRevision)
    }

    @Test
    fun undoStarterPreservesAttachmentsAddedAfterStarterApply() {
        val attExisting = sampleAttachment("att-1", "before.txt")
        val attAddedAfter = sampleAttachment("att-2", "after.png")
        val initial = BriefingReducer.addAttachment(
            BriefingReducer.edit(BriefingUiState(sessionId = "sess-home"), "기존 초안"),
            attExisting,
        )

        val applied = BriefingReducer.applyStarter(
            state = initial,
            prompt = "예시 문장입니다.",
            mode = StarterDraftApplyMode.OVERWRITE,
        )
        val withNewAttachment = BriefingReducer.addAttachment(applied, attAddedAfter)
        assertNotNull(withNewAttachment.activeUndoSnapshot)

        val undone = BriefingReducer.undoStarter(withNewAttachment)
        assertEquals("기존 초안", undone.input)
        assertEquals(listOf(attExisting, attAddedAfter), undone.attachments)
        assertEquals(listOf(attExisting, attAddedAfter), undone.draftsByTarget[HomeDraftTargetKey.HOME]?.attachments)
        assertNull(undone.activeUndoSnapshot)
    }

    @Test
    fun undoStarterIsInvalidatedAfterUserEditsText() {
        val initial = BriefingReducer.edit(BriefingUiState(sessionId = "sess-home"), "기존 초안")
        val applied = BriefingReducer.applyStarter(
            state = initial,
            prompt = "예시 문장입니다.",
            mode = StarterDraftApplyMode.OVERWRITE,
        )
        assertNotNull(applied.activeUndoSnapshot)

        val edited = BriefingReducer.edit(applied, "예시 문장입니다. 추가 수정")
        assertNull(edited.activeUndoSnapshot)

        val afterUndoAttempt = BriefingReducer.undoStarter(edited)
        assertEquals("예시 문장입니다. 추가 수정", afterUndoAttempt.input)
        assertNull(afterUndoAttempt.activeUndoSnapshot)
    }

    @Test
    fun requiresConfirmationCoversWhitespaceOnlyNewlinesAndAttachmentOnlyDrafts() {
        assertFalse(ComposerDraftProtection.requiresConfirmation("", emptyList()))
        assertTrue(ComposerDraftProtection.requiresConfirmation("   ", emptyList()))
        assertTrue(ComposerDraftProtection.requiresConfirmation("\n", emptyList()))
        assertTrue(ComposerDraftProtection.requiresConfirmation("초안", emptyList()))
        assertTrue(ComposerDraftProtection.requiresConfirmation("", listOf(sampleAttachment())))
    }

    @Test
    fun perTargetDraftIsolationNeverLeaksAcrossHomeAndProjectsAndClearsOnlySentTarget() {
        val homeAttachment = sampleAttachment("att-home", "home.txt")
        val projectAttachment = sampleAttachment("att-proj", "proj.txt")

        var state = BriefingUiState(sessionId = "sess-home")
        state = BriefingReducer.edit(state, "홈 초안  ")
        state = BriefingReducer.addAttachment(state, homeAttachment)

        state = BriefingReducer.selectProjectTarget(state, "proj-a")
        assertEquals("proj-a", state.selectedProjectId)
        assertEquals("", state.input)
        assertTrue(state.attachments.isEmpty())

        state = BriefingReducer.edit(state, "프로젝트 A 초안")
        state = BriefingReducer.addAttachment(state, projectAttachment)

        state = BriefingReducer.selectProjectTarget(state, "proj-b")
        assertEquals("proj-b", state.selectedProjectId)
        assertEquals("", state.input)
        assertTrue(state.attachments.isEmpty())

        state = BriefingReducer.selectProjectTarget(state, null)
        assertNull(state.selectedProjectId)
        assertEquals("홈 초안  ", state.input)
        assertEquals(listOf(homeAttachment), state.attachments)

        state = BriefingReducer.sent(BriefingReducer.sending(state), "running", "sess-home")
        assertEquals("", state.input)
        assertTrue(state.attachments.isEmpty())
        assertFalse(HomeDraftTargetKey.HOME in state.draftsByTarget)

        state = BriefingReducer.selectProjectTarget(state, "proj-a")
        assertEquals("프로젝트 A 초안", state.input)
        assertEquals(listOf(projectAttachment), state.attachments)
    }

    @Test
    fun starterActionsNeverTriggerSendOrSessionCreation() {
        val base = BriefingUiState(sessionId = null)
        val inserted = BriefingReducer.applyStarter(
            state = base,
            prompt = "초안을 다듬어 주세요.",
            mode = StarterDraftApplyMode.INSERT,
        )
        assertFalse(inserted.isSending)
        assertFalse(inserted.isAwaitingReply)
        assertNull(inserted.pendingPrompt)
        assertNull(inserted.sessionId)
        assertTrue(inserted.messages.isEmpty())

        val appended = BriefingReducer.applyStarter(
            state = inserted,
            prompt = "할 일도 정리해 주세요.",
            mode = StarterDraftApplyMode.APPEND,
        )
        assertEquals("초안을 다듬어 주세요.\n할 일도 정리해 주세요.", appended.input)
        assertFalse(appended.isSending)
        assertNull(appended.pendingPrompt)
        assertNull(appended.sessionId)
    }

    @Test
    fun messagesLoadedMapsGenUiBlocksAndDisplayContentOntoHomeChatMessage() {
        val block = GenUiGateResult.Allowed(
            id = "blk-1",
            botDisplayName = "홈 에이전트",
            kind = GenUiAllowedKind.SELECT_LIST,
            title = "다음 단계 선택",
            payload = GenUiPayload(
                options = persistentListOf(
                    GenUiSelectOption(id = "opt-1", title = "요약하기"),
                    GenUiSelectOption(id = "opt-2", title = "할 일 나누기"),
                ),
            ),
        )
        val detail = ProjectSessionDetail(
            session = ProjectSessionSummary(
                sessionId = "sess-home",
                projectId = "",
                title = "홈",
                status = "idle",
            ),
            messages = persistentListOf(
                ProjectSessionMessage(
                    messageId = "m1",
                    role = BotChatRole.ASSISTANT,
                    content = "원하시는 방향을 골라 주세요.\n```a2ui\n{}\n```",
                    genuiBlocks = persistentListOf(block),
                    renderedFenceIndices = persistentListOf(0),
                ),
            ),
        )

        val loaded = BriefingReducer.messagesLoaded(BriefingUiState(sessionId = "sess-home"), detail)
        assertEquals(1, loaded.messages.size)
        val message = loaded.messages.single()
        assertEquals(HomeChatRole.ASSISTANT, message.role)
        assertEquals("원하시는 방향을 골라 주세요.", message.displayText.trim())
        assertEquals(1, message.genuiBlocks.size)
        assertEquals(block, message.genuiBlocks.single())
        assertTrue(loaded.canSubmitChoice)
    }

    @Test
    fun actionClassFromWireMapsWriteScopedAndDraftLocalToWriteLocal() {
        assertEquals(ActionClass.WRITE_LOCAL, ActionClass.fromWire("write_scoped"))
        assertEquals(ActionClass.WRITE_LOCAL, ActionClass.fromWire("draft_local"))
        assertEquals(ActionClass.WRITE_LOCAL, ActionClass.fromWire("WRITE_LOCAL"))
        assertEquals(ActionClass.READ_LOCAL, ActionClass.fromWire("read_local"))
    }

    @Test
    fun messagesLoadedMarksOnlyAQuestionThatStillWaitsForAnAnswer() {
        fun question(id: String, status: String) = ProjectSessionMessage(
            messageId = id,
            role = BotChatRole.ASSISTANT,
            content = "어디에 배포할까요?",
            userQuestion = SessionUserQuestion(
                requestId = id,
                status = status,
                questions = persistentListOf(SessionQuestion(id = "q0", question = "어디에 배포할까요?")),
            ),
        )
        val detail = ProjectSessionDetail(
            session = ProjectSessionSummary(sessionId = "sess-home", projectId = "", title = "홈", status = "running"),
            messages = persistentListOf(question("done", "completed"), question("open", "in_progress")),
        )
        val loaded = BriefingReducer.messagesLoaded(BriefingUiState(sessionId = "sess-home"), detail)
        assertEquals(mapOf("done" to false, "open" to true), loaded.messages.associate { it.id to it.hasPendingQuestion })
    }
}
