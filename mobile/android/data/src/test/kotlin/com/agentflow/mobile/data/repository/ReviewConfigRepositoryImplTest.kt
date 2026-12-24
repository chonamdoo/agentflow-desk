package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ReviewAttemptSignal
import com.agentflow.mobile.core.model.ReviewCandidate
import com.agentflow.mobile.core.model.ReviewPolicyDraft
import com.agentflow.mobile.core.model.ReviewPolicyDrafts
import com.agentflow.mobile.core.model.ReviewPolicySlot
import com.agentflow.mobile.core.network.api.ReviewConfigApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.ReviewConfigMapper
import com.agentflow.mobile.domain.repository.ReviewSaveOutcome
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ReviewConfigRepositoryImplTest {
    private val json = NetworkModule.provideJson()

    private val statusBody = """
        {"projectId":"p1","supportsReviewConfig":true,"supportsPolicyConfig":true,"degradedReason":null,
         "floor":"cross_provider","required":2,"usableCount":2,"legacyMaxSlotCap":2,"runnerMaxParallelCap":3,"maxParallelCap":3,
         "recommendedMaxParallel":2,"effectiveMaxParallel":2,"independentProviderCount":2,"minRoundsCap":1,"maxRoundsCap":3,
         "drift":"none","revision":"rev-2",
         "policy":{"revision":"rev-2","parallel":true,"max_rounds":2,"slots":[
            {"id":"slot-claude","primary":{"provider":"claude","account_id":"acc-c1","model":"opus","effort":"high"},
             "backups":[{"provider":"claude","account_id":"acc-c2"}]},
            {"id":"slot-codex","primary":{"provider":"codex","account_id":"default"},"backups":[]}]},
         "hasExtendedPolicy":true,"policyParseError":null,"stackPolicies":[],"stackConflict":false,
         "declared":{"slots":[{"provider":"claude"}],"maxParallel":2},
         "units":[
            {"provider":"claude","pinned":true,"usable":true,"reason":null,"loggedIn":true,"accountCount":2,"accountLabels":["개인","팀"],"accountIds":["acc-c1","acc-c2"]},
            {"provider":"codex","pinned":true,"usable":true,"reason":null,"loggedIn":true,"accountCount":1,"accountLabels":["default"]},
            {"provider":"agy","pinned":false,"usable":false,"reason":"not_pinned","accountCount":0,"accountLabels":[],"accountIds":[]}],
         "availableModels":{"claude":[{"id":"opus","label":"Opus","efforts":["low","high"],"defaultEffort":"high"}]},
         "supportsEffort":{"claude":true,"codex":false},"checkedAt":"2026-12-16T00:00:00Z"}
    """.trimIndent()

    private class Harness(val server: MockWebServer) {
        val hosts = FakeHostRepository()
        val host: HostProfile = requireNotNull(hosts.activeProfile.value).copy(baseUrl = server.url("/").toString().trimEnd('/'))
        val registry = ActiveHostRegistry()
        val expiry = SessionExpiry()
        lateinit var repo: ReviewConfigRepositoryImpl

        init {
            hosts.activeProfile.value = host
            registry.update(host.baseUrl, "test-token", host.id, host.pairedAtEpochMs)
            val json = NetworkModule.provideJson()
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideRetrofit(client, json).create(ReviewConfigApi::class.java)
            repo = ReviewConfigRepositoryImpl(hosts, registry, api, expiry, json)
        }
    }

    @Test
    fun statusMapsExtendedPolicyAccountAllowlistsAndServerJudgments() {
        val status = ReviewConfigMapper.parseStatus(json.parseToJsonElement(statusBody).jsonObject, "p1")
        assertEquals("rev-2", status.revision)
        assertEquals(2, status.effectiveMaxParallel)
        assertEquals(3, status.runnerMaxParallelCap)
        assertEquals(2, status.independentProviderCount)
        val policy = requireNotNull(status.policy)
        assertTrue(policy.parallel)
        assertEquals(2, policy.maxRounds)
        assertEquals(ReviewCandidate("claude", "acc-c1", "opus", "high"), policy.slots[0].primary)
        assertEquals(listOf(ReviewCandidate("claude", "acc-c2")), policy.slots[0].backups)
        assertEquals(listOf("acc-c1", "acc-c2"), status.units[0].accountIds)
        assertNull(status.units[1].accountIds)
        assertEquals(emptyList<String>(), status.units[2].accountIds)
        assertEquals("not_pinned", status.units[2].reason)
        assertEquals(listOf("low", "high"), ReviewPolicyDrafts.effortsFor(status, "claude", "opus"))
        assertEquals(emptyList<String>(), ReviewPolicyDrafts.effortsFor(status, "codex", null))
        assertEquals(emptyList<String>(), status.parseIssues)
    }

    @Test
    fun missingServerJudgmentsStayUnknownAndLockInsteadOfDefaulting() {
        val raw = json.parseToJsonElement(statusBody).jsonObject
        val stripped = JsonObject(raw - setOf("required", "effectiveMaxParallel", "runnerMaxParallelCap", "maxParallelCap", "floor", "maxRoundsCap"))
        val status = ReviewConfigMapper.parseStatus(stripped, "p1")
        assertNull(status.required)
        assertNull(status.effectiveMaxParallel)
        assertNull(status.runnerMaxParallelCap)
        assertNull(status.floor)
        assertNull(status.maxRoundsCap)
        assertEquals(
            listOf("floor 값이 없습니다", "required 값이 없습니다", "runnerMaxParallelCap 값이 없습니다", "effectiveMaxParallel 값이 없습니다", "maxRoundsCap 값이 없습니다"),
            status.parseIssues,
        )
    }

    @Test
    fun unparsableSlotsBackupsOrPolicyShapeAreReportedNotSilentlyDropped() {
        fun withPolicy(policy: String) = ReviewConfigMapper.parseStatus(
            json.parseToJsonElement(statusBody.replace(Regex("\"policy\":\\{\"revision\".*?\"backups\":\\[\\]\\}\\]\\}", RegexOption.DOT_MATCHES_ALL), "\"policy\":$policy")).jsonObject,
            "p1",
        )
        val droppedSlot = withPolicy("""{"parallel":true,"max_rounds":2,"slots":[{"id":"ok","primary":{"provider":"claude","account_id":"acc-c1"}},{"id":"bad","primary":{"account_id":"x"}}]}""")
        assertEquals(listOf("ok"), droppedSlot.policy?.slots?.map { it.id })
        assertEquals(listOf("슬롯 #2을 해석할 수 없습니다"), droppedSlot.parseIssues)
        val droppedBackup = withPolicy("""{"parallel":true,"max_rounds":2,"slots":[{"id":"ok","primary":{"provider":"claude","account_id":"acc-c1"},"backups":[{"provider":""}]}]}""")
        assertEquals(listOf("슬롯 #1을 해석할 수 없습니다"), droppedBackup.parseIssues)
        val badShape = withPolicy("""{"parallel":"yes","slots":[]}""")
        assertNull(badShape.policy)
        assertEquals(listOf("정책 형식을 해석할 수 없습니다"), badShape.parseIssues)
        val none = withPolicy("null")
        assertNull(none.policy)
        assertEquals(emptyList<String>(), none.parseIssues)
    }

    @Test
    fun accountListsDropBlankNonStringAndDuplicateEntries() {
        val status = ReviewConfigMapper.parseStatus(
            json.parseToJsonElement(statusBody.replace("\"accountIds\":[\"acc-c1\",\"acc-c2\"]", "\"accountIds\":[\"acc-c1\",\" \",7,null,\"acc-c1\",\"acc-c2\"]")).jsonObject,
            "p1",
        )
        assertEquals(listOf("acc-c1", "acc-c2"), status.units[0].accountIds)
    }

    @Test
    fun updateRequestCarriesRevisionAndSnakeCasePolicyOnly() {
        val draft = ReviewPolicyDraft(
            revision = "rev-2",
            parallel = false,
            maxRounds = 1,
            slots = listOf(ReviewPolicySlot(" s1 ", ReviewCandidate("claude", "acc-c1", "opus", " "), listOf(ReviewCandidate("codex", "default")))),
        )
        val body = ReviewConfigMapper.buildUpdateRequest("p1", draft)
        assertEquals("p1", body["projectId"]!!.jsonPrimitive.content)
        assertEquals("rev-2", body["revision"]!!.jsonPrimitive.content)
        val policy = body["policy"]!!.jsonObject
        assertEquals("rev-2", policy["revision"]!!.jsonPrimitive.content)
        assertEquals("false", policy["parallel"]!!.jsonPrimitive.content)
        assertEquals("1", policy["max_rounds"]!!.jsonPrimitive.content)
        val slot = policy["slots"]!!.jsonArray.single().jsonObject
        assertEquals("s1", slot["id"]!!.jsonPrimitive.content)
        val primary = slot["primary"]!!.jsonObject
        assertEquals(setOf("provider", "account_id", "model"), primary.keys)
        assertEquals("codex", slot["backups"]!!.jsonArray.single().jsonObject["provider"]!!.jsonPrimitive.content)
        val noRevision = ReviewConfigMapper.buildUpdateRequest("p1", draft.copy(revision = null))
        assertFalse(noRevision.containsKey("revision"))
        assertFalse(noRevision["policy"]!!.jsonObject.containsKey("revision"))
    }

    @Test
    fun attemptsAreGroupedByProjectFromBoardReviewSlots() {
        val snapshot = json.decodeFromString(
            com.agentflow.mobile.core.network.dto.SnapshotResponseDto.serializer(),
            """{"af":{"projects":[{"id":"p1","runs":[{"run":"r1","review":{"slots":[{"reviewer":"claude","status":"failover"},{"reviewer":"x","provider":"codex","verdict":"hold"}]}}]}],
                "runs":[{"run":"r2","project":"p2","review":{"slots":[{"reviewer":"agy","status":"cancelled"}]}}]}}""",
        )
        val attempts = ReviewConfigMapper.attemptsByProject(snapshot)
        assertEquals(
            listOf(ReviewAttemptSignal("claude", "failover", null), ReviewAttemptSignal("codex", null, "hold")),
            attempts["p1"],
        )
        assertEquals(listOf(ReviewAttemptSignal("agy", "cancelled", null)), attempts["p2"])
    }

    @Test
    fun overviewReadsCapabilityGateAndActiveProjects() = runTest {
        MockWebServer().use { server ->
            val h = Harness(server)
            server.enqueue(MockResponse().setBody("""{"projects":[{"id":"p1","name":"Alpha","path":"/a"},{"id":"p2","path":"/b","archivedAt":"2026-01-01"}],
                "providers":[{"id":"aurora","displayName":"오로라","aliases":["aurora-cli"],"loginCommand":null}],
                "capabilities":{"schema":1,"items":{"af.parallel_review":{"state":"unavailable","reason":"disabled"}}}}"""))
            val locked = h.repo.overview(h.host).getOrThrow()
            assertFalse(locked.capabilityAvailable)
            assertEquals("disabled", locked.capabilityReason)
            assertEquals(listOf("p1"), locked.projects.map { it.id })
            assertEquals("Alpha", locked.projects.single().name)
            assertEquals("aurora", locked.providers.keyOf("aurora-cli"))
            server.enqueue(MockResponse().setBody("""{"projects":[],"capabilities":{"schema":1,"items":{"af.parallel_review":{"state":"available"}}}}"""))
            assertTrue(h.repo.overview(h.host).getOrThrow().capabilityAvailable)
            server.enqueue(MockResponse().setBody("""{"projects":[]}"""))
            val absent = h.repo.overview(h.host).getOrThrow()
            assertFalse(absent.capabilityAvailable)
            assertEquals("absent", absent.capabilityReason)
            server.enqueue(MockResponse().setBody("""{"projects":[],"capabilities":{"schema":2,"items":{"af.parallel_review":{"state":"available"}}}}"""))
            val future = h.repo.overview(h.host).getOrThrow()
            assertFalse(future.capabilityAvailable)
            assertEquals("schema_unsupported", future.capabilityReason)
            server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"snapshot_failed","message":"db busy"}}"""))
            val failed = h.repo.overview(h.host).exceptionOrNull()?.message.orEmpty()
            assertTrue(failed, failed.startsWith("리뷰 설정을 불러오지 못했습니다"))
            assertTrue(failed, failed.contains("snapshot_failed"))
            assertFalse(failed, failed.contains("저장"))
            assertEquals("/api/snapshot", server.takeRequest().path)
        }
    }

    @Test
    fun loadFetchesStatusAccountsAndLimitsAndToleratesOptionalFailures() = runTest {
        MockWebServer().use { server ->
            val h = Harness(server)
            server.enqueue(MockResponse().setBody(statusBody))
            server.enqueue(MockResponse().setBody("""{"accounts":[{"id":"acc-c1","account":{"id":"acc-c1","providerKind":"claude","enabled":true,"archivedAt":null},
                "status":{"authState":"expiring","quotaSnapshot":{"windows":[{"provider":"claude","windowId":"weekly","status":"limited","usedPercent":100,"resetsAt":"2026-12-20T00:00:00Z"}]}}}]}"""))
            server.enqueue(MockResponse().setBody("""{"windows":[{"provider":"codex","windowId":"five_hour","status":"warning","usedPercent":90}]}"""))
            val context = h.repo.load(h.host, "p1", refresh = true).getOrThrow()
            assertEquals("rev-2", context.status.revision)
            assertEquals("expiring", context.accounts.single().authState)
            assertEquals(listOf("five_hour", "weekly"), context.windows.map { it.windowId })
            assertEquals("/api/af/review/status?projectId=p1&refresh=1", server.takeRequest().path)
            assertEquals("/api/provider-accounts", server.takeRequest().path)
            assertEquals("/api/usage/limits", server.takeRequest().path)

            server.enqueue(MockResponse().setBody(statusBody))
            server.enqueue(MockResponse().setResponseCode(500))
            server.enqueue(MockResponse().setBody("not json"))
            val degraded = h.repo.load(h.host, "p1", refresh = false).getOrThrow()
            assertTrue(degraded.accounts.isEmpty())
            assertTrue(degraded.windows.isEmpty())
            assertEquals("/api/af/review/status?projectId=p1", server.takeRequest().path)

            server.enqueue(MockResponse().setBody(statusBody))
            assertTrue(h.repo.load(h.host, "other", refresh = false).isFailure)
        }
    }

    @Test
    fun saveReportsServerStatusOnlyAfterConfirmedWrite() = runTest {
        MockWebServer().use { server ->
            val h = Harness(server)
            val draft = ReviewPolicyDrafts.fromStatus(ReviewConfigMapper.parseStatus(json.parseToJsonElement(statusBody).jsonObject, "p1"))
            server.enqueue(MockResponse().setBody("""{"ok":true,"status":$statusBody}"""))
            val saved = h.repo.save(h.host, "p1", draft).getOrThrow()
            assertTrue(saved is ReviewSaveOutcome.Saved)
            assertEquals("rev-2", (saved as ReviewSaveOutcome.Saved).status.revision)
            val request = server.takeRequest()
            assertEquals("PUT", request.method)
            assertEquals("/api/af/review/config", request.path)
            val sent = json.parseToJsonElement(request.body.readUtf8()) as JsonObject
            assertEquals("rev-2", sent["revision"]!!.jsonPrimitive.content)
            assertEquals(2, sent["policy"]!!.jsonObject["slots"]!!.jsonArray.size)

            server.enqueue(MockResponse().setResponseCode(409).setBody("""{"error":{"code":"kit_too_old","message":"Project kit lacks afdesk/9; upgrade kit before configuring review policy."}}"""))
            val old = h.repo.save(h.host, "p1", draft).getOrThrow() as ReviewSaveOutcome.Rejected
            assertTrue(old.error.isKitTooOld)
            assertTrue(old.error.detail.contains("afdesk/9"))

            server.enqueue(MockResponse().setResponseCode(409).setBody("""{"error":{"code":"review_revision_conflict","message":"stale"}}"""))
            val conflict = h.repo.save(h.host, "p1", draft).getOrThrow() as ReviewSaveOutcome.Rejected
            assertTrue(conflict.error.isConflict)

            server.enqueue(MockResponse().setResponseCode(403).setBody("""{"error":{"code":"unauthorized_account","message":"acc-x"}}"""))
            assertEquals("unauthorized_account", (h.repo.save(h.host, "p1", draft).getOrThrow() as ReviewSaveOutcome.Rejected).error.code)

            server.enqueue(MockResponse().setBody("""{"ok":false,"status":$statusBody}"""))
            assertTrue(h.repo.save(h.host, "p1", draft).isFailure)
            server.enqueue(MockResponse().setBody("""{"ok":false}"""))
            assertTrue(h.repo.save(h.host, "p1", draft).isFailure)
            server.enqueue(MockResponse().setBody("""{"ok":true}"""))
            assertTrue(h.repo.save(h.host, "p1", draft).isFailure)

            server.enqueue(MockResponse().setResponseCode(401))
            assertTrue(h.repo.save(h.host, "p1", draft).exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(h.expiry.isExpired(h.host))
        }
    }

    @Test
    fun readOnlyScopeNeverSendsWrite() = runTest {
        MockWebServer().use { server ->
            val h = Harness(server)
            val readOnly = h.host.copy(scope = "mobile:readonly")
            h.hosts.activeProfile.value = readOnly
            val draft = ReviewPolicyDraft(null, false, 3, listOf(ReviewPolicySlot("s", ReviewCandidate("claude", "default"))))
            assertTrue(h.repo.save(readOnly, "p1", draft).isFailure)
            assertEquals(0, server.requestCount)
        }
    }
}
