package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.BoardFilter
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.EvidenceTarget
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParallelReviewProgress
import com.agentflow.mobile.core.model.ParallelReviewSlot
import com.agentflow.mobile.core.model.ParallelReviewSlotStatus
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.WaitingKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.ParallelReviewMapper
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.screens.BoardScreen
import com.agentflow.mobile.ui.screens.EvidenceDetailScreen
import com.agentflow.mobile.viewmodel.EvidenceViewModel
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h844dp-xhdpi")
class ParallelReviewEntryFlowTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun threeProviderReview() = ParallelReviewProgress(
        runId = "run-c24",
        projectId = "agentflow-desk",
        headSha = "new8888",
        floor = "cross_provider",
        requiredQuorum = 2,
        maxParallel = 3,
        round = 1,
        maxRounds = 3,
        slots = listOf(
            ParallelReviewSlot(
                slotId = "slot-claude",
                provider = "claude",
                accountId = "acct-claude",
                modelRequested = "opus-5.5",
                status = ParallelReviewSlotStatus.APPROVED,
                reviewedSha = "old7777",
            ),
            ParallelReviewSlot(
                slotId = "slot-codex",
                provider = "codex",
                accountId = "acct-codex",
                modelRequested = "gpt-5.4",
                status = ParallelReviewSlotStatus.QUOTA_EXHAUSTED,
                reason = "5h_limit",
                nextCheckAt = "15:00",
            ),
            ParallelReviewSlot(
                slotId = "slot-agy",
                provider = "agy",
                accountId = "acct-agy",
                modelRequested = "gemini-4-neon",
                status = ParallelReviewSlotStatus.IN_PROGRESS,
            ),
        ),
    )

    @Test
    fun boardCardShowsThreeProviderReviewProgressAndOpensDetailWhileHidingWhenDisabled() {
        val review = threeProviderReview()
        val visibleCard = BoardCard(
            id = "run:agentflow-desk:run-c24",
            title = "병렬 리뷰 대상 PR",
            meta = "agentflow-desk · review #1",
            cardState = CardState.NEEDS_YOU,
            waitingKind = WaitingKind.HUMAN,
            projectId = "agentflow-desk",
            runId = "run-c24",
            parallelReview = review,
        )
        val opened = mutableListOf<String>()

        val snapshot = DeskSnapshot(
            serverVersion = "0.7.14",
            generatedAt = "2026-12-13T10:00:00Z",
            estop = EstopState(active = false, containmentGrade = "D · seatbelt", updatedAtEpochMs = 1_765_500_000_000L),
            bots = emptyList(),
            approvals = emptyList(),
            rooms = emptyList(),
            boardCards = listOf(visibleCard),
            notifications = emptyList(),
            evidence = emptyList(),
            orchestratorSessionId = null,
            parallelReviewAvailable = true,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(844.dp)) {
                    BoardScreen(
                        state = HomeUiState(
                            snapshot = snapshot,
                            activeHost = HostProfile(
                                id = "h1",
                                displayName = "desk",
                                baseUrl = "https://desk.tail.ts.net",
                                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                                isActive = true,
                            ),
                            filter = BoardFilter.ALL,
                        ),
                        unreadCount = 0,
                        estopActive = false,
                        nowMs = 1_765_500_000_000L,
                        onSelectFilter = {},
                        onOpenSettings = {},
                        onOpenNotifications = {},
                        onOpenHalt = {},
                        onOpenCard = { opened += it.runId.orEmpty() },
                        onRetry = {},
                        onOpenPairing = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("커밋 변경 무효 · 재검토 필요 (0/2)").assertIsDisplayed()
        composeRule.onNodeWithText("claude opus-5.5: 커밋 변경 무효").assertIsDisplayed()
        composeRule.onNodeWithText("codex gpt-5.4: 사용량 소진").assertIsDisplayed()
        composeRule.onNodeWithText("agy gemini-4-neon: 진행 중").assertIsDisplayed()
        composeRule.onNodeWithText("병렬 리뷰 대상 PR").performClick()
        assertEquals(listOf("run-c24"), opened)
    }

    @Test
    fun evidenceDetailShowsQuorumStaleShaAndQuotaNoticesAndHidesWhenParallelReviewNull() {
        val target = EvidenceTarget(
            runId = "run-c24",
            projectId = "agentflow-desk",
            title = "병렬 리뷰 대상 PR",
            cardState = CardState.NEEDS_YOU,
            sessionId = null,
            headSha = "new8888",
            actions = emptyList(),
            parallelReview = threeProviderReview(),
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(844.dp)) {
                    EvidenceDetailScreen(
                        target = target,
                        unlocked = false,
                        state = EvidenceViewModel.State(),
                        onUnlock = {},
                        onSetMode = {},
                        onAct = { _, _ -> },
                        onLoadImage = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("병렬 리뷰 · 정족수").assertIsDisplayed()
        composeRule.onNodeWithText("동시 한도 3 · 진행 중 1/3 · 라운드 1/3").assertIsDisplayed()
        composeRule.onNodeWithText("커밋 변경으로 이전 리뷰 무효").assertIsDisplayed()
        composeRule.onNodeWithText("사용량 소진 슬롯 보류").assertIsDisplayed()
        composeRule.onNodeWithText("claude opus-5.5: 커밋 변경 무효").assertExists()
        composeRule.onNodeWithText("커밋 변경 무효").assertDoesNotExist()
    }

    @Test
    fun evidenceDetailHidesParallelReviewCardWhenCapabilityUnavailable() {
        val target = EvidenceTarget(
            runId = "run-hidden",
            projectId = "agentflow-desk",
            title = "숨김 대상 작업",
            cardState = CardState.WORKING,
            sessionId = null,
            headSha = "aaa1111",
            actions = emptyList(),
            parallelReview = null,
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(844.dp)) {
                    EvidenceDetailScreen(
                        target = target,
                        unlocked = false,
                        state = EvidenceViewModel.State(),
                        onUnlock = {},
                        onSetMode = {},
                        onAct = { _, _ -> },
                        onLoadImage = {},
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithText("병렬 리뷰 · 정족수").assertCountEquals(0)
    }

    @Test
    fun snapshotHttpJourneyVerifiesCapabilityGatingAndRealServerHideBehavior() {
        val liveUrl = System.getenv("AF_LIVE_REVIEW_BASE_URL")?.trim()?.takeIf { it.isNotEmpty() }
        val liveToken = System.getenv("AF_LIVE_REVIEW_TOKEN")?.trim()?.takeIf { it.isNotEmpty() }
        val mockServer = if (liveUrl == null) MockWebServer() else null
        val validToken = liveToken ?: "local_c24_token"
        if (mockServer != null) {
            mockServer.enqueue(
                MockResponse().setResponseCode(200).setBody(
                    """
                    {
                      "seq": 1,
                      "serverVersion": "0.7.14",
                      "generatedAt": "2026-12-13T10:00:00Z",
                      "capabilities": {
                        "schema": 1,
                        "items": {
                          "af.parallel_review": { "state": "available" }
                        }
                      },
                      "af": {
                        "projects": [
                          {
                            "id": "desk",
                            "runs": [
                              {
                                "run": "run-live-c24",
                                "card_state": "PR_OPEN",
                                "review": {
                                  "floor": "cross_provider",
                                  "required": 2,
                                  "max_parallel": 2,
                                  "slots": [
                                    {"reviewer": "claude", "model_requested": "opus-5.5", "verdict": "pass", "sha": "abc1234"},
                                    {"reviewer": "codex", "model_requested": "gpt-5.4", "status": "quota_exhausted", "reason": "5h_limit"}
                                  ]
                                }
                              }
                            ],
                            "prs": [{"run": "run-live-c24", "sha": "abc1234", "url": "https://example.test/pr/1", "merged": false}]
                          }
                        ]
                      }
                    }
                    """.trimIndent(),
                ),
            )
            mockServer.start()
        }

        try {
            val baseUrl = (liveUrl ?: mockServer!!.url("/").toString()).trimEnd('/') + "/"
            val client = OkHttpClient.Builder()
                .addInterceptor { chain ->
                    chain.proceed(
                        chain.request().newBuilder()
                            .header("Authorization", "Bearer $validToken")
                            .build(),
                    )
                }
                .build()
            val api = NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
                    .newBuilder()
                    .baseUrl(baseUrl)
                    .build(),
            )
            val resp = runBlocking { api.getSnapshot() }
            assertEquals(200, resp.code())
            val body = resp.body()!!
            val available = ParallelReviewMapper.isParallelReviewAvailable(body.capabilities)
            val cards = DeskMappers.mapBoard(body.af, emptyList(), nowMs = 1_765_500_000_000L, parallelReviewAvailable = available)
            val targets = DeskMappers.mapEvidenceTargets(body.af, body.sessions, parallelReviewAvailable = available)

            if (liveUrl != null) {
                assertFalse(available)
                assertTrue(cards.all { it.parallelReview == null })
                assertTrue(targets.all { it.parallelReview == null })
            } else {
                assertTrue(available)
                val review = targets.single().parallelReview
                assertNotNull(review)
                assertEquals(1, review!!.distinctApprovedProviders)
                assertFalse(review.isQuorumSatisfied)
                assertTrue(review.hasQuotaExhaustion)
                assertNull(DeskMappers.mapEvidenceTargets(body.af, body.sessions, parallelReviewAvailable = false).single().parallelReview)
            }

            val evidencePath = System.getenv("AF_LIVE_REVIEW_EVIDENCE_PATH")
            if (!evidencePath.isNullOrBlank()) {
                val capState = body.capabilities?.items?.get("af.parallel_review")?.state
                val capReason = body.capabilities?.items?.get("af.parallel_review")?.reason
                val receipt = """{"mode":"${if (liveUrl != null) "real_server" else "loopback"}","baseUrl":"$baseUrl","httpCode":${resp.code()},"capabilityState":"$capState","capabilityReason":"$capReason","parallelReviewAvailable":$available,"visibleCards":${cards.count { it.parallelReview != null }},"visibleTargets":${targets.count { it.parallelReview != null }}}"""
                File(evidencePath).apply {
                    parentFile?.mkdirs()
                    writeText(receipt)
                }
            }
        } finally {
            mockServer?.shutdown()
        }
    }
}
