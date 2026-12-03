package com.agentflow.mobile.domain

import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.agui.AgUiTextMessage
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotChatMessage
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.BotMessagePhase
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotToolActivity
import com.agentflow.mobile.core.model.BotToolActivityKind
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.domain.mvi.BotHistoryRequestBinding
import com.agentflow.mobile.domain.mvi.BotLiveReducer
import com.agentflow.mobile.domain.mvi.BotLiveUiIntent
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.filterMessagesForConversation
import com.agentflow.mobile.domain.mvi.pickBotChatMessage
import com.agentflow.mobile.domain.mvi.resolveBotHistoryTarget
import com.agentflow.mobile.domain.mvi.shouldReleaseBotStream
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BotChatPhaseMergePipelineTest {

    private fun sampleBot(botId: String = "bot-1"): BotSummary = BotSummary(
        botId = botId,
        slug = botId,
        displayName = "점검 봇",
        role = "개발",
        cardState = CardState.WORKING,
        characterState = BotCharacterState.WORKING,
        hueSlot = AgentHueSlot.SLOT_2,
        policyEpoch = 1,
        activeRunId = "run-1",
    )

    @Test
    fun a09DoneMessageEndingWithRunningSuffixIsFinalAndReleasesStream() {
        val ellipsisDone = BotChatMessage(
            messageId = "m-a09-1",
            conversationId = "conv-1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "배치 작업이 백그라운드에서 실행 중…",
            contentRevision = 2L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val asciiDotsDone = BotChatMessage(
            messageId = "m-a09-2",
            conversationId = "conv-1",
            seq = 3,
            role = BotChatRole.ASSISTANT,
            content = "상태 확인 실행 중...",
            contentRevision = 2L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )

        assertTrue(ellipsisDone.phase.isFinal)
        assertTrue(ellipsisDone.isFinalPhase)
        assertFalse(ellipsisDone.phase.isActiveProgress)
        assertTrue(asciiDotsDone.phase.isFinal)
        assertTrue(shouldReleaseBotStream("m-a09-1", "conv-1", listOf(ellipsisDone)))
        assertTrue(shouldReleaseBotStream("m-a09-2", "conv-1", listOf(asciiDotsDone)))

        val initialState = BotLiveUiState(
            bot = sampleBot(),
            conversationId = "conv-1",
            streamState = AgUiStreamState(
                isRunning = true,
                messages = persistentListOf(
                    AgUiTextMessage("m-a09-1", AgUiRole.ASSISTANT, "초안", completed = false, updatedAt = 10L),
                    AgUiTextMessage("m-a09-2", AgUiRole.ASSISTANT, "초안2", completed = false, updatedAt = 11L),
                ),
            ),
        )
        val reduced = BotLiveReducer.reduce(
            initialState,
            BotLiveUiIntent.HistoryLoaded(
                conversationId = "conv-1",
                messages = listOf(ellipsisDone, asciiDotsDone),
                request = BotHistoryRequestBinding("bot-1", "conv-1"),
            ),
        ).state

        assertTrue("m-a09-1" in reduced.streamState.terminalMessageIds)
        assertTrue("m-a09-2" in reduced.streamState.terminalMessageIds)
        assertTrue(reduced.streamState.messages.all { it.completed })
    }

    @Test
    fun a10Pass2MessageWithHighContentRevisionRemainsInProgressAndKeepsStreamAlive() {
        val pass2 = BotChatMessage(
            messageId = "m-a10",
            conversationId = "conv-1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "2단계 검증 결과를 정리하고 있습니다.",
            contentRevision = 3L,
            phase = BotMessagePhase.PASS2,
            isFinal = false,
        )

        assertFalse(pass2.phase.isFinal)
        assertFalse(pass2.isFinalPhase)
        assertTrue(pass2.phase.isActiveProgress)
        assertFalse(shouldReleaseBotStream("m-a10", "conv-1", listOf(pass2)))

        val initialState = BotLiveUiState(
            bot = sampleBot(),
            conversationId = "conv-1",
            streamState = AgUiStreamState(
                isRunning = true,
                messages = persistentListOf(
                    AgUiTextMessage("m-a10", AgUiRole.ASSISTANT, "스트리밍", completed = false, updatedAt = 10L),
                ),
            ),
        )
        val reduced = BotLiveReducer.reduce(
            initialState,
            BotLiveUiIntent.HistoryLoaded(
                conversationId = "conv-1",
                messages = listOf(pass2),
                request = BotHistoryRequestBinding("bot-1", "conv-1"),
            ),
        ).state

        assertEquals(listOf(pass2), reduced.chatMessages)
        assertFalse("m-a10" in reduced.streamState.terminalMessageIds)
        assertFalse(reduced.streamState.messages.single().completed)
    }

    @Test
    fun a11HigherRevisionShorterContentReplacesLowerRevisionLongerContentAndPreservesToolEvents() {
        val existingTools = persistentListOf(
            BotToolActivity(BotToolActivityKind.TOOL, "read_file", "README.md"),
        )
        val longerLowerRev = BotChatMessage(
            messageId = "m-a11",
            conversationId = "conv-1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "아주 길고 상세한 1단계 초안 텍스트입니다. 길이가 훨씬 깁니다.",
            contentRevision = 2L,
            phase = BotMessagePhase.PASS1,
            isFinal = false,
            toolEvents = existingTools,
        )
        val shorterHigherRev = BotChatMessage(
            messageId = "m-a11",
            conversationId = "conv-1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "완료",
            contentRevision = 3L,
            phase = BotMessagePhase.DONE,
            isFinal = true,
            toolEvents = persistentListOf(),
        )

        val picked = pickBotChatMessage(longerLowerRev, shorterHigherRev)
        assertEquals("완료", picked.content)
        assertEquals(3L, picked.contentRevision)
        assertEquals(BotMessagePhase.DONE, picked.phase)
        assertEquals(existingTools, picked.toolEvents)

        val staleLonger = shorterHigherRev.copy(
            content = "지연 도착한 훨씬 긴 구버전 본문",
            contentRevision = 1L,
            phase = BotMessagePhase.PASS1,
            isFinal = false,
        )
        val kept = pickBotChatMessage(picked, staleLonger)
        assertEquals("완료", kept.content)
        assertEquals(3L, kept.contentRevision)
        assertEquals(BotMessagePhase.DONE, kept.phase)
    }

    @Test
    fun a12ExactConversationFilterDropsBlankAndMismatchedConversationRows() {
        val valid = BotChatMessage(
            messageId = "m-valid",
            conversationId = "conv-1",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "유효",
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val blankConv = valid.copy(messageId = "m-blank", conversationId = "")
        val whitespaceConv = valid.copy(messageId = "m-space", conversationId = "   ")
        val otherConv = valid.copy(messageId = "m-other", conversationId = "conv-2")

        val filtered = filterMessagesForConversation(
            messages = listOf(valid, blankConv, whitespaceConv, otherConv),
            activeConversationId = "conv-1",
        )
        assertEquals(listOf("m-valid"), filtered.map { it.messageId })
        assertTrue(filterMessagesForConversation(listOf(valid, blankConv), null).isEmpty())
        assertTrue(filterMessagesForConversation(listOf(valid, blankConv), "   ").isEmpty())

        val state = BotLiveReducer.reduce(
            BotLiveUiState(bot = sampleBot(), conversationId = "conv-1"),
            BotLiveUiIntent.HistoryLoaded(
                conversationId = "conv-1",
                messages = listOf(valid, blankConv, whitespaceConv, otherConv),
                request = BotHistoryRequestBinding("bot-1", "conv-1"),
            ),
        ).state
        assertEquals(listOf("m-valid"), state.chatMessages.map { it.messageId })
    }

    @Test
    fun a13LateResponseForAnotherConversationNeverChangesActiveConversationOrReinfers() {
        val activeMsg = BotChatMessage(
            messageId = "m-active",
            conversationId = "conv-b",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "현재 대화",
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )
        val staleOtherMsg = BotChatMessage(
            messageId = "m-stale",
            conversationId = "conv-a",
            seq = 1,
            role = BotChatRole.ASSISTANT,
            content = "늦은 다른 대화",
            phase = BotMessagePhase.DONE,
            isFinal = true,
        )

        assertNull(
            resolveBotHistoryTarget(
                activeBotId = "bot-1",
                activeConversationId = "conv-b",
                requestedBotId = "bot-1",
                requestedConversationId = null,
                responseConversationId = "conv-a",
            ),
        )
        assertNull(
            resolveBotHistoryTarget(
                activeBotId = "bot-1",
                activeConversationId = "conv-b",
                requestedBotId = "bot-1",
                requestedConversationId = "conv-b",
                responseConversationId = "conv-a",
            ),
        )
        assertNull(
            resolveBotHistoryTarget(
                activeBotId = "bot-1",
                activeConversationId = null,
                requestedBotId = "bot-1",
                requestedConversationId = null,
                responseConversationId = null,
            ),
        )
        assertNull(
            resolveBotHistoryTarget(
                activeBotId = "bot-2",
                activeConversationId = "conv-b",
                requestedBotId = "bot-1",
                requestedConversationId = "conv-b",
                responseConversationId = "conv-b",
            ),
        )

        val currentState = BotLiveUiState(
            bot = sampleBot("bot-1"),
            conversationId = "conv-b",
            chatMessages = persistentListOf(activeMsg),
        )
        val afterLateUnbound = BotLiveReducer.reduce(
            currentState,
            BotLiveUiIntent.HistoryLoaded(
                conversationId = "conv-a",
                messages = listOf(staleOtherMsg),
                request = BotHistoryRequestBinding("bot-1", null),
            ),
        ).state
        assertEquals("conv-b", afterLateUnbound.conversationId)
        assertEquals(listOf("m-active"), afterLateUnbound.chatMessages.map { it.messageId })

        val afterMismatchedServerResponse = BotLiveReducer.reduce(
            currentState,
            BotLiveUiIntent.HistoryLoaded(
                conversationId = "conv-a",
                messages = listOf(staleOtherMsg),
                request = BotHistoryRequestBinding("bot-1", "conv-b"),
            ),
        ).state
        assertEquals("conv-b", afterMismatchedServerResponse.conversationId)
        assertEquals(listOf("m-active"), afterMismatchedServerResponse.chatMessages.map { it.messageId })
    }

    @Test
    fun a17MissingOrUnknownPhaseRendersRowAndKeepsStreamAlive() {
        assertEquals(BotMessagePhase.UNKNOWN, BotMessagePhase.fromWire(null))
        assertEquals(BotMessagePhase.UNKNOWN, BotMessagePhase.fromWire(""))
        assertEquals(BotMessagePhase.UNKNOWN, BotMessagePhase.fromWire("custom_future"))
        assertFalse(BotMessagePhase.UNKNOWN.isFinal)
        assertFalse(BotMessagePhase.UNKNOWN.isActiveProgress)

        val legacyRow = BotChatMessage(
            messageId = "m-a17",
            conversationId = "conv-1",
            seq = 2,
            role = BotChatRole.ASSISTANT,
            content = "구 서버 응답 본문",
            contentRevision = 1L,
            phase = BotMessagePhase.UNKNOWN,
            isFinal = null,
        )
        assertFalse(shouldReleaseBotStream("m-a17", "conv-1", listOf(legacyRow)))

        val initialState = BotLiveUiState(
            bot = sampleBot(),
            conversationId = "conv-1",
            streamState = AgUiStreamState(
                isRunning = true,
                messages = persistentListOf(
                    AgUiTextMessage("m-a17", AgUiRole.ASSISTANT, "스트리밍", completed = false, updatedAt = 10L),
                ),
            ),
        )
        val reduced = BotLiveReducer.reduce(
            initialState,
            BotLiveUiIntent.HistoryLoaded(
                conversationId = "conv-1",
                messages = listOf(legacyRow),
                request = BotHistoryRequestBinding("bot-1", "conv-1"),
            ),
        ).state

        assertEquals(listOf(legacyRow), reduced.chatMessages)
        assertFalse("m-a17" in reduced.streamState.terminalMessageIds)
        assertFalse(reduced.streamState.messages.single().completed)

        val nonTerminalWs = DeskRealtimeEvent.BotChatMessageTerminal(
            botId = "bot-1",
            conversationId = "conv-1",
            messageId = "m-a17",
            phase = BotMessagePhase.UNKNOWN,
            timestampEpochMs = 100L,
            isFinal = null,
        )
        assertFalse(shouldReleaseBotStream("m-a17", "conv-1", listOf(legacyRow), nonTerminalWs))

        val terminalWs = nonTerminalWs.copy(phase = BotMessagePhase.FAILED, isFinal = true)
        assertTrue(shouldReleaseBotStream("m-a17", "conv-1", listOf(legacyRow), terminalWs))
        assertFalse(shouldReleaseBotStream("m-a17", "conv-other", listOf(legacyRow), terminalWs))
    }
}
