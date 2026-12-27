package com.agentflow.mobile.e2e

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.MobileScope
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NetworkOptimization3309ServerTest : WiringServerCase() {

    @Test
    fun multiplexedRealtimeAndCoalescedSnapshotsWorkAgainstLiveServer() = runBlocking {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)

        val connectedPersonal = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val connectedSession = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val received = List(4) { CompletableDeferred<DeskRealtimeEvent.EstopChanged>() }

        val jobs = listOf(
            launch {
                owner.realtime.observeEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.EstopChanged) received[0].complete(ev)
                }
            },
            launch {
                owner.realtime.observePersonalEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected) connectedPersonal.complete(ev)
                    if (ev is DeskRealtimeEvent.EstopChanged) received[1].complete(ev)
                }
            },
            launch {
                owner.realtime.observeSessionEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected) connectedSession.complete(ev)
                    if (ev is DeskRealtimeEvent.EstopChanged) received[2].complete(ev)
                }
            },
            launch {
                owner.realtime.observeEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.EstopChanged) received[3].complete(ev)
                }
            },
        )

        try {
            val snapshots = List(4) { async { owner.snapshots.fetchSnapshot() } }.awaitAll()
            assertTrue(snapshots.all { it.isSuccess })
            assertEquals(1, snapshots.map { it.getOrThrow().serverVersion }.toSet().size)

            withTimeout(15_000L) {
                connectedPersonal.await()
                connectedSession.await()
            }

            call("POST", "/api/bots/estop", """{"estop":true}""")
            val events = withTimeout(15_000L) {
                received.map { it.await() }
            }
            assertTrue(events.all { it.active })
        } finally {
            jobs.forEach { it.cancelAndJoin() }
        }
    }
}
