package com.agentflow.mobile.core.designsystem

import androidx.compose.ui.graphics.compositeOver
import com.agentflow.mobile.core.designsystem.components.WORKING_LATE_THRESHOLD_MS
import com.agentflow.mobile.core.designsystem.components.WORKING_ROOM_WAITING_ALPHA
import com.agentflow.mobile.core.designsystem.components.WORKING_SKIPPED_STEP_ALPHA
import com.agentflow.mobile.core.designsystem.components.WorkingBotSubject
import com.agentflow.mobile.core.designsystem.components.WorkingCardModel
import com.agentflow.mobile.core.designsystem.components.WorkingCardStyle
import com.agentflow.mobile.core.designsystem.components.WorkingCopy
import com.agentflow.mobile.core.designsystem.components.WorkingDetails
import com.agentflow.mobile.core.designsystem.components.WorkingElapsedFormatter
import com.agentflow.mobile.core.designsystem.components.WorkingFileRead
import com.agentflow.mobile.core.designsystem.components.WorkingNote
import com.agentflow.mobile.core.designsystem.components.WorkingNoteKind
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.core.designsystem.components.WorkingStep
import com.agentflow.mobile.core.designsystem.components.WorkingStepKind
import com.agentflow.mobile.core.designsystem.components.WorkingStepState
import com.agentflow.mobile.core.designsystem.components.WorkingTimeSplit
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.model.BotCharacterState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkingCardTest {

    @Test
    fun definesAllFiveWorkingStagesWithExactHeartbeats() {
        assertEquals(5, WorkingStage.entries.size)
        assertEquals("대기 중", WorkingStage.WAITING.labelKo)
        assertNull(WorkingStage.WAITING.heartbeatLabelKo)

        assertEquals("생각 중", WorkingStage.THINKING.labelKo)
        assertEquals("생각 중…", WorkingStage.THINKING.heartbeatLabelKo)

        assertEquals("도구 쓰는 중", WorkingStage.USING_TOOL.labelKo)
        assertEquals("작업 중…", WorkingStage.USING_TOOL.heartbeatLabelKo)

        assertEquals("글 쓰는 중", WorkingStage.WRITING.labelKo)
        assertEquals("쓰는 중…", WorkingStage.WRITING.heartbeatLabelKo)

        assertEquals("완료", WorkingStage.DONE.labelKo)
        assertNull(WorkingStage.DONE.heartbeatLabelKo)
    }

    @Test
    fun formatsElapsedTimeForLiveDoneAndMinuteTransitions() {
        assertEquals("0초", WorkingElapsedFormatter.format(-500L))
        assertEquals("0초", WorkingElapsedFormatter.format(0L))
        assertEquals("3초", WorkingElapsedFormatter.format(3_000L))
        assertEquals("42초", WorkingElapsedFormatter.format(42_900L))
        assertEquals("1:00", WorkingElapsedFormatter.format(60_000L))
        assertEquals("1:12", WorkingElapsedFormatter.format(72_000L))
        assertEquals("4.2초", WorkingElapsedFormatter.format(4_200L, completed = true))
        assertEquals("12.4초", WorkingElapsedFormatter.format(12_400L, completed = true))
        assertEquals("4초", WorkingElapsedFormatter.format(4_000L, completed = true))
        assertEquals("1:05", WorkingElapsedFormatter.format(65_400L, completed = true))
    }

    @Test
    fun enforcesVisualTokensAndBotEyeStatesAcrossAllStatusesInDarkAndLight() {
        assertEquals(20_000L, WORKING_LATE_THRESHOLD_MS)
        assertEquals(0.62f, WORKING_ROOM_WAITING_ALPHA, 0.0001f)
        assertEquals(0.5f, WORKING_SKIPPED_STEP_ALPHA, 0.0001f)

        assertEquals(BotCharacterState.WORKING, WorkingCardStyle.botCharacterStateFor(WorkingStatus.RUNNING))
        assertEquals(BotCharacterState.WORKING, WorkingCardStyle.botCharacterStateFor(WorkingStatus.LATE))
        assertEquals(BotCharacterState.WORKING, WorkingCardStyle.botCharacterStateFor(WorkingStatus.STOPPED))
        assertEquals(BotCharacterState.BLOCKED, WorkingCardStyle.botCharacterStateFor(WorkingStatus.FAILED))
        assertEquals(BotCharacterState.IDLE, WorkingCardStyle.botCharacterStateFor(WorkingStatus.DONE))
        assertEquals(BotCharacterState.IDLE, WorkingCardStyle.botCharacterStateFor(WorkingStatus.RUNNING, isWaiting = true))

        for (tokens in listOf(AgentFlowDarkColors, AgentFlowLightColors)) {
            assertEquals(tokens.s1, WorkingCardStyle.headerBackground(tokens, WorkingStatus.RUNNING))
            assertEquals(tokens.s1, WorkingCardStyle.headerBackground(tokens, WorkingStatus.STOPPED))
            assertEquals(tokens.sunk, WorkingCardStyle.headerBackground(tokens, WorkingStatus.DONE))
            assertEquals(
                tokens.needs.copy(alpha = 0.10f).compositeOver(tokens.s1),
                WorkingCardStyle.headerBackground(tokens, WorkingStatus.LATE),
            )
            assertEquals(
                tokens.failed.copy(alpha = 0.10f).compositeOver(tokens.s1),
                WorkingCardStyle.headerBackground(tokens, WorkingStatus.FAILED),
            )

            assertNull(WorkingCardStyle.headerBottomDivider(tokens, WorkingStatus.RUNNING))
            assertNull(WorkingCardStyle.headerBottomDivider(tokens, WorkingStatus.STOPPED))
            assertNull(WorkingCardStyle.headerBottomDivider(tokens, WorkingStatus.DONE))
            assertEquals(tokens.needs.copy(alpha = 0.28f), WorkingCardStyle.headerBottomDivider(tokens, WorkingStatus.LATE))
            assertEquals(tokens.failed.copy(alpha = 0.28f), WorkingCardStyle.headerBottomDivider(tokens, WorkingStatus.FAILED))

            assertEquals(tokens.needs, WorkingCardStyle.elapsedTextColor(tokens, WorkingStatus.LATE, plain = false))
            assertEquals(tokens.fg2, WorkingCardStyle.elapsedTextColor(tokens, WorkingStatus.RUNNING, plain = true))
            assertEquals(tokens.fg3, WorkingCardStyle.elapsedTextColor(tokens, WorkingStatus.RUNNING, plain = false))

            assertEquals(tokens.needs, WorkingCardStyle.statusTextColor(tokens, WorkingStatus.LATE))
            assertEquals(tokens.fg3, WorkingCardStyle.statusTextColor(tokens, WorkingStatus.STOPPED))
            assertEquals(tokens.failed, WorkingCardStyle.statusTextColor(tokens, WorkingStatus.FAILED))
            assertEquals(tokens.fg2, WorkingCardStyle.statusTextColor(tokens, WorkingStatus.RUNNING))
            assertEquals(tokens.fg2, WorkingCardStyle.statusTextColor(tokens, WorkingStatus.DONE))

            assertEquals(tokens.needs, WorkingCardStyle.noteIconTint(tokens, WorkingNoteKind.WARN))
            assertEquals(tokens.failed, WorkingCardStyle.noteIconTint(tokens, WorkingNoteKind.BAD))
            assertEquals(tokens.fg4, WorkingCardStyle.noteIconTint(tokens, WorkingNoteKind.INFO))
        }
    }

    @Test
    fun distinguishesBotHeaderVsPlainHeaderAndDetailDrawerAvailability() {
        val bot = WorkingBotSubject.fromSeed("Content Studio", "bot-content")
        val botCard = WorkingCardModel(
            id = "wk-1",
            bot = bot,
            stage = WorkingStage.USING_TOOL,
            status = WorkingStatus.RUNNING,
            elapsedMs = 9_000L,
        )
        assertTrue(botCard.isBotHeader)
        assertTrue(botCard.isActive)
        assertTrue(botCard.showsLiveHeartbeat)
        assertFalse(botCard.hasExpandableDetails)

        val plainCard = WorkingCardModel(
            id = "wk-2",
            bot = bot,
            plain = true,
            stage = WorkingStage.USING_TOOL,
            status = WorkingStatus.RUNNING,
            elapsedMs = 9_000L,
        )
        assertFalse(plainCard.isBotHeader)

        val doneWithDetails = WorkingCardModel(
            id = "wk-3",
            bot = bot,
            stage = WorkingStage.DONE,
            status = WorkingStatus.DONE,
            elapsedMs = 4_200L,
            steps = listOf(WorkingStep("s1", WorkingStepKind.FILE_READ, "파일 3개 읽음", state = WorkingStepState.DONE)),
            doneSummary = WorkingCopy.doneSummary(commandCount = 1, fileCount = 3),
            details = WorkingDetails(
                fullCommand = "npm test",
                readFiles = listOf(WorkingFileRead("src/auth/login.tsx", 142)),
                timeSplit = WorkingTimeSplit(thinkingMs = 1_100L, commandMs = 1_200L, writingMs = 1_900L),
            ),
        )
        assertFalse(doneWithDetails.isActive)
        assertFalse(doneWithDetails.showsLiveHeartbeat)
        assertTrue(doneWithDetails.hasExpandableDetails)
        assertEquals("완료 · 명령 1개 · 파일 3개", doneWithDetails.doneSummary)
        assertEquals(4_200L, doneWithDetails.details?.timeSplit?.totalMs)

        val lateCard = botCard.copy(status = WorkingStatus.LATE, note = WorkingCopy.lateNote(20))
        assertTrue(lateCard.isActive)
        assertFalse(lateCard.showsLiveHeartbeat)

        val waitingCard = botCard.copy(stage = WorkingStage.WAITING, isWaiting = true)
        assertFalse(waitingCard.isActive)
        assertFalse(waitingCard.showsLiveHeartbeat)
    }

    @Test
    fun enforcesFourRulesCopySanitizationAndZeroForbiddenTokens() {
        assertEquals("작업 단계 실행 중", WorkingCopy.sanitizeStepLabel("처리 중"))
        assertEquals("작업 단계 실행 중", WorkingCopy.sanitizeStepLabel("로딩 중..."))
        assertEquals("작업 단계 실행 중", WorkingCopy.sanitizeStepLabel("잠시만요"))
        assertEquals("작업 단계 실행 중", WorkingCopy.sanitizeStepLabel("   "))
        assertEquals("파일 3개 읽음", WorkingCopy.sanitizeStepLabel("파일 3개 읽음"))

        assertEquals("멈추기", WorkingCopy.roomStopLabel(1))
        assertEquals("둘 다 멈추기", WorkingCopy.roomStopLabel(2))
        assertEquals("모두 멈추기", WorkingCopy.roomStopLabel(3))
        assertEquals("2명이 답하는 중", WorkingCopy.roomActiveCountLabel(2))
        assertEquals("읽은 파일 3개", WorkingCopy.readFilesHeader(3))
        assertEquals("4.2초가 어디에 쓰였나", WorkingCopy.timeSplitHeader("4.2초"))

        val allCopy = buildList {
            addAll(WorkingStage.entries.map { it.labelKo })
            addAll(WorkingStage.entries.mapNotNull { it.heartbeatLabelKo })
            WorkingStatus.entries.forEach { st ->
                WorkingStage.entries.forEach { stage ->
                    add(WorkingCopy.statusLabel(st, stage))
                }
            }
            add(WorkingCopy.ACTION_STOP)
            add(WorkingCopy.ACTION_STOP_TWO)
            add(WorkingCopy.ACTION_STOP_ALL)
            add(WorkingCopy.ACTION_RETRY)
            add(WorkingCopy.ACTION_DETAILS)
            add(WorkingCopy.ACTION_COLLAPSE)
            add(WorkingCopy.ACTION_COPY)
            add(WorkingCopy.DETAIL_COMMAND_HEADER)
            add(WorkingCopy.STEP_DEFAULT_THINKING)
            add(WorkingCopy.STEP_DEFAULT_FALLBACK)
            add(WorkingCopy.doneSummary(1, 3))
            add(WorkingCopy.roomActiveCountLabel(2))
            add(WorkingCopy.readFilesHeader(3))
            add(WorkingCopy.timeSplitHeader("4.2초"))
            val late = WorkingCopy.lateNote(20)
            add(late.leadBold)
            add(late.body)
        }

        val forbiddenPatterns = listOf(
            Regex("CodeDen", RegexOption.IGNORE_CASE),
            Regex("E-Stop", RegexOption.IGNORE_CASE),
            Regex("비상\\s*정지"),
            Regex("\\bL[0-3]\\b"),
        )

        allCopy.forEach { copy ->
            forbiddenPatterns.forEach { pattern ->
                assertFalse("Forbidden token (${pattern.pattern}) found in '$copy'", pattern.containsMatchIn(copy))
            }
            WorkingCopy.FORBIDDEN_ABSTRACT_COPY.forEach { vague ->
                assertFalse("Forbidden vague copy '$vague' found in '$copy'", copy.contains(vague))
            }
        }
    }
}
