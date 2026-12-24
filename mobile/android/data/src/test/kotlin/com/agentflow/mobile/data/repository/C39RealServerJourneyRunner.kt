package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiConnectionStatus
import com.agentflow.mobile.core.agui.AgUiReconnectPolicy
import com.agentflow.mobile.core.agui.AgUiSseClient
import com.agentflow.mobile.core.agui.AgUiStreamSignal
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.realtime.DeskRealtimeClient
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.nio.file.Files
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

object C39RealServerJourneyRunner {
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

    private class ClientStack(
        val registry: ActiveHostRegistry,
        val expiry: SessionExpiry,
        val okHttp: OkHttpClient,
        val unauthHttp: OkHttpClient,
        val hostRepo: HostConnectionRepositoryImpl,
        val realtimeRepo: DeskRealtimeRepositoryImpl,
        val botStreamRepo: BotStreamRepositoryImpl,
        val roomRepo: RoomRepositoryImpl,
        val estopRepo: EstopRepositoryImpl,
        val scope: CoroutineScope,
    ) {
        fun shutdown() {
            scope.cancel()
            okHttp.dispatcher.executorService.shutdownNow()
            okHttp.connectionPool.evictAll()
            unauthHttp.dispatcher.executorService.shutdownNow()
            unauthHttp.connectionPool.evictAll()
        }
    }

