package com.agentflow.mobile.core.model

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BotParityModelsAndPolicyTest {
    @Test
    fun actionGatingEnforcesMobileReadonlyBootHoldAndGlobalHalt() {
        // mobile:standard on normal host without estop -> allowed
        assertTrue(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertTrue(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertTrue(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertTrue(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertTrue(BotControlPolicy.canResolveWorkflowHandoff("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL))
        assertTrue(BotControlPolicy.canApproveOutboundSend("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL))
        assertTrue(BotControlPolicy.canResolveBrowserWall("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL))

        // mobile:readonly -> ALL mutations disabled
        assertFalse(BotControlPolicy.canToggleBotState("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertFalse(BotControlPolicy.canToggleRoutine("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertFalse(BotControlPolicy.canResolveWorkflowHandoff("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canApproveOutboundSend("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canResolveBrowserWall("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL))

        // 전체 봇 멈춤 (estopActive = true) -> ALL mutations disabled
        assertFalse(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertFalse(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertFalse(BotControlPolicy.canResolveWorkflowHandoff("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canApproveOutboundSend("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canResolveBrowserWall("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL))

        // boot-hold -> outbound send approval disabled, resuming paused bot/routine disabled, pausing allowed
        assertFalse(BotControlPolicy.canApproveOutboundSend("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD))
        assertFalse(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = true))
        assertTrue(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = false))
        assertFalse(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = true))
        assertTrue(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = false))
    }
}
