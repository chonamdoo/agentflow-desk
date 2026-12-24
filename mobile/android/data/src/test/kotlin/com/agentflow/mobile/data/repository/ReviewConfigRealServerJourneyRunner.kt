package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingParseResult
import com.agentflow.mobile.core.model.PairingUriParser
import com.agentflow.mobile.core.model.ReviewCandidate
import com.agentflow.mobile.core.model.ReviewPolicyDrafts
import com.agentflow.mobile.core.model.ReviewPolicySlot
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.ReviewConfigApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.storage.HostProfileStore
import com.agentflow.mobile.core.network.vpn.VpnTransportMonitor
import com.agentflow.mobile.domain.repository.BiometricKeyProvider
import com.agentflow.mobile.domain.repository.ReviewSaveOutcome
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.io.File
import java.nio.file.Files
import java.util.UUID
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

object ReviewConfigRealServerJourneyRunner {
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

    private class Device(val hostRepo: HostConnectionRepositoryImpl, val review: ReviewConfigRepositoryImpl, val okHttp: OkHttpClient, val scope: CoroutineScope) {
        fun shutdown() {
            scope.cancel()
            okHttp.dispatcher.executorService.shutdownNow()
            okHttp.connectionPool.evictAll()
        }
    }

    private fun device(): Device {
        val registry = ActiveHostRegistry()
        val expiry = SessionExpiry()
        val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(okHttp, json)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val hostRepo = HostConnectionRepositoryImpl(
            store = MemoryProfileStore(),
            activeHostRegistry = registry,
            unauthenticatedApiService = NetworkModule.provideUnauthenticatedApiService(NetworkModule.provideUnauthenticatedOkHttpClient(), json),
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
        val review = ReviewConfigRepositoryImpl(hostRepo, registry, retrofit.create(ReviewConfigApi::class.java), expiry, json)
        return Device(hostRepo, review, okHttp, scope)
    }

    private fun executable(dir: File, name: String, body: String): File =
        File(dir, name).apply { writeText(body); setExecutable(true) }

    private const val AF_SHIM = """#!/usr/bin/env python3
import json, sys, os
root = os.environ["AF_SHIM_ROOT"]
show_path = os.path.join(root, "show.json")
with open(os.path.join(root, "af.log"), "a") as log:
    log.write(" ".join(sys.argv[1:]) + "\n")
args = sys.argv[1:]
if args[:1] == ["--version"]:
    print("af 2.9.0"); sys.exit(0)
if args[:1] == ["state-root"]:
    print(json.dumps({"resolved": os.path.join(root, "state")})); sys.exit(0)
if args[:2] == ["host", "id"]:
    print("0190a1b2-c3d4-7e5f-8a9b-000000000962"); sys.exit(0)
if args[:2] == ["review", "show"]:
    print(open(show_path).read()); sys.exit(0)
if args[:2] == ["review", "set"] and "--policy-stdin" in args:
    incoming = json.loads(sys.stdin.read())
    show = json.load(open(show_path))
    if incoming.get("revision") != show.get("revision"):
        sys.stderr.write("af: review_revision_conflict: stale revision %s\n" % incoming.get("revision")); sys.exit(2)
    n = int(show["revision"].split("-")[1]) + 1
    incoming.pop("revision", None)
    show["policy"] = incoming
    show["revision"] = "rev-%d" % n
    json.dump(show, open(show_path, "w"))
    with open(os.path.join(root, "af-set.log"), "a") as calls:
        calls.write(json.dumps(incoming, sort_keys=True) + "\n")
    print(json.dumps({"ok": True})); sys.exit(0)
print("{}")
"""

    private fun showPayload() = """
        {"units":[
          {"provider":"claude","pinned":true,"version":"2.1.300","launcher":"/usr/local/bin/claude","credential":"host_session","accounts":["acc-c1","acc-c2"],
           "models":[{"id":"claude-opus-5-5","efforts":["low","medium","high"]}]},
          {"provider":"codex","pinned":true,"version":"0.160.0","launcher":"/usr/local/bin/codex","credential":"seeded_login","accounts":["acc-x1"],
           "models":[{"id":"gpt-6-3-astra","efforts":["medium","high"]}]}],
         "backend":"sandbox","floor":"cross_provider","required":2,"profile":"default","revision":"rev-1"}
    """.trimIndent()

    private class Server(val process: Process, val baseUrl: String)

    private fun start(serverBin: String, migrations: String, root: File, bin: File, token: String): Server {
        val pb = ProcessBuilder(
            serverBin, "--host", "127.0.0.1", "--port", "0", "--attach-port", "0",
            "--lock-home", File(root, "lock").absolutePath,
            "--data-dir", File(root, "data").absolutePath,
            "--migrations-dir", migrations,
        )
        val env = pb.environment()
        env["AFDESK_TOKEN"] = token
        env["AFDESK_HOME"] = root.absolutePath
        env["AFDESK_LOCK_HOME"] = File(root, "lock").absolutePath
        env["AGENT_FLOW_STATE_ROOT"] = File(root, "state").absolutePath
        env["AF_SHIM_ROOT"] = root.absolutePath
        env["HOME"] = File(root, "home").absolutePath
        env["PATH"] = bin.absolutePath + File.pathSeparator + "/usr/bin" + File.pathSeparator + "/bin"
        pb.redirectError(File(root, "server-${System.nanoTime()}.err"))
        val process = pb.start()
        val ready = process.inputStream.bufferedReader().readLine() ?: error("server exited before ready (rc=${process.waitFor()})")
        val obj = json.parseToJsonElement(ready).jsonObject
        require(obj["ready"]?.jsonPrimitive?.content == "true") { "unexpected ready line $ready" }
        return Server(process, obj["url"]!!.jsonPrimitive.content)
    }

    private fun stop(server: Server) {
        server.process.destroy()
        if (!server.process.waitFor(10, TimeUnit.SECONDS)) server.process.destroyForcibly()
    }

    private fun admin(http: OkHttpClient, server: Server, token: String, method: String, path: String, body: String? = null): Pair<Int, String> {
        val builder = Request.Builder().url("${server.baseUrl}$path").header("Authorization", "Bearer $token")
        if (method == "POST") builder.post((body ?: "{}").toRequestBody("application/json".toMediaType())) else builder.get()
        http.newCall(builder.build()).execute().use { return it.code to (it.body?.string() ?: "") }
    }

    private fun pair(http: OkHttpClient, server: Server, token: String, device: Device, label: String): HostProfile = runBlocking(Dispatchers.Default) {
        val (code, raw) = admin(http, server, token, "POST", "/api/network/mobile-pair", """{"scope":"mobile:standard","allowLoopback":true}""")
        require(code == 200) { "pair issue failed: $code $raw" }
        val uri = json.parseToJsonElement(raw).jsonObject["pairUri"]!!.jsonPrimitive.content
        device.hostRepo.pairFromPayload((PairingUriParser.parse(uri) as PairingParseResult.Success).payload, label).getOrThrow()
    }

    @JvmStatic
    fun main(args: Array<String>) {
        val serverBin = args.getOrNull(0) ?: error("arg[0]: af-desk-server binary")
        val migrations = args.getOrNull(1) ?: error("arg[1]: migrations dir")
        val root = Files.createTempDirectory("af-962-review-journey-").toFile()
        listOf("data", "lock", "state", "home", "bin", "repo/.git/agent-flow/kit").forEach { File(root, it).mkdirs() }
        val bin = File(root, "bin")
        val af = executable(bin, "af", AF_SHIM)
        executable(bin, "claude", "#!/bin/sh\nif [ \"\$1\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\necho '{\"loggedIn\":true,\"authMethod\":\"oauth\"}'\n")
        executable(bin, "codex", "#!/bin/sh\nif [ \"\$1\" = \"--version\" ]; then echo 'codex-cli 0.160.0'; exit 0; fi\necho 'Logged in using ChatGPT'\n")
        File(root, "data/tools.lock.json").writeText("""{"schema":1,"af":{"path":"${af.absolutePath}"}}""")
        File(root, "show.json").writeText(showPayload())
        val kit = File(root, "repo/.git/agent-flow/kit/kit.json")
        fun writeKit(vararg capabilities: String) =
            kit.writeText("""{"version":"2.9.0","capabilities":[${capabilities.joinToString(",") { "\"$it\"" }}],"pinned_providers":["claude","codex"]}""")
        writeKit("afdesk/6", "afdesk/9")
        val token = "af962_install_${UUID.randomUUID().toString().replace("-", "")}"
        val http = OkHttpClient.Builder().connectTimeout(5, TimeUnit.SECONDS).readTimeout(30, TimeUnit.SECONDS).build()
        val a = device()
        val b = device()
        var server = start(serverBin, migrations, root, bin, token)
        try {
            val (pc, praw) = admin(http, server, token, "POST", "/api/projects", """{"path":"${File(root, "repo").absolutePath}","name":"Review962"}""")
            require(pc in 200..201) { "project add failed: $pc $praw" }
            val projectId = (json.parseToJsonElement(praw).jsonObject["project"] as JsonObject)["id"]!!.jsonPrimitive.content
            val hostA = pair(http, server, token, a, "Android-A")

            runBlocking(Dispatchers.Default) {
                val overview = a.review.overview(hostA).getOrThrow()
                require(!overview.capabilityAvailable) { "af.parallel_review must stay closed until verified: $overview" }
                require(overview.projects.any { it.id == projectId })
                println("STEP_1_CAPABILITY_GATE_CLOSED reason=${overview.capabilityReason}")

                val loaded = a.review.load(hostA, projectId, refresh = true).getOrThrow()
                require(loaded.status.supportsPolicyConfig) { "expected afdesk/9 kit support: ${loaded.status}" }
                require(loaded.status.revision == "rev-1")
                require(loaded.status.parseIssues.isEmpty()) { "real server status must carry every judgment: ${loaded.status.parseIssues}" }
                val base = ReviewPolicyDrafts.fromStatus(loaded.status)
                val draft = base.copy(
                    parallel = true,
                    maxRounds = 2,
                    slots = listOf(
                        ReviewPolicySlot("slot-claude", ReviewCandidate("claude", "acc-c1", "claude-opus-5-5", "high"), listOf(ReviewCandidate("claude", "acc-c2", "claude-opus-5-5", "high"))),
                        ReviewPolicySlot("slot-codex", ReviewCandidate("codex", "acc-x1", "gpt-6-3-astra", "high")),
                    ),
                )
                val saved = a.review.save(hostA, projectId, draft).getOrThrow()
                require(saved is ReviewSaveOutcome.Saved && saved.status.revision == "rev-2") { "save failed: $saved" }
                require(saved.status.effectiveMaxParallel == 2 && saved.status.independentProviderCount == 2) { "server judgments: ${saved.status}" }
                require(saved.status.parseIssues.isEmpty()) { "saved status must carry every judgment: ${saved.status.parseIssues}" }
                println("STEP_2_SAVED revision=${saved.status.revision} effectiveMaxParallel=${saved.status.effectiveMaxParallel} independentProviders=${saved.status.independentProviderCount} required=${saved.status.required} loadParseIssues=${loaded.status.parseIssues.size} saveParseIssues=${saved.status.parseIssues.size}")

                val stale = a.review.save(hostA, projectId, draft).getOrThrow()
                require(stale is ReviewSaveOutcome.Rejected && stale.error.code == "review_revision_conflict") { "expected conflict: $stale" }
                println("STEP_3_STALE_REVISION_REJECTED code=${stale.error.code}")
            }
            stop(server)
            server = start(serverBin, migrations, root, bin, token)
            val hostB = pair(http, server, token, b, "Android-B")
            runBlocking(Dispatchers.Default) {
                val reread = b.review.load(hostB, projectId, refresh = true).getOrThrow().status
                val policy = requireNotNull(reread.policy)
                require(reread.revision == "rev-2" && policy.parallel && policy.maxRounds == 2) { "after restart: $reread" }
                require(policy.slots.map { it.id } == listOf("slot-claude", "slot-codex"))
                require(policy.slots[0].backups.single() == ReviewCandidate("claude", "acc-c2", "claude-opus-5-5", "high"))
                println("STEP_4_RESTART_OTHER_DEVICE_READ revision=${reread.revision} slots=${policy.slots.size} backups=${policy.slots[0].backups.size} maxRounds=${policy.maxRounds}")

                writeKit("afdesk/6")
                val setsBefore = File(root, "af-set.log").readLines().size
                val old = b.review.save(hostB, projectId, ReviewPolicyDrafts.fromStatus(reread).copy(maxRounds = 1)).getOrThrow()
                require(old is ReviewSaveOutcome.Rejected && old.error.isKitTooOld) { "old kit must not report saved: $old" }
                require(File(root, "af-set.log").readLines().size == setsBefore)
                println("STEP_5_OLD_KIT_NO_FALSE_SAVE code=${old.error.code} afSetCallsDelta=0")
            }
            val setCalls = File(root, "af-set.log").readLines()
            val logged = File(root, "af.log").readLines().filter { it.startsWith("review set") }
            require(setCalls.size == 1 && logged.size == 2) { "af review set calls: set=$setCalls log=$logged" }
            require(logged.all { it == "review set --project $projectId --policy-stdin" }) { "argv: $logged" }
            val written = json.parseToJsonElement(setCalls.single()).jsonObject
            require(written["max_rounds"]!!.jsonPrimitive.content == "2" && written["parallel"]!!.jsonPrimitive.content == "true")
            println("STEP_6_AF_CALL_LOG_MATCH accepted=1 refused_conflict=1 argv='${logged.first()}'")
            println("RP7_ANDROID_REVIEW_CONFIG_REAL_SERVER_JOURNEY_PASS")
        } finally {
            a.shutdown()
            b.shutdown()
            http.dispatcher.executorService.shutdownNow()
            stop(server)
            root.deleteRecursively()
        }
    }
}