    private fun buildClientStack(outboxDir: File): ClientStack {
        val registry = ActiveHostRegistry()
        val expiry = SessionExpiry()
        val interceptor = DynamicHostInterceptor(registry)
        val okHttp = NetworkModule.provideOkHttpClient(interceptor)
        val unauthHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(okHttp, json))
        val unauthApi = NetworkModule.provideUnauthenticatedApiService(unauthHttp, json)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val hostRepo = HostConnectionRepositoryImpl(
            store = MemoryProfileStore(),
            activeHostRegistry = registry,
            unauthenticatedApiService = unauthApi,
            vpnMonitor = StaticVpnMonitor(),
            apiService = api,
            biometricKeys = object : BiometricKeyProvider {
                override fun publicKeyBase64(): String? = null
            },
            scope = scope,
            clockMs = { System.currentTimeMillis() },
            json = json,
            sessionExpiry = expiry,
        )
        val realtimeRepo = DeskRealtimeRepositoryImpl(
            hostRepository = hostRepo,
            realtimeClient = DeskRealtimeClient(okHttp, initialReconnectDelayMs = 50L, maxReconnectDelayMs = 200L),
            registry = registry,
            sessionExpiry = expiry,
        )
        val botStreamRepo = BotStreamRepositoryImpl(
            hostRepository = hostRepo,
            sseClient = AgUiSseClient(
                httpClient = okHttp,
                reconnectPolicy = AgUiReconnectPolicy(initialDelayMs = 50L, maxDelayMs = 200L, maxRetries = 2),
            ),
            registry = registry,
            sessionExpiry = expiry,
        )
        val roomRepo = RoomRepositoryImpl(
            hostRepository = hostRepo,
            api = api,
            realtimeRepository = realtimeRepo,
            registry = registry,
            outbox = RoomOutbox(outboxDir, json),
            expiry = expiry,
        )
        val estopRepo = EstopRepositoryImpl(
            hostRepository = hostRepo,
            apiService = api,
            registry = registry,
            sessionExpiry = expiry,
        )
        return ClientStack(registry, expiry, okHttp, unauthHttp, hostRepo, realtimeRepo, botStreamRepo, roomRepo, estopRepo, scope)
    }

    private fun adminCall(
        http: OkHttpClient,
        baseUrl: String,
        token: String,
        method: String,
        path: String,
        bodyJson: String? = null,
    ): Pair<Int, String> {
        val media = "application/json".toMediaType()
        val builder = Request.Builder()
            .url("$baseUrl$path")
            .header("Authorization", "Bearer $token")
        when (method) {
            "GET" -> builder.get()
            "POST" -> builder.post((bodyJson ?: "{}").toRequestBody(media))
            "DELETE" -> builder.delete()
            else -> error("Unsupported method $method")
        }
        http.newCall(builder.build()).execute().use { resp ->
            return resp.code to (resp.body?.string() ?: "")
        }
    }

    @JvmStatic
    fun main(args: Array<String>) {
        val serverBin = args.getOrNull(0) ?: System.getProperty("af.c39.realServerBin")
            ?: error("Provide af-desk-server binary path as arg[0] or -Daf.c39.realServerBin")
        val migrationsDir = args.getOrNull(1) ?: System.getProperty("af.c39.migrationsDir")
            ?: error("Provide migrations dir as arg[1] or -Daf.c39.migrationsDir")
        val tmpRoot = Files.createTempDirectory("af-c39-real-journey-").toFile()
        val dataDir = File(tmpRoot, "data").apply { mkdirs() }
        val lockDir = File(tmpRoot, "lock").apply { mkdirs() }
        val stateDir = File(tmpRoot, "empty-state").apply { mkdirs() }
        val installToken = "afc39_real_server_install_token_${UUID.randomUUID().toString().replace("-", "")}"

        val pb = ProcessBuilder(
            serverBin,
            "--host", "127.0.0.1",
            "--port", "0",
            "--attach-port", "0",
            "--lock-home", lockDir.absolutePath,
            "--data-dir", dataDir.absolutePath,
            "--migrations-dir", migrationsDir,
        )
        pb.environment()["AFDESK_TOKEN"] = installToken
        pb.environment()["AFDESK_HOME"] = tmpRoot.absolutePath
        pb.environment()["AFDESK_LOCK_HOME"] = lockDir.absolutePath
        pb.environment()["AGENT_FLOW_STATE_ROOT"] = stateDir.absolutePath
        pb.redirectErrorStream(false)
        val process = pb.start()
        val adminHttp = OkHttpClient.Builder().connectTimeout(5, TimeUnit.SECONDS).readTimeout(10, TimeUnit.SECONDS).build()
        val stackA = buildClientStack(File(tmpRoot, "outbox-a"))
        val stackB = buildClientStack(File(tmpRoot, "outbox-b"))
        try {
            val reader = BufferedReader(InputStreamReader(process.inputStream))
            val readyLine = reader.readLine()
                ?: error("af-desk-server exited before printing ready JSON (stderr=${process.errorStream.bufferedReader().readText()})")
            val readyObj = json.parseToJsonElement(readyLine).jsonObject
            require(readyObj["ready"]?.jsonPrimitive?.content == "true") { "Unexpected ready line: $readyLine" }
            val baseUrl = readyObj["url"]?.jsonPrimitive?.content ?: error("Missing url in $readyLine")

            val (bot1Code, bot1Raw) = adminCall(
                adminHttp,
                baseUrl,
                installToken,
                "POST",
                "/api/bots",
                """{"slug":"c39-bot-alpha","displayName":"Bot Alpha","kind":"specialist","role":"ops","autonomyLevel":1}""",
            )
            require(bot1Code in 200..201) { "bot1 failed: $bot1Code $bot1Raw" }
            val bot1Id = json.parseToJsonElement(bot1Raw).jsonObject.let { obj ->
                (obj["bot"] as? JsonObject)?.get("botId")?.jsonPrimitive?.content
                    ?: obj["botId"]?.jsonPrimitive?.content
                    ?: (obj["bot"] as? JsonObject)?.get("id")?.jsonPrimitive?.content
                    ?: obj["id"]?.jsonPrimitive?.content
                    ?: error("missing bot1 id: $bot1Raw")
            }
            val (bot2Code, bot2Raw) = adminCall(
                adminHttp,
                baseUrl,
                installToken,
                "POST",
                "/api/bots",
                """{"slug":"c39-bot-beta","displayName":"Bot Beta","kind":"specialist","role":"ops","autonomyLevel":1}""",
            )
            require(bot2Code in 200..201) { "bot2 failed: $bot2Code $bot2Raw" }
            val bot2Id = json.parseToJsonElement(bot2Raw).jsonObject.let { obj ->
                (obj["bot"] as? JsonObject)?.get("botId")?.jsonPrimitive?.content
                    ?: obj["botId"]?.jsonPrimitive?.content
                    ?: (obj["bot"] as? JsonObject)?.get("id")?.jsonPrimitive?.content
                    ?: obj["id"]?.jsonPrimitive?.content
                    ?: error("missing bot2 id: $bot2Raw")
            }

            fun issuePairUri(): String {
                val (code, raw) = adminCall(adminHttp, baseUrl, installToken, "POST", "/api/network/mobile-pair", """{"scope":"mobile:standard","allowLoopback":true}""")
                require(code == 200) { "pair issue failed: $code $raw" }
                return json.parseToJsonElement(raw).jsonObject["pairUri"]!!.jsonPrimitive.content
            }

            fun parsePayload(uri: String) = (PairingUriParser.parse(uri) as PairingParseResult.Success).payload

            runBlocking(Dispatchers.Default) {
                val profileA = stackA.hostRepo.pairFromPayload(parsePayload(issuePairUri()), "Android-A").getOrThrow()
                val profileB = stackB.hostRepo.pairFromPayload(parsePayload(issuePairUri()), "Android-B").getOrThrow()
                require(!stackA.expiry.isExpired(profileA) && !stackB.expiry.isExpired(profileB))

                val (netCode, devicesRaw) = adminCall(adminHttp, baseUrl, installToken, "GET", "/api/network")
                require(netCode == 200) { "GET /api/network failed: $netCode $devicesRaw" }
                val devicesArr: JsonArray = json.parseToJsonElement(devicesRaw).jsonObject["devices"]?.jsonArray
                    ?: error("missing devices array in /api/network: $devicesRaw")
                val devAObj = devicesArr.firstOrNull { elem ->
                    val obj = elem.jsonObject
                    listOf("label", "name", "deviceName").any { key -> obj[key]?.jsonPrimitive?.content == "Android-A" }
                }?.jsonObject ?: error("Android-A not found in devices: $devicesRaw")
                val devAId = (devAObj["id"] ?: devAObj["deviceId"])?.jsonPrimitive?.content
                    ?: error("missing id for Android-A: $devAObj")

                val aWsEvents = mutableListOf<DeskRealtimeEvent>()
                val aSseSignals = mutableListOf<AgUiStreamSignal>()
                val bWsEvents = mutableListOf<DeskRealtimeEvent>()

                val aWsJob = launch { stackA.realtimeRepo.observeEvents().collect { synchronized(aWsEvents) { aWsEvents += it } } }
                val aSseJob = launch { stackA.botStreamRepo.observeBotStream(bot1Id, null).collect { synchronized(aSseSignals) { aSseSignals += it } } }
                val bWsJob = launch { stackB.realtimeRepo.observeEvents().collect { synchronized(bWsEvents) { bWsEvents += it } } }

                try {
                    withTimeout(10_000) {
                        while (synchronized(aSseSignals) { aSseSignals.none { it == AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.LIVE) } }) {
                            delay(25)
                        }
                    }
                    println("STEP_1_PAIRED_AND_LIVE_STREAMS_OK devA=$devAId bot1=$bot1Id bot2=$bot2Id")

                    val initialRooms = stackB.roomRepo.listRooms().getOrThrow().size
                    val (revCode, revRaw) = adminCall(adminHttp, baseUrl, installToken, "DELETE", "/api/network/devices/$devAId")
                    require(revCode == 200 && revRaw.contains("\"revoked\":true")) { "revoke failed: $revCode $revRaw" }

                    val createRevoked = stackA.roomRepo.createRoom("Revoked Room", listOf(bot1Id, bot2Id))
                    require(createRevoked.exceptionOrNull() is UnauthorizedSessionException) { "Expected UnauthorizedSessionException, got $createRevoked" }
                    require(stackA.expiry.isExpired(profileA)) { "Expected SessionExpiry expired for Device A" }
                    require(stackA.registry.snapshot()?.isRevoked == true) { "Expected ActiveHostEndpoint marked revoked" }

                    withTimeout(5_000) {
                        while (synchronized(aSseSignals) { aSseSignals.none { it == AgUiStreamSignal.ConnectionChanged(AgUiConnectionStatus.FAILED) } }) {
                            delay(25)
                        }
                    }

                    val failClosedResp = stackA.okHttp.newCall(
                        Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
                    ).execute().use { it.code to (it.body?.string().orEmpty()) }
                    require(failClosedResp.first == 401 && failClosedResp.second.contains("session_revoked")) {
                        "Expected fail-closed synthetic 401 from DynamicHostInterceptor, got $failClosedResp"
                    }

                    val estopBlocked = stackA.estopRepo.engage("revoked-attempt")
                    require(estopBlocked.exceptionOrNull() is UnauthorizedSessionException) { "Expected Estop fail-closed, got $estopBlocked" }
                    val roomsAfterRevoked = stackB.roomRepo.listRooms().getOrThrow().size
                    require(roomsAfterRevoked == initialRooms) { "Side effect on revoked write: $initialRooms -> $roomsAfterRevoked" }
                    println("STEP_2_REVOKED_A_PROPAGATED_OK sseFailed=true interceptorFailClosed=401 estopBlocked=true sideEffects=0")

                    val createdByB = stackB.roomRepo.createRoom("Healthy Device B Room", listOf(bot1Id, bot2Id)).getOrThrow()
                    require(createdByB.roomId.isNotBlank())
                    require(!stackB.expiry.isExpired(profileB))
                    println("STEP_3_HEALTHY_DEVICE_B_CONTROL_OK roomId=${createdByB.roomId}")

                    val repairedA = stackA.hostRepo.pairFromPayload(parsePayload(issuePairUri()), "Android-A-Repaired").getOrThrow()
                    require(!stackA.expiry.isExpired(repairedA))
                    require(stackA.registry.snapshot()?.isRevoked == false)
                    val roomsSeenByRepairedA = stackA.roomRepo.listRooms().getOrThrow()
                    require(roomsSeenByRepairedA.any { it.roomId == createdByB.roomId })
                    println("STEP_4_REPAIRED_A_RECOVERED_OK roomsCount=${roomsSeenByRepairedA.size}")
                    println("C39_ANDROID_CLIENT_REAL_SERVER_JOURNEY_PASS")
                } finally {
                    aWsJob.cancel()
                    aSseJob.cancel()
                    bWsJob.cancel()
                }
            }
        } finally {
            stackA.shutdown()
            stackB.shutdown()
            adminHttp.dispatcher.executorService.shutdownNow()
            adminHttp.connectionPool.evictAll()
            if (process.isAlive) {
                process.destroy()
                if (!process.waitFor(5, TimeUnit.SECONDS)) process.destroyForcibly()
            }
            tmpRoot.deleteRecursively()
        }
    }
}
