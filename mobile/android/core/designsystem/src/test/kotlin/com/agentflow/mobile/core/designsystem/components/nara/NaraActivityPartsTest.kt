package com.agentflow.mobile.core.designsystem.components.nara

import org.junit.Assert.assertEquals
import org.junit.Test

class NaraActivityPartsTest {
    @Test
    fun resolveModeCoversAllAdaptiveStatesAndKeyboardHide() {
        assertEquals(
            NaraLiveActivityMode.HIDDEN,
            resolveNaraLiveActivityMode(deviceCount = 0, activeAgents = 0, totalAgents = 0, keyboardVisible = false),
        )
        assertEquals(
            NaraLiveActivityMode.HIDDEN,
            resolveNaraLiveActivityMode(deviceCount = 0, activeAgents = 0, totalAgents = 3, keyboardVisible = false),
        )
        assertEquals(
            NaraLiveActivityMode.HIDDEN,
            resolveNaraLiveActivityMode(deviceCount = 2, activeAgents = 2, totalAgents = 4, keyboardVisible = true),
        )
        assertEquals(
            NaraLiveActivityMode.DEVICES_ONLY,
            resolveNaraLiveActivityMode(deviceCount = 1, activeAgents = 0, totalAgents = 2, keyboardVisible = false),
        )
        assertEquals(
            NaraLiveActivityMode.AGENTS_ONLY,
            resolveNaraLiveActivityMode(deviceCount = 0, activeAgents = 2, totalAgents = 4, keyboardVisible = false),
        )
        assertEquals(
            NaraLiveActivityMode.BOTH,
            resolveNaraLiveActivityMode(deviceCount = 2, activeAgents = 3, totalAgents = 4, keyboardVisible = false),
        )
    }

    @Test
    fun resolveDockStateCoversAllFourStatesAndKeyboardHide() {
        assertEquals(
            NaraActivityDockState(showActivity = true, showScrollToBottom = false),
            resolveNaraActivityDockState(
                deviceCount = 1,
                activeAgents = 0,
                totalAgents = 0,
                canScrollToBottom = false,
                keyboardVisible = false,
            ),
        )
        assertEquals(
            NaraActivityDockState(showActivity = true, showScrollToBottom = true),
            resolveNaraActivityDockState(
                deviceCount = 1,
                activeAgents = 1,
                totalAgents = 2,
                canScrollToBottom = true,
                keyboardVisible = false,
            ),
        )
        assertEquals(
            NaraActivityDockState(showActivity = false, showScrollToBottom = true),
            resolveNaraActivityDockState(
                deviceCount = 0,
                activeAgents = 0,
                totalAgents = 0,
                canScrollToBottom = true,
                keyboardVisible = false,
            ),
        )
        assertEquals(
            NaraActivityDockState(showActivity = false, showScrollToBottom = false),
            resolveNaraActivityDockState(
                deviceCount = 0,
                activeAgents = 0,
                totalAgents = 0,
                canScrollToBottom = false,
                keyboardVisible = false,
            ),
        )
        assertEquals(
            NaraActivityDockState(showActivity = false, showScrollToBottom = false),
            resolveNaraActivityDockState(
                deviceCount = 2,
                activeAgents = 2,
                totalAgents = 3,
                canScrollToBottom = true,
                keyboardVisible = true,
            ),
        )
    }
}
