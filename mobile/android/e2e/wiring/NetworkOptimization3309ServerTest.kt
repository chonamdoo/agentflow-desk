package com.agentflow.mobile.e2e

import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.data.repository.DeskRealtimeRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.data.repository.SnapshotRequestCoordinator
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.util.concurrent.atomic.AtomicInteger
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class NetworkOptimization3309ServerTest : WiringServerCase() {

    @Test
    fun multiplexedRealtimeAndCoalescedSnapshotsEnforceCallBoundsAgainstLiveServer() = runBlocking {
        val owner = Device(pairedToken(MobileScope.MOBILE_STANDARD), MobileScope.MOBILE_STANDARD.wire)
        val snapshotHttpCalls = AtomicInteger(0)
        val wsUpgradeCalls = AtomicInteger(0)
        val registry = ActiveHostRegistry().apply {
            update(owner.host.baseUrl, null, owner.host.id, owner.host.pairedAtEpochMs)
        }
        val countedHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            .newBuilder()
            .addNetworkInterceptor { chain ->
                val req = chain.request()
                if (req.url.encodedPath == "/api/snapshot") {
                    snapshotHttpCalls.incrementAndGet()
                } else if (req.url.encodedPath == "/ws" && req.header("Upgrade").equals("websocket", ignoreCase = true)) {
                    wsUpgradeCalls.incrementAndGet()
                }
                chain.proceed(req)
            }
            .build()
        assertNull(countedHttp.cache)

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        registry.update(owner.host.baseUrl, token, owner.host.id, owner.host.pairedAtEpochMs)
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(countedHttp, json))
        val hosts = com.agentflow.mobile.InMemoryHostRepository(listOf(owner.host), token)
        val coordinator = SnapshotRequestCoordinator(registry)
        val snapshotsRepo = DeskSnapshotRepositoryImpl(
            hosts,
            api,
            ApprovalFeedStateStore(),
            ApprovalDispatchLedger(),
            coordinator,
        )
        val realtimeRepo = DeskRealtimeRepositoryImpl(
            hosts,
            DeskRealtimeClient(countedHttp),
            registry,
            SessionExpiry(),
        )

        val connectedPersonal = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val connectedSession = CompletableDeferred<DeskRealtimeEvent.Reconnected>()
        val received = List(4) { CompletableDeferred<DeskRealtimeEvent.EstopChanged>() }

        val jobs = listOf(
            launch {
                realtimeRepo.observeEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.EstopChanged) received[0].complete(ev)
                }
            },
            launch {
                realtimeRepo.observePersonalEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected) connectedPersonal.complete(ev)
                    if (ev is DeskRealtimeEvent.EstopChanged) received[1].complete(ev)
                }
            },
            launch {
                realtimeRepo.observeSessionEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.Reconnected) connectedSession.complete(ev)
                    if (ev is DeskRealtimeEvent.EstopChanged) received[2].complete(ev)
                }
            },
            launch {
                realtimeRepo.observeEvents().collect { ev ->
                    if (ev is DeskRealtimeEvent.EstopChanged) received[3].complete(ev)
                }
            },
        )

        try {
            val snapshots = List(4) { async { snapshotsRepo.fetchSnapshot() } }.awaitAll()
            assertTrue(snapshots.all { it.isSuccess })
            assertEquals(1, snapshots.map { it.getOrThrow().serverVersion }.toSet().size)
            assertEquals(1, snapshotHttpCalls.get())

            withTimeout(15_000L) {
                connectedPersonal.await()
                connectedSession.await()
            }
            assertEquals(1, wsUpgradeCalls.get())

            call("POST", "/api/bots/estop", """{"estop":true}""")
            val events = withTimeout(15_000L) {
                received.map { it.await() }
            }
            assertTrue(events.all { it.active })
            assertEquals(1, wsUpgradeCalls.get())
        } finally {
            jobs.forEach { it.cancelAndJoin() }
        }
    }
}
