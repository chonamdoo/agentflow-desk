package com.agentflow.mobile

import com.agentflow.mobile.core.model.ApprovalDecision
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.BotApprovalItem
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
import com.agentflow.mobile.data.repository.ApprovalRepositoryImpl
import com.agentflow.mobile.data.repository.DeskSnapshotRepositoryImpl
import com.agentflow.mobile.domain.approval.ApprovalDispatchLedger
import com.agentflow.mobile.domain.approval.ApprovalFeedStateStore
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ResolveApprovalUseCase
import com.agentflow.mobile.viewmodel.InboxViewModel
import java.io.File
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestCoroutineScheduler
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

@OptIn(ExperimentalCoroutinesApi::class)
object InboxApprovalGuardRealServerJourneyRunner {
    private val json = NetworkModule.provideJson()
    private const val SHA = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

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

    private class Device(
        val hosts: LiveHostRepo,
        val snapshots: DeskSnapshotRepositoryImpl,
        val approvals: ApprovalRepositoryImpl,
        val feed: ApprovalFeedStateStore,
        val ledger: ApprovalDispatchLedger,
    )

    private object AcceptingSigner : BiometricSigner {
        override suspend fun sign(request: BiometricSignRequest): Result<String> = Result.success("c2ln")
    }

    private fun call(http: OkHttpClient, baseUrl: String, token: String?, method: String, path: String, body: String? = null): Pair<Int, JsonObject> {
        val builder = Request.Builder().url("$baseUrl$path")
        token?.let { builder.header("Authorization", "Bearer $it") }
        if (method == "POST") builder.post((body ?: "{}").toRequestBody("application/json".toMediaType())) else builder.get()
        http.newCall(builder.build()).execute().use { resp ->
            val raw = resp.body?.string().orEmpty()
            return resp.code to (if (raw.isNotBlank()) json.parseToJsonElement(raw).jsonObject else JsonObject(emptyMap()))
        }
    }

    private fun pair(http: OkHttpClient, baseUrl: String, installToken: String, deviceId: String): String {
        val (status, body) = call(http, baseUrl, installToken, "POST", "/api/network/mobile-pair",
            """{"allowLoopback":true,"scope":"${MobileScope.MOBILE_STANDARD.wire}"}""")
        require(status == 200) { "mobile-pair failed ($status): $body" }
        val code = body["code"]?.jsonPrimitive?.content ?: error("missing pair code")
        val env = body["environmentId"]?.jsonPrimitive?.content ?: error("missing env")
        val (exStatus, ex) = call(http, baseUrl, null, "POST", "/api/auth/pair/exchange",
            """{"code":"$code","env":"$env","deviceId":"$deviceId","deviceName":"$deviceId","platform":"android"}""")
        require(exStatus == 200) { "pair/exchange failed ($exStatus): $ex" }
        return listOf("sessionToken", "accessToken", "token").firstNotNullOfOrNull { ex[it]?.jsonPrimitive?.content }
            ?: error("missing session token")
    }

    private fun migrationsDir(): File {
        var cursor: File? = File(System.getProperty("user.dir") ?: ".").absoluteFile
        while (cursor != null) {
            File(cursor, "server-rs/crates/af-desk-db/migrations").takeIf { it.isDirectory }?.let { return it }
            cursor = cursor.parentFile
        }
        error("server-rs/crates/af-desk-db/migrations not found above ${System.getProperty("user.dir")}")
    }

