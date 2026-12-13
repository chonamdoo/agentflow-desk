package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.IncidentOverview
import com.agentflow.mobile.core.model.IncidentVisibility
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.IncidentsOverviewDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.repository.IncidentRepositoryImpl
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostNotConnectedException
import com.agentflow.mobile.domain.repository.IncidentRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.ui.screens.IncidentsScreen
import com.agentflow.mobile.viewmodel.IncidentsViewModel
import java.io.File
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class IncidentsViewModelAndScreenTest {

    @get:Rule
    val composeRule = createComposeRule()

    private val mainDispatcher = StandardTestDispatcher()

    @Before
    fun setUp() {
        Dispatchers.setMain(mainDispatcher)
    }

    @After
    fun tearDown() {
        Dispatchers.resetMain()
    }

    @Test
    fun viewModelSanitizesFailuresAndCancelsStaleLoadOnRetry() = runTest(mainDispatcher) {
        val cases = listOf(
            UnauthorizedSessionException() to "연결이 만료됐습니다. 기기를 다시 연결하세요.",
            SecurityException("raw-secret-path") to "이 기기에는 장애 초안 조회 권한이 없습니다.",
            HostNotConnectedException() to "호스트 연결을 확인한 뒤 다시 시도하세요.",
            IOException("secret-token=abc") to "호스트 연결을 확인한 뒤 다시 시도하세요.",
            IllegalArgumentException("raw-json-secret") to "서버에서 받은 초안 형식을 확인할 수 없습니다.",
            SerializationException("raw-payload-leak") to "서버에서 받은 초안 형식을 확인할 수 없습니다.",
            IllegalStateException("internal-trace") to "호스트가 조회를 완료하지 못했습니다. 잠시 후 다시 시도하세요.",
        )
        for ((error, expected) in cases) {
            val vm = IncidentsViewModel(object : IncidentRepository {
                override suspend fun load(): Result<IncidentOverview> = Result.failure(error)
            })
            vm.load()
            runCurrent()
            val failed = vm.state.value as Loadable.Failed
            assertEquals(expected, failed.message)
            assertFalse(failed.message.contains("secret"))
            assertFalse(failed.message.contains("raw-"))
        }

        val firstGate = CompletableDeferred<Result<IncidentOverview>>()
        val secondOverview = IncidentOverview(
            shareable = emptyList(),
            privateDrafts = emptyList(),
            unobservedCount = 0,
            envOnlyCount = 0,
            publishSupported = false,
        )
        var calls = 0
        val vm = IncidentsViewModel(object : IncidentRepository {
            override suspend fun load(): Result<IncidentOverview> {
                calls += 1
                return if (calls == 1) {
                    withContext(NonCancellable) { firstGate.await() }
                } else {
                    Result.success(secondOverview)
                }
            }
        })

        vm.load()
        runCurrent()
        assertEquals(Loadable.Loading, vm.state.value)

        vm.load()
        runCurrent()
        assertEquals(Loadable.Loaded(secondOverview), vm.state.value)

        firstGate.complete(Result.failure(IOException("stale failure")))
        runCurrent()
        assertEquals(Loadable.Loaded(secondOverview), vm.state.value)
    }

    @Test
    fun incidentsScreenRendersUnknownCountDistinctFromZeroAndPreservesPrivateExplicitReason() {
        val rawJson = """
            {
              "drafts": {
                "inc-812": { "id": "inc-812", "title": "제목만 있는 초안", "owner_repo": "desk", "unique_occurrence_count": null },
                "inc-zero": { "id": "inc-zero", "contract_id": "C26A", "reason_code": "ZERO_OBSERVED", "owner_repo": "core", "unique_occurrence_count": 0 }
              },
              "incidents": [
                { "id": "inc-812", "private": true, "contract_id": "C26A", "reason_code": "PRIVATE_EXPLICIT_REASON", "status": "confirmed" }
              ]
            }
        """.trimIndent()
        val overview = DeskMappers.mapIncidents(Json.decodeFromString(IncidentsOverviewDto.serializer(), rawJson))
        assertEquals(listOf("inc-zero"), overview.shareable.map { it.draftId })
        assertEquals(0, overview.shareable.single().occurrenceCount)
        assertEquals(IncidentVisibility.PRIVATE, overview.privateDrafts.single().visibility)
        assertNull(overview.privateDrafts.single().occurrenceCount)

        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    IncidentsScreen(
                        state = Loadable.Loaded(overview),
                        onRetry = {},
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        val titleBounds = composeRule.onNodeWithText("장애 접수").assertIsDisplayed().getUnclippedBoundsInRoot()
        val countBounds = composeRule.onNodeWithText("공유 초안 1 · 민감 1").assertIsDisplayed().getUnclippedBoundsInRoot()
        val shareableMetaBounds = composeRule.onNodeWithText("agentflow-core · 발생 0건").assertIsDisplayed().getUnclippedBoundsInRoot()
        val cardIdBounds = composeRule.onNodeWithText("inc-812").assertIsDisplayed().getUnclippedBoundsInRoot()
        val reasonBounds = composeRule.onNodeWithText("C26A · PRIVATE_EXPLICIT_REASON").assertIsDisplayed().getUnclippedBoundsInRoot()
        val unknownMetaBounds = composeRule.onNodeWithText("agentflow-desk · 발생 횟수 미확인").assertIsDisplayed().getUnclippedBoundsInRoot()
        composeRule.onAllNodesWithText("agentflow-desk · 발생 0건").assertCountEquals(0)

        assertTrue(titleBounds.left >= 0.dp && titleBounds.right <= 360.dp)
        assertTrue(countBounds.top > titleBounds.bottom)
        assertTrue(shareableMetaBounds.top > countBounds.bottom)
        assertTrue(cardIdBounds.top > shareableMetaBounds.bottom)
        assertTrue(reasonBounds.top > cardIdBounds.bottom)
        assertTrue(unknownMetaBounds.top > reasonBounds.bottom)

        val dumpPath = System.getenv("AF_DUMP_INCIDENTS_BOUNDS_PATH")
        if (!dumpPath.isNullOrBlank()) {
            fun rectJson(name: String, b: androidx.compose.ui.unit.DpRect): String =
                """"$name":{"leftDp":${b.left.value},"topDp":${b.top.value},"rightDp":${b.right.value},"bottomDp":${b.bottom.value},"widthDp":${b.right.value - b.left.value},"heightDp":${b.bottom.value - b.top.value}}"""
            val json = buildString {
                append("{")
                append(""""viewport":{"widthDp":360,"heightDp":740,"theme":"dark","qualifiers":"w360dp-h740dp-xhdpi"},""")
                append(""""elements":{""")
                append(
                    listOf(
                        rectJson("screenTitle", titleBounds),
                        rectJson("countSummary", countBounds),
                        rectJson("shareableZeroMeta", shareableMetaBounds),
                        rectJson("privateCardId", cardIdBounds),
                        rectJson("privateReasonHeadline", reasonBounds),
                        rectJson("privateUnknownMeta", unknownMetaBounds),
                    ).joinToString(","),
                )
                append("}}")
            }
            File(dumpPath).apply {
                parentFile?.mkdirs()
                writeText(json)
            }
        }
    }

    @Test
    fun incidentsScreenFailedStateTriggersRetryCallback() {
        var retries = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                    IncidentsScreen(
                        state = Loadable.Failed("서버에서 받은 초안 형식을 확인할 수 없습니다."),
                        onRetry = { retries += 1 },
                        onBack = {},
                    )
                }
            }
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("장애 초안을 불러오지 못했습니다").assertIsDisplayed()
        composeRule.onNodeWithText("서버에서 받은 초안 형식을 확인할 수 없습니다.").assertIsDisplayed()
        composeRule.onNodeWithText("다시 시도").assertIsDisplayed().performClick()
        assertEquals(1, retries)
    }

    @Test
    fun realClientHttpJourneyExercisesRetrofitRepositoryViewModelAndScreen() {
        val liveUrl = System.getenv("AF_LIVE_INCIDENTS_BASE_URL")?.trim()?.takeIf { it.isNotEmpty() }
        val liveToken = System.getenv("AF_LIVE_INCIDENTS_TOKEN")?.trim()?.takeIf { it.isNotEmpty() }
        val mockServer = if (liveUrl == null) MockWebServer() else null
        val validToken = liveToken ?: "local_loopback_valid_token"
        if (mockServer != null) {
            mockServer.dispatcher = object : Dispatcher() {
                override fun dispatch(request: RecordedRequest): MockResponse {
                    val auth = request.getHeader("Authorization")
                    if (auth != "Bearer $validToken") {
                        return MockResponse().setResponseCode(401).setBody("""{"error":"unauthorized"}""")
                    }
                    return MockResponse().setResponseCode(200).setBody(
                        """
                        {
                          "drafts": {
                            "inc-share-812": {
                              "id": "inc-share-812",
                              "data": {
                                "contract_id": "C26A",
                                "reason_code": "SHAREABLE_SYNC_DELAY",
                                "owner_repo": "core",
                                "unique_occurrence_count": 3
                              }
                            },
                            "inc-overlap-812": {
                              "id": "inc-overlap-812",
                              "title": "공개 초안 제목만 있음",
                              "data": { "owner_repo": "desk", "unique_occurrence_count": null }
                            }
                          },
                          "incidents": [
                            {
                              "id": "inc-share-812",
                              "data": {
                                "contract_id": "C26A",
                                "reason_code": "SHAREABLE_SYNC_DELAY",
                                "owner_repo": "core",
                                "unique_occurrence_count": 3
                              }
                            },
                            {
                              "id": "inc-overlap-812",
                              "private": true,
                              "contract_id": "C26A",
                              "reason_code": "PRIVATE_OVERLAP_REASON",
                              "status": "confirmed"
                            }
                          ]
                        }
                        """.trimIndent(),
                    )
                }
            }
            mockServer.start()
        }

        try {
            val baseUrl = (liveUrl ?: mockServer!!.url("/").toString()).trimEnd('/') + "/"
            val activeToken = AtomicReference("invalid_revoked_token")
            val getCalls = AtomicInteger(0)
            val writeCalls = AtomicInteger(0)
            val httpCodes = mutableListOf<Int>()

            val client = OkHttpClient.Builder()
                .addInterceptor { chain ->
                    val req = chain.request().newBuilder()
                        .header("Authorization", "Bearer ${activeToken.get()}")
                        .build()
                    if (req.method == "GET") getCalls.incrementAndGet() else writeCalls.incrementAndGet()
                    val resp = chain.proceed(req)
                    httpCodes += resp.code
                    resp
                }
                .build()

            val api = NetworkModule.provideApiService(
                NetworkModule.provideRetrofit(client, NetworkModule.provideJson())
                    .newBuilder()
                    .baseUrl(baseUrl)
                    .build(),
            )

            val hostRepo = object : HostConnectionRepository {
                private val profile = HostProfile(
                    id = "live-812",
                    displayName = "live-host",
                    baseUrl = baseUrl.trimEnd('/'),
                    transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                    isActive = true,
                )
                override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(listOf(profile))
                override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(profile)
                override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
                override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String): HostProfile? = profile
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
                override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
                override suspend fun activeBearerToken(): String = activeToken.get()
                override suspend fun previewHost(baseUrl: String) = HostPreview()
                override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
            }

            val repo = IncidentRepositoryImpl(hostRepo, api)
            val unauthorizedResult = runBlocking { repo.load() }
            assertTrue(unauthorizedResult.exceptionOrNull() is UnauthorizedSessionException)

            activeToken.set(validToken)
            val loadedResult = runBlocking { repo.load() }
            val overview = loadedResult.getOrThrow()

            assertEquals(0, writeCalls.get())
            assertEquals(2, getCalls.get())
            assertEquals(listOf(401, 200), httpCodes)
            assertEquals(listOf("inc-share-812"), overview.shareable.map { it.draftId })
            assertEquals(3, overview.shareable.single().occurrenceCount)
            assertEquals(listOf("inc-overlap-812"), overview.privateDrafts.map { it.draftId })
            assertTrue(overview.privateDrafts.single().isPrivate)
            assertEquals("PRIVATE_OVERLAP_REASON", overview.privateDrafts.single().reasonCode)
            assertNull(overview.privateDrafts.single().occurrenceCount)

            composeRule.setContent {
                AgentFlowTheme(darkTheme = true) {
                    Box(modifier = Modifier.width(360.dp).height(740.dp)) {
                        IncidentsScreen(
                            state = Loadable.Loaded(overview),
                            onRetry = {},
                            onBack = {},
                        )
                    }
                }
            }
            composeRule.waitForIdle()

            composeRule.onNodeWithText("공유 초안 1 · 민감 1").assertIsDisplayed()
            composeRule.onNodeWithText("C26A · SHAREABLE_SYNC_DELAY").assertIsDisplayed()
            composeRule.onNodeWithText("agentflow-core · 발생 3건").assertIsDisplayed()
            composeRule.onNodeWithText("C26A · PRIVATE_OVERLAP_REASON").assertIsDisplayed()
            composeRule.onNodeWithText("agentflow-desk · 발생 횟수 미확인").assertIsDisplayed()

            val evidencePath = System.getenv("AF_LIVE_INCIDENTS_EVIDENCE_PATH")
            if (!evidencePath.isNullOrBlank()) {
                val receipt = """{"mode":"${if (liveUrl != null) "real_server" else "loopback"}","baseUrl":"$baseUrl","getCalls":${getCalls.get()},"writeCalls":${writeCalls.get()},"httpCodes":$httpCodes,"shareableIds":["${overview.shareable.single().draftId}"],"privateIds":["${overview.privateDrafts.single().draftId}"],"privateReason":"${overview.privateDrafts.single().reasonCode}","privateOccurrenceCount":${overview.privateDrafts.single().occurrenceCount}}"""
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
