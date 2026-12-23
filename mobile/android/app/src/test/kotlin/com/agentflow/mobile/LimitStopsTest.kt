package com.agentflow.mobile

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.viewmodel.LimitStops
import com.agentflow.mobile.viewmodel.resumesAfterLimit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class LimitStopsTest {
    private var asked = 0
    private var answer = CompletableDeferred<Boolean?>()

    private fun stops(scope: TestScope) = LimitStops(scope.backgroundScope) {
        asked += 1
        answer.await()
    }

    private fun event(replayed: Boolean = false, resetsAt: String? = "3am") = DeskRealtimeEvent.ProviderLimitReached(
        sessionId = "s-1",
        projectId = "p",
        provider = "local-llm",
        model = null,
        accountId = null,
        accountLabel = null,
        resetsAt = resetsAt,
        allBackupsLimited = false,
        recommendedBackupAccountId = null,
        recommendedBackupAccountLabel = null,
        message = "",
        lastPrompt = null,
        timestampEpochMs = 0L,
        replayed = replayed,
    )

    @Test
    fun theSettingAtTheMomentOfTheStopIsRemembered() = runTest {
        val stops = stops(this)
        stops.stopped(event())
        answer.complete(false)
        runCurrent()
        assertEquals(false, stops.state.value["s-1"]?.resumedWhenStopped)
        assertEquals("3am", stops.state.value["s-1"]?.resetsAt)
    }

    @Test
    fun aStopThatIsSentAgainAfterAReconnectIsNotGivenTheCurrentSetting() = runTest {
        val stops = stops(this)
        stops.stopped(event(replayed = true))
        runCurrent()
        assertEquals(0, asked)
        assertNull(stops.state.value["s-1"]?.resumedWhenStopped)
    }

    @Test
    fun reconnectingForgetsTheRememberedSettingAndALateAnswer() = runTest {
        val stops = stops(this)
        stops.stopped(event())
        answer.complete(true)
        runCurrent()
        stops.connectionChanged()
        assertNull(stops.state.value["s-1"]?.resumedWhenStopped)
        answer = CompletableDeferred()
        stops.stopped(event())
        stops.connectionChanged()
        answer.complete(true)
        runCurrent()
        assertNull(stops.state.value["s-1"]?.resumedWhenStopped)
    }

    @Test
    fun resumingIsPromisedOnlyWhenItWasOnAtTheStopAndIsStillOn() {
        assertEquals(true, resumesAfterLimit(whenStopped = true, now = true))
        assertEquals(false, resumesAfterLimit(whenStopped = false, now = true))
        assertNull(resumesAfterLimit(whenStopped = null, now = true))
        assertNull(resumesAfterLimit(whenStopped = null, now = false))
        assertNull(resumesAfterLimit(whenStopped = true, now = false))
    }
}
