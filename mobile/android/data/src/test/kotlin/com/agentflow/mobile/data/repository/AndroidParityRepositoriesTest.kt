package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotDashboardDecisionDraft
import com.agentflow.mobile.core.model.BotDashboardEvidence
import com.agentflow.mobile.core.model.BotDashboardMetricDraft
import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.BotDashboardSnapshot
import com.agentflow.mobile.core.model.BotMemoryDraft
import com.agentflow.mobile.core.model.EmptyProjectOutcome
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ProjectMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ReviewFloorOutcome
import com.agentflow.mobile.core.model.ReviewFloorValue
import com.agentflow.mobile.core.network.api.BotParityApi
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.ParityFailureException
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.coroutines.test.runTest
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AndroidParityRepositoriesTest {
    private val validHash = "b".repeat(64)

    private class Harness(server: MockWebServer, scope: String = MobileScope.MOBILE_STANDARD.wire) {
        val hosts = FakeHostRepository()
        val host: HostProfile = requireNotNull(hosts.activeProfile.value).copy(
            baseUrl = server.url("/").toString().trimEnd('/'),
            scope = scope,
        )
        val registry = ActiveHostRegistry()
        val expiry = SessionExpiry()
        val json = NetworkModule.provideJson()
        val botRepo: BotParityRepositoryImpl
        val sessionRepo: SessionParityRepositoryImpl
        val afRepo: AfParityRepositoryImpl

        init {
            hosts.activeProfile.value = host
            registry.update(host.baseUrl, "tok-1", host.id, host.pairedAtEpochMs)
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideRetrofit(client, json).create(BotParityApi::class.java)
            botRepo = BotParityRepositoryImpl(hosts, registry, api, expiry, json)
            sessionRepo = SessionParityRepositoryImpl(hosts, registry, api, expiry, json)
            afRepo = AfParityRepositoryImpl(hosts, registry, api, expiry, json)
        }
    }

    @Test
    fun toneMutationSurfacesServer403OwnerApprovalRequiredFailClosed() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse()
                    .setResponseCode(403)
                    .setBody("""{"error":{"code":"owner_approval_required","message":"desktop only"}}"""),
            )
            val res = h.botRepo.updateTone(h.host, "bot 1", "tone.md", "hi")
            assertTrue(res.isFailure)
            val err = res.exceptionOrNull() as ParityFailureException
            assertEquals("owner_approval_required", err.code)
            assertEquals(403, err.httpStatus)
            assertEquals("/api/bots/bot%201/tone", server.takeRequest().path)

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .setBody("""{"ok":true,"botId":"b1","removed":true}"""),
            )
            val delRes = h.botRepo.deleteTone(h.host, "b1")
            assertTrue(delRes.isFailure)
            assertEquals("owner_approval_required", (delRes.exceptionOrNull() as ParityFailureException).code)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun botPagesRejectsBotMismatchAndSurfaces410Gone() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"botId":"wrong","pages":[]}""",
                ),
            )
            val mismatch = h.botRepo.loadPages(h.host, "b1")
            assertTrue(mismatch.isFailure)
            assertEquals("bot_id_mismatch", (mismatch.exceptionOrNull() as ParityFailureException).code)

            server.enqueue(
                MockResponse().setResponseCode(410).setBody(
                    """{"error":{"code":"page_revoked","message":"revoked"}}""",
                ),
            )
            val gone = h.botRepo.loadPageBundle(h.host, "b1", "p1")
            assertTrue(gone.isFailure)
            val goneErr = gone.exceptionOrNull() as ParityFailureException
            assertTrue(goneErr.isGone)
            assertEquals("page_revoked", goneErr.code)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun aBotPageLifetimeIsMeasuredOnTheServersClock() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            val body = """{"page":{"pageId":"p1","botId":"b1","title":"보고","sourceKind":"page_blocks_v1","currentVersion":1,""" +
                """"visibility":"private","expiresAt":1893456060000,"createdAt":1,"updatedAt":1},"bundle":{"blocks":[]}}"""
            server.enqueue(MockResponse().setHeader("Date", "Tue, 01 Jan 2030 00:00:00 GMT").setBody(body))
            val dated = h.botRepo.loadPageBundle(h.host, "b1", "p1").getOrThrow()
            assertEquals(59_000L, dated.serverLifetimeMs)

            server.enqueue(MockResponse().setBody(body))
            assertNull(h.botRepo.loadPageBundle(h.host, "b1", "p1").getOrThrow().serverLifetimeMs)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun checklistGatesCapabilityAndRejectsReadonlyPatchAndSurfaces409() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"capabilities":{"schema":1,"items":{"bots.result_checklists":{"state":"unavailable"}}}}""",
                ),
            )
            val locked = h.botRepo.loadChecklist(h.host, "b1", "blk-1")
            assertTrue(locked.isFailure)
            assertTrue((locked.exceptionOrNull() as ParityFailureException).isCapabilityUnavailable)

            val readonlyH = Harness(server, scope = MobileScope.MOBILE_READONLY.wire)
            val denied = readonlyH.botRepo.setChecklistItem(readonlyH.host, "b1", "blk-1", "i1", true, null)
            assertTrue(denied.isFailure)
            assertEquals("readonly_forbidden", (denied.exceptionOrNull() as ParityFailureException).code)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"capabilities":{"schema":1,"items":{"bots.result_checklists":{"state":"available"}}}}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"checklist_conversation_mismatch","message":"mismatch"}}""",
                ),
            )
            val conflict = h.botRepo.setChecklistItem(h.host, "b1", "blk-1", "i1", true, "c1")
            assertTrue(conflict.isFailure)
            assertTrue((conflict.exceptionOrNull() as ParityFailureException).isConflict)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun dashboardPreviewBlocksCompletedStatus() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            val res = h.botRepo.previewDashboard(
                h.host,
                "b1",
                "goal",
                listOf(BotDashboardMilestoneDraft("m1", "done", "completed")),
                null,
                null,
            )
            assertTrue(res.isFailure)
            assertEquals("invalid_milestone_status", (res.exceptionOrNull() as ParityFailureException).code)
            assertEquals(0, server.requestCount)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun dashboardPreviewReloadsFullDashboardAndConfirmDecodesLayoutObject() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            val previewJson = """
                {"botId":"b1","preview":{
                  "goal":"ship","milestones":[],"widgets":[],"staleAfterSec":60,"starterQuestions":[],
                  "previewSha256":"sha123","generatedAt":10,"previewOnly":true,"confirmed":false,"countsAsApproval":false
                },"confirmedVersion":0,"requiresExplicitConfirm":true,"runCreated":false}
            """.trimIndent()
            val dashboardJson = """
                {"botId":"b1","state":"preview","starterQuestions":[],"confirmedVersion":0,
                 "codingComplete":false,"goal":"ship","milestones":[],"preview":{
                   "goal":"ship","milestones":[],"widgets":[],"staleAfterSec":60,"starterQuestions":[],
                   "previewSha256":"sha123","generatedAt":10,"previewOnly":true,"confirmed":false,"countsAsApproval":false
                 },"confirmed":null,"metrics":[],"decisionItems":[],"pendingApprovalsCount":0,
                 "staleAfterSec":60,"freshness":"unknown","stale":false,"completionTruth":"bot_milestone"}
            """.trimIndent()
            val confirmJson = """
                {"botId":"b1","confirmed":{
                  "goal":"ship","milestones":[],"widgets":[],"staleAfterSec":60,"starterQuestions":[],
                  "layoutSha256":"sha123","version":1,"confirmedAt":20,"confirmedBy":"mobile:standard",
                  "requestId":"r1","codingComplete":false,"completionTruth":"bot_milestone"
                },"confirmedVersion":1,"confirmedAt":20,"requestId":"r1","idempotentReplay":false,
                  "codingComplete":false,"completionTruth":"bot_milestone"}
            """.trimIndent()
            server.enqueue(MockResponse().setResponseCode(200).setBody(previewJson))
            server.enqueue(MockResponse().setResponseCode(200).setBody(dashboardJson))
            val previewed = h.botRepo.previewDashboard(h.host, "b1", "ship", emptyList(), null, null)
            assertTrue(previewed.isSuccess)
            assertEquals(2, server.requestCount)

            server.enqueue(MockResponse().setResponseCode(200).setBody(confirmJson))
            val confirmed = h.botRepo.confirmDashboard(h.host, "b1", "sha123", "r1", null)
            assertTrue(confirmed.isSuccess)
            assertEquals("sha123", confirmed.getOrThrow().confirmed.layoutSha256)
            assertEquals(1L, confirmed.getOrThrow().confirmedVersion)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun decisionUpdateSendsEvidenceLinksBack() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {"botId":"b1","decisionItems":[{"itemId":"d1","title":"t","reason":"","status":"resolved",
                      "evidenceLinks":[{"kind":"bot_message","targetId":"m1","label":"l","verified":false}],
                      "updatedAt":2}]}
                    """.trimIndent(),
                ),
            )
            val saved = h.botRepo.updateDecisions(
                h.host,
                "b1",
                listOf(
                    BotDashboardDecisionDraft(
                        itemId = "d1",
                        title = "t",
                        status = "resolved",
                        evidenceLinks = listOf(BotDashboardEvidence("bot_message", "m1", "l", true)),
                    ),
                ),
            )
            assertEquals("resolved", saved.getOrThrow().single().status)
            val request = server.takeRequest()
            assertEquals("/api/bots/b1/dashboard/decisions", request.path)
            assertEquals(
                """{"decisionItems":[{"itemId":"d1","title":"t","status":"resolved",""" +
                    """"evidenceLinks":[{"kind":"bot_message","targetId":"m1","label":"l"}]}]}""",
                request.body.readUtf8(),
            )
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun decisionUpdateSendsExpectedVersionWhenPresent() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {"botId":"b1","decisionItems":[{"itemId":"d1","title":"t","reason":"","status":"resolved",
                      "evidenceLinks":[],"updatedAt":2}],"decisionsVersion":"v2"}
                    """.trimIndent(),
                ),
            )
            val saved = h.botRepo.updateDecisions(
                h.host,
                "b1",
                listOf(BotDashboardDecisionDraft(itemId = "d1", title = "t", status = "resolved")),
                expectedDecisionsVersion = "v1",
            )
            assertEquals("resolved", saved.getOrThrow().single().status)
            val request = server.takeRequest()
            assertEquals("/api/bots/b1/dashboard/decisions", request.path)
            assertEquals(
                """{"decisionItems":[{"itemId":"d1","title":"t","status":"resolved"}],"expectedDecisionsVersion":"v1"}""",
                request.body.readUtf8(),
            )
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun sessionCompactDecodesReceiptWithNullTurnId() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"seq":42,"sessionId":"s1","threadId":"t1","turnId":null,"itemId":null,"status":"idle"}""",
                ),
            )
            val res = h.sessionRepo.compactSession(h.host, "s1")
            assertTrue(res.isSuccess)
            val receipt = res.getOrThrow()
            assertEquals(42L, receipt.seq)
            assertNull(receipt.turnId)
            assertEquals("idle", receipt.status)
            assertEquals("{}", server.takeRequest().body.readUtf8())
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"seq":43,"sessionId":"s1","threadId":"t1","turnId":null,"itemId":null,"status":"idle"}""",
                ),
            )
            assertTrue(h.sessionRepo.compactSession(h.host, "s1", "결정 사항만").isSuccess)
            assertEquals("""{"focus":"결정 사항만"}""", server.takeRequest().body.readUtf8())
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun toolApprovalRefetchesAndBlocksHighRiskApproveAndHashMismatch() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            val highApproval = """
                {"approvals":[{"approvalId":"a1","sessionId":"s1","turnId":"t1","provider":"codex",
                  "requestId":"r1","toolName":"Bash","riskLevel":"high","mobileApprovable":true,
                  "actionHash":"$validHash","status":"pending","createdAt":"2026-12-22T00:00:00Z",
                  "expiresAt":"2099-01-01T00:00:00Z"}]}
            """.trimIndent()
            server.enqueue(MockResponse().setResponseCode(200).setBody(highApproval))
            val blocked = h.sessionRepo.decideToolApproval(
                h.host,
                "s1",
                "a1",
                "approve",
                validHash,
                null,
                1700000000000L,
            )
            assertTrue(blocked.isFailure)
            assertEquals("mobile_tool_risk_blocked", (blocked.exceptionOrNull() as ParityFailureException).code)
            assertEquals(1, server.requestCount)

            server.enqueue(MockResponse().setResponseCode(200).setBody(highApproval))
            val otherHash = "c".repeat(64)
            val mismatch = h.sessionRepo.decideToolApproval(
                h.host,
                "s1",
                "a1",
                "deny",
                otherHash,
                "changed",
                1700000000000L,
            )
            assertTrue(mismatch.isFailure)
            assertEquals("action_hash_mismatch", (mismatch.exceptionOrNull() as ParityFailureException).code)

            val expiredApproval = """
                {"approvals":[{"approvalId":"a1","sessionId":"s1","turnId":"t1","provider":"codex",
                  "requestId":"r1","toolName":"Read","riskLevel":"low","mobileApprovable":true,
                  "actionHash":"$validHash","status":"pending","createdAt":"2020-01-01T00:00:00Z",
                  "expiresAt":"2020-01-02T00:00:00Z"}]}
            """.trimIndent()
            server.enqueue(MockResponse().setResponseCode(200).setBody(expiredApproval))
            val expiredRes = h.sessionRepo.decideToolApproval(
                h.host, "s1", "a1", "approve", validHash, null, 1700000000000L,
            )
            assertTrue(expiredRes.isFailure)
            assertEquals("mobile_tool_risk_blocked", (expiredRes.exceptionOrNull() as ParityFailureException).code)

            val lowApproval = """
                {"approvals":[{"approvalId":"a2","sessionId":"s1","turnId":"t1","provider":"codex",
                  "requestId":"r2","toolName":"Read","riskLevel":"low","mobileApprovable":true,
                  "actionHash":"$validHash","status":"pending","createdAt":"2026-12-22T00:00:00Z",
                  "expiresAt":"2099-01-01T00:00:00Z"}]}
            """.trimIndent()
            val decidedJson = """
                {"approval":{"approvalId":"a2","sessionId":"s1","turnId":"t1","provider":"codex",
                  "requestId":"r2","toolName":"Read","riskLevel":"low","mobileApprovable":true,
                  "actionHash":"$validHash","status":"approved","decision":"approve",
                  "decidedBy":"mobile:standard","createdAt":"2026-12-22T00:00:00Z",
                  "expiresAt":"2099-01-01T00:00:00Z","decidedAt":"2026-12-22T00:01:00Z"}}
            """.trimIndent()
            server.enqueue(MockResponse().setResponseCode(200).setBody(lowApproval))
            server.enqueue(MockResponse().setResponseCode(200).setBody(decidedJson))
            val ok = h.sessionRepo.decideToolApproval(
                h.host, "s1", "a2", "approve", validHash, null, 1700000000000L,
            )
            assertTrue(ok.isSuccess)
            assertEquals("approved", ok.getOrThrow().status)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun approveMemoryOmitsEditedFieldsWhenUnchangedAndSendsOnlyChangedField() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            val noteJson = """
                {"note":{"botId":"b1","noteId":"n1","rev":2,"title":"Rule","body":"Be brief","bodySha256":"abc",
                  "provenance":"verified","status":"active","sourceRunId":"run-1","sourceTaint":0,
                  "sourceRef":null,"scopeRef":null,"pinned":false,"priority":1,"expiresAt":9999999,
                  "createdAt":100,"updatedAt":200,"expiryNoticeEmitted":false},"memoryGeneration":5}
            """.trimIndent()
            server.enqueue(MockResponse().setResponseCode(200).setBody(noteJson))
            val unchanged = h.botRepo.approveMemory(
                h.host,
                "b1",
                "n1",
                BotMemoryDraft(
                    noteId = "n1",
                    title = "Rule",
                    body = "Be brief",
                    expectedRev = 1L,
                    expectedBodySha256 = "abc",
                ),
            )
            assertTrue(unchanged.isSuccess)
            val unchangedBody = server.takeRequest().body.readUtf8()
            assertTrue(!unchangedBody.contains("editedTitle"))
            assertTrue(!unchangedBody.contains("editedBody"))

            server.enqueue(MockResponse().setResponseCode(200).setBody(noteJson))
            val titleEdited = h.botRepo.approveMemory(
                h.host,
                "b1",
                "n1",
                BotMemoryDraft(
                    noteId = "n1",
                    title = "Rule",
                    body = "Be brief",
                    expectedRev = 1L,
                    expectedBodySha256 = "abc",
                    editedTitle = "New title",
                ),
            )
            assertTrue(titleEdited.isSuccess)
            val editedBody = server.takeRequest().body.readUtf8()
            assertTrue(editedBody.contains("\"editedTitle\":\"New title\""))
            assertTrue(!editedBody.contains("editedBody"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun reviewFloorChecksKitCapabilitiesAndRequiresConfirm() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            val needsConfirm = h.afRepo.setReviewFloor(h.host, "p1", ReviewFloorValue.CROSS_PROVIDER, false)
            assertTrue(needsConfirm.getOrThrow() is ReviewFloorOutcome.Rejected)
            assertEquals(0, server.requestCount)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projectId":"p1","supportsReviewConfig":true,"supportsPolicyConfig":true,"kitCapabilities":["afdesk/1"]}""",
                ),
            )
            val oldKit = h.afRepo.setReviewFloor(h.host, "p1", ReviewFloorValue.CROSS_PROVIDER, true).getOrThrow()
            assertTrue(oldKit is ReviewFloorOutcome.Rejected)
            assertEquals("kit_too_old", (oldKit as ReviewFloorOutcome.Rejected).code)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projectId":"p1","supportsReviewConfig":true,"supportsPolicyConfig":true,"kitCapabilities":["afdesk/6"]}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"ok":true,"status":{"projectId":"p1","floor":"cross_provider","kitCapabilities":["afdesk/6"]}}""",
                ),
            )
            val saved = h.afRepo.setReviewFloor(h.host, "p1", ReviewFloorValue.CROSS_PROVIDER, true).getOrThrow()
            assertTrue(saved is ReviewFloorOutcome.Saved)
            assertEquals("cross_provider", (saved as ReviewFloorOutcome.Saved).status.floor)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun projectAddVerifiesRegistrationAndSnapshot() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"code":0,"stdout":"{}","stderr":"","timedOut":false,
                        "registration":{"project":{"id":"p-new","path":"/Users/dev/new-app","name":"NewApp"}}}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projects":[{"id":"p-new","path":"/Users/dev/new-app","name":"NewApp"}]}""",
                ),
            )
            val ok = h.afRepo.addProject(h.host, "/Users/dev/new-app")
            assertTrue(ok.isSuccess)
            assertTrue(ok.getOrThrow().verifiedInSnapshot)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"code":0,"stdout":"{}","stderr":"","timedOut":false,
                        "registration":{"project":{"id":"p-missing","path":"/Users/dev/missing"}}}""",
                ),
            )
            server.enqueue(MockResponse().setResponseCode(200).setBody("""{"projects":[]}"""))
            val unverified = h.afRepo.addProject(h.host, "/Users/dev/missing")
            assertTrue(unverified.isFailure)
            assertEquals(
                "project_not_verified_in_snapshot",
                (unverified.exceptionOrNull() as ParityFailureException).code,
            )
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun emptyProjectHandlesSuccessNonZeroCodeErrorsAndExistsRefresh() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val readonly = Harness(server, scope = MobileScope.MOBILE_READONLY.wire)
            val denied = readonly.afRepo.createEmptyProject(readonly.host, "demo").exceptionOrNull() as ParityFailureException
            assertEquals("readonly_forbidden", denied.code)
            assertEquals(0, server.requestCount)

            val h = Harness(server)
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"code":0,"stdout":"{}","stderr":"","timedOut":false,
                        "registration":{"project":{"id":"p-empty","path":"/Users/dev/AgentFlow/demo","name":"demo"}}}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projects":[{"id":"p-empty","path":"/Users/dev/AgentFlow/demo","name":"demo"}]}""",
                ),
            )
            val created = h.afRepo.createEmptyProject(h.host, "demo").getOrThrow() as EmptyProjectOutcome.Created
            assertEquals("/Users/dev/AgentFlow/demo", created.receipt.projectPath)
            assertTrue(created.receipt.verifiedInSnapshot)
            val createReq = server.takeRequest()
            assertEquals("POST /api/projects/empty", "${createReq.method} ${createReq.path}")
            assertEquals("""{"name":"demo"}""", createReq.body.readUtf8())
            assertEquals("/api/snapshot", server.takeRequest().path)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"code":2,"stdout":"","stderr":"af rejected","timedOut":false}""",
                ),
            )
            val nonZero = h.afRepo.createEmptyProject(h.host, "demo").exceptionOrNull() as ParityFailureException
            assertEquals("project_add_failed", nonZero.code)
            assertTrue(nonZero.message.orEmpty().contains("af rejected"))
            server.takeRequest()

            val expectedErrors = listOf(
                400 to "invalid_project_name",
                400 to "project_folder_unavailable",
                503 to "git_not_found",
                403 to "project_add_restricted",
                403 to "forbidden",
            )
            val seenMessages = mutableSetOf<String>()
            expectedErrors.forEach { (status, code) ->
                server.enqueue(
                    MockResponse().setResponseCode(status).setBody("""{"error":{"code":"$code","message":""}}"""),
                )
                val err = h.afRepo.createEmptyProject(h.host, "demo").exceptionOrNull() as ParityFailureException
                assertEquals(code, err.code)
                val msg = err.message.orEmpty()
                assertTrue(msg.isNotBlank())
                assertTrue("Duplicate message for $code", seenMessages.add(msg))
                server.takeRequest()
            }

            server.enqueue(
                MockResponse().setResponseCode(500).setBody("""{"error":{"code":"unknown_empty_err","message":"boom"}}"""),
            )
            val unknownErr = h.afRepo.createEmptyProject(h.host, "demo").exceptionOrNull() as ParityFailureException
            assertEquals("처리하지 못했습니다 (unknown_empty_err)", unknownErr.message)
            server.takeRequest()

            server.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"project_folder_exists","message":"같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: /Users/dev/AgentFlow/dup"}}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projects":[{"id":"p-dup","path":"/Users/dev/AgentFlow/dup","name":"dup"}]}""",
                ),
            )
            val exists = h.afRepo.createEmptyProject(h.host, "dup").getOrThrow() as EmptyProjectOutcome.AlreadyExists
            assertTrue(exists.snapshotChecked)
            assertEquals("p-dup", exists.existingProjectId)
            assertEquals("/Users/dev/AgentFlow/dup", exists.existingProjectPath)
            assertTrue(exists.message.contains("/Users/dev/AgentFlow/dup"))
            assertEquals("POST /api/projects/empty", server.takeRequest().let { "${it.method} ${it.path}" })
            assertEquals("/api/snapshot", server.takeRequest().path)

            server.enqueue(
                MockResponse().setResponseCode(409).setBody("""{"error":{"code":"project_folder_exists","message":"already exists"}}"""),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projects":[{"id":"p-dup","path":"/Users/dev/AgentFlow/dup","name":"dup"}]}""",
                ),
            )
            val noPath = h.afRepo.createEmptyProject(h.host, "dup").getOrThrow() as EmptyProjectOutcome.AlreadyExists
            assertTrue(noPath.snapshotChecked)
            assertNull(noPath.existingProjectId)
            assertNull(noPath.existingProjectPath)
            server.takeRequest()
            server.takeRequest()

            server.enqueue(
                MockResponse().setResponseCode(409).setBody(
                    """{"error":{"code":"project_folder_exists","message":"같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: /Users/dev/AgentFlow/dup"}}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projects":[
                        {"id":"p-other-home","path":"/Users/other/AgentFlow/dup","name":"dup"},
                        {"id":"p-other-dir","path":"/tmp/work/dup","name":"dup"}
                    ]}""",
                ),
            )
            val unmatched = h.afRepo.createEmptyProject(h.host, "dup").getOrThrow() as EmptyProjectOutcome.AlreadyExists
            assertTrue(unmatched.snapshotChecked)
            assertNull(unmatched.existingProjectId)
            assertNull(unmatched.existingProjectPath)
            assertTrue(unmatched.message.contains("등록된 프로젝트 목록에는 아직 없어요"))
            server.takeRequest()
            server.takeRequest()
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun questionAnswerPostsOnceForAnOwnerAndNeverFromReadonly() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val answers = mapOf("q0" to listOf("q0_o1"))
            val readonly = Harness(server, scope = MobileScope.MOBILE_READONLY.wire)
            val denied = readonly.sessionRepo.respondToQuestion(readonly.host, "s1", "r1", answers).exceptionOrNull()
            assertEquals("readonly_forbidden", (denied as ParityFailureException).code)
            assertEquals(0, server.requestCount)

            val h = Harness(server)
            server.enqueue(MockResponse().setBody("""{"ok":true,"seq":3,"sessionId":"s1","requestId":"r1","status":"answered"}"""))
            assertTrue(h.sessionRepo.respondToQuestion(h.host, "s1", "r1", answers).isSuccess)
            val request = server.takeRequest()
            assertEquals("POST /api/sessions/s1/respond", "${request.method} ${request.path}")
            assertEquals(
                """{"requestId":"r1","response":{"kind":"answer","answers":{"q0":["q0_o1"]}}}""",
                request.body.readUtf8(),
            )

            server.enqueue(MockResponse().setBody("""{"ok":true,"requestId":"other"}"""))
            val mismatch = h.sessionRepo.respondToQuestion(h.host, "s1", "r1", answers).exceptionOrNull()
            assertEquals("invalid_response", (mismatch as ParityFailureException).code)

            server.enqueue(MockResponse().setResponseCode(409).setBody("""{"error":{"code":"turn_not_active","message":"끝난 턴입니다"}}"""))
            val settled = h.sessionRepo.respondToQuestion(h.host, "s1", "r1", answers).exceptionOrNull() as ParityFailureException
            assertEquals(409, settled.httpStatus)
            assertEquals("끝난 턴입니다", settled.message)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun queueCompactionGlobalApprovalsAndSideChatEnforceScopeAndServerContracts() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val readonly = Harness(server, scope = MobileScope.MOBILE_READONLY.wire)
            assertEquals(
                "readonly_forbidden",
                (readonly.sessionRepo.deleteQueuedMessage(readonly.host, "s1", "q1").exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(
                "readonly_forbidden",
                (readonly.sessionRepo.sendQueuedMessageNow(readonly.host, "s1", "q1").exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(
                "readonly_forbidden",
                (readonly.sessionRepo.updateCompactionPolicy(readonly.host, "s1", "custom", 70).exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(
                "readonly_forbidden",
                (readonly.sessionRepo.createSideChat(readonly.host, "s1", "t1", "hi").exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(0, server.requestCount)

            val h = Harness(server)
            server.enqueue(
                MockResponse().setBody(
                    """{"messages":[{"id":"turn-t1","sessionId":"s1","input":{"text":"대기 말"},"sender":"user","createdAt":"2026-01-01T00:00:00Z"}]}""",
                ),
            )
            val queued = h.sessionRepo.listQueuedMessages(h.host, "s1").getOrThrow()
            assertEquals(1, queued.size)
            assertEquals("turn-t1", queued.single().id)
            assertEquals("대기 말", queued.single().text)
            assertEquals("GET /api/sessions/s1/queue", server.takeRequest().let { "${it.method} ${it.path}" })

            server.enqueue(MockResponse().setResponseCode(409).setBody("""{"error":{"code":"already_sent","message":"already sent"}}"""))
            val alreadySent = h.sessionRepo.sendQueuedMessageNow(h.host, "s1", "turn-t1").exceptionOrNull() as ParityFailureException
            assertEquals("already_sent", alreadySent.code)
            assertEquals(409, alreadySent.httpStatus)
            assertEquals("POST /api/sessions/s1/queue/turn-t1/send-now", server.takeRequest().let { "${it.method} ${it.path}" })

            server.enqueue(MockResponse().setBody("""{"ok":true,"messages":[]}"""))
            assertTrue(h.sessionRepo.deleteQueuedMessage(h.host, "s1", "turn-t1").getOrThrow().isEmpty())
            assertEquals("DELETE /api/sessions/s1/queue/turn-t1", server.takeRequest().let { "${it.method} ${it.path}" })

            val invalidThreshold = h.sessionRepo.updateCompactionPolicy(h.host, "s1", "custom", 101).exceptionOrNull() as ParityFailureException
            assertEquals("invalid_compaction_threshold", invalidThreshold.code)
            server.enqueue(MockResponse().setBody("""{"id":"s1"}"""))
            assertTrue(h.sessionRepo.updateCompactionPolicy(h.host, "s1", "custom", 65).isSuccess)
            val patchReq = server.takeRequest()
            assertEquals("PATCH /api/sessions/s1", "${patchReq.method} ${patchReq.path}")
            assertEquals("""{"autoCompactMode":"custom","autoCompactThresholdPercent":65}""", patchReq.body.readUtf8())

            server.enqueue(
                MockResponse().setBody(
                    """{"approvals":[
                        {"approvalId":"a1","sessionId":"s-one","turnId":"t1","provider":"claude","requestId":"r1","toolName":"Edit","riskLevel":"low","mobileApprovable":true,"actionHash":"$validHash","status":"pending","createdAt":"2026-01-01T00:00:00Z","expiresAt":"2026-01-01T01:00:00Z"},
                        {"approvalId":"a2","sessionId":"s-two","turnId":"t2","provider":"custom-engine","requestId":"r2","toolName":"Bash","riskLevel":"medium","mobileApprovable":true,"actionHash":"$validHash","status":"pending","createdAt":"2026-01-01T00:00:00Z","expiresAt":"2026-01-01T01:00:00Z"}
                    ]}""",
                ),
            )
            val allApprovals = h.sessionRepo.listAllToolApprovals(h.host, "pending").getOrThrow()
            assertEquals(listOf("s-one", "s-two"), allApprovals.map { it.sessionId })
            assertEquals("GET /api/tool-approvals?status=pending", server.takeRequest().let { "${it.method} ${it.path}" })

            server.enqueue(MockResponse().setResponseCode(201).setBody("""{"sessionId":"side-1","session":{"id":"side-1"}}"""))
            assertEquals("side-1", h.sessionRepo.createSideChat(h.host, "s1", "t-9", "이유 알려줘").getOrThrow())
            val sideReq = server.takeRequest()
            assertEquals("POST /api/sessions/s1/side-chat", "${sideReq.method} ${sideReq.path}")
            assertEquals("""{"question":"이유 알려줘","turnId":"t-9"}""", sideReq.body.readUtf8())

            server.enqueue(
                MockResponse().setBody(
                    """{"fileName":"s1.md","markdown":"# hi","jsonFileName":"s1.json","json":{"schemaVersion":1,"session":{"id":"s1"}}}""",
                ),
            )
            val exported = h.sessionRepo.exportSessionJson(h.host, "s1").getOrThrow()
            assertEquals("GET /api/sessions/s1/export", server.takeRequest().let { "${it.method} ${it.path}" })
            assertEquals("""{"schemaVersion":1,"session":{"id":"s1"}}""", exported)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun dashboardMetricsDeleteAndRestoreCallExpectedRoutesAndPreserveUnknownValues() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val readonly = Harness(server, scope = MobileScope.MOBILE_READONLY.wire)
            assertEquals(
                "readonly_forbidden",
                (readonly.botRepo.recordDashboardMetrics(
                    readonly.host,
                    "b1",
                    listOf(BotDashboardMetricDraft("m1", "대기", null, "건")),
                ).exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(
                "readonly_forbidden",
                (readonly.botRepo.deleteDashboard(readonly.host, "b1").exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(
                "readonly_forbidden",
                (readonly.botRepo.restoreDashboard(readonly.host, "b1").exceptionOrNull() as ParityFailureException).code,
            )
            assertEquals(0, server.requestCount)

            val h = Harness(server)
            server.enqueue(
                MockResponse().setBody(
                    """{"botId":"b1","metrics":[{"metricId":"m1","label":"대기","value":null,"valueState":"unknown","isZero":false,"unit":"건","updatedAt":null,"staleAfterSec":60,"freshness":"unknown","stale":false}],"deduplicatedEvents":0,"freshness":"unknown","stale":false}""",
                ),
            )
            val saved = h.botRepo.recordDashboardMetrics(
                h.host,
                "b1",
                listOf(BotDashboardMetricDraft("m1", "대기", null, "건")),
            ).getOrThrow()
            val metricReq = server.takeRequest()
            assertEquals("POST /api/bots/b1/dashboard/metrics", "${metricReq.method} ${metricReq.path}")
            assertTrue(metricReq.body.readUtf8().contains(""""value":null"""))
            assertNull(saved.single().value)
            assertEquals("unknown", saved.single().valueState)

            server.enqueue(
                MockResponse().setBody(
                    """{"ok":true,"botId":"b1","state":"deleted","deletedAt":100,"canRestore":true}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{"botId":"b1","state":"deleted","starterQuestions":[],"confirmedVersion":1,"codingComplete":false,"deletedAt":100,"canRestore":true}""",
                ),
            )
            val deleted = h.botRepo.deleteDashboard(h.host, "b1").getOrThrow()
            assertTrue(deleted is BotDashboardSnapshot.Deleted)
            val deleteReq = server.takeRequest()
            assertEquals("POST /api/bots/b1/dashboard/delete", "${deleteReq.method} ${deleteReq.path}")
            val deleteReloadReq = server.takeRequest()
            assertEquals("GET /api/bots/b1/dashboard", "${deleteReloadReq.method} ${deleteReloadReq.path}")

            server.enqueue(
                MockResponse().setBody(
                    """{"ok":true,"botId":"b1","restored":true,"confirmedVersion":1}""",
                ),
            )
            server.enqueue(
                MockResponse().setBody(
                    """{"botId":"b1","state":"confirmed","starterQuestions":[],"confirmedVersion":1,"codingComplete":false,"goal":"g","milestones":[],"metrics":[],"decisionItems":[],"pendingApprovalsCount":0,"staleAfterSec":60,"freshness":"unknown","stale":false,"completionTruth":"bot_milestone"}""",
                ),
            )
            val restored = h.botRepo.restoreDashboard(h.host, "b1").getOrThrow()
            assertTrue(restored is BotDashboardSnapshot.Active)
            val restoreReq = server.takeRequest()
            assertEquals("POST /api/bots/b1/dashboard/restore", "${restoreReq.method} ${restoreReq.path}")
            val restoreReloadReq = server.takeRequest()
            assertEquals("GET /api/bots/b1/dashboard", "${restoreReloadReq.method} ${restoreReloadReq.path}")
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun generalEmptyProjectAccepts201WithoutRegistrationAndRejectsMixedOr200() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val h = Harness(server)

            val mixedErr = h.afRepo.createEmptyProject(
                h.host,
                "mixed-proj",
                projectMode = ProjectMode.MIXED,
            ).exceptionOrNull() as ParityFailureException
            assertEquals("invalid_request", mixedErr.code)
            assertEquals(0, server.requestCount)

            server.enqueue(
                MockResponse().setResponseCode(201).setBody(
                    """{"project":{"id":"p-gen","path":"/Users/dev/AgentFlow/notes","isGitRepo":false,"projectMode":"general","codeScopeGlobs":null},"created":true}""",
                ),
            )
            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"projects":[{"id":"p-gen","path":"/Users/dev/AgentFlow/notes","isGitRepo":false,"projectMode":"general","codeScopeGlobs":null}]}""",
                ),
            )
            val created = h.afRepo.createEmptyProject(
                h.host,
                "notes",
                projectMode = ProjectMode.GENERAL,
            ).getOrThrow() as EmptyProjectOutcome.Created
            assertEquals("p-gen", created.receipt.projectId)
            assertEquals("/Users/dev/AgentFlow/notes", created.receipt.projectPath)
            assertEquals(ProjectMode.GENERAL, created.receipt.projectMode)
            assertTrue(created.receipt.verifiedInSnapshot)
            val req = server.takeRequest()
            assertEquals("POST /api/projects/empty", "${req.method} ${req.path}")
            assertEquals("""{"name":"notes","projectMode":"general"}""", req.body.readUtf8())
            assertEquals("/api/snapshot", server.takeRequest().path)

            server.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """{"code":0,"stdout":"{}","stderr":"","timedOut":false,"registration":{"project":{"id":"p-code","path":"/Users/dev/AgentFlow/notes"}}}""",
                ),
            )
            val badStatus = h.afRepo.createEmptyProject(
                h.host,
                "notes",
                projectMode = ProjectMode.GENERAL,
            ).exceptionOrNull() as ParityFailureException
            assertEquals("unexpected_empty_project_status", badStatus.code)
            server.takeRequest()
        } finally {
            server.shutdown()
        }
    }
}
