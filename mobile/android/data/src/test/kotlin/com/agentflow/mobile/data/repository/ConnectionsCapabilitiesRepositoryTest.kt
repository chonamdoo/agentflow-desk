package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.ExternalConnectorKind
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.ConnectionsCapabilitiesResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.ConnectionsCapabilitiesMapper
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import dagger.Lazy
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.SerializationException
import kotlinx.serialization.decodeFromString
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ConnectionsCapabilitiesRepositoryTest {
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

    private val exactServerCapabilitiesJson = """
        {
          "channels": [
            {"id":"gmail","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"imap","canReceive":true,"canDraft":false,"canSendAfterApproval":false,"supportsSmtp":false,"readOnlyMode":true,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"telegram","canReceive":true,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":true},
            {"id":"slack","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"discord","canReceive":true,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"whatsapp","canReceive":true,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"x","canReceive":false,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"linkedin","canReceive":false,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"threads","canReceive":true,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"webhook","canReceive":true,"canDraft":false,"canSendAfterApproval":false,"supportsSmtp":false,"readOnlyMode":true,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"personal_mail","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
            {"id":"personal_calendar","canReceive":true,"canDraft":false,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false}
          ],
          "mcp": {
            "scopeModes": ["all_allowed_bots", "selected_bots_only"],
            "desktopOnlyInstall": true
          },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only", "no_tools", "no_host_access"],
            "oneClickRevoke": true,
            "catalog": [
              {"id": "muse_ai", "status": "planned"},
              {"id": "pickle", "status": "planned"}
            ]
          }
        }
    """.trimIndent()

    @Test
    fun decodesExactServerCapabilitiesFixtureOverGetForStandardAndReadonlyScopes() = runBlocking {
        val server = MockWebServer()
        val methods = CopyOnWriteArrayList<String>()
        val paths = CopyOnWriteArrayList<String>()
        val authHeaders = CopyOnWriteArrayList<String>()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                methods += request.method.orEmpty()
                paths += request.path.orEmpty()
                authHeaders += request.getHeader("Authorization").orEmpty()
                return MockResponse()
                    .setResponseCode(200)
                    .setHeader("Content-Type", "application/json")
                    .setHeader("Cache-Control", "no-store")
                    .setBody(exactServerCapabilitiesJson)
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            for (scope in listOf(MobileScope.MOBILE_STANDARD.wire, MobileScope.MOBILE_READONLY.wire)) {
                val host = hostFor(baseUrl, id = "host-$scope", scope = scope, pairedAt = 1700000000000L)
                val profiles = TestHostRepository(host)
                val registry = ActiveHostRegistry().apply {
                    update(baseUrl, "cds_cap_token", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs)
                }
                val repo = buildRepository(profiles, registry)

                val result = repo.connectionsCapabilities(host)

                assertTrue("scope $scope failed: ${result.exceptionOrNull()}", result.isSuccess)
                val caps = result.getOrThrow()
                assertEquals(12, caps.channels.size)

                val gmail = requireNotNull(caps.channelForKind(ExternalConnectorKind.GMAIL))
                assertTrue(gmail.canReceive)
                assertTrue(gmail.canDraft)
                assertTrue(gmail.canSendAfterApproval)
                assertFalse(gmail.supportsSmtp)
                assertFalse(gmail.readOnlyMode)
                assertTrue(gmail.requiresDesktopSetup)

                val imap = requireNotNull(caps.channelForKind(ExternalConnectorKind.IMAP_SMTP))
                assertEquals("imap", imap.id)
                assertTrue(imap.canReceive)
                assertFalse(imap.canDraft)
                assertFalse(imap.canSendAfterApproval)
                assertFalse(imap.supportsSmtp)
                assertTrue(imap.readOnlyMode)

                val threads = requireNotNull(caps.channelForKind(ExternalConnectorKind.THREADS))
                assertTrue(threads.canReceive)
                assertFalse(threads.canDraft)
                assertTrue(threads.canSendAfterApproval)
                assertFalse(threads.readOnlyMode)

                val telegram = requireNotNull(caps.channelForKind(ExternalConnectorKind.TELEGRAM))
                assertFalse(telegram.canDraft)
                assertTrue(telegram.supportsAutoIngest)

                val slack = requireNotNull(caps.channelForKind(ExternalConnectorKind.SLACK))
                assertTrue(slack.canDraft)

                val discord = requireNotNull(caps.channelForKind(ExternalConnectorKind.DISCORD))
                assertFalse(discord.canDraft)

                val whatsapp = requireNotNull(caps.channelForKind(ExternalConnectorKind.WHATSAPP))
                assertTrue(whatsapp.canReceive)
                assertFalse(whatsapp.canDraft)
                assertTrue(whatsapp.canSendAfterApproval)
                assertFalse(whatsapp.supportsAutoIngest)

                val x = requireNotNull(caps.channelForKind(ExternalConnectorKind.X))
                assertFalse(x.canReceive)
                assertFalse(x.canDraft)
                assertTrue(x.canSendAfterApproval)

                val linkedin = requireNotNull(caps.channelForKind(ExternalConnectorKind.LINKEDIN))
                assertFalse(linkedin.canReceive)
                assertFalse(linkedin.canDraft)
                assertTrue(linkedin.canSendAfterApproval)

                assertNotNull(caps.channelById("webhook"))
                assertTrue(requireNotNull(caps.channelById("webhook")).readOnlyMode)
                assertNotNull(caps.channelById("personal_mail"))
                assertNotNull(caps.channelById("personal_calendar"))

                assertEquals(listOf("all_allowed_bots", "selected_bots_only"), caps.mcp.scopeModes)
                assertTrue(caps.mcp.desktopOnlyInstall)

                assertFalse(caps.externalBots.pairingSupported)
                assertTrue(caps.externalBots.optInDefaultOff)
                assertEquals(
                    listOf("read_only", "no_tools", "no_host_access"),
                    caps.externalBots.fixedSecurityLocks,
                )
                assertTrue(caps.externalBots.oneClickRevoke)
                assertEquals(2, caps.externalBots.catalog.size)
                assertEquals("muse_ai", caps.externalBots.catalog[0].id)
                assertEquals("planned", caps.externalBots.catalog[0].status)
                assertEquals("pickle", caps.externalBots.catalog[1].id)
                assertEquals("planned", caps.externalBots.catalog[1].status)
            }

            assertEquals(listOf("GET", "GET"), methods)
            assertEquals(listOf("/api/connections/capabilities", "/api/connections/capabilities"), paths)
            assertFalse(paths.any { it.contains("external-bots") })
            assertEquals(listOf("Bearer cds_cap_token", "Bearer cds_cap_token"), authHeaders)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun rejectsStaleResultWhenActiveHostChangesMidFlight() = runBlocking {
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
                    .setBody(exactServerCapabilitiesJson)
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

            val deferred = async(Dispatchers.IO) { repo.connectionsCapabilities(hostA) }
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
    fun propagatesCancellationAndFailsClosedOnErrorsAndMalformedPayloads() = runBlocking {
        val server = MockWebServer()
        val requestArrived = CountDownLatch(1)
        val allowResponse = CountDownLatch(1)
        val cancelCheck = AtomicBoolean(true)
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                if (cancelCheck.getAndSet(false)) {
                    requestArrived.countDown()
                    allowResponse.await(5, TimeUnit.SECONDS)
                    return MockResponse().setResponseCode(200).setBody(exactServerCapabilitiesJson)
                }
                return when (request.getHeader("Authorization")) {
                    "Bearer cds_401" -> MockResponse().setResponseCode(401).setBody("""{"error":{"code":"unauthorized"}}""")
                    "Bearer cds_403" -> MockResponse().setResponseCode(403).setBody("""{"error":{"code":"forbidden"}}""")
                    "Bearer cds_500" -> MockResponse().setResponseCode(500).setBody("""{"error":{"message":"internal_secret"}}""")
                    "Bearer cds_missing" -> MockResponse().setResponseCode(200).setBody("""{"channels":[]}""")
                    "Bearer cds_dup" -> MockResponse().setResponseCode(200).setBody(
                        """
                        {
                          "channels": [
                            {"id":"gmail","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},
                            {"id":" GMAIL ","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false}
                          ],
                          "mcp": {"scopeModes":["all_allowed_bots"],"desktopOnlyInstall":true},
                          "externalBots": {"pairingSupported":false,"optInDefaultOff":true,"fixedSecurityLocks":["read_only"],"oneClickRevoke":true,"catalog":[]}
                        }
                        """.trimIndent(),
                    )
                    "Bearer cds_blank_cat" -> MockResponse().setResponseCode(200).setBody(
                        """
                        {
                          "channels": [{"id":"gmail","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false}],
                          "mcp": {"scopeModes":["all_allowed_bots"],"desktopOnlyInstall":true},
                          "externalBots": {"pairingSupported":false,"optInDefaultOff":true,"fixedSecurityLocks":["read_only"],"oneClickRevoke":true,"catalog":[{"id":" ","status":"planned"}]}
                        }
                        """.trimIndent(),
                    )
                    else -> MockResponse().setResponseCode(200).setBody("not-json")
                }
            }
        }
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')

            val cancelHost = hostFor(baseUrl, id = "host-cancel", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1000L)
            val cancelRepo = buildRepository(
                TestHostRepository(cancelHost),
                ActiveHostRegistry().apply { update(baseUrl, "cds_cancel", hostId = cancelHost.id, pairedAtEpochMs = cancelHost.pairedAtEpochMs) },
            )
            val outcome = AtomicReference<Any?>(null)
            val job = async(Dispatchers.IO) {
                outcome.set(cancelRepo.connectionsCapabilities(cancelHost))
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
            assertTrue(cancelled)
            assertNull(outcome.get())

            val host401 = hostFor(baseUrl, id = "host-401", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1001L)
            val expiry = SessionExpiry()
            val repo401 = buildRepository(
                TestHostRepository(host401),
                ActiveHostRegistry().apply { update(baseUrl, "cds_401", hostId = host401.id, pairedAtEpochMs = host401.pairedAtEpochMs) },
                expiry,
            )
            assertTrue(repo401.connectionsCapabilities(host401).exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(expiry.isExpired(host401))

            for ((idx, token) in listOf("cds_403", "cds_500", "cds_missing", "cds_dup", "cds_blank_cat", "cds_bad").withIndex()) {
                val host = hostFor(baseUrl, id = "host-$idx", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 1010L + idx)
                val repo = buildRepository(
                    TestHostRepository(host),
                    ActiveHostRegistry().apply { update(baseUrl, token, hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs) },
                )
                val res = repo.connectionsCapabilities(host)
                assertTrue("expected failure for $token", res.isFailure)
                assertFalse(res.exceptionOrNull()?.message.orEmpty().contains("internal_secret"))
            }
        } finally {
            allowResponse.countDown()
            server.shutdown()
        }
    }

    private fun capabilitiesPayload(
        channels: String = """[{"id":"gmail","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false}]""",
        scopeModes: String = """["all_allowed_bots"]""",
        fixedSecurityLocks: String = """["read_only"]""",
        catalog: String = """[{"id":"muse_ai","status":"planned"}]""",
    ): String = """
        {
          "channels": $channels,
          "mcp": {"scopeModes":$scopeModes,"desktopOnlyInstall":true},
          "externalBots": {"pairingSupported":false,"optInDefaultOff":true,"fixedSecurityLocks":$fixedSecurityLocks,"oneClickRevoke":true,"catalog":$catalog}
        }
    """.trimIndent()

    private fun runMapperRejectionCase(body: String, label: String, expectedError: String) = runBlocking {
        val dto = NetworkModule.provideJson().decodeFromString<ConnectionsCapabilitiesResponseDto>(body)
        val mapperError = try {
            ConnectionsCapabilitiesMapper.map(dto)
            null
        } catch (error: SerializationException) {
            error
        }
        assertNotNull("expected SerializationException for $label", mapperError)
        assertEquals("unexpected mapper error for $label", expectedError, mapperError?.message)

        val server = MockWebServer()
        server.enqueue(MockResponse().setResponseCode(200).setBody(body))
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = hostFor(baseUrl, id = "host-$label", scope = MobileScope.MOBILE_STANDARD.wire, pairedAt = 2000L)
            val repo = buildRepository(
                TestHostRepository(host),
                ActiveHostRegistry().apply { update(baseUrl, "cds_$label", hostId = host.id, pairedAtEpochMs = host.pairedAtEpochMs) },
            )
            val result = repo.connectionsCapabilities(host)
            assertTrue("expected rejection for $label", result.isFailure)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun rejectsEmptyChannels() {
        runMapperRejectionCase(
            capabilitiesPayload(channels = "[]"),
            "empty_channels",
            "Channel capabilities must not be empty",
        )
    }

    @Test
    fun rejectsBlankChannelId() {
        runMapperRejectionCase(
            capabilitiesPayload(
                channels = """[{"id":" ","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false}]""",
            ),
            "blank_channel_id",
            "Channel capability id must not be blank",
        )
    }

    @Test
    fun rejectsDuplicateChannelId() {
        runMapperRejectionCase(
            capabilitiesPayload(
                channels = """[{"id":"gmail","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false},{"id":" GMAIL ","canReceive":true,"canDraft":true,"canSendAfterApproval":true,"supportsSmtp":false,"readOnlyMode":false,"requiresDesktopSetup":true,"supportsAutoIngest":false}]""",
            ),
            "dup_channels",
            "Duplicate channel capability id: gmail",
        )
    }

    @Test
    fun rejectsEmptyCatalog() {
        runMapperRejectionCase(
            capabilitiesPayload(catalog = "[]"),
            "empty_catalog",
            "External bot catalog must not be empty",
        )
    }

    @Test
    fun rejectsBlankCatalogId() {
        runMapperRejectionCase(
            capabilitiesPayload(catalog = """[{"id":" ","status":"planned"}]"""),
            "blank_catalog_id",
            "External bot catalog entry must include id and status",
        )
    }

    @Test
    fun rejectsBlankCatalogStatus() {
        runMapperRejectionCase(
            capabilitiesPayload(catalog = """[{"id":"muse_ai","status":" "}]"""),
            "blank_catalog_status",
            "External bot catalog entry must include id and status",
        )
    }

    @Test
    fun rejectsDuplicateCatalogId() {
        runMapperRejectionCase(
            capabilitiesPayload(catalog = """[{"id":"muse_ai","status":"planned"},{"id":" MUSE_AI ","status":"planned"}]"""),
            "dup_catalog_id",
            "Duplicate external bot catalog id: muse_ai",
        )
    }

    @Test
    fun rejectsEmptyScopeModes() {
        runMapperRejectionCase(
            capabilitiesPayload(scopeModes = "[]"),
            "empty_scope_modes",
            "MCP scopeModes must not be empty",
        )
    }

    @Test
    fun rejectsBlankScopeMode() {
        runMapperRejectionCase(
            capabilitiesPayload(scopeModes = """[" "]"""),
            "blank_scope_mode",
            "MCP scopeMode must not be blank",
        )
    }

    @Test
    fun rejectsDuplicateScopeModes() {
        runMapperRejectionCase(
            capabilitiesPayload(scopeModes = """["all_allowed_bots"," ALL_ALLOWED_BOTS "]"""),
            "dup_scope_modes",
            "Duplicate MCP scopeMode: all_allowed_bots",
        )
    }

    @Test
    fun rejectsEmptySecurityLocks() {
        runMapperRejectionCase(
            capabilitiesPayload(fixedSecurityLocks = "[]"),
            "empty_locks",
            "External bot fixedSecurityLocks must not be empty",
        )
    }

    @Test
    fun rejectsBlankSecurityLock() {
        runMapperRejectionCase(
            capabilitiesPayload(fixedSecurityLocks = """[" "]"""),
            "blank_lock",
            "External bot fixedSecurityLock must not be blank",
        )
    }

    @Test
    fun rejectsDuplicateSecurityLocks() {
        runMapperRejectionCase(
            capabilitiesPayload(fixedSecurityLocks = """["read_only"," READ_ONLY "]"""),
            "dup_locks",
            "Duplicate external bot fixedSecurityLock: read_only",
        )
    }
}
