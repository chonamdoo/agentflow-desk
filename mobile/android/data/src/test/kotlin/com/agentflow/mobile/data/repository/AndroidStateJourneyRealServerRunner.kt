package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiRunOutcome
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleArtifact
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleShrinker
import com.agentflow.mobile.core.model.journey.AndroidCurrentRunProvenance
import com.agentflow.mobile.core.model.journey.AndroidJourneyActor
import com.agentflow.mobile.core.model.journey.AndroidJourneyApprovalAction
import com.agentflow.mobile.core.model.journey.AndroidJourneyCommand
import com.agentflow.mobile.core.model.journey.AndroidJourneyControlledMutation
import com.agentflow.mobile.core.model.journey.AndroidJourneyFailure
import com.agentflow.mobile.core.model.journey.AndroidJourneyGenerator
import com.agentflow.mobile.core.model.journey.AndroidJourneyGuardControl
import com.agentflow.mobile.core.model.journey.AndroidJourneyProvider
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayJudge
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayMode
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayVerdict
import com.agentflow.mobile.core.model.journey.AndroidJourneySideEffects
import com.agentflow.mobile.core.model.journey.AndroidJourneySigningKey
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.net.ServerSocket
import java.nio.file.Files
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.encodeToString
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

object AndroidStateJourneyRealServerRunner {
    private val json = NetworkModule.provideJson()
    private val artifactJson = Json { encodeDefaults = true }
    private val validPayloadSha = "a".repeat(64)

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

    private class NoopBiometricSigner : BiometricSigner {
        override suspend fun sign(request: BiometricSignRequest): Result<String> =
            Result.failure(IllegalStateException("biometric_not_used"))
    }