    @JvmStatic
    fun main(args: Array<String>) {
        val bin = System.getenv("AF_DESK_SERVER_BIN")?.trim().orEmpty()
        require(bin.isNotEmpty() && File(bin).canExecute()) { "AF_DESK_SERVER_BIN must point to an executable af-desk-server" }
        val root = Files.createTempDirectory("af-1192-inbox-guard-").toFile()
        val lock = File(root, "lock").apply { mkdirs() }
        val data = File(root, "data").apply { mkdirs() }
        val installToken = "af1192_inbox_guard_install_token_0123456789abcdef"
        val process = ProcessBuilder(
            bin, "--host", "127.0.0.1", "--port", "0", "--attach-port", "0",
            "--lock-home", lock.absolutePath, "--data-dir", data.absolutePath, "--migrations-dir", migrationsDir().absolutePath,
        ).apply {
            environment()["AFDESK_TOKEN"] = installToken
            environment()["AFDESK_HOME"] = root.absolutePath
            environment()["AFDESK_LOCK_HOME"] = lock.absolutePath
        }.start()
        val scheduler = TestCoroutineScheduler()
        Dispatchers.setMain(StandardTestDispatcher(scheduler))
        val clients = mutableListOf<OkHttpClient>()
        try {
            val ready = json.parseToJsonElement(process.inputStream.bufferedReader().readLine() ?: error("server exited early")).jsonObject
            val baseUrl = ready["url"]?.jsonPrimitive?.content ?: error("missing url: $ready")
            println("REAL_SERVER_READY url=$baseUrl")
            val admin = OkHttpClient().also(clients::add)

            val (botStatus, botBody) = call(admin, baseUrl, installToken, "POST", "/api/bots",
                """{"slug":"guard-bot","displayName":"Guard Bot","kind":"specialist","role":"ops","autonomyLevel":1}""")
            require(botStatus == 201) { "create bot failed ($botStatus): $botBody" }
            val botId = botBody["bot"]?.jsonObject?.get("botId")?.jsonPrimitive?.content ?: error("missing botId")
            repeat(3) { idx ->
                val (status, body) = call(admin, baseUrl, installToken, "POST", "/api/bots/$botId/approvals",
                    """{"runId":"run-guard-$idx","actionId":"slack.send","actionClass":"write_external","payloadSha256":"$SHA","reversible":true,"tainted":false,"ttlSec":600}""")
                require(status == 201) { "create approval failed ($status): $body" }
            }
            fun serverStatuses(): Map<String, String> {
                val (status, body) = call(admin, baseUrl, installToken, "GET", "/api/bots/$botId/approvals")
                require(status == 200) { "approvals query failed ($status): $body" }
                return (body["approvals"] as? JsonArray).orEmpty().associate {
                    it.jsonObject["approvalId"]!!.jsonPrimitive.content to it.jsonObject["status"]!!.jsonPrimitive.content
                }
            }

            val profile = HostProfile(
                id = "real-desk-1192", displayName = "127.0.0.1", baseUrl = baseUrl,
                scope = MobileScope.MOBILE_STANDARD.wire, transportKind = TailscaleTransportKind.LAN_FALLBACK,
                isActive = true, pairedAtEpochMs = System.currentTimeMillis(),
            )
            fun device(deviceId: String): Device {
                val hosts = LiveHostRepo(profile)
                val registry = ActiveHostRegistry().apply { update(baseUrl, pair(admin, baseUrl, installToken, deviceId)) }
                val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)).also(clients::add)
                val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(okHttp, json))
                val feed = ApprovalFeedStateStore()
                val ledger = ApprovalDispatchLedger()
                return Device(hosts, DeskSnapshotRepositoryImpl(hosts, api, feed, ledger), ApprovalRepositoryImpl(hosts, api, AcceptingSigner, ledger), feed, ledger)
            }
            val phone = device("dev-1192-phone")
            val hosts = phone.hosts
            val snapshots = phone.snapshots
            val ledger = phone.ledger
            val otherDevice = device("dev-1192-other").approvals

            val vm = InboxViewModel(
                ResolveApprovalUseCase(phone.approvals), phone.feed, ledger, hosts, SessionExpiry(), sendsNothing(phone.approvals),
            )
            fun pump(what: String, done: () -> Boolean) {
                repeat(400) {
                    scheduler.runCurrent()
                    if (done()) return
                    Thread.sleep(25)
                }
                error("Timed out waiting for $what; state=${vm.state.value}")
            }
            fun refresh(): List<BotApprovalItem> = runBlocking {
                val snapshot = snapshots.fetchSnapshot().getOrThrow()
                vm.setApprovals(snapshot.approvals)
                snapshot.approvals
            }
            fun request(item: BotApprovalItem, scope: ApprovalScopeChoice) {
                vm.dispatch(InboxUiIntent.RequestDecision(item, scope))
                require(item.approvalId in vm.state.value.pendingApprovalIds) { "decision for ${item.approvalId} was not queued: ${vm.state.value}" }
            }
            fun attempts() = ledger.snapshot().metrics.totalDispatchAttempts
            fun untouched(item: BotApprovalItem) = item.approvalId !in ledger.snapshot().states

            val pending = refresh()
            pump("authoritative feed") { vm.state.value.approvals.size == 3 }
            val (apr1, apr2, apr3) = pending.sortedBy { it.runId }

            request(apr1, ApprovalScopeChoice.ONCE)
            pump("current approval dispatch") { vm.state.value.pendingApprovalIds.isEmpty() }
            require(serverStatuses()[apr1.approvalId] == "approved") { "apr1 not approved on server: ${serverStatuses()}" }
            require(attempts() == 1) { "expected 1 dispatch, got ${attempts()}" }
            println("STEP_1_CURRENT_APPROVAL_OK server=${serverStatuses()[apr1.approvalId]} dispatchAttempts=${attempts()}")

            refresh()
            pump("refreshed feed") { vm.state.value.approvals.map { it.approvalId }.toSet() == setOf(apr2.approvalId, apr3.approvalId) }
            request(apr2, ApprovalScopeChoice.ONCE)
            val rejectedElsewhere = runBlocking {
                otherDevice.resolveApproval(
                    ApprovalDecision(apr2.approvalId, ApprovalScopeChoice.REJECT, cardId = apr2.cardId.ifBlank { "apr:${apr2.approvalId}" },
                        payloadSha256 = apr2.descriptor.payloadSha256, policyEpoch = apr2.descriptor.policyEpoch),
                ).getOrThrow()
            }
            require(rejectedElsewhere.accepted) { "other device rejection not accepted: $rejectedElsewhere" }
            runBlocking { snapshots.fetchSnapshot().getOrThrow() }
            pump("stale request refusal") { vm.state.value.pendingApprovalIds.isEmpty() }
            require(attempts() == 1) { "stale request was dispatched: ${attempts()}" }
            require(untouched(apr2)) { "stale request reached the approval repository: ${ledger.snapshot().states}" }
            require(serverStatuses()[apr2.approvalId] == "denied" || serverStatuses()[apr2.approvalId] == "rejected") {
                "apr2 server status changed by the phone: ${serverStatuses()}"
            }
            println("STEP_2_REQUEST_CHANGED_REFUSED_OK server=${serverStatuses()[apr2.approvalId]} dispatchAttempts=${attempts()}")

            refresh()
            pump("feed with apr3 only") { vm.state.value.approvals.map { it.approvalId } == listOf(apr3.approvalId) }
            request(apr3, ApprovalScopeChoice.ONCE)
            hosts.mutableActive.value = profile.copy(scope = MobileScope.MOBILE_READONLY.wire)
            pump("permission change refusal") { vm.state.value.pendingApprovalIds.isEmpty() }
            require(attempts() == 1) { "readonly decision was dispatched: ${attempts()}" }
            require(untouched(apr3)) { "readonly decision reached the approval repository: ${ledger.snapshot().states}" }
            require(serverStatuses()[apr3.approvalId] == "pending") { "apr3 changed on server: ${serverStatuses()}" }
            println("STEP_3_PERMISSION_CHANGED_REFUSED_OK server=${serverStatuses()[apr3.approvalId]} dispatchAttempts=${attempts()}")

            hosts.mutableActive.value = profile
            refresh()
            pump("restored feed") { vm.state.value.approvals.map { it.approvalId } == listOf(apr3.approvalId) }
            request(apr3, ApprovalScopeChoice.REJECT)
            pump("current rejection dispatch") { vm.state.value.pendingApprovalIds.isEmpty() }
            require(attempts() == 2) { "expected 2 dispatches, got ${attempts()}" }
            require(serverStatuses()[apr3.approvalId] != "pending") { "apr3 rejection not recorded: ${serverStatuses()}" }
            println("STEP_4_CURRENT_REJECTION_OK server=${serverStatuses()[apr3.approvalId]} dispatchAttempts=${attempts()}")
            println("REAL_SERVER_JOURNEY_PASS")
        } finally {
            Dispatchers.resetMain()
            clients.forEach { it.dispatcher.executorService.shutdown(); it.connectionPool.evictAll() }
            process.destroy()
            if (!process.waitFor(5, TimeUnit.SECONDS)) process.destroyForcibly()
            root.deleteRecursively()
        }
    }
}
