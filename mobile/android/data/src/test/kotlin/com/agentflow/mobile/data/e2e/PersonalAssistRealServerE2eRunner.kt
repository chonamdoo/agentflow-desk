package com.agentflow.mobile.data.e2e

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.PendingDeviceQueryRequest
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

object PersonalAssistRealServerE2eRunner {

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
        override suspend fun forgetUnlistedTokens() {
            tokens.keys.retainAll(profiles.value.map { it.id }.toSet())
        }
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

    @JvmStatic
    fun main(args: Array<String>) {
        val serverBin = args.getOrNull(0)
            ?: System.getenv("AF_DESK_SERVER_BIN")
            ?: error("arg[0] or AF_DESK_SERVER_BIN: af-desk-server binary")
        val migrationsDir = args.getOrNull(1)
            ?: System.getenv("AF_DESK_MIGRATIONS_DIR")
            ?: error("arg[1] or AF_DESK_MIGRATIONS_DIR: migrations dir")
        runJourney(File(serverBin), File(migrationsDir))
    }

    fun runJourney(serverBin: File, migrationsDir: File) = runBlocking(Dispatchers.Default) {
        require(serverBin.isFile && serverBin.canExecute()) { "server binary not executable: $serverBin" }
        require(migrationsDir.isDirectory) { "migrations dir not found: $migrationsDir" }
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
            require(readyObj["ready"]?.jsonPrimitive?.content == "true") { "unexpected ready line: $readyLine" }
            val baseUrl = readyObj["url"]!!.jsonPrimitive.content

            pairDevice(http, baseUrl, token, standardClient, "mobile:standard", "Android-Standard")
            pairDevice(http, baseUrl, token, readOnlyClient, "mobile:readonly", "Android-ReadOnly")

            val roPresence = readOnlyClient.personalRepo.updateDevicePresence(
                online = true,
                supportedKinds = listOf(PersonalQueryKind.CALENDAR_BUSY),
            )
            require(roPresence is PersonalAssistResult.Forbidden) { "readonly presence must be forbidden" }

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
            require(roApprove is PersonalAssistResult.Forbidden) { "readonly approve must be forbidden" }

            val initialOverview = (standardClient.personalRepo.fetchOverview() as PersonalAssistResult.Success).value
            require(initialOverview.capabilities.verified) { "capabilities must be verified" }
            require(!initialOverview.capabilities.deviceQuery) { "device_query must start disabled" }

            val presence = (standardClient.personalRepo.updateDevicePresence(
                online = true,
                supportedKinds = listOf(PersonalQueryKind.CALENDAR_BUSY, PersonalQueryKind.CONTACT_SELECTED),
                ttlSecs = 60L,
            ) as PersonalAssistResult.Success).value
            val deviceId = presence.deviceId
            require(deviceId.isNotBlank() && presence.online) { "presence must report online deviceId" }

            val (botCode, botBody) = adminCall(
                http,
                baseUrl,
                token,
                "POST",
                "/api/bots",
                """{"slug":"bot-pa17","displayName":"PA17 Device Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}}""",
            )
            require(botCode in 200..201) { "create bot failed: $botCode $botBody" }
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
            require(permCode == 200) { "permission grant failed: $permCode $permBody" }

            val grantedOverview = (standardClient.personalRepo.fetchOverview() as PersonalAssistResult.Success).value
            require(grantedOverview.capabilities.deviceQuery) { "device_query capability must open after grant" }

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

            var pending = emptyList<PendingDeviceQueryRequest>()
            repeat(30) {
                val res = standardClient.personalRepo.fetchPendingDeviceQueries()
                if (res is PersonalAssistResult.Success && res.value.isNotEmpty()) {
                    pending = res.value
                    return@repeat
                }
                delay(100)
            }
            require(pending.size == 1) { "expected 1 pending request, got ${pending.size}" }
            val req = pending[0]
            require(req.requestId == "req-e2e-cal-1") { "unexpected requestId ${req.requestId}" }
            require(req.queryKind == PersonalQueryKind.CALENDAR_BUSY) { "unexpected queryKind ${req.queryKind}" }

            val busyIntervals = PersonalAccessPolicy.filterAndClampBusyIntervals(
                rawIntervals = listOf(1797728400000L to 1797732000000L),
                windowStartIso = "2026-12-20T09:00:00+09:00",
                windowEndIso = "2026-12-20T18:00:00+09:00",
            )
            require(busyIntervals.size == 1) { "expected 1 clamped busy interval" }

            val respondRes = standardClient.personalRepo.respondToDeviceQuery(
                request = req,
                accepted = true,
                busyIntervals = busyIntervals,
            )
            require(respondRes is PersonalAssistResult.Success) { "respond failed: $respondRes" }

            val (queryCode, queryBody) = queryDeferred.await()
            require(queryCode == 200) { "query failed: $queryCode $queryBody" }
            val queryJson = json.parseToJsonElement(queryBody).jsonObject
            require(queryJson["status"]?.jsonPrimitive?.content == "accepted") { "expected accepted: $queryBody" }
            val resultBusy = queryJson["result"]!!.jsonObject["busy"]!!.jsonArray
            require(resultBusy.size == 1 && resultBusy[0].jsonObject.keys == setOf("start", "end")) {
                "unexpected busy payload: $queryBody"
            }
            require(!queryBody.contains("title")) { "calendar title must never appear: $queryBody" }

            val (revokeCode, _) = adminCall(
                http,
                baseUrl,
                token,
                "PUT",
                "/api/personal-connections/device-permission",
                """{"deviceId":"$deviceId","botId":"$botId","conversationId":"$convId","queryKind":"calendar_busy","allow":false}""",
            )
            require(revokeCode == 200) { "revoke failed: $revokeCode" }
            val revokedOverview = (standardClient.personalRepo.fetchOverview() as PersonalAssistResult.Success).value
            require(!revokedOverview.capabilities.deviceQuery) { "device_query must close after revoke" }

            val handoffRes = standardClient.personalRepo.fetchWebHandoffSessionStatus("ws-e2e-check")
            require(handoffRes !is PersonalAssistResult.Success) { "mobile handoff must not self-authenticate" }
            println("PA17_REAL_SERVER_E2E_PASS deviceId=$deviceId botId=$botId")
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
