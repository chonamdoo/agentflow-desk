package com.agentflow.mobile

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.ui.screens.HomeBriefingHelpers
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BriefingHelpersTest {
    @Test
    fun isConnectivityErrorMatchesTransportFailuresAndIgnoresAppToolTimeouts() {
        assertTrue(HomeBriefingHelpers.isConnectivityError("Failed to connect to /10.0.2.2:19122"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("connect timed out"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("Read timed out"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("Socket timeout"))
        assertTrue(HomeBriefingHelpers.isConnectivityError("Unable to resolve host \"desk.local\""))

        assertFalse(HomeBriefingHelpers.isConnectivityError("Tool execution timed out after 30s"))
        assertFalse(HomeBriefingHelpers.isConnectivityError("Provider CLI command timeout"))
        assertFalse(HomeBriefingHelpers.isConnectivityError("작업이 timeout으로 중단되었습니다"))
        assertFalse(HomeBriefingHelpers.isConnectivityError(null))
        assertFalse(HomeBriefingHelpers.isConnectivityError("   "))
    }
}
