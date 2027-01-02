package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalLifecycleState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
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
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

object ApprovalRealServerJourneyRunner {
    private val json = NetworkModule.provideJson()
    private val validSha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

    private class LiveHostRepo(initial: HostProfile) : HostConnectionRepository {
        val mutableActive = MutableStateFlow<HostProfile?>(initial)
        override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(initial))
        override val activeProfile: StateFlow<HostProfile?> = mutableActive
        override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) {
            mutableActive.value = profile
        }
        override suspend fun switchActiveHost(profileId: String): HostProfile? = mutableActive.value
        override suspend fun removeProfile(profileId: String) {
            mutableActive.value = null
        }
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) =
            Result.success(requireNotNull(mutableActive.value))
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = ""
        override suspend fun previewHost(baseUrl: String) = HostPreview()
        override suspend fun signOutActiveDevice() = Result.success(Unit)
    }

    private fun adminCall(
        http: OkHttpClient,
        baseUrl: String,
        token: String?,
        method: String,
        path: String,
        bodyJson: String? = null,
    ): Pair<Int, JsonObject> {
        val builder = Request.Builder().url("$baseUrl$path")
        if (!token.isNullOrBlank()) {
            builder.header("Authorization", "Bearer $token")
        }
        val media = "application/json".toMediaType()
        when (method) {
            "GET" -> builder.get()
            "POST" -> builder.post((bodyJson ?: "{}").toRequestBody(media))
            "PUT" -> builder.put((bodyJson ?: "{}").toRequestBody(media))
            else -> error("Unsupported method: $method")
        }
        http.newCall(builder.build()).execute().use { resp ->
            val raw = resp.body?.string().orEmpty()
            val obj = if (raw.isNotBlank()) json.parseToJsonElement(raw).jsonObject else JsonObject(emptyMap())
            return resp.code to obj
        }
    }

    private fun pairSession(
        http: OkHttpClient,
        baseUrl: String,
        installToken: String,
        scope: String,
        deviceId: String,
    ): String {
        val (pairStatus, pairBody) = adminCall(
            http = http,
            baseUrl = baseUrl,
            token = installToken,
            method = "POST",
            path = "/api/network/mobile-pair",
            bodyJson = """{"allowLoopback":true,"scope":"$scope"}""",
        )
        require(pairStatus == 200) { "mobile-pair failed ($pairStatus): $pairBody" }
        val code = pairBody["code"]?.jsonPrimitive?.content ?: error("missing pair code: $pairBody")
        val env = pairBody["environmentId"]?.jsonPrimitive?.content ?: error("missing env: $pairBody")
        val (exStatus, exBody) = adminCall(
            http = http,
            baseUrl = baseUrl,
            token = null,
            method = "POST",
            path = "/api/auth/pair/exchange",
            bodyJson = """{"code":"$code","env":"$env","deviceId":"$deviceId","deviceName":"$deviceId","platform":"android"}""",
        )
        require(exStatus == 200) { "pair/exchange failed ($exStatus): $exBody" }
        return exBody["sessionToken"]?.jsonPrimitive?.content
            ?: exBody["accessToken"]?.jsonPrimitive?.content
            ?: exBody["token"]?.jsonPrimitive?.content
            ?: error("missing session token: $exBody")
    }

    private fun countApprovedOnServer(
        http: OkHttpClient,
        baseUrl: String,
        installToken: String,
        botId: String,
    ): Int {
        val (status, body) = adminCall(http, baseUrl, installToken, "GET", "/api/bots/$botId/approvals")
        require(status == 200) { "bot approvals query failed ($status): $body" }
        val items = body["approvals"] as? JsonArray ?: JsonArray(emptyList())
        return items.count { it.jsonObject["status"]?.jsonPrimitive?.content == "approved" }
    }

    private fun resolveMigrationsDir(): File {
        val envDir = System.getenv("AF_DESK_MIGRATIONS_DIR")?.trim()?.takeIf { it.isNotEmpty() }?.let(::File)
        if (envDir != null && envDir.isDirectory) return envDir
        var cursor: File? = File(System.getProperty("user.dir") ?: ".").absoluteFile
        while (cursor != null) {
            val candidate = File(cursor, "server-rs/crates/af-desk-db/migrations")
            if (candidate.isDirectory) return candidate
            cursor = cursor.parentFile
        }
        error("Could not locate server-rs/crates/af-desk-db/migrations; set AF_DESK_MIGRATIONS_DIR")
    }

    @JvmStatic
    fun main(args: Array<String>) = runBlocking {
        val binPath = System.getenv("AF_DESK_SERVER_BIN")?.trim().orEmpty()
        require(binPath.isNotEmpty() && File(binPath).canExecute()) {
            "AF_DESK_SERVER_BIN must point to an executable af-desk-server binary (got '$binPath')"
        }
        val migrationsDir = resolveMigrationsDir()
        val tmpRoot = Files.createTempDirectory("af-811-real-server-").toFile()
        val lockDir = File(tmpRoot, "lock").apply { mkdirs() }
        val dataDir = File(tmpRoot, "data").apply { mkdirs() }
        val installToken = "af811_real_server_install_token_0123456789abcdef"
        val process = ProcessBuilder(
            binPath,
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--attach-port",
            "0",
            "--lock-home",
            lockDir.absolutePath,
            "--data-dir",
            dataDir.absolutePath,
            "--migrations-dir",
            migrationsDir.absolutePath,
        ).apply {
            environment()["AFDESK_TOKEN"] = installToken
            environment()["AFDESK_HOME"] = tmpRoot.absolutePath
            environment()["AFDESK_LOCK_HOME"] = lockDir.absolutePath
            redirectErrorStream(false)
        }.start()

        var adminHttp: OkHttpClient? = null
        var clientHttp: OkHttpClient? = null
        try {
            val stdout = BufferedReader(InputStreamReader(process.inputStream))
            val readyLine = stdout.readLine()
                ?: error("af-desk-server exited before printing ready JSON (stderr=${process.errorStream.bufferedReader().readText()})")
            val readyObj = json.parseToJsonElement(readyLine).jsonObject
            require(readyObj["ready"]?.jsonPrimitive?.content == "true") { "Unexpected ready line: $readyLine" }
            val baseUrl = readyObj["url"]?.jsonPrimitive?.content ?: error("Missing url in $readyLine")
            println("REAL_SERVER_READY url=$baseUrl bin=$binPath")

            val http = OkHttpClient.Builder().build()
            adminHttp = http
            val standardToken = pairSession(http, baseUrl, installToken, MobileScope.MOBILE_STANDARD.wire, "dev-811-std")
            val readonlyToken = pairSession(http, baseUrl, installToken, MobileScope.MOBILE_READONLY.wire, "dev-811-ro")

            val (botStatus, botBody) = adminCall(
                http = http,
                baseUrl = baseUrl,
                token = installToken,
                method = "POST",
                path = "/api/bots",
                bodyJson = """{"slug":"c17-real-bot","displayName":"C17 Real Bot","kind":"specialist","role":"ops","autonomyLevel":1}""",
            )
            require(botStatus == 201) { "create bot failed ($botStatus): $botBody" }
            val botId = botBody["bot"]?.jsonObject?.get("botId")?.jsonPrimitive?.content
                ?: botBody["botId"]?.jsonPrimitive?.content
                ?: error("missing botId: $botBody")

            val hostProfile = HostProfile(
                id = "real-desk-811",
                displayName = "127.0.0.1",
                baseUrl = baseUrl,
                scope = MobileScope.MOBILE_STANDARD.wire,
                transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isActive = true,
                pairedAtEpochMs = System.currentTimeMillis(),
            )
            val hostRepo = LiveHostRepo(hostProfile)
            val registry = ActiveHostRegistry().apply { update(baseUrl, standardToken) }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            clientHttp = okHttp
            val api = NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(okHttp, json),
            )
            val feedStore = ApprovalFeedStateStore()
            val ledger = ApprovalDispatchLedger()
            val snapshotRepo = DeskSnapshotRepositoryImpl(hostRepo, api, feedStore, ledger)
            val approvalRepo = ApprovalRepositoryImpl(hostRepo, api, FakeSigner(), ledger)

            val emptySnap = snapshotRepo.fetchSnapshot().getOrThrow()
            require(emptySnap.isApprovalFeedAuthoritative && emptySnap.approvals.isEmpty()) {
                "Expected authoritative empty approvals, got ${emptySnap.approvalFeedState}"
            }
            println("STEP_1_EMPTY_OK authoritative=true count=0")

            val createdIds = mutableListOf<String>()
            for (idx in 1..3) {
                val (aprStatus, aprBody) = adminCall(
                    http = http,
                    baseUrl = baseUrl,
                    token = installToken,
                    method = "POST",
                    path = "/api/bots/$botId/approvals",
                    bodyJson = """{"runId":"run-real-$idx","actionId":"slack.send","actionClass":"write_external","payloadSha256":"$validSha","reversible":true,"tainted":false,"ttlSec":600}""",
                )
                require(aprStatus == 201) { "create approval $idx failed ($aprStatus): $aprBody" }
                val aid = aprBody["approvalId"]?.jsonPrimitive?.content
                    ?: aprBody["approval"]?.jsonObject?.get("approvalId")?.jsonPrimitive?.content
                    ?: error("missing approvalId: $aprBody")
                createdIds += aid
            }

            val pendingSnap = snapshotRepo.fetchSnapshot().getOrThrow()
            require(pendingSnap.isApprovalFeedAuthoritative && pendingSnap.approvals.size == 3) {
                "Expected 3 pending approvals, got ${pendingSnap.approvalFeedState}"
            }
            val first = pendingSnap.approvals.first()
            require(first.createdAtEpochMs > 1_000_000_000_000L && first.expiresAtEpochMs > first.createdAtEpochMs) {
                "Wire timestamps failed to parse: created=${first.createdAtEpochMs} expires=${first.expiresAtEpochMs}"
            }
            println("STEP_2_WIRE_PARSE_OK count=${pendingSnap.approvals.size} createdAtMs=${first.createdAtEpochMs} expiresAtMs=${first.expiresAtEpochMs}")

            require(ledger.snapshot().metrics.totalDispatchAttempts == 0)
            require(countApprovedOnServer(http, baseUrl, installToken, botId) == 0)

            val apr1 = pendingSnap.approvals.first { it.approvalId == createdIds[0] }
            val apr2 = pendingSnap.approvals.first { it.approvalId == createdIds[1] }
            val apr3 = pendingSnap.approvals.first { it.approvalId == createdIds[2] }

            val ok1 = approvalRepo.resolveApproval(
                ApprovalDecision(apr1.approvalId, ApprovalScopeChoice.ONCE, cardId = apr1.cardId, payloadSha256 = validSha, policyEpoch = apr1.descriptor.policyEpoch),
            ).getOrThrow()
            require(ok1.accepted) { "Expected apr1 approve accepted, got $ok1" }
            require(ledger.snapshot().metrics.totalDispatchAttempts == 1)
            require(ledger.snapshot().metrics.acceptedDispatches == 1)
            require(countApprovedOnServer(http, baseUrl, installToken, botId) == 1)
            println("STEP_3_APPROVE_OK dispatchAttempts=1 accepted=1 serverApproved=1")

            hostRepo.mutableActive.value = hostProfile.copy(scope = MobileScope.MOBILE_READONLY.wire)
            val clientRo = approvalRepo.resolveApproval(
                ApprovalDecision(apr2.approvalId, ApprovalScopeChoice.ONCE, cardId = apr2.cardId, payloadSha256 = validSha, policyEpoch = apr2.descriptor.policyEpoch),
            ).getOrThrow()
            require(!clientRo.accepted && clientRo.exitCode == AfExitCode.REFUSED)
            require(ledger.snapshot().metrics.totalDispatchAttempts == 1)
            require(countApprovedOnServer(http, baseUrl, installToken, botId) == 1)

            hostRepo.mutableActive.value = hostProfile
            registry.update(baseUrl, readonlyToken)
            val serverRo403 = approvalRepo.resolveApproval(
                ApprovalDecision(apr2.approvalId, ApprovalScopeChoice.ONCE, cardId = apr2.cardId, payloadSha256 = validSha, policyEpoch = apr2.descriptor.policyEpoch),
            ).getOrThrow()
            require(!serverRo403.accepted && serverRo403.exitCode == AfExitCode.REFUSED) {
                "Expected real server 403 refusal, got $serverRo403"
            }
            require(ledger.snapshot().metrics.totalDispatchAttempts == 1) {
                "Dispatch count changed on 403: ${ledger.snapshot().metrics}"
            }
            require(countApprovedOnServer(http, baseUrl, installToken, botId) == 1)
            println("STEP_4_READONLY_403_OK detail=${serverRo403.detail} dispatchAttempts=1 serverApproved=1")

            registry.update(baseUrl, standardToken)
            val replay1 = approvalRepo.resolveApproval(
                ApprovalDecision(apr1.approvalId, ApprovalScopeChoice.ONCE, cardId = apr1.cardId, payloadSha256 = validSha, policyEpoch = apr1.descriptor.policyEpoch),
            ).getOrThrow()
            require(!replay1.accepted && replay1.exitCode == AfExitCode.REFUSED) { "Expected replay 409, got $replay1" }
            require(ledger.stateOf(apr1.approvalId) == ApprovalLifecycleState.TERMINAL_CONFLICT)
            require(ledger.snapshot().metrics.totalDispatchAttempts == 1)
            require(countApprovedOnServer(http, baseUrl, installToken, botId) == 1)
            println("STEP_5_REPLAY_409_OK state=${ledger.stateOf(apr1.approvalId)} dispatchAttempts=1 serverApproved=1")

            val deny2 = approvalRepo.resolveApproval(
                ApprovalDecision(apr2.approvalId, ApprovalScopeChoice.REJECT, cardId = apr2.cardId, payloadSha256 = validSha, policyEpoch = apr2.descriptor.policyEpoch),
            ).getOrThrow()
            require(deny2.accepted) { "Expected deny2 accepted, got $deny2" }
            val staleApprove2 = approvalRepo.resolveApproval(
                ApprovalDecision(apr2.approvalId, ApprovalScopeChoice.ONCE, cardId = apr2.cardId, payloadSha256 = validSha, policyEpoch = apr2.descriptor.policyEpoch),
            ).getOrThrow()
            require(!staleApprove2.accepted)
            require(countApprovedOnServer(http, baseUrl, installToken, botId) == 1)
            println("STEP_6_DENY_FIRST_OK serverApproved=1")

            val raceA = async {
                approvalRepo.resolveApproval(
                    ApprovalDecision(apr3.approvalId, ApprovalScopeChoice.REJECT, cardId = apr3.cardId, payloadSha256 = validSha, policyEpoch = apr3.descriptor.policyEpoch),
                ).getOrThrow()
            }
            val raceB = async {
                approvalRepo.resolveApproval(
                    ApprovalDecision(apr3.approvalId, ApprovalScopeChoice.ONCE, cardId = apr3.cardId, payloadSha256 = validSha, policyEpoch = apr3.descriptor.policyEpoch),
                ).getOrThrow()
            }
            val outcomes = listOf(raceA.await(), raceB.await())
            require(outcomes.count { it.accepted } == 1) { "Expected exactly 1 race winner, got $outcomes" }
            require(ledger.snapshot().metrics.byApprovalId[apr3.approvalId] == 1) {
                "Expected exactly 1 wire dispatch for apr3, got ${ledger.snapshot().metrics.byApprovalId}"
            }
            val replay3 = approvalRepo.resolveApproval(
                ApprovalDecision(apr3.approvalId, ApprovalScopeChoice.ONCE, cardId = apr3.cardId, payloadSha256 = validSha, policyEpoch = apr3.descriptor.policyEpoch),
            ).getOrThrow()
            require(!replay3.accepted)
            val finalServerApproved = countApprovedOnServer(http, baseUrl, installToken, botId)
            require(finalServerApproved == 1) { "Expected cumulative serverApproved == 1, got $finalServerApproved" }
            println("STEP_7_CONCURRENT_RACE_OK apr3Dispatches=${ledger.snapshot().metrics.byApprovalId[apr3.approvalId]} serverApproved=$finalServerApproved")

            val afterAllSnap = snapshotRepo.fetchSnapshot().getOrThrow()
            require(afterAllSnap.isApprovalFeedAuthoritative && afterAllSnap.approvals.isEmpty()) {
                "Expected empty authoritative pending list after all resolved, got ${afterAllSnap.approvals}"
            }

            registry.update(baseUrl, "invalid_token_should_401")
            val unauth = snapshotRepo.fetchSnapshot()
            require(unauth.exceptionOrNull() is UnauthorizedSessionException) {
                "Expected UnauthorizedSessionException, got $unauth"
            }

            registry.update(baseUrl, standardToken)
            process.destroy()
            process.waitFor(5, TimeUnit.SECONDS)
            if (process.isAlive) process.destroyForcibly()
            val offlineRes = snapshotRepo.fetchSnapshot()
            require(offlineRes.isFailure)
            val storedAfterOffline = feedStore.state.value?.feedState as? ApprovalFeedState.Error
            require(storedAfterOffline?.kind == ApprovalReadFailureKind.OFFLINE) {
                "Expected OFFLINE error in feedStore, got $storedAfterOffline"
            }
            println("STEP_8_UNAUTH_AND_OFFLINE_OK unauth=401 offlineKind=${storedAfterOffline.kind}")
            println("REAL_SERVER_JOURNEY_PASS")
        } finally {
            adminHttp?.dispatcher?.executorService?.shutdown()
            adminHttp?.connectionPool?.evictAll()
            clientHttp?.dispatcher?.executorService?.shutdown()
            clientHttp?.connectionPool?.evictAll()
            if (process.isAlive) {
                process.destroy()
                if (!process.waitFor(5, TimeUnit.SECONDS)) {
                    process.destroyForcibly()
                }
            }
            tmpRoot.deleteRecursively()
        }
    }
}
