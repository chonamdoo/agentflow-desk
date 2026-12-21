package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotDashboardMilestoneDraft
import com.agentflow.mobile.core.model.HostProfile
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
            val res = h.botRepo.updateTone(h.host, "b1", "tone.md", "hi")
            assertTrue(res.isFailure)
            val err = res.exceptionOrNull() as ParityFailureException
            assertEquals("owner_approval_required", err.code)
            assertEquals(403, err.httpStatus)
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
}
