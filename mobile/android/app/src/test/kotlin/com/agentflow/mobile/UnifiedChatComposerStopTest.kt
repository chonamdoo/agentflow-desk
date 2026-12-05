package com.agentflow.mobile

import com.agentflow.mobile.core.designsystem.components.WorkingCardModel
import com.agentflow.mobile.core.designsystem.components.WorkingStage
import com.agentflow.mobile.core.designsystem.components.WorkingStatus
import com.agentflow.mobile.ui.components.ComposerPrimaryActionMode
import com.agentflow.mobile.ui.components.resolveComposerPrimaryAction
import com.agentflow.mobile.ui.screens.isBotWorkingCardStoppable
import com.agentflow.mobile.ui.screens.resolveRoomComposerStopAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UnifiedChatComposerStopTest {

    @Test
    fun composerShowsStopOnlyWhenRunningWithBlankDraftNoAttachmentsAndStopCallback() {
        assertEquals(
            ComposerPrimaryActionMode.STOP,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 0,
                canSend = false,
                isSending = false,
                isRunning = true,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.STOP,
            resolveComposerPrimaryAction(
                value = "   \n\t  ",
                attachmentsCount = 0,
                canSend = false,
                isSending = false,
                isRunning = true,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SEND_ENABLED,
            resolveComposerPrimaryAction(
                value = "방향 수정",
                attachmentsCount = 0,
                canSend = true,
                isSending = false,
                isRunning = true,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SEND_ENABLED,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 1,
                canSend = true,
                isSending = false,
                isRunning = true,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SEND_DISABLED,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 0,
                canSend = false,
                isSending = false,
                isRunning = true,
                hasStopAction = false,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SENDING,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 0,
                canSend = false,
                isSending = true,
                isRunning = true,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SEND_ENABLED,
            resolveComposerPrimaryAction(
                value = "hello",
                attachmentsCount = 0,
                canSend = true,
                isSending = false,
                isRunning = false,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SEND_DISABLED,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 0,
                canSend = false,
                isSending = false,
                isRunning = false,
                hasStopAction = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.STOPPING,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 0,
                canSend = false,
                isSending = false,
                isRunning = true,
                hasStopAction = false,
                isStopping = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SENDING,
            resolveComposerPrimaryAction(
                value = "",
                attachmentsCount = 0,
                canSend = false,
                isSending = true,
                isRunning = true,
                hasStopAction = false,
                isStopping = true,
            ),
        )
        assertEquals(
            ComposerPrimaryActionMode.SEND_ENABLED,
            resolveComposerPrimaryAction(
                value = "새 지시",
                attachmentsCount = 0,
                canSend = true,
                isSending = false,
                isRunning = true,
                hasStopAction = false,
                isStopping = true,
            ),
        )
    }

    @Test
    fun roomComposerStopActionRequiresMutatePermissionAndNotAlreadyStopping() {
        var stopped = 0
        val allowed = resolveRoomComposerStopAction(
            canMutate = true,
            isStopping = false,
            onStopRoom = { stopped += 1 },
        )
        assertNotNull(allowed)
        allowed!!.invoke()
        assertEquals(1, stopped)

        assertNull(
            resolveRoomComposerStopAction(
                canMutate = false,
                isStopping = false,
                onStopRoom = { stopped += 1 },
            ),
        )
        assertNull(
            resolveRoomComposerStopAction(
                canMutate = true,
                isStopping = true,
                onStopRoom = { stopped += 1 },
            ),
        )
    }

    @Test
    fun botWorkingCardStoppableMatchesActiveStatusesOnly() {
        fun card(status: WorkingStatus, stage: WorkingStage = WorkingStage.THINKING) = WorkingCardModel(
            id = "w-${status.name}",
            stage = stage,
            status = status,
            elapsedMs = 2_000L,
        )

        assertTrue(isBotWorkingCardStoppable(card(WorkingStatus.RUNNING), isTurnActive = true))
        assertFalse(isBotWorkingCardStoppable(card(WorkingStatus.RUNNING, WorkingStage.WAITING), isTurnActive = true))
        assertTrue(isBotWorkingCardStoppable(card(WorkingStatus.LATE), isTurnActive = true))
        assertFalse(isBotWorkingCardStoppable(card(WorkingStatus.DONE, WorkingStage.DONE), isTurnActive = false))
        assertFalse(isBotWorkingCardStoppable(card(WorkingStatus.STOPPED), isTurnActive = false))
        assertFalse(isBotWorkingCardStoppable(card(WorkingStatus.FAILED), isTurnActive = false))
        assertTrue(isBotWorkingCardStoppable(null, isTurnActive = true))
        assertFalse(isBotWorkingCardStoppable(null, isTurnActive = false))
    }
}
