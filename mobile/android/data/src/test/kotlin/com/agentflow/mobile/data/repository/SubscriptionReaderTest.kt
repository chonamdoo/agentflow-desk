package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.RateLimitsDto
import com.agentflow.mobile.core.network.dto.SubscriptionLimitDto
import com.agentflow.mobile.core.network.dto.SubscriptionSummaryDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.domain.mvi.Loadable
import java.time.Instant
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.onEach
import kotlinx.coroutines.flow.take
import kotlinx.coroutines.flow.toList
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class SubscriptionReaderTest {
    private val hosts = FakeHostRepository()
    private val profile = requireNotNull(hosts.activeProfile.value)
    private val registry = ActiveHostRegistry().apply {
        update(profile.baseUrl, "a", profile.id, profile.pairedAtEpochMs)
    }
    private val row = SubscriptionLimitDto("future", "account", "Future", source = "account", state = "available", remainingPercent = 0)
    private var requestCount = 0
    private var refreshDelay = 0L
    private var rows = listOf(row)
    private val api = object : StubApiService() {
        override suspend fun getUsageLimits(binding: HostBinding?): Response<RateLimitsDto> {
            assertTrue(binding != null && binding === registry.snapshot()?.binding)
            requestCount++
            if (requestCount > 1) delay(refreshDelay)
            return Response.success(RateLimitsDto(summary = SubscriptionSummaryDto(60, rows)))
        }
    }

    @Test
    fun drawerOnlyReadsLimitsAndDistinguishesMissingEmptyAndError() = runTest {
        MockWebServer().use { server ->
            val host = profile.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = host
            registry.update(host.baseUrl, "a", host.id, host.pairedAtEpochMs)
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val service = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = UsageRepositoryImpl(hosts, service, registry)
            suspend fun read() = repo.subscriptionLimits(host).first { it != Loadable.Loading }
            server.enqueue(MockResponse().setBody("""{"windows":[]}"""))
            assertEquals(Loadable.Loaded(null), read())
            server.enqueue(MockResponse().setResponseCode(503))
            assertTrue(read() is Loadable.Failed)
            server.enqueue(MockResponse().setBody("""{"summary":{"refreshAfterSeconds":60,"entries":[]}}"""))
            assertEquals(Loadable.Loaded(emptyList<Any>()), read())
            assertEquals(3, server.requestCount)
            repeat(3) {
                val request = server.takeRequest()
                assertEquals("/api/usage/limits", request.path)
                assertEquals("GET", request.method)
            }
        }
    }

    @Test
    fun zeroIsValidButOldAndInvalidValuesAreNotShown() = runTest {
        rows = listOf(
            row, row.copy(remainingPercent = 100), row.copy(remainingPercent = 101), row.copy(remainingPercent = -1),
            row.copy(remainingPercent = null), row.copy(resetsAt = "not-a-date"), row.copy(state = "unknown"),
            row.copy(state = "expired"), row.copy(state = "unmetered"), row.copy(state = "stale"),
        )
        val result = SubscriptionReader(hosts, api, registry).observe(profile).first { it is Loadable.Loaded }
        val values = requireNotNull((result as Loadable.Loaded).value)
        assertEquals(listOf(0, 100) + List(8) { null }, values.map { it.remainingPercent })
        assertEquals("Future", values.first().displayName)
        assertEquals("stale", values.last().state)
        assertEquals(1, requestCount)
    }

    @Test
    fun cachedLimitsNeverCrossSessionResetOrRefreshTime() = runTest {
        var now = 1000L
        rows = listOf(row.copy(resetsAt = Instant.ofEpochMilli(4000).toString()))
        val reader = SubscriptionReader(hosts, api, registry) { now }
        suspend fun read() = reader.observe(profile).first { it != Loadable.Loading }
        read()
        now = 3999
        read()
        assertEquals(1, requestCount)
        now = 4000
        val expired = requireNotNull((read() as Loadable.Loaded).value).single()
        assertEquals("expired", expired.state)
        assertNull(expired.remainingPercent)
        assertEquals(2, requestCount)
        now += 60000
        read()
        assertEquals(3, requestCount)
        registry.update(profile.baseUrl, "b", profile.id, profile.pairedAtEpochMs)
        read()
        assertEquals(4, requestCount)
        registry.update(profile.baseUrl, "b", profile.id, profile.pairedAtEpochMs + 1)
        assertEquals(Loadable.Idle, read())
        assertEquals(4, requestCount)
    }

    @Test
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    fun openDrawerRefreshesAtResetAndNeverReusesExpiredPercentage() = runTest {
        rows = listOf(
            row.copy(resetsAt = Instant.ofEpochMilli(3000).toString()),
            row.copy(accountId = "other", remainingPercent = 60, resetsAt = Instant.ofEpochMilli(3500).toString()),
        )
        val reader = SubscriptionReader(hosts, api, registry) { testScheduler.currentTime }
        refreshDelay = 900L
        val emittedAt = mutableListOf<Long>()
        val values = reader.observe(profile).onEach {
            emittedAt.add(testScheduler.currentTime)
            if (it is Loadable.Loaded) rows = listOf(row.copy(remainingPercent = 80))
        }.take(5).toList()
        assertEquals(listOf(0L, 0L, 3000L, 3500L, 3900L), emittedAt)
        assertEquals(Loadable.Loading, values[0])
        val amounts = values.drop(1).map { state ->
            requireNotNull((state as Loadable.Loaded).value).map { it.remainingPercent }
        }
        assertEquals(listOf(listOf(0, 60), listOf(null, 60), listOf(null, null), listOf(80)), amounts)
        assertEquals("expired", (values[2] as Loadable.Loaded).value?.first()?.state)
        assertEquals(2, requestCount)
    }

    @Test
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    fun periodicRefreshNeverEmptiesRowsAndHostSwitchClearsThemImmediately() = runTest {
        val reader = SubscriptionReader(hosts, api, registry) { testScheduler.currentTime }
        val values = reader.observe(profile).onEach {
            if (it is Loadable.Loaded && requestCount == 1) rows = listOf(row.copy(remainingPercent = 48))
            if (it is Loadable.Loaded && requestCount == 2) registry.update(profile.baseUrl, "b", "other")
        }.take(5).toList()
        assertEquals(Loadable.Loading, values[0])
        assertEquals(0, (values[1] as Loadable.Loaded).value?.single()?.remainingPercent)
        assertEquals(48, (values[2] as Loadable.Loaded).value?.single()?.remainingPercent)
        assertEquals(Loadable.Loading, values[3])
        assertEquals(Loadable.Idle, values[4])
        assertEquals(60000L, testScheduler.currentTime)
        assertEquals(2, requestCount)
    }
}
