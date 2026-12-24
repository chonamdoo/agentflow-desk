package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.SwarmPlan
import com.agentflow.mobile.core.model.SwarmPlanSliceEdit
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Test

private const val LISTED = """{"batches":[{"batchId":"batch-1","planSha":"sha-1","state":"proposed","slices":[
    {"ref":"a","task":"A","provider":"never-seen-provider","model":"m1","effort":"high","ownedPaths":["a"],"acceptanceCommand":"t",
     "composition":{"selector":"bugfix","label":"버그 수정","disposition":"pr","sha256":"0123456789abcdef"}},
    {"ref":"b","task":"B","provider":"claude","model":"m2","effort":"low","ownedPaths":["b"],"acceptanceCommand":"t",
     "composition":{"selector":"doc-stage1","label":"문서","disposition":"report","sha256":"fedcba9876543210"}}]}]}"""

class SwarmPlanRepositoryImplTest {
    private val server = MockWebServer()
    private lateinit var host: HostProfile
    private lateinit var repository: SwarmPlanRepositoryImpl

    @Before
    fun start() {
        server.start()
        host = HostProfile(
            id = "host-1",
            displayName = "Host",
            baseUrl = server.url("/").toString().trimEnd('/'),
            transportKind = TailscaleTransportKind.LAN_FALLBACK,
            scope = MobileScope.MOBILE_STANDARD.wire,
            isActive = true,
            pairedAtEpochMs = 1L,
        )
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs) }
        val json = NetworkModule.provideJson()
        val retrofit = NetworkModule.provideRetrofit(
            NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)),
            json,
        )
        repository = SwarmPlanRepositoryImpl(
            SingleHost(host),
            registry,
            NetworkModule.provideSwarmPlanApi(retrofit),
            SessionExpiry(),
            json,
        )
    }

    @After
    fun stop() = server.shutdown()

    private fun answer(body: String, code: Int = 200) = server.enqueue(MockResponse().setResponseCode(code).setBody(body))

    private suspend fun listed(): SwarmPlan {
        answer(LISTED)
        return repository.plans(host, "p1").getOrThrow().single().also { server.takeRequest() }
    }

    private fun sent() = server.takeRequest().let { "${it.method} ${it.path}" to Json.parseToJsonElement(it.body.readUtf8()) }

    private fun json(text: String) = Json.parseToJsonElement(text)

    @Test
    fun decisionsCarryTheShownPlanAndAReviseSendsOnlyWhatChanged() = runBlocking {
        val plan = listed()
        val batch = "/api/projects/p1/swarm/batches/batch-1"

        answer("""{"slices":[]}""")
        repository.approve(host, "p1", plan, compositionsShown = true).getOrThrow()
        assertEquals("POST $batch/approve" to json("""{"planSha":"sha-1","compositionsShown":true}"""), sent())

        answer("""{"slices":[]}""")
        repository.approve(host, "p1", plan, compositionsShown = false).getOrThrow()
        assertEquals("POST $batch/approve" to json("""{"planSha":"sha-1"}"""), sent())

        answer("""{"slices":[]}""")
        repository.retry(host, "p1", plan, "a").getOrThrow()
        assertEquals("POST $batch/retry" to json("""{"planSha":"sha-1","sliceRefs":["a"]}"""), sent())

        answer("{}")
        val (first, second) = plan.slices.map(SwarmPlanSliceEdit::of)
        repository.revise(host, "p1", plan, listOf(first.copy(task = "A2"), second.copy(effort = "", removeWorkflow = true))).getOrThrow()
        assertEquals(
            "PATCH $batch" to json(
                """{"planSha":"sha-1","slices":[
                    {"ref":"a","task":"A2","ownedPaths":["a"],"acceptanceCommand":"t","provider":"never-seen-provider","model":"m1"},
                    {"ref":"b","task":"B","ownedPaths":["b"],"acceptanceCommand":"t","provider":"claude","model":"m2","effort":null,"composition":null}]}""",
            ),
            sent(),
        )
    }

    @Test
    fun aDecisionWhoseResponseIsLostIsNeverSentAgain() = runBlocking {
        val plan = listed()
        listOf(
            MockResponse().setSocketPolicy(SocketPolicy.DISCONNECT_AFTER_REQUEST),
            MockResponse().setResponseCode(408),
        ).forEach { lost ->
            answer("""{"batches":[]}""")
            repository.plans(host, "p1").getOrThrow()
            val before = server.requestCount
            server.enqueue(lost)
            answer("""{"slices":[]}""")
            val result = repository.approve(host, "p1", plan, compositionsShown = true)
            assertEquals(true, result.isFailure)
            assertEquals(before + 1, server.requestCount)
            repository.approve(host, "p1", plan, compositionsShown = true).getOrThrow()
        }
    }

    @Test
    fun aRefusedDecisionKeepsTheServerCode() = runBlocking {
        val plan = listed()
        listOf(403 to "forbidden", 404 to "project_not_found", 409 to "composition_changed", 409 to "composition_not_shown")
            .forEach { (status, code) ->
                answer("""{"error":{"code":"$code","message":"refused"}}""", status)
                val failure = repository.approve(host, "p1", plan, compositionsShown = true).exceptionOrNull()
                assertEquals(code, (failure as ParityFailureException).code)
            }
    }

    private class SingleHost(host: HostProfile) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOf(host))
        override val activeProfile = MutableStateFlow<HostProfile?>(host)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = error("unused")
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken() = "tok"
        override suspend fun signOutActiveDevice() = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = HostPreview()
    }
}
