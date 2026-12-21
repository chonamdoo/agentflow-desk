package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.ChannelPairingKind
import com.agentflow.mobile.domain.repository.ChannelPairingScope
import com.agentflow.mobile.domain.repository.ChannelPairingStatus
import com.agentflow.mobile.domain.repository.ChannelPairingsOverview
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.Lazy
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ChannelPairingsRepositoryTest {
    private class TestHostRepository(initial: HostProfile) : HostConnectionRepository {
        override val profiles = MutableStateFlow(listOf(initial))
        override val activeProfile = MutableStateFlow<HostProfile?>(initial)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = activeProfile.value
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(requireNotNull(activeProfile.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "cds_test_token"
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
    }

    private fun hostFor(baseUrl: String, id: String, scope: String, pairedAt: Long): HostProfile = HostProfile(
        id = id,
        displayName = "Test Mac",
        baseUrl = baseUrl,
        transportKind = TailscaleTransportKind.LAN_FALLBACK,
        scope = scope,
        isActive = true,
        pairedAtEpochMs = pairedAt,
    )

    private fun buildRepository(
        profiles: HostConnectionRepository,
        registry: ActiveHostRegistry,
        sessionExpiry: SessionExpiry = SessionExpiry(),
    ): WorkspaceRepository {
        val json = NetworkModule.provideJson()
        val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(client, json)
        val api = NetworkModule.provideWorkspaceApi(retrofit)
        val unusedNotes = Lazy<WorkspaceNotes> { throw AssertionError("notes must not be accessed") }
        return WorkspaceRepository(profiles, registry, api, sessionExpiry, unusedNotes)
    }

    @Test
    fun usesGetChannelsPairingsEndpointOnlyAndAllowsStandardAndReadonlyScopes() = runBlocking {
        val server = MockWebServer()
        val methods = CopyOnWriteArrayList<String>()
        val paths = CopyOnWriteArrayList<String>()
        val authHeaders = CopyOnWriteArrayList<String>()
        val payload = """
            {
              "pending": [
                {
                  "id": "pend-1",
                  "pairingId": "pair_secret_111",
                  "status": "pending",
                  "provider": "telegram",
                  "senderId": "99887766",
                  "displayName": "운영팀 텔레그램",
                  "name": "010 1234 5678로 연락",
                  "requestedScopes": ["board:read", "action:approve"],
                  "allowedProjects": ["proj_internal_1"],
                  "createdAt": "2026-06-01T08:00:00Z",
                  "expiresAt": "2026-06-01T08:15:00Z"
                },
                {
                  "id": "pend-2",
                  "pairingId": "pair_secret_222",
                  "status": "pending",
                  "provider": "010 1234 5678로 연락",
                  "senderId": "77665544",
                  "displayName": "OTP 123 456",
                  "requestedScopes": ["evil:scope"]
                }
              ],
              "pairings": [
                {
                  "id": "conn-1",
                  "provider": "slack",
                  "senderId": "U04RAWID1",
                  "displayName": "민수 (운영 채널)",
                  "provenance": "confirm_code",
                  "scopes": ["board:read"],
                  "allowedProjects": null,
                  "isOwner": true,
                  "createdAt": "2026-05-01T08:00:00Z",
                  "expiresAt": null,
                  "revokedAt": null
                },
                {
                  "id": "conn-2",
                  "provider": "discord",
                  "senderId": "33445566",
                  "displayName": "1234 5678",
                  "scopes": ["board:read"],
                  "isOwner": false,
                  "revokedAt": null
                },
                {
                  "id": "conn-3",
                  "provider": "unknown_bridge_x",
                  "senderId": "bridge-99",
                  "displayName": "cds_leaked_token_value",
                  "scopes": ["board:read"],
                  "isOwner": false,
                  "revokedAt": null
                },
                {
                  "id": "conn-revoked",
                  "provider": "discord",
                  "senderId": "11223344",
                  "displayName": "해제된 디스코드",
                  "scopes": ["board:read"],
                  "revokedAt": "2026-05-02T08:00:00Z"
                }
              ]
            }
        """.trimIndent()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                methods += request.method.orEmpty()
                paths += request.path.orEmpty()
                authHeaders += request.getHeader("Authorization").orEmpty()
                return MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(payload)
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            for (scope in listOf(MobileScope.MOBILE_STANDARD.wire, MobileScope.MOBILE_READONLY.wire)) {
                val host = hostFor(baseUrl, id = "host-$scope", scope = scope, pairedAt = 1700000000000L)
                val profiles = TestHostRepository(host)
                val registry = ActiveHostRegistry().apply {
                    update(baseUrl, "cds_read_token", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
                }
                val repo = buildRepository(profiles, registry)

                val result = repo.channelPairings(host)

                assertTrue("scope $scope failed: ${result.exceptionOrNull()}", result.isSuccess)
                val overview = result.getOrThrow()
                assertEquals(2, overview.pending.size)
                assertEquals(ChannelPairingKind.TELEGRAM, overview.pending[0].kind)
                assertEquals(ChannelPairingStatus.PENDING, overview.pending[0].status)
                assertEquals(
                    listOf(ChannelPairingScope.BOARD_READ, ChannelPairingScope.ACTION_APPROVE),
                    overview.pending[0].scopes,
                )
                assertEquals(1, overview.pending[0].allowedProjectCount)
                assertEquals(ChannelPairingKind.UNKNOWN, overview.pending[1].kind)
                assertEquals(ChannelPairingStatus.PENDING, overview.pending[1].status)
                assertEquals(listOf(ChannelPairingScope.OTHER), overview.pending[1].scopes)

                assertEquals(3, overview.connected.size)
                assertEquals(ChannelPairingKind.SLACK, overview.connected[0].kind)
                assertEquals(ChannelPairingStatus.OWNER_CONNECTED, overview.connected[0].status)
                assertEquals(ChannelPairingKind.DISCORD, overview.connected[1].kind)
                assertEquals(ChannelPairingStatus.CONNECTED, overview.connected[1].status)
                assertEquals(ChannelPairingKind.UNKNOWN, overview.connected[2].kind)
                assertEquals(ChannelPairingStatus.CONNECTED, overview.connected[2].status)

                val serialized = overview.toString()
                listOf(
                    "운영팀 텔레그램",
                    "민수 (운영 채널)",
                    "010 1234 5678로 연락",
                    "OTP 123 456",
                    "1234 5678",
                    "unknown_bridge_x",
                    "pair_secret_111",
                    "pair_secret_222",
                    "proj_internal_1",
                    "99887766",
                    "U04RAWID1",
                    "cds_leaked_token_value",
                    "evil:scope",
                    "해제된 디스코드",
                ).forEach { forbidden ->
                    assertFalse("forbidden leak: $forbidden", serialized.contains(forbidden))
                }
            }

            assertEquals(listOf("GET", "GET"), methods)
            assertEquals(listOf("/api/channels/pairings", "/api/channels/pairings"), paths)
            assertEquals(listOf("Bearer cds_read_token", "Bearer cds_read_token"), authHeaders)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun rejectsStaleResultWhenActiveHostOrAccountChangesMidFlight() = runBlocking {
        val server = MockWebServer()
        val requestArrived = CountDownLatch(1)
        val allowResponse = CountDownLatch(1)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                requestArrived.countDown()
                allowResponse.await(5, TimeUnit.SECONDS)
                return MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody("""{"pending":[{"id":"p1","pairingId":"pair_1","status":"pending","provider":"telegram","senderId":"1","displayName":"Host A 채널","requestedScopes":["board:read"]}],"pairings":[]}""")
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val hostA = hostFor(baseUrl, id = "host-a", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1000L)
            val hostB = hostFor(baseUrl, id = "host-b", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 2000L)
            val profiles = TestHostRepository(hostA)
            val registry = ActiveHostRegistry().apply {
                update(baseUrl, "cds_token_a", hostId = hostA.id, pairedAtEpochMs = hostA.pairedAtEpochMs)
            }
            val repo = buildRepository(profiles, registry)

            val deferred = async(Dispatchers.IO) { repo.channelPairings(hostA) }
            assertTrue(requestArrived.await(5, TimeUnit.SECONDS))

            profiles.activeProfile.value = hostB
            registry.update(baseUrl, "cds_token_b", hostId = hostB.id, pairedAtEpochMs = hostB.pairedAtEpochMs)
            allowResponse.countDown()

            val result = deferred.await()
            assertTrue(result.isFailure)
            assertEquals("연결된 기기가 바뀌었습니다.", result.exceptionOrNull()?.message)
        } finally {
            allowResponse.countDown()
            server.shutdown()
        }
    }

    @Test
    fun propagatesCancellationAndDoesNotEmitWriteRequests() = runBlocking {
        val server = MockWebServer()
        val requestArrived = CountDownLatch(1)
        val allowResponse = CountDownLatch(1)
        val methods = CopyOnWriteArrayList<String>()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                methods += request.method.orEmpty()
                requestArrived.countDown()
                allowResponse.await(5, TimeUnit.SECONDS)
                return MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody("""{"pending":[],"pairings":[]}""")
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = hostFor(baseUrl, id = "host-cancel", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1000L)
            val profiles = TestHostRepository(host)
            val registry = ActiveHostRegistry().apply {
                update(baseUrl, "cds_token_c", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
            }
            val repo = buildRepository(profiles, registry)

            val returnedResult = AtomicReference<Result<ChannelPairingsOverview>?>(null)
            val caughtCancellation = AtomicBoolean(false)
            val finished = CountDownLatch(1)

            val job = async(Dispatchers.IO) {
                try {
                    returnedResult.set(repo.channelPairings(host))
                } catch (error: CancellationException) {
                    caughtCancellation.set(true)
                    throw error
                } finally {
                    finished.countDown()
                }
            }
            assertTrue(requestArrived.await(5, TimeUnit.SECONDS))
            job.cancel()
            allowResponse.countDown()

            val cancelled = try {
                job.await()
                false
            } catch (_: CancellationException) {
                true
            }
            assertTrue(finished.await(5, TimeUnit.SECONDS))
            assertTrue(cancelled)
            assertNull(returnedResult.get())
            assertTrue(caughtCancellation.get())
            assertEquals(listOf("GET"), methods)
        } finally {
            allowResponse.countDown()
            server.shutdown()
        }
    }

    @Test
    fun mapsUnauthorizedForbiddenServerErrorAndMalformedJsonCleanly() = runBlocking {
        val server = MockWebServer()
        server.enqueue(MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}"""))
        server.enqueue(MockResponse().setResponseCode(403).setBody("""{"error":{"code":"forbidden"}}"""))
        server.enqueue(
            MockResponse()
                .setResponseCode(500)
                .setBody("""{"error":{"message":"sql_internal_secret 010 1234 5678로 연락 OTP 123 456"}}"""),
        )
        server.enqueue(MockResponse().setResponseCode(200).setBody("not-json"))
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')

            val host401 = hostFor(baseUrl, id = "host-401", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1001L)
            val expiry401 = SessionExpiry()
            val repo401 = buildRepository(
                TestHostRepository(host401),
                ActiveHostRegistry().apply { update(baseUrl, "cds_401", hostId = host401.id, pairedAtEpochMs = host401.pairedAtEpochMs) },
                expiry401,
            )
            val res401 = repo401.channelPairings(host401)
            assertTrue(res401.exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(expiry401.isExpired(host401))

            val host403 = hostFor(baseUrl, id = "host-403", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1002L)
            val repo403 = buildRepository(
                TestHostRepository(host403),
                ActiveHostRegistry().apply { update(baseUrl, "cds_403", hostId = host403.id, pairedAtEpochMs = host403.pairedAtEpochMs) },
            )
            val res403 = repo403.channelPairings(host403)
            assertEquals("이 기기에는 권한이 없습니다.", res403.exceptionOrNull()?.message)

            val host500 = hostFor(baseUrl, id = "host-500", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1003L)
            val repo500 = buildRepository(
                TestHostRepository(host500),
                ActiveHostRegistry().apply { update(baseUrl, "cds_500", hostId = host500.id, pairedAtEpochMs = host500.pairedAtEpochMs) },
            )
            val res500 = repo500.channelPairings(host500)
            assertTrue(res500.isFailure)
            val err500 = res500.exceptionOrNull()?.message.orEmpty()
            assertFalse(err500.contains("sql_internal_secret"))
            assertFalse(err500.contains("010 1234 5678로 연락"))
            assertFalse(err500.contains("OTP 123 456"))

            val hostBadJson = hostFor(baseUrl, id = "host-json", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1004L)
            val repoBadJson = buildRepository(
                TestHostRepository(hostBadJson),
                ActiveHostRegistry().apply { update(baseUrl, "cds_json", hostId = hostBadJson.id, pairedAtEpochMs = hostBadJson.pairedAtEpochMs) },
            )
            val resBadJson = repoBadJson.channelPairings(hostBadJson)
            assertEquals("서버 응답을 확인할 수 없습니다. 목록을 새로 고치세요.", resBadJson.exceptionOrNull()?.message)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun rejectsEmptyObjectAndStructurallyEmptyItemsOverHttp() = runBlocking {
        val payloads = listOf(
            """{}""",
            """{"pairings":[{}]}""",
            """{"pending":[{}]}""",
        )
        val server = MockWebServer()
        val methods = CopyOnWriteArrayList<String>()
        val paths = CopyOnWriteArrayList<String>()
        val index = AtomicInteger(0)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                methods += request.method.orEmpty()
                paths += request.path.orEmpty()
                val body = payloads[index.getAndIncrement()]
                return MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(body)
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            payloads.forEachIndexed { idx, payload ->
                val host = hostFor(
                    baseUrl,
                    id = "host-invalid-$idx",
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    pairedAt = 2000L + idx,
                )
                val registry = ActiveHostRegistry().apply {
                    update(baseUrl, "cds_invalid_$idx", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
                }
                val repo = buildRepository(TestHostRepository(host), registry)

                val result = repo.channelPairings(host)

                assertTrue("expected failure for $payload", result.isFailure)
                assertFalse(result.isSuccess)
                assertFalse(result.exceptionOrNull() is UnauthorizedSessionException)
            }
            assertEquals(List(payloads.size) { "GET" }, methods)
            assertEquals(List(payloads.size) { "/api/channels/pairings" }, paths)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun acceptsSingleEmptyCollectionKeyAndBothEmptyCollectionKeysOverHttp() = runBlocking {
        val payloads = listOf(
            """{"pairings":[]}""",
            """{"pending":[]}""",
            """{"pairings":[],"pending":[]}""",
        )
        val server = MockWebServer()
        val methods = CopyOnWriteArrayList<String>()
        val paths = CopyOnWriteArrayList<String>()
        val index = AtomicInteger(0)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                methods += request.method.orEmpty()
                paths += request.path.orEmpty()
                val body = payloads[index.getAndIncrement()]
                return MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setBody(body)
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            payloads.forEachIndexed { idx, payload ->
                val host = hostFor(
                    baseUrl,
                    id = "host-empty-$idx",
                    scope = MobileScope.MOBILE_READONLY.wire,
                    pairedAt = 3000L + idx,
                )
                val registry = ActiveHostRegistry().apply {
                    update(baseUrl, "cds_empty_$idx", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
                }
                val repo = buildRepository(TestHostRepository(host), registry)

                val result = repo.channelPairings(host)

                assertTrue("expected success for $payload: ${result.exceptionOrNull()}", result.isSuccess)
                val overview = result.getOrThrow()
                assertTrue(overview.pending.isEmpty())
                assertTrue(overview.connected.isEmpty())
            }
            assertEquals(List(payloads.size) { "GET" }, methods)
            assertEquals(List(payloads.size) { "/api/channels/pairings" }, paths)
        } finally {
            server.shutdown()
        }
    }
}
