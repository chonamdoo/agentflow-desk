package com.agentflow.mobile.data.e2e

import com.agentflow.mobile.core.model.BusyInterval
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.PersonalAccessPolicy
import com.agentflow.mobile.core.model.PersonalActionKind
import com.agentflow.mobile.core.model.PersonalActionState
import com.agentflow.mobile.core.model.PersonalActionSummaryModel
import com.agentflow.mobile.core.model.PersonalQueryKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.data.repository.HostConnectionRepositoryImpl
import com.agentflow.mobile.data.repository.PersonalAssistRepositoryImpl
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.PersonalAssistResult
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.File
import java.nio.file.Files
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PersonalAssistRealServerE2eTest {

    private val json = NetworkModule.provideJson()

    private class MemoryProfileStore : HostProfileStore {
        private val profiles = MutableStateFlow<List<HostProfile>>(emptyList())
        private val tokens = mutableMapOf<String, String>()
        override val profilesFlow: Flow<List<HostProfile>> = profiles
        override suspend fun readProfiles(): List<HostProfile> = profiles.value
        override suspend fun saveProfiles(profiles: List<HostProfile>) {
            this.profiles.value = profiles
        }
        override suspend fun readToken(profileId: String): String? = tokens[profileId]
        override suspend fun saveToken(profileId: String, token: String?) {
            if (token == null) tokens.remove(profileId) else tokens[profileId] = token
        }
    }

    private class StaticVpnMonitor : VpnTransportMonitor {
        override val state: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override fun refresh() = Unit
    }

    private class PairedClient(
        val hostRepo: HostConnectionRepositoryImpl,
        val personalRepo: PersonalAssistRepositoryImpl,
        val okHttp: OkHttpClient,
        val scope: CoroutineScope,
    ) {
        fun shutdown() {
            scope.cancel()
            okHttp.dispatcher.executorService.shutdownNow()
            okHttp.connectionPool.evictAll()
        }
    }

    private fun createClient(): PairedClient {
        val registry = ActiveHostRegistry()
        val expiry = SessionExpiry()
        val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(okHttp, json)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val hostRepo = HostConnectionRepositoryImpl(
            store = MemoryProfileStore(),
            activeHostRegistry = registry,
            unauthenticatedApiService = NetworkModule.provideUnauthenticatedApiService(
                NetworkModule.provideUnauthenticatedOkHttpClient(),
                json,
            ),
            vpnMonitor = StaticVpnMonitor(),
            apiService = NetworkModule.provideApiService(retrofit),
            biometricKeys = object : BiometricKeyProvider {
                override fun publicKeyBase64(): String? = null
            },
            scope = scope,
            clockMs = { System.currentTimeMillis() },
            json = json,
            sessionExpiry = expiry,
        )
        val personalRepo = PersonalAssistRepositoryImpl(
            profiles = hostRepo,
            registry = registry,
            expiry = expiry,
            api = NetworkModule.providePersonalAssistApi(retrofit),
        )
        return PairedClient(hostRepo, personalRepo, okHttp, scope)
    }

    private fun locateServerBinary(): File {
        val envPath = System.getenv("AF_DESK_SERVER_BIN")
        if (!envPath.isNullOrBlank()) {
            val f = File(envPath)
            if (f.isFile && f.canExecute()) return f
        }
        val candidates = listOf(
            File("/Users/namdoo/Developer/Aiproject/agentflow-desk/server-rs/target/debug/af-desk-server"),
            File("../../server-rs/target/debug/af-desk-server"),
            File("../../../server-rs/target/debug/af-desk-server"),
        )
        return candidates.firstOrNull { it.isFile && it.canExecute() }
            ?: error("af-desk-server binary not found; set AF_DESK_SERVER_BIN")
    }

    private fun locateMigrationsDir(): File {
        val candidates = listOf(
            File("../../server-rs/crates/af-desk-db/migrations"),
            File("../../../server-rs/crates/af-desk-db/migrations"),
            File("server-rs/crates/af-desk-db/migrations"),
        )
        return candidates.firstOrNull { it.isDirectory }
            ?: error("migrations directory not found from ${File(".").absolutePath}")
    }

    private fun adminCall(
        http: OkHttpClient,
        baseUrl: String,
        token: String,
        method: String,
        path: String,
        body: String? = null,
    ): Pair<Int, String> {
        val builder = Request.Builder()
            .url("$baseUrl$path")
            .header("Authorization", "Bearer $token")
        val media = "application/json".toMediaType()
        when (method) {
            "POST" -> builder.post((body ?: "{}").toRequestBody(media))
            "PUT" -> builder.put((body ?: "{}").toRequestBody(media))
            else -> builder.get()
        }
        http.newCall(builder.build()).execute().use { resp ->
            return resp.code to (resp.body?.string() ?: "")
        }
    }

    private suspend fun pairDevice(
        http: OkHttpClient,
        baseUrl: String,
        token: String,
        client: PairedClient,
        scope: String,
        label: String,
    ): HostProfile {
        val (code, raw) = adminCall(
            http,
            baseUrl,
            token,
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"$scope","allowLoopback":true}""",
        )
        require(code == 200) { "pair failed: $code $raw" }
        val uri = json.parseToJsonElement(raw).jsonObject["pairUri"]!!.jsonPrimitive.content
        val parsed = PairingUriParser.parse(uri) as PairingParseResult.Success
        return client.hostRepo.pairFromPayload(parsed.payload, label).getOrThrow()
    }

    @Test
    fun realServerDeviceQueryConsentRevocationAndReadOnlyIsolation() = runBlocking(Dispatchers.Default) {
        val serverBin = locateServerBinary()
        val migrationsDir = locateMigrationsDir()
        val root = Files.createTempDirectory("af-2015-android-e2e-").toFile()
        listOf("data", "lock", "state", "home").forEach { File(root, it).mkdirs() }
        val token = "af2015_install_${UUID.randomUUID().toString().replace("-", "")}"
        val pb = ProcessBuilder(
            serverBin.absolutePath,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", File(root, "lock").absolutePath,
            "--data-dir", File(root, "data").absolutePath,
            "--migrations-dir", migrationsDir.absolutePath,
        )
        pb.environment()["AFDESK_TOKEN"] = token
        pb.environment()["AFDESK_HOME"] = root.absolutePath
        pb.environment()["AFDESK_LOCK_HOME"] = File(root, "lock").absolutePath
        pb.environment()["AGENT_FLOW_STATE_ROOT"] = File(root, "state").absolutePath
        pb.environment()["HOME"] = File(root, "home").absolutePath
        pb.redirectError(File(root, "server.err"))

        val process = pb.start()
        val http = OkHttpClient.Builder()
            .connectTimeout(5, TimeUnit.SECONDS)
            .readTimeout(30, TimeUnit.SECONDS)
            .build()
        val standardClient = createClient()
        val readOnlyClient = createClient()

        try {
            val readyLine = process.inputStream.bufferedReader().readLine()
                ?: error("af-desk-server exited before ready")
            val readyObj = json.parseToJsonElement(readyLine).jsonObject
            assertEquals("true", readyObj["ready"]?.jsonPrimitive?.content)
            val baseUrl = readyObj["url"]!!.jsonPrimitive.content

            pairDevice(http, baseUrl, token, standardClient, "mobile:standard", "Android-Standard")
            pairDevice(http, baseUrl, token, readOnlyClient, "mobile:readonly", "Android-ReadOnly")

            val roPresence = readOnlyClient.personalRepo.updateDevicePresence(
                online = true,
                supportedKinds = listOf(PersonalQueryKind.CALENDAR_BUSY),
            )
            assertTrue(roPresence is PersonalAssistResult.Forbidden)

            val roApprove = readOnlyClient.personalRepo.approvePersonalAction(
                PersonalActionSummaryModel(
                    actionId = "act-ro",
                    approvalId = "apr-ro",
                    owner = "owner",
                    deviceScope = "any_owner_device",
                    botId = "bot-1",
                    conversationId = "conv-1",
                    connectionId = "conn-1",
                    connectorId = "ext-1",
                    serviceKind = "gmail",
                    accountId = "user@example.com",
                    actionKind = PersonalActionKind.MAIL_SEND,
                    rawState = "pending_approval",
                    effectiveState = PersonalActionState.PENDING_APPROVAL,
                    canonicalPayloadSha256 = "sha",
                    effectFingerprint = "fp",
                    effectId = "eff",
                    permissionVersion = 1L,
                    policyEpoch = 1L,
                    expiresAtEpochMs = 1900000000000L,
                    confirmRepeat = false,
                    targetRef = "bob@example.com",
                    previewSummary = "bob@example.com",
                    approvedAt = null,
                    approvedBy = null,
                    approvedDevice = null,
                    completedAt = null,
                    outcomeCode = null,
                    externalRef = null,
                    createdAt = 1800000000000L,
                    updatedAt = 1800000000000L,
                ),
            )
            assertTrue(roApprove is PersonalAssistResult.Forbidden)

            val initialOverview = (standardClient.personalRepo.fetchOverview() as PersonalAssistResult.Success).value
            assertTrue(initialOverview.capabilities.verified)
            assertFalse(initialOverview.capabilities.deviceQuery)

            val presence = (standardClient.personalRepo.updateDevicePresence(
                online = true,
                supportedKinds = listOf(PersonalQueryKind.CALENDAR_BUSY, PersonalQueryKind.CONTACT_SELECTED),
                ttlSecs = 60L,
            ) as PersonalAssistResult.Success).value
            val deviceId = presence.deviceId
            assertTrue(deviceId.isNotBlank())
            assertTrue(presence.online)

            val (botCode, botBody) = adminCall(
                http,
                baseUrl,
                token,
                "POST",
                "/api/bots",
                """{"slug":"bot-pa17","displayName":"PA17 Device Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}}""",
            )
            assertTrue("create bot failed: $botCode $botBody", botCode in 200..201)
            val botObj = json.parseToJsonElement(botBody).jsonObject
            val botId = botObj["bot"]?.jsonObject?.get("botId")?.jsonPrimitive?.content
                ?: botObj["botId"]?.jsonPrimitive?.content
                ?: error("missing botId in $botBody")

            val convId = "conv-$botId"
            val (permCode, permBody) = adminCall(
                http,
                baseUrl,
                token,
                "PUT",
                "/api/personal-connections/device-permission",
                """{"deviceId":"$deviceId","botId":"$botId","conversationId":"$convId","queryKind":"calendar_busy","allow":true}""",
            )
            assertEquals("permission grant failed: $permBody", 200, permCode)

            val grantedOverview = (standardClient.personalRepo.fetchOverview() as PersonalAssistResult.Success).value
            assertTrue(grantedOverview.capabilities.deviceQuery)

            val queryDeferred = async(Dispatchers.IO) {
                adminCall(
                    http,
                    baseUrl,
                    token,
                    "POST",
                    "/api/personal-connections/device/query",
                    """
                    {
                      "requestId": "req-e2e-cal-1",
                      "deviceId": "$deviceId",
                      "botId": "$botId",
                      "conversationId": "$convId",
                      "queryKind": "calendar_busy",
                      "scope": {
                        "timeZone": "Asia/Seoul",
                        "start": "2026-12-20T09:00:00+09:00",
                        "end": "2026-12-20T18:00:00+09:00"
                      },
                      "timeoutMs": 15000
                    }
                    """.trimIndent(),
                )
            }

            var pending = emptyList<com.agentflow.mobile.core.model.PendingDeviceQueryRequest>()
            repeat(30) {
                val res = standardClient.personalRepo.fetchPendingDeviceQueries()
                if (res is PersonalAssistResult.Success && res.value.isNotEmpty()) {
                    pending = res.value
                    return@repeat
                }
                delay(100)
            }
            assertEquals(1, pending.size)
            val req = pending[0]
            assertEquals("req-e2e-cal-1", req.requestId)
            assertEquals(PersonalQueryKind.CALENDAR_BUSY, req.queryKind)

            val busyIntervals = PersonalAccessPolicy.filterAndClampBusyIntervals(
                rawIntervals = listOf(
                    1797728400000L to 1797732000000L,
                ),
                windowStartIso = "2026-12-20T09:00:00+09:00",
                windowEndIso = "2026-12-20T18:00:00+09:00",
            )
            assertEquals(1, busyIntervals.size)

            val respondRes = standardClient.personalRepo.respondToDeviceQuery(
                request = req,
                accepted = true,
                busyIntervals = busyIntervals,
            )
            assertTrue("respond failed: $respondRes", respondRes is PersonalAssistResult.Success)

            val (queryCode, queryBody) = queryDeferred.await()
            assertEquals("query response failed: $queryBody", 200, queryCode)
            val queryJson = json.parseToJsonElement(queryBody).jsonObject
            assertEquals("accepted", queryJson["status"]?.jsonPrimitive?.content)
            val resultBusy = queryJson["result"]!!.jsonObject["busy"]!!.jsonArray
            assertEquals(1, resultBusy.size)
            assertEquals(setOf("start", "end"), resultBusy[0].jsonObject.keys)
            assertFalse(queryBody.contains("title"))

            val (revokeCode, _) = adminCall(
                http,
                baseUrl,
                token,
                "PUT",
                "/api/personal-connections/device-permission",
                """{"deviceId":"$deviceId","botId":"$botId","conversationId":"$convId","queryKind":"calendar_busy","allow":false}""",
            )
            assertEquals(200, revokeCode)
            val revokedOverview = (standardClient.personalRepo.fetchOverview() as PersonalAssistResult.Success).value
            assertFalse(revokedOverview.capabilities.deviceQuery)

            val handoffRes = standardClient.personalRepo.fetchWebHandoffSessionStatus("ws-e2e-check")
            assertFalse(handoffRes is PersonalAssistResult.Success)
        } finally {
            standardClient.shutdown()
            readOnlyClient.shutdown()
            http.dispatcher.executorService.shutdownNow()
            http.connectionPool.evictAll()
            process.destroy()
            if (!process.waitFor(10, TimeUnit.SECONDS)) {
                process.destroyForcibly()
            }
            root.deleteRecursively()
        }
    }
}