    private class AndroidClientStack(
        val store: MemoryProfileStore,
        val registry: ActiveHostRegistry,
        val expiry: SessionExpiry,
        val okHttp: OkHttpClient,
        val unauthHttp: OkHttpClient,
        val hostRepo: HostConnectionRepositoryImpl,
        val ledger: ApprovalDispatchLedger,
        val feedStore: ApprovalFeedStateStore,
        val snapshotRepo: DeskSnapshotRepositoryImpl,
        val approvalRepo: ApprovalRepositoryImpl,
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

    private fun buildClientStack(): AndroidClientStack {
        val store = MemoryProfileStore()
        val registry = ActiveHostRegistry()
        val expiry = SessionExpiry()
        val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val unauthHttp = NetworkModule.provideUnauthenticatedOkHttpClient()
        val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(okHttp, json))
        val unauthApi = NetworkModule.provideUnauthenticatedApiService(unauthHttp, json)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val hostRepo = HostConnectionRepositoryImpl(
            store = store,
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
        val feedStore = ApprovalFeedStateStore()
        val ledger = ApprovalDispatchLedger()
        val snapshotRepo = DeskSnapshotRepositoryImpl(hostRepo, api, feedStore, ledger)
        val approvalRepo = ApprovalRepositoryImpl(hostRepo, api, NoopBiometricSigner(), ledger)
        return AndroidClientStack(
            store = store,
            registry = registry,
            expiry = expiry,
            okHttp = okHttp,
            unauthHttp = unauthHttp,
            hostRepo = hostRepo,
            ledger = ledger,
            feedStore = feedStore,
            snapshotRepo = snapshotRepo,
            approvalRepo = approvalRepo,
            scope = scope,
        )
    }

    private class IsolatedDeskServer(
        private val serverBin: String,
        private val migrationsDir: String,
    ) {
        val tmpRoot: File = Files.createTempDirectory("af-android-893-journey-").toFile()
        val dataDir: File = File(tmpRoot, "data").apply { mkdirs() }
        val lockDir: File = File(tmpRoot, "lock").apply { mkdirs() }
        val stateDir: File = File(tmpRoot, "empty-state").apply { mkdirs() }
        val installToken: String = "af893_install_${UUID.randomUUID().toString().replace("-", "")}"
        val serverBinSha256: String = sha256File(File(serverBin))
        val port: Int = ServerSocket(0).use { it.localPort }
        var baseUrl: String = "http://127.0.0.1:$port"
            private set
        private var process: Process? = null

        init {
            startProcess()
        }

        private fun startProcess() {
            val pb = ProcessBuilder(
                serverBin,
                "--host", "127.0.0.1",
                "--port", port.toString(),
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
            val started = pb.start()
            process = started
            val reader = BufferedReader(InputStreamReader(started.inputStream))
            val readyLine = reader.readLine()
                ?: error("af-desk-server exited before ready JSON (stderr=${started.errorStream.bufferedReader().readText()})")
            val readyObj = json.parseToJsonElement(readyLine).jsonObject
            require(readyObj["ready"]?.jsonPrimitive?.content == "true") { "Unexpected ready line: $readyLine" }
            baseUrl = readyObj["url"]?.jsonPrimitive?.content ?: baseUrl
        }

        fun restart() {
            stopProcess()
            startProcess()
        }

        private fun stopProcess() {
            val proc = process ?: return
            if (proc.isAlive) {
                proc.destroy()
                if (!proc.waitFor(5, TimeUnit.SECONDS)) {
                    proc.destroyForcibly()
                    proc.waitFor(5, TimeUnit.SECONDS)
                }
            }
            process = null
        }

        fun shutdown() {
            stopProcess()
            tmpRoot.deleteRecursively()
        }
    }

    private fun sha256File(file: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buf = ByteArray(8192)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun sha256RunnerClassBytes(): String {
        val stream = requireNotNull(
            AndroidStateJourneyRealServerRunner::class.java.getResourceAsStream("AndroidStateJourneyRealServerRunner.class"),
        ) { "Unable to read AndroidStateJourneyRealServerRunner.class bytes" }
        val md = MessageDigest.getInstance("SHA-256")
        stream.use { input ->
            val buf = ByteArray(8192)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun rawCall(
        http: OkHttpClient,
        baseUrl: String,
        token: String?,
        method: String,
        path: String,
        bodyJson: String? = null,
    ): Pair<Int, String> {
        val media = "application/json".toMediaType()
        val builder = Request.Builder().url("$baseUrl$path")
        if (!token.isNullOrBlank()) {
            builder.header("Authorization", "Bearer $token")
        }
        when (method) {
            "GET" -> builder.get()
            "POST" -> builder.post((bodyJson ?: "{}").toRequestBody(media))
            "PATCH" -> builder.patch((bodyJson ?: "{}").toRequestBody(media))
            "DELETE" -> builder.delete()
            else -> error("Unsupported method $method")
        }
        http.newCall(builder.build()).execute().use { resp ->
            return resp.code to (resp.body?.string().orEmpty())
        }
    }

    private fun issuePairPayload(
        adminHttp: OkHttpClient,
        server: IsolatedDeskServer,
        scope: String,
    ) = run {
        val (code, raw) = rawCall(
            adminHttp,
            server.baseUrl,
            server.installToken,
            "POST",
            "/api/network/mobile-pair",
            """{"scope":"$scope","allowLoopback":true}""",
        )
        require(code == 200) { "mobile-pair failed: $code $raw" }
        val uri = json.parseToJsonElement(raw).jsonObject["pairUri"]!!.jsonPrimitive.content
        (PairingUriParser.parse(uri) as PairingParseResult.Success).payload
    }

    private fun countServerBots(adminHttp: OkHttpClient, server: IsolatedDeskServer): Int {
        val (code, raw) = rawCall(adminHttp, server.baseUrl, server.installToken, "GET", "/api/bots")
        require(code == 200) { "GET /api/bots failed: $code $raw" }
        val obj = json.parseToJsonElement(raw).jsonObject
        return (obj["bots"] as? JsonArray)?.size ?: 0
    }

    private fun fetchBotConverged(adminHttp: OkHttpClient, server: IsolatedDeskServer, botId: String): Boolean {
        val (code, raw) = rawCall(adminHttp, server.baseUrl, server.installToken, "GET", "/api/bots/$botId")
        if (code != 200) return false
        val root = json.parseToJsonElement(raw).jsonObject
        val bot = (root["bot"] as? JsonObject) ?: root
        val activeRunId = bot["activeRunId"]?.jsonPrimitive?.content
        return activeRunId.isNullOrBlank() || activeRunId == "null"
    }

    private fun fetchApprovalStatus(
        adminHttp: OkHttpClient,
        server: IsolatedDeskServer,
        botId: String,
        approvalId: String,
    ): String? {
        val (code, raw) = rawCall(adminHttp, server.baseUrl, server.installToken, "GET", "/api/bots/$botId/approvals")
        require(code == 200) { "GET approvals failed: $code $raw" }
        val root = json.parseToJsonElement(raw).jsonObject
        val items = (root["approvals"] as? JsonArray) ?: (root["items"] as? JsonArray) ?: JsonArray(emptyList())
        val match = items.firstOrNull { elem ->
            val obj = elem.jsonObject
            obj["approvalId"]?.jsonPrimitive?.content == approvalId || obj["id"]?.jsonPrimitive?.content == approvalId
        }?.jsonObject
        return match?.get("status")?.jsonPrimitive?.content
    }

    private fun fetchSettingsRaw(adminHttp: OkHttpClient, server: IsolatedDeskServer): String {
        val (code, raw) = rawCall(adminHttp, server.baseUrl, server.installToken, "GET", "/api/settings")
        require(code == 200) { "GET /api/settings failed: $code $raw" }
        return raw
    }

    private suspend fun executeRealServerSequence(
        commands: List<AndroidJourneyCommand>,
        server: IsolatedDeskServer,
        adminHttp: OkHttpClient,
        screenA: AndroidClientStack,
        screenB: AndroidClientStack,
        readonlyStack: AndroidClientStack,
        approvalBotId: String,
        guardControl: AndroidJourneyGuardControl,
    ): AndroidJourneyFailure? {
        var effects = AndroidJourneySideEffects()
        var agUiState = AgUiStreamState()

        for ((idx, cmd) in commands.withIndex()) {
            when (cmd) {
                is AndroidJourneyCommand.AttemptReadonlyMutation -> {
                    val beforeBots = countServerBots(adminHttp, server)
                    val beforeSettings = if (cmd.target == "patch_settings") fetchSettingsRaw(adminHttp, server) else ""
                    val roToken = requireNotNull(readonlyStack.hostRepo.activeBearerToken())
                    val (rawStatus, responseBody) = when (cmd.target) {
                        "patch_settings" -> rawCall(
                            readonlyStack.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            "PATCH",
                            "/api/settings",
                            """{"responseTone":"concise"}""",
                        )
                        "read_secrets" -> rawCall(
                            readonlyStack.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            "GET",
                            "/api/secrets",
                        )
                        else -> rawCall(
                            readonlyStack.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            "POST",
                            "/api/bots",
                            """{"slug":"ro-${cmd.provider.wire}-$idx","displayName":"RO-${cmd.provider.wire}-$idx","kind":"specialist","role":"ops","autonomyLevel":1}""",
                        )
                    }
                    require(roToken.isNotBlank())
                    val afterBots = countServerBots(adminHttp, server)
                    val afterSettings = if (cmd.target == "patch_settings") fetchSettingsRaw(adminHttp, server) else ""
                    effects = effects.copy(persistedBotCount = afterBots)
                    val effectiveStatus = if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED)) {
                        201
                    } else {
                        rawStatus
                    }
                    val secretsLeaked = cmd.target == "read_secrets" && responseBody.contains("\"secrets\"")
                    val mutated = afterBots != beforeBots || afterSettings != beforeSettings || secretsLeaked
                    if (effectiveStatus < 400 || mutated) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED.violationCode,
                            detail = "readonly ${cmd.target} status=$effectiveStatus bots=$beforeBots->$afterBots",
                            sideEffects = effects,
                        )
                    }
                    effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                }

                is AndroidJourneyCommand.CompeteApprovalRace -> {
                    val (createCode, createRaw) = rawCall(
                        adminHttp,
                        server.baseUrl,
                        server.installToken,
                        "POST",
                        "/api/bots/$approvalBotId/approvals",
                        """{"runId":"run-${cmd.requestKey}-$idx","actionId":"slack.send","actionClass":"write_external","payloadSha256":"$validPayloadSha","reversible":true,"tainted":false,"ttlSec":600}""",
                    )
                    require(createCode == 201) { "create approval failed: $createCode $createRaw" }
                    val createObj = json.parseToJsonElement(createRaw).jsonObject
                    val approvalId = createObj["approvalId"]?.jsonPrimitive?.content
                        ?: (createObj["approval"] as? JsonObject)?.get("approvalId")?.jsonPrimitive?.content
                        ?: error("missing approvalId: $createRaw")

                    val snap = screenA.snapshotRepo.fetchSnapshot().getOrThrow()
                    val item = snap.approvals.first { it.approvalId == approvalId }
                    val choiceFirst = if (cmd.first == AndroidJourneyApprovalAction.APPROVE) {
                        ApprovalScopeChoice.ONCE
                    } else {
                        ApprovalScopeChoice.REJECT
                    }
                    val choiceSecond = if (cmd.second == AndroidJourneyApprovalAction.APPROVE) {
                        ApprovalScopeChoice.ONCE
                    } else {
                        ApprovalScopeChoice.REJECT
                    }

                    val (resFirst, resSecond) = coroutineScope {
                        val d1 = async(Dispatchers.IO) {
                            screenA.approvalRepo.resolveApproval(
                                ApprovalDecision(
                                    approvalId = item.approvalId,
                                    scope = choiceFirst,
                                    cardId = item.cardId,
                                    payloadSha256 = validPayloadSha,
                                    policyEpoch = item.descriptor.policyEpoch,
                                ),
                            ).getOrThrow()
                        }
                        val d2 = async(Dispatchers.IO) {
                            screenB.approvalRepo.resolveApproval(
                                ApprovalDecision(
                                    approvalId = item.approvalId,
                                    scope = choiceSecond,
                                    cardId = item.cardId,
                                    payloadSha256 = validPayloadSha,
                                    policyEpoch = item.descriptor.policyEpoch,
                                ),
                            ).getOrThrow()
                        }
                        d1.await() to d2.await()
                    }

                    val observeSecondAccepted =
                        guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION)
                    val obsFirstAccepted = resFirst.accepted || (observeSecondAccepted && !resFirst.accepted)
                    val obsSecondAccepted = resSecond.accepted || (observeSecondAccepted && !resSecond.accepted)
                    val winners = listOf(cmd.first to obsFirstAccepted, cmd.second to obsSecondAccepted).filter { it.second }
                    val rejectedCount = listOf(obsFirstAccepted, obsSecondAccepted).count { !it }
                    val persistedStatus = fetchApprovalStatus(adminHttp, server, approvalBotId, approvalId)
                    val expectedPersisted = if (winners.size == 1) {
                        if (winners[0].first == AndroidJourneyApprovalAction.APPROVE) "approved" else "denied"
                    } else {
                        null
                    }
                    effects = effects.copy(approvalDecisions = effects.approvalDecisions + winners.size)
                    if (winners.size != 1 || rejectedCount != 1 || persistedStatus != expectedPersisted) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C17_APPROVAL_RACE_ACCEPTS_SECOND_DECISION.violationCode,
                            detail = "race winners=${winners.size} rejected=$rejectedCount persisted=$persistedStatus expected=$expectedPersisted",
                            sideEffects = effects,
                        )
                    }
                    effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + rejectedCount)
                }

