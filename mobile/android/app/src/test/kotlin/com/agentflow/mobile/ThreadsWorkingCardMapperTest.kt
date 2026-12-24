package com.agentflow.mobile

import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiRunOutcome
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.agui.AgUiTextMessage
import com.agentflow.mobile.core.agui.AgUiToolCall
import com.agentflow.mobile.core.designsystem.components.WORKING_LATE_THRESHOLD_MS
import com.agentflow.mobile.core.designsystem.components.WorkingNoteKind
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.core.designsystem.components.WorkingStepState
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.RoomSummary
import com.agentflow.mobile.core.model.ThreadBot
import com.agentflow.mobile.ui.screens.buildBotWorkingCardModel
import com.agentflow.mobile.ui.screens.buildRoomWorkingItems
import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ThreadsWorkingCardMapperTest {

    private fun sampleBot(
        cardState: CardState = CardState.WORKING,
        stateRaw: String = "active",
        summary: String = "",
    ) = BotSummary(
        botId = "bot-studio",
        slug = "content-studio",
        displayName = "Content Studio",
        role = "worker",
        cardState = cardState,
        characterState = BotCharacterState.WORKING,
        hueSlot = AgentHueSlot.SLOT_4,
        policyEpoch = 1,
        activeRunId = "run-1",
        activeRunSummary = summary,
        stateRaw = stateRaw,
    )

    @Test
    fun returnsNullWhenIdleWithNoRunActivity() {
        val model = buildBotWorkingCardModel(
            bot = sampleBot(cardState = CardState.IDLE),
            stream = AgUiStreamState(),
            nowMs = 10_000L,
            runStartedAtMs = 10_000L,
        )
        assertNull(model)
    }

    @Test
    fun mapsThinkingToolWritingLateStoppedFailedAndDoneInPlace() {
        val thinking = buildBotWorkingCardModel(
            bot = sampleBot(),
            stream = AgUiStreamState(isRunning = true, lastEventTimestamp = 10_000L),
            nowMs = 11_000L,
            runStartedAtMs = 10_000L,
        )
        assertNotNull(thinking)
        assertEquals(WorkingStage.THINKING, thinking!!.stage)
        assertEquals(WorkingStatus.RUNNING, thinking.status)
        assertEquals(1_000L, thinking.elapsedMs)
        assertTrue(thinking.showsLiveHeartbeat)

        val toolUse = buildBotWorkingCardModel(
            bot = sampleBot(),
            stream = AgUiStreamState(
                isRunning = true,
                lastEventTimestamp = 15_000L,
                toolCalls = persistentListOf(
                    AgUiToolCall("tc-1", "read_file", argsBuffer = "src/login.tsx", completed = true),
                    AgUiToolCall("tc-2", "run_shell", argsBuffer = "npm test", completed = false),
                ),
            ),
            nowMs = 19_000L,
            runStartedAtMs = 10_000L,
        )!!
        assertEquals(WorkingStage.USING_TOOL, toolUse.stage)
        assertEquals(WorkingStatus.RUNNING, toolUse.status)
        assertEquals(2, toolUse.steps.size)
        assertEquals(WorkingStepState.DONE, toolUse.steps[0].state)
        assertEquals(WorkingStepState.RUNNING, toolUse.steps[1].state)

        val writing = buildBotWorkingCardModel(
            bot = sampleBot(),
            stream = AgUiStreamState(
                isRunning = true,
                lastEventTimestamp = 22_000L,
                messages = persistentListOf(
                    AgUiTextMessage("m1", AgUiRole.ASSISTANT, "원인을 찾았습니다.", completed = false, updatedAt = 22_000L),
                ),
            ),
            nowMs = 24_000L,
            runStartedAtMs = 10_000L,
        )!!
        assertEquals(WorkingStage.WRITING, writing.stage)
        assertEquals("원인을 찾았습니다.", writing.streamingText)

        val late = buildBotWorkingCardModel(
            bot = sampleBot(),
            stream = AgUiStreamState(isRunning = true, lastEventTimestamp = 10_000L),
            nowMs = 10_000L + WORKING_LATE_THRESHOLD_MS + 2_000L,
            runStartedAtMs = 10_000L,
        )!!
        assertEquals(WorkingStatus.LATE, late.status)
        assertEquals(WorkingNoteKind.WARN, late.note?.kind)
        assertFalse(late.showsLiveHeartbeat)

        val stopped = buildBotWorkingCardModel(
            bot = sampleBot(cardState = CardState.PAUSED, stateRaw = "paused"),
            stream = AgUiStreamState(
                isRunning = false,
                toolCalls = persistentListOf(AgUiToolCall("tc-1", "run_shell", completed = false)),
            ),
            nowMs = 28_000L,
            runStartedAtMs = 10_000L,
        )!!
        assertEquals(WorkingStatus.STOPPED, stopped.status)
        assertEquals(WorkingStepState.SKIPPED, stopped.steps.first().state)
        assertEquals(WorkingNoteKind.INFO, stopped.note?.kind)

        val failed = buildBotWorkingCardModel(
            bot = sampleBot(cardState = CardState.BLOCKED),
            stream = AgUiStreamState(isRunning = false, lastError = "종료 코드 127"),
            nowMs = 16_000L,
            runStartedAtMs = 10_000L,
        )!!
        assertEquals(WorkingStatus.FAILED, failed.status)
        assertEquals(WorkingNoteKind.BAD, failed.note?.kind)

        val done = buildBotWorkingCardModel(
            bot = sampleBot(cardState = CardState.IDLE),
            stream = AgUiStreamState(
                isRunning = false,
                lastOutcome = AgUiRunOutcome.SUCCESS,
                toolCalls = persistentListOf(
                    AgUiToolCall("tc-1", "read_file", argsBuffer = "a.kt", completed = true),
                    AgUiToolCall("tc-2", "run_shell", argsBuffer = "./gradlew test", completed = true),
                ),
            ),
            nowMs = 14_200L,
            runStartedAtMs = 10_000L,
        )!!
        assertEquals(WorkingStatus.DONE, done.status)
        assertEquals(WorkingStage.DONE, done.stage)
        assertTrue(done.hasExpandableDetails)
        assertEquals("완료 · 명령 1개 · 파일 1개", done.doneSummary)
        assertEquals("./gradlew test", done.details?.fullCommand)
        assertEquals(thinking.id, done.id)
    }

    @Test
    fun roomMapperPreservesAskOrderAndMarksWaitingBotsAtDimmedState() {
        val room = RoomSummary(
            roomId = "room-1",
            name = "11월 릴리스 룸",
            mode = "roundtable",
            memberCount = 3,
            turnSeq = 2,
            maxHops = 4,
            chainStatus = "running",
        )
        val bots = listOf(
            ThreadBot("b1", "Content Studio", "초안 쓰는 중", CardState.WORKING, BotCharacterState.WORKING, 0),
            ThreadBot("b2", "Coder Bridge", "릴리스 검증 완료", CardState.READY_TO_MERGE, BotCharacterState.READY_TO_MERGE, 0),
            ThreadBot("b3", "QA Runner", "대기 중", CardState.QUEUED, BotCharacterState.IDLE, 0),
        )
        val items = buildRoomWorkingItems(room, bots)
        assertEquals(listOf("Content Studio", "Coder Bridge", "QA Runner"), items.map { it.bot?.displayName })
        assertEquals(WorkingStatus.RUNNING, items[0].status)
        assertFalse(items[0].isWaiting)
        assertEquals(WorkingStatus.DONE, items[1].status)
        assertFalse(items[1].isWaiting)
        assertTrue(items[2].isWaiting)
        assertEquals(WorkingStage.WAITING, items[2].stage)

        val scopedRoom = room.copy(members = listOf("b2"))
        val scopedItems = buildRoomWorkingItems(scopedRoom, bots)
        assertEquals(listOf("Coder Bridge"), scopedItems.map { it.bot?.displayName })
    }
}
