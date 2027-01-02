package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.LiveCapabilityState
import com.agentflow.mobile.core.model.LiveSurfaceCapabilities
import com.agentflow.mobile.core.model.LiveSurfaceFrameCodec
import com.agentflow.mobile.core.model.LiveSurfaceInputAction
import com.agentflow.mobile.core.model.LiveSurfaceKind
import com.agentflow.mobile.core.model.decodeLiveSurfaceFrame
import com.agentflow.mobile.core.model.validateLiveSurfaceText
import com.agentflow.mobile.core.model.validateNormalizedPoint
import com.agentflow.mobile.core.network.api.LiveSurfaceApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.LiveSurfaceServerEvent
import com.agentflow.mobile.core.network.realtime.LiveSurfaceWsClient
import com.agentflow.mobile.core.network.realtime.parseServerEvent
import com.agentflow.mobile.data.mapper.LiveSurfaceCapabilityMapper
import com.agentflow.mobile.domain.repository.LiveSurfaceHttpException
import java.io.File
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LiveSurfaceContractAndRepoTest {
    private val json = Json { ignoreUnknownKeys = true }

    private class FakeHostRepository : com.agentflow.mobile.domain.repository.HostConnectionRepository {
        private val profile = com.agentflow.mobile.core.model.HostProfile(
            id = "pair-desk",
            displayName = "desk.tail9f.ts.net",
            baseUrl = "https://desk.tail9f.ts.net",
            transportKind = com.agentflow.mobile.core.model.TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            isActive = true,
        )
        override val profiles = kotlinx.coroutines.flow.MutableStateFlow(listOf(profile))
        override val activeProfile = kotlinx.coroutines.flow.MutableStateFlow<com.agentflow.mobile.core.model.HostProfile?>(profile)
        override val vpnState = kotlinx.coroutines.flow.MutableStateFlow(com.agentflow.mobile.core.model.VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: com.agentflow.mobile.core.model.HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: com.agentflow.mobile.core.model.PairingPayload, deviceLabel: String) = Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "cds_token"
        override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
    }

    private fun fixture(name: String): JsonObject {
        val candidates = listOf(
            File("../../../design/fixtures/live-surface/v1/$name"),
            File("design/fixtures/live-surface/v1/$name"),
            File("../../design/fixtures/live-surface/v1/$name"),
        )
        val file = candidates.firstOrNull { it.isFile }
            ?: error("Fixture not found: $name (cwd=${File(".").absolutePath})")
        return json.parseToJsonElement(file.readText()).jsonObject
    }

    private fun hexToBytes(hex: String): ByteArray {
        val len = hex.length
        return ByteArray(len / 2) { index ->
            hex.substring(index * 2, index * 2 + 2).toInt(16).toByte()
        }
    }

    @Test
    fun fixture05BinaryFrameHeaderVectorsDecodeAndRejectInvalidHeaders() {
        val root = fixture("05-binary-frame-header.json")
        val validHeaders = root.getValue("validHeaders").jsonArray
        assertEquals(2, validHeaders.size)
        validHeaders.forEach { el ->
            val obj = el.jsonObject
            val name = obj.getValue("name").jsonPrimitive.content
            val headerBytes = hexToBytes(obj.getValue("hex").jsonPrimitive.content)
            assertNull("$name empty payload", decodeLiveSurfaceFrame(headerBytes))
            val payload = byteArrayOf(0x01, 0x02, 0x03)
            val decoded = requireNotNull(decodeLiveSurfaceFrame(headerBytes + payload)) { name }
            val exp = obj.getValue("header").jsonObject
            assertEquals(name, exp.getValue("version").jsonPrimitive.int, decoded.header.version)
            assertEquals(
                name,
                LiveSurfaceFrameCodec.entries.first { it.wire == exp.getValue("codec").jsonPrimitive.content },
                decoded.header.codec,
            )
            assertEquals(name, exp.getValue("rotationDeg").jsonPrimitive.int, decoded.header.rotationDeg)
            assertEquals(name, exp.getValue("generation").jsonPrimitive.long, decoded.header.generation)
            assertEquals(name, exp.getValue("frameSeq").jsonPrimitive.long, decoded.header.frameSeq)
            assertEquals(name, exp.getValue("timestampMs").jsonPrimitive.long, decoded.header.timestampMs)
            assertEquals(name, exp.getValue("width").jsonPrimitive.int, decoded.header.width)
            assertEquals(name, exp.getValue("height").jsonPrimitive.int, decoded.header.height)
            assertTrue(name, payload.contentEquals(decoded.payload))
        }

        val invalidHeaders = root.getValue("invalidHeaders").jsonArray
        assertEquals(7, invalidHeaders.size)
        invalidHeaders.forEach { el ->
            val obj = el.jsonObject
            val name = obj.getValue("name").jsonPrimitive.content
            assertNull(name, decodeLiveSurfaceFrame(hexToBytes(obj.getValue("hex").jsonPrimitive.content)))
        }
    }

    @Test
    fun inputValidationRejectsOutOfBoundsCoordinatesComposingAndOversizedText() {
        val wsClient = LiveSurfaceWsClient(NetworkModule.provideUnauthenticatedOkHttpClient())
        assertTrue(validateNormalizedPoint(0.5, 0.85))
        assertFalse(validateNormalizedPoint(1.2, 0.5))
        assertFalse(validateNormalizedPoint(0.5, -0.05))
        assertFalse(validateNormalizedPoint(Double.NaN, 0.5))

        assertNull(wsClient.encodeInputAction(LiveSurfaceInputAction.Tap(1.2, 0.5)))
        assertNull(wsClient.encodeInputAction(LiveSurfaceInputAction.Swipe(0.2, 0.2, 0.2, 1.01, 200)))
        assertNull(wsClient.encodeInputAction(LiveSurfaceInputAction.Text("한", composing = true)))
        assertNotNull(validateLiveSurfaceText("한", isComposing = true))
        assertNotNull(validateLiveSurfaceText("a".repeat(4_097), isComposing = false))
        assertNotNull(wsClient.encodeInputAction(LiveSurfaceInputAction.Text("오늘의 운동", composing = false)))
    }

    @Test
    fun fixture01ListAndTicketEnforceTicketScope() = runTest {
        val root = fixture("01-rest-and-ticket.json")
        val listJson = root.getValue("listResponse").toString()
        val ticketJson = root.getValue("ticketResponse").toString()

        val server = MockWebServer()
        server.start()
        try {
            val hosts = FakeHostRepository()
            val baseUrl = server.url("/").toString().trimEnd('/')
            hosts.activeProfile.value = requireNotNull(hosts.activeProfile.value).copy(baseUrl = baseUrl)
            val registry = ActiveHostRegistry().apply { update(baseUrl, "tok-1") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideRetrofit(client, json).create(LiveSurfaceApi::class.java)
            val repo = LiveSurfaceRepositoryImpl(hosts, api, LiveSurfaceWsClient(client))

            server.enqueue(MockResponse().setResponseCode(200).setBody(listJson))
            val surfaces = repo.listSurfaces("sess-001").getOrThrow()
            val listReq = server.takeRequest()
            assertEquals("GET /api/sessions/sess-001/live-surfaces", "${listReq.method} ${listReq.path}")
            assertEquals(3, surfaces.size)
            assertEquals(LiveSurfaceKind.ANDROID, surfaces[0].kind)
            assertTrue(surfaces[0].actions.back)
            assertFalse(surfaces[1].actions.back)
            assertTrue(surfaces[2].actions.back)

            val readyEvent = parseServerEvent(
                """{"type":"ready","surfaceId":"surf-and-001","state":"live","generation":1,"controlEpoch":2,"controlOwner":"agent","canControl":true,"actions":{"tap":true,"swipe":true,"unicodeText":false,"home":true,"back":false,"enter":true}}""",
                json,
            ) as LiveSurfaceServerEvent.Ready
            val parsedActions = requireNotNull(readyEvent.actions)
            assertTrue(parsedActions.tap)
            assertTrue(parsedActions.swipe)
            assertFalse(parsedActions.unicodeText)
            assertTrue(parsedActions.home)
            assertFalse(parsedActions.back)
            assertTrue(parsedActions.enter)

            server.enqueue(MockResponse().setResponseCode(200).setBody(ticketJson))
            val ticket = repo.issueTicket("surf-and-001").getOrThrow()
            val ticketReq = server.takeRequest()
            assertEquals("POST /api/live-surfaces/surf-and-001/ticket", "${ticketReq.method} ${ticketReq.path}")
            assertEquals("live_surface", ticket.ticketScope)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"surfaceId":"surf-and-001","ticket":"bad","wsPath":"/ws","expiresAt":"","ttlSecs":30,"ticketScope":"general_ws","canControl":false}""",
                ),
            )
            assertTrue(repo.issueTicket("surf-and-001").isFailure)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun createSendsContractBodyKeepsServerReasonAndOnlyListsRunningEmulators() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val hosts = FakeHostRepository()
            val baseUrl = server.url("/").toString().trimEnd('/')
            hosts.activeProfile.value = requireNotNull(hosts.activeProfile.value).copy(baseUrl = baseUrl)
            val registry = ActiveHostRegistry().apply { update(baseUrl, "tok-1") }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideRetrofit(client, NetworkModule.provideJson()).create(LiveSurfaceApi::class.java)
            val repo = LiveSurfaceRepositoryImpl(hosts, api, LiveSurfaceWsClient(client))

            server.enqueue(
                MockResponse().setResponseCode(201).setBody("""{"surfaceId":"s-1","sessionId":"sess-1","kind":"ios","state":"live"}"""),
            )
            assertEquals(LiveSurfaceKind.IOS, repo.createSurface("sess-1", LiveSurfaceKind.IOS, null).getOrThrow().kind)
            val request = server.takeRequest()
            assertEquals("POST /api/sessions/sess-1/live-surfaces", "${request.method} ${request.path}")
            assertEquals(
                json.parseToJsonElement("""{"kind":"ios","viewerMode":"mobile_single","maxFps":15}"""),
                json.parseToJsonElement(request.body.readUtf8()),
            )

            server.enqueue(
                MockResponse().setResponseCode(503).setBody(
                    """{"error":{"code":"capability_unavailable","message":"off","capability":"live.ios","reason":"missing_dependency"}}""",
                ),
            )
            val failure = repo.createSurface("sess-1", LiveSurfaceKind.IOS, null).exceptionOrNull() as LiveSurfaceHttpException
            assertEquals(
                listOf<Any?>(503, "capability_unavailable", "missing_dependency"),
                listOf(failure.statusCode, failure.code, failure.reason),
            )

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"devices":[{"platform":"android","deviceId":"avd:Tablet","name":"Tablet","state":"stopped","canBoot":false,"bootBlockedReason":"Project-scoped mobile sessions cannot boot or shut down shared host devices."},{"platform":"android","deviceId":"avd:Legacy","name":"Legacy","state":"stopped"},{"platform":"android","deviceId":"emulator-5554","name":"Pixel 8","state":"device"},{"platform":"android","deviceId":"R3CN30","name":"내 휴대폰","state":"device"},{"platform":"android","deviceId":"avd:","name":"Empty","state":"stopped"},{"platform":"android","deviceId":"avd:-flag","name":"Flag","state":"stopped"},{"platform":"android","deviceId":"avd:../x","name":"Traversal","state":"stopped"},{"platform":"android","deviceId":"avd:a b","name":"Space","state":"stopped"},{"platform":"android","deviceId":"emulator-5556","name":"Old","state":"offline"},{"platform":"ios","deviceId":"emulator-9","name":"iPhone","state":"device"}]}""",
                ),
            )
            val targets = repo.listAndroidTargets().getOrThrow()
            assertEquals(listOf("emulator-5554", "avd:Tablet", "avd:Legacy"), targets.map { it.id })
            assertEquals(listOf(false, true, true), targets.map { it.isStopped })
            assertEquals(listOf(null, false, null), targets.map { it.canBoot })
            assertEquals(listOf(false, true, false), targets.map { it.isBootBlocked })
            assertEquals(
                "Project-scoped mobile sessions cannot boot or shut down shared host devices.",
                targets[1].bootBlockedReason,
            )

            assertTrue(repo.shutdownDevice(LiveSurfaceKind.ANDROID, "avd:Tablet").isFailure)
            assertTrue(repo.shutdownDevice(LiveSurfaceKind.ANDROID, "R3CN30").isFailure)
            assertTrue(repo.shutdownDevice(LiveSurfaceKind.CHROME, "chrome").isFailure)
            server.takeRequest()
            server.takeRequest()
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"ok":true}"""))
            assertTrue(repo.shutdownDevice(LiveSurfaceKind.ANDROID, "emulator-5554").isSuccess)
            val shutdownReq = server.takeRequest()
            assertEquals("POST /api/qa/mobile/devices/android/emulator-5554/shutdown", "${shutdownReq.method} ${shutdownReq.path}")

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"devices":[{"platform":"ios","deviceId":"8010C576-41B5-4C64-BA6C-8D3CE304109B","name":"iPhone 17","state":"Booted"},{"platform":"ios","deviceId":"9010C576-41B5-4C64-BA6C-8D3CE304109B","name":"Old iPhone","state":"Shutdown"},{"platform":"ios","deviceId":"booted","name":"Alias","state":"Booted"},{"platform":"android","deviceId":"emulator-5554","name":"Pixel 8","state":"device"}]}""",
                ),
            )
            val iosTargets = repo.listIosTargets().getOrThrow()
            assertEquals(listOf("8010C576-41B5-4C64-BA6C-8D3CE304109B"), iosTargets.map { it.id })
            assertEquals(listOf(false), iosTargets.map { it.isStopped })
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun capabilityMapperTreatsMissingUnknownAndNewSchemaAsNotReported() {
        fun map(raw: String) = LiveSurfaceCapabilityMapper.map(json.decodeFromString<CapabilitiesSnapshotDto>(raw))
        val mixed = map(
            """{"schema":1,"items":{"live.surface":{"state":"available"},"live.android":{"state":"available"},"live.ios":{"state":"unavailable","reason":"unsupported_platform"},"live.chrome":{"state":"soon"}}}""",
        )
        assertEquals(LiveCapabilityState.Available, mixed.forKind(LiveSurfaceKind.ANDROID))
        assertEquals(LiveCapabilityState.Unavailable("unsupported_platform"), mixed.forKind(LiveSurfaceKind.IOS))
        assertEquals(LiveCapabilityState.Missing, mixed.forKind(LiveSurfaceKind.CHROME))
        assertFalse(mixed.remoteControlAvailable)

        assertEquals(LiveSurfaceCapabilities(), map("""{"schema":2,"items":{"live.surface":{"state":"available"}}}"""))
        val withoutSurface = map("""{"schema":1,"items":{"live.android":{"state":"available"}}}""")
        assertFalse(withoutSurface.isReported)
        assertEquals(LiveCapabilityState.Missing, withoutSurface.forKind(LiveSurfaceKind.ANDROID))
    }
}