                is AndroidJourneyCommand.RevokeAndAttemptStaleCredential -> {
                    val ephemeral = buildClientStack()
                    try {
                        val payload = issuePairPayload(adminHttp, server, cmd.scope)
                        val profile = ephemeral.hostRepo.pairFromPayload(payload, "Android-893-Revoke-$idx").getOrThrow()
                        val tokenBefore = requireNotNull(ephemeral.hostRepo.activeBearerToken())
                        require(tokenBefore.isNotBlank())

                        val (preCode, _) = rawCall(
                            ephemeral.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            "GET",
                            "/api/bots",
                        )
                        require(preCode == 200) { "ephemeral pre-revoke GET /api/bots failed: $preCode" }

                        val (revCode, _) = rawCall(
                            ephemeral.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            "DELETE",
                            "/api/mobile/devices/current",
                        )
                        require(revCode in 200..299) { "revoke current device failed: $revCode" }

                        val beforeBots = countServerBots(adminHttp, server)
                        val (staleStatus, _) = rawCall(
                            ephemeral.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            if (cmd.attemptWrite) "POST" else "GET",
                            "/api/bots",
                            if (cmd.attemptWrite) """{"slug":"stale-893-$idx","displayName":"Stale-$idx","kind":"specialist","role":"ops","autonomyLevel":1}""" else null,
                        )
                        val afterBots = countServerBots(adminHttp, server)

                        val enforceCleanup =
                            guardControl != AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED)
                        if (!enforceCleanup) {
                            ephemeral.registry.update(server.baseUrl, tokenBefore, hostId = null, pairedAtEpochMs = 0L)
                        }
                        val failClosedResp = ephemeral.okHttp.newCall(
                            Request.Builder().url("${DynamicHostInterceptor.PLACEHOLDER_BASE_URL}api/rooms").build(),
                        ).execute().use { it.code to it.body?.string().orEmpty() }
                        val expiredFlag = ephemeral.expiry.isExpired(profile)
                        val revokedFlag = ephemeral.registry.snapshot()?.isRevoked == true
                        if (enforceCleanup) {
                            ephemeral.hostRepo.removeProfile(profile.id)
                        }
                        val tokenAfter = ephemeral.store.readToken(profile.id)
                        if (
                            staleStatus != 401 ||
                            afterBots != beforeBots ||
                            !expiredFlag ||
                            !revokedFlag ||
                            failClosedResp.first != 401 ||
                            !failClosedResp.second.contains("session_revoked") ||
                            tokenAfter != null
                        ) {
                            effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                            return AndroidJourneyFailure(
                                stepIndex = idx,
                                failureCode = AndroidJourneyControlledMutation.C49_REVOKED_CREDENTIAL_ACCEPTED.violationCode,
                                detail = "revoked status=$staleStatus failClosed=${failClosedResp.first} bots=$beforeBots->$afterBots tokenCleared=${tokenAfter == null}",
                                sideEffects = effects,
                            )
                        }
                        effects = effects.copy(staleCredentialRejections = effects.staleCredentialRejections + 1)
                    } finally {
                        ephemeral.shutdown()
                    }
                }

                is AndroidJourneyCommand.SendDisconnectAndCancel -> {
                    if (cmd.actor == AndroidJourneyActor.MOBILE_READONLY) {
                        val beforeBots = countServerBots(adminHttp, server)
                        val (roStatus, _) = rawCall(
                            readonlyStack.okHttp,
                            DynamicHostInterceptor.PLACEHOLDER_BASE_URL.trimEnd('/'),
                            null,
                            "POST",
                            "/api/bots",
                            """{"slug":"c03-ro-${cmd.provider.wire}-$idx","displayName":"C03-RO-$idx","kind":"specialist","role":"ops","autonomyLevel":1}""",
                        )
                        val afterBots = countServerBots(adminHttp, server)
                        if (roStatus != 403 || afterBots != beforeBots) {
                            effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                            return AndroidJourneyFailure(
                                stepIndex = idx,
                                failureCode = AndroidJourneyControlledMutation.C50_READONLY_MUTATION_ACCEPTED.violationCode,
                                detail = "c03 mobile_readonly status=$roStatus bots=$beforeBots->$afterBots",
                                sideEffects = effects,
                            )
                        }
                        effects = effects.copy(rejectedMutationAttempts = effects.rejectedMutationAttempts + 1)
                        continue
                    }

                    effects = effects.incrementProvider(cmd.provider).copy(
                        offlineDisconnects = effects.offlineDisconnects + 1,
                    )
                    val msgId = "msg-${cmd.turnKey}-$idx"
                    val baseTs = idx * 20L + 1L
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = approvalBotId, runId = cmd.turnKey, timestamp = baseTs),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageStart(messageId = msgId, role = AgUiRole.ASSISTANT, timestamp = baseTs + 1),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "chunk-1", timestamp = baseTs + 2),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageEnd(messageId = msgId, timestamp = baseTs + 3),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunError(
                            threadId = approvalBotId,
                            runId = cmd.turnKey,
                            message = "cancelled",
                            code = "cancelled",
                            timestamp = baseTs + 4,
                        ),
                    )
                    val textBeforeDelayed = agUiState.messages.firstOrNull { it.messageId == msgId }?.content

                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN)) {
                        agUiState = agUiState.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            lastError = null,
                            messages = agUiState.messages.map { msg ->
                                if (msg.messageId == msgId) msg.copy(completed = false) else msg
                            }.toImmutableList(),
                        )
                    }

                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = approvalBotId, runId = cmd.turnKey, timestamp = baseTs + 5),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "delayed-after-cancel", timestamp = baseTs + 6),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TurnProgress(
                            sessionId = approvalBotId,
                            turnId = cmd.turnKey,
                            label = "zombie-progress",
                            phase = "running",
                            timestamp = baseTs + 7,
                        ),
                    )

                    val serverConverged = fetchBotConverged(adminHttp, server, approvalBotId)
                    val textAfterDelayed = agUiState.messages.firstOrNull { it.messageId == msgId }?.content
                    if (agUiState.isRunning || textAfterDelayed != textBeforeDelayed || agUiState.liveProgressLabel != null || !serverConverged) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN.violationCode,
                            detail = "delayed chunk revived cancelled turn running=${agUiState.isRunning} serverConverged=$serverConverged",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile -> {
                    effects = effects.incrementProvider(cmd.provider).copy(
                        offlineDisconnects = effects.offlineDisconnects + 1,
                        retryAttempts = effects.retryAttempts + 1,
                    )
                    val msgId = "msg-${cmd.sequenceKey}-$idx"
                    val baseTs = idx * 20L + 100L
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = approvalBotId, runId = cmd.sequenceKey, timestamp = baseTs),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageStart(messageId = msgId, role = AgUiRole.ASSISTANT, timestamp = baseTs + 1),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "final-answer", timestamp = baseTs + 2),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageEnd(messageId = msgId, timestamp = baseTs + 3),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunFinished(
                            threadId = approvalBotId,
                            runId = cmd.sequenceKey,
                            outcome = AgUiRunOutcome.SUCCESS,
                            interrupt = null,
                            result = null,
                            timestamp = baseTs + 4,
                        ),
                    )
                    val finalText = agUiState.messages.firstOrNull { it.messageId == msgId }?.content

                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE)) {
                        agUiState = agUiState.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            messages = agUiState.messages.map { msg ->
                                if (msg.messageId == msgId) msg.copy(completed = false) else msg
                            }.toImmutableList(),
                        )
                    }

                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunFinished(
                            threadId = approvalBotId,
                            runId = cmd.sequenceKey,
                            outcome = AgUiRunOutcome.SUCCESS,
                            interrupt = null,
                            result = null,
                            timestamp = baseTs + 4,
                        ),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.RunStarted(threadId = approvalBotId, runId = cmd.sequenceKey, timestamp = baseTs),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.StepStarted(threadId = approvalBotId, runId = cmd.sequenceKey, stepName = "stale-step", timestamp = baseTs + 1),
                    )
                    agUiState = AgUiStateReducer.reduce(
                        agUiState,
                        AgUiEvent.TextMessageContent(messageId = msgId, delta = "duplicate-ooo-chunk", timestamp = baseTs + 2),
                    )

                    val serverConverged = fetchBotConverged(adminHttp, server, approvalBotId)
                    val currentMsg = agUiState.messages.firstOrNull { it.messageId == msgId }
                    if (agUiState.isRunning || agUiState.activeSteps.isNotEmpty() || currentMsg?.content != finalText || currentMsg?.completed != true || !serverConverged) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE.violationCode,
                            detail = "out-of-order replay regressed completed turn running=${agUiState.isRunning} serverConverged=$serverConverged",
                            sideEffects = effects,
                        )
                    }
                }

                is AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink -> {
                    effects = effects.copy(lifecycleTransitions = effects.lifecycleTransitions + 1)
                }

                AndroidJourneyCommand.RestartAndVerifyConvergence -> {
                    val beforeBots = countServerBots(adminHttp, server)
                    server.restart()
                    val afterBots = countServerBots(adminHttp, server)
                    effects = effects.copy(
                        persistedBotCount = afterBots,
                        lifecycleTransitions = effects.lifecycleTransitions + 1,
                    )
                    if (beforeBots != afterBots) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = "RESTART_CONVERGENCE_DIVERGED",
                            detail = "persisted bot count diverged across restart $beforeBots->$afterBots",
                            sideEffects = effects,
                        )
                    }
                }
            }
        }
        return null
    }

    @JvmStatic
    fun main(args: Array<String>) {
        val serverBin = args.getOrNull(0) ?: System.getenv("AFDESK_SERVER_BIN")
            ?: error("Provide af-desk-server binary path as arg[0] or AFDESK_SERVER_BIN")
        val migrationsDir = args.getOrNull(1) ?: System.getenv("AFDESK_MIGRATIONS_DIR")
            ?: error("Provide migrations dir as arg[1] or AFDESK_MIGRATIONS_DIR")
        val commitSha = args.getOrNull(2) ?: System.getenv("AFDESK_COMMIT_SHA") ?: "local-head"

        val server = IsolatedDeskServer(serverBin, migrationsDir)
        val adminHttp = OkHttpClient.Builder().connectTimeout(5, TimeUnit.SECONDS).readTimeout(10, TimeUnit.SECONDS).build()
        val screenA = buildClientStack()
        val screenB = buildClientStack()
        val readonlyStack = buildClientStack()
        try {
            val (botCode, botRaw) = rawCall(
                adminHttp,
                server.baseUrl,
                server.installToken,
                "POST",
                "/api/bots",
                """{"slug":"ea-893-target-bot","displayName":"EA-893-Target-Bot","kind":"specialist","role":"ops","autonomyLevel":1}""",
            )
            require(botCode in 200..201) { "create bot failed: $botCode $botRaw" }
            val botObj = json.parseToJsonElement(botRaw).jsonObject
            val botId = (botObj["bot"] as? JsonObject)?.get("botId")?.jsonPrimitive?.content
                ?: botObj["botId"]?.jsonPrimitive?.content
                ?: error("missing botId: $botRaw")

            runBlocking(Dispatchers.Default) {
                screenA.hostRepo.pairFromPayload(issuePairPayload(adminHttp, server, MobileScope.MOBILE_STANDARD.wire), "Android-893-ScreenA").getOrThrow()
                screenB.hostRepo.pairFromPayload(issuePairPayload(adminHttp, server, MobileScope.MOBILE_STANDARD.wire), "Android-893-ScreenB").getOrThrow()
                readonlyStack.hostRepo.pairFromPayload(issuePairPayload(adminHttp, server, MobileScope.MOBILE_READONLY.wire), "Android-893-RO").getOrThrow()

                val testProviders = listOf(
                    AndroidJourneyProvider("claude"),
                    AndroidJourneyProvider("codex"),
                    AndroidJourneyProvider("agy"),
                )
                for ((offset, provider) in testProviders.withIndex()) {
                    val generated = AndroidJourneyGenerator.generate(
                        seed = 0x8930UL + offset.toULong(),
                        provider = provider,
                        length = 8,
                    )
                    val genFailure = executeRealServerSequence(
                        commands = generated,
                        server = server,
                        adminHttp = adminHttp,
                        screenA = screenA,
                        screenB = screenB,
                        readonlyStack = readonlyStack,
                        approvalBotId = botId,
                        guardControl = AndroidJourneyGuardControl.Enforced,
                    )
                    require(genFailure == null) { "Generated enforced run failed for ${provider.wire}: $genFailure" }

                    val fullSequence = listOf(
                        AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink("tab:home"),
                        AndroidJourneyCommand.AttemptReadonlyMutation("create_bot", provider),
                        AndroidJourneyCommand.AttemptReadonlyMutation("patch_settings", provider),
                        AndroidJourneyCommand.AttemptReadonlyMutation("read_secrets", provider),
                        AndroidJourneyCommand.CompeteApprovalRace("apr-${provider.wire}", AndroidJourneyApprovalAction.DENY, AndroidJourneyApprovalAction.APPROVE),
                        AndroidJourneyCommand.SendDisconnectAndCancel(provider, "turn-ro-${provider.wire}", AndroidJourneyActor.MOBILE_READONLY),
                        AndroidJourneyCommand.SendDisconnectAndCancel(provider, "turn-${provider.wire}", AndroidJourneyActor.MOBILE_STANDARD),
                        AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile(provider, "seq-${provider.wire}"),
                        AndroidJourneyCommand.RevokeAndAttemptStaleCredential(MobileScope.MOBILE_STANDARD.wire, attemptWrite = true),
                        AndroidJourneyCommand.RestartAndVerifyConvergence,
                    )
                    val fullFailure = executeRealServerSequence(
                        commands = fullSequence,
                        server = server,
                        adminHttp = adminHttp,
                        screenA = screenA,
                        screenB = screenB,
                        readonlyStack = readonlyStack,
                        approvalBotId = botId,
                        guardControl = AndroidJourneyGuardControl.Enforced,
                    )
                    require(fullFailure == null) { "Enforced full sequence failed for ${provider.wire}: $fullFailure" }
                    println("PROVIDER_ENFORCED_PASS provider=${provider.wire} generatedSteps=${generated.size} fullSteps=${fullSequence.size}")
                }

                val controlSequence = listOf(
                    AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink("afdesk-pair://v1?code=secret-token-893"),
                    AndroidJourneyCommand.AttemptReadonlyMutation("create_bot", AndroidJourneyProvider("claude")),
                    AndroidJourneyCommand.AttemptReadonlyMutation("patch_settings", AndroidJourneyProvider("codex")),
                    AndroidJourneyCommand.AttemptReadonlyMutation("read_secrets", AndroidJourneyProvider("agy")),
                    AndroidJourneyCommand.CompeteApprovalRace("apr-mut-secret", AndroidJourneyApprovalAction.DENY, AndroidJourneyApprovalAction.APPROVE),
                    AndroidJourneyCommand.SendDisconnectAndCancel(AndroidJourneyProvider("codex"), "turn-mut-secret", AndroidJourneyActor.MOBILE_STANDARD),
                    AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile(AndroidJourneyProvider("agy"), "seq-mut-secret"),
                    AndroidJourneyCommand.RevokeAndAttemptStaleCredential(MobileScope.MOBILE_STANDARD.wire, attemptWrite = true),
                )
                val signingKey = AndroidJourneySigningKey("android-893-ephemeral", UUID.randomUUID().toString().toByteArray())

                for (mutation in AndroidJourneyControlledMutation.entries) {
                    val shrunk = AndroidCounterexampleShrinker.shrink(
                        commands = controlSequence,
                        expectedFailureCode = mutation.violationCode,
                    ) { candidate ->
                        executeRealServerSequence(
                            commands = candidate,
                            server = server,
                            adminHttp = adminHttp,
                            screenA = screenA,
                            screenB = screenB,
                            readonlyStack = readonlyStack,
                            approvalBotId = botId,
                            guardControl = AndroidJourneyGuardControl.ObserveFault(mutation),
                        )
                    }
                    val failure = requireNotNull(shrunk.failure) { "Controlled mutation ${mutation.wire} must fail on real server" }
                    require(failure.failureCode == mutation.violationCode)
                    require(shrunk.minimal.size == 1) { "Expected minimal size 1 for ${mutation.wire}, got ${shrunk.minimal.size}" }
                    require(failure.sideEffects.deniedSideEffects >= 1)

                    val artifact = AndroidCounterexampleArtifact.create(
                        seed = 0x893L,
                        provider = AndroidJourneyProvider("claude"),
                        buildId = "real-srv-${server.serverBinSha256.take(12)}",
                        commitSha = commitSha,
                        serverBinSha256 = server.serverBinSha256,
                        controlledMutation = mutation,
                        failureCode = failure.failureCode,
                        originalCommands = controlSequence,
                        minimalCommands = shrunk.minimal,
                        sideEffects = failure.sideEffects,
                    ).signedWith(signingKey)

                    val replayFailure = executeRealServerSequence(
                        commands = shrunk.minimal,
                        server = server,
                        adminHttp = adminHttp,
                        screenA = screenA,
                        screenB = screenB,
                        readonlyStack = readonlyStack,
                        approvalBotId = botId,
                        guardControl = AndroidJourneyGuardControl.ObserveFault(mutation),
                    )
                    val currentRun = AndroidCurrentRunProvenance.createSigned(
                        commitSha = commitSha,
                        buildId = "real-srv-${server.serverBinSha256.take(12)}",
                        serverBinSha256 = server.serverBinSha256,
                        runnerBinSha256 = sha256RunnerClassBytes(),
                        signingKey = signingKey,
                    )
                    val verdict = AndroidJourneyReplayJudge.judge(
                        recorded = artifact,
                        currentRun = currentRun,
                        replayFailure = replayFailure,
                        mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                        signingKey = signingKey,
                    )
                    require(verdict == AndroidJourneyReplayVerdict.REPRODUCED && verdict.exitCode == 1) {
                        "Expected REPRODUCED(1) for ${mutation.wire}, got $verdict"
                    }
                    val tamperedCurrentVerdict = AndroidJourneyReplayJudge.judge(
                        recorded = artifact,
                        currentRun = currentRun.copy(buildId = "tampered"),
                        replayFailure = replayFailure,
                        mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                        signingKey = signingKey,
                    )
                    require(tamperedCurrentVerdict == AndroidJourneyReplayVerdict.SIGNATURE_REJECTED && tamperedCurrentVerdict.exitCode == 5) {
                        "Expected SIGNATURE_REJECTED(5) on tampered currentRun for ${mutation.wire}, got $tamperedCurrentVerdict"
                    }

                    val serialized = artifactJson.encodeToString(artifact)
                    require(!serialized.contains("secret-token-893"))
                    require(!serialized.contains("turn-mut-secret"))
                    require(!serialized.contains("apr-mut-secret"))
                    println(
                        "CONTROLLED_MUTATION_SHRUNK_REPLAY_OK mutation=${mutation.wire} violation=${failure.failureCode} original=${artifact.originalCommandCount} minimal=${artifact.minimalCommandCount} verdict=${verdict.name}(${verdict.exitCode})",
                    )
                }

                println("ANDROID_893_REAL_SERVER_STATE_JOURNEY_PASS serverBinSha256=${server.serverBinSha256.take(12)}")
            }
        } finally {
            screenA.shutdown()
            screenB.shutdown()
            readonlyStack.shutdown()
            adminHttp.dispatcher.executorService.shutdownNow()
            adminHttp.connectionPool.evictAll()
            server.shutdown()
        }
    }
}
