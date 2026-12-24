package com.agentflow.mobile

import androidx.compose.ui.test.junit4.v2.createComposeRule
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.ParallelReviewMapper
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
