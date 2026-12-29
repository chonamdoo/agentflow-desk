package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.test.getBoundsInRoot
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.ui.screens.HtmlResultCard
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.roundToInt
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ArtifactHtmlPreview
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.DeskRealtimeEvent
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.HtmlPreviewNode
import com.agentflow.mobile.core.model.HtmlResultPreview
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionHtmlArtifacts
import com.agentflow.mobile.core.model.SessionHtmlPreviewError
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.api.AgentFlowApiService
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.data.repository.SessionOverviewRepositoryImpl
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.repository.SessionOverviewRepository
import com.agentflow.mobile.domain.repository.UnauthorizedSessionException
import com.agentflow.mobile.domain.repository.Workspace
import com.agentflow.mobile.ui.screens.ProjectSessionScreen
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionHtmlPreviewState
import com.agentflow.mobile.viewmodel.SessionOverviewViewModel
import java.util.concurrent.TimeUnit
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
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

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class SessionHtmlArtifactsTest {
    @get:Rule
    val composeRule = createComposeRule()

    private val sha = "a".repeat(64)
    private val art1 = "tres-${"1".repeat(64)}"
    private val art2 = "tres-${"2".repeat(64)}"
    private val rawHtml =
        "<section><h2>검색 결과</h2><p>안전 본문</p><script>alert(1)</script><img src=\"https://evil.example/x.png\"></section>"

    private val hostA = HostProfile(
        id = "h-a",
        displayName = "Desk A",
        baseUrl = "https://desk-a.example",
        environmentId = "env-a",
        scope = MobileScope.MOBILE_STANDARD.wire,
        transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
        isActive = true,
        pairedAtEpochMs = 100L,
    )

    private fun artifact(
        id: String = art1,
        kind: String = "file",
        name: String = "summary.html",
        mediaType: String = "text/html",
        sha256: String? = sha,
        sessionId: String? = "s1",
        threadId: String? = "t1",
        itemId: String? = "m1",
        isExecutable: Boolean = false,
    ) = SessionArtifactSummary(
        id = id,
        kind = kind,
        name = name,
        mediaType = mediaType,
        sizeBytes = rawHtml.length.toLong(),
        createdAt = "2026-12-29T10:00:00.000Z",
        isExecutable = isExecutable,
        sha256 = sha256,
        projectId = "p1",
        sessionId = sessionId,
        threadId = threadId,
        itemId = itemId,
    )

    private fun previewModel(
        artifactId: String = art1,
        sessionId: String = "s1",
        itemId: String = "m1",
        title: String = "summary.html",
    ) = ArtifactHtmlPreview(
        artifactId = artifactId,
        sessionId = sessionId,
        itemId = itemId,
        title = title,
        rawSource = rawHtml,
        htmlPreview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 2,
            truncated = true,
            nodes = listOf(
                HtmlPreviewNode.Heading(2, "검색 결과"),
                HtmlPreviewNode.Paragraph("안전 본문"),
                HtmlPreviewNode.Table(
                    caption = "요약 표",
                    headers = listOf("항목", "값"),
                    rows = listOf(listOf("중앙값", "86 ms")),
                ),
            ),
        ),
    )

    private fun previewJson(
        artifactId: String = art1,
        sessionId: String = "s1",
        itemId: String = "m1",
        title: String = "summary.html",
        rawSource: String = rawHtml,
    ): JsonObject = Json.parseToJsonElement(
        """
        {
          "artifactId": "$artifactId",
          "sessionId": "$sessionId",
          "itemId": "$itemId",
          "title": "$title",
          "rawSource": ${JsonPrimitive(rawSource)},
          "htmlPreview": {
            "schema": "afdesk.html-preview/1",
            "supported": true,
            "strippedCount": 2,
            "truncated": false,
            "nodes": [
              {"kind": "heading", "level": 2, "text": "검색 결과"},
              {"kind": "paragraph", "text": "안전 본문"},
              {"kind": "quote", "text": "인용"},
              {"kind": "code", "text": "val x = 1"},
              {"kind": "list", "ordered": false, "items": ["하나", "둘"]},
              {"kind": "table", "caption": "표", "headers": ["A", "B"], "rows": [["1", "2"]]},
              {"kind": "divider"}
            ]
          }
        }
        """.trimIndent(),
    ) as JsonObject

    @Test
    fun attributionAcceptsOnlyStrictServerTurnHtmlResults() {
        assertTrue(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(), "s1", "t1"))
        assertTrue(
            SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(
                artifact(mediaType = "text/html; charset=utf-8"),
                "s1",
                "t1",
            ),
        )
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(id = "att-forged"), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(kind = "image"), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(mediaType = "text/markdown"), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(sha256 = null), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(sha256 = "not-sha"), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(sessionId = "s2"), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(threadId = "t2"), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(itemId = null), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(isExecutable = true), "s1", "t1"))
        assertFalse(SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(artifact(name = "run.sh"), "s1", "t1"))

        assertFalse(
            SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(
                artifact = artifact(),
                sessionId = "s1",
                threadId = null,
                requireThreadId = true,
            ),
        )
        assertFalse(
            SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(
                artifact = artifact(),
                sessionId = "s1",
                threadId = "t2",
                requireThreadId = true,
            ),
        )
        assertTrue(
            SessionHtmlArtifacts.isAttributedHtmlTurnArtifact(
                artifact = artifact(),
                sessionId = "s1",
                threadId = "t1",
                requireThreadId = true,
            ),
        )
        val grouped = SessionHtmlArtifacts.groupByItemId(
            artifacts = listOf(
                artifact(),
                artifact(id = art2, sessionId = "s2"),
                artifact(id = "att-raw-html"),
            ),
            sessionId = "s1",
            threadId = "t1",
        )
        assertEquals(listOf("m1"), grouped.keys.toList())
        assertEquals(listOf(art1), grouped["m1"]?.map { it.id })
    }

    @Test
    fun strictMapperRejectsExtraFieldsWrongSchemaWrongIdentityAndOversizedRaw() {
        val valid = previewJson()
        val parsed = SessionOverviewMapper.parseArtifactHtmlPreview(valid, art1, "s1", "m1")
        assertNotNull(parsed)
        assertEquals(7, parsed?.htmlPreview?.nodes?.size)

        val extraTop = JsonObject(valid + ("extra" to JsonPrimitive(true)))
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(extraTop, art1, "s1", "m1"))
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(valid, art2, "s1", "m1"))
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(valid, art1, "s2", "m1"))
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(valid, art1, "s1", "m2"))

        val wrongSchema = Json.parseToJsonElement(
            valid.toString().replace("afdesk.html-preview/1", "afdesk.inline-report/1"),
        ) as JsonObject
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(wrongSchema, art1, "s1", "m1"))

        val stringBool = Json.parseToJsonElement(
            valid.toString().replace("\"supported\":true", "\"supported\":\"true\""),
        ) as JsonObject
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(stringBool, art1, "s1", "m1"))

        val badHeading = Json.parseToJsonElement(
            valid.toString().replace("\"level\":2", "\"level\":7"),
        ) as JsonObject
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(badHeading, art1, "s1", "m1"))

        val unknownNode = Json.parseToJsonElement(
            valid.toString().replace("\"kind\":\"divider\"", "\"kind\":\"script\""),
        ) as JsonObject
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(unknownNode, art1, "s1", "m1"))

        val withNullByte = previewJson(rawSource = "<p>a\u0000b</p>")
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(withNullByte, art1, "s1", "m1"))

        val oversized = previewJson(rawSource = "a".repeat(SessionHtmlArtifacts.MAX_PREVIEW_BYTES + 1))
        assertNull(SessionOverviewMapper.parseArtifactHtmlPreview(oversized, art1, "s1", "m1"))
    }

    @Test
    fun repositorySendsNoStoreChecksIdentityAndHandles413And401WithoutLeakingRaw() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val host = hostA.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs)
            val expiry = SessionExpiry()
            val okHttp = OkHttpClient.Builder()
                .addInterceptor(DynamicHostInterceptor(registry))
                .build()
            val json = NetworkModule.provideJson()
            val retrofit = NetworkModule.provideRetrofit(okHttp, json)
            val api = retrofit.create(AgentFlowApiService::class.java)
            val hostRepo = object : HostConnectionRepository {
                override val profiles = MutableStateFlow(listOf(host))
                override val activeProfile = MutableStateFlow<HostProfile?>(host)
                override val vpnState = MutableStateFlow(VpnTransportState())
                override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String): HostProfile = host
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(host)
                override suspend fun probeHost(baseUrl: String, bearerToken: String?) = HostProbeResult(reachable = true)
                override suspend fun activeBearerToken(): String = "tok"
                override suspend fun previewHost(baseUrl: String) = HostPreview()
                override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
            }
            val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
            val workspace = com.agentflow.mobile.data.repository.WorkspaceRepository(
                hostRepo,
                registry,
                workspaceApi,
                expiry,
            ) { error("unused") }
            val repo = SessionOverviewRepositoryImpl(
                hostRepository = hostRepo,
                api = api,
                workspace = workspace,
                registry = registry,
                sessionExpiry = expiry,
            )

            server.enqueue(
                MockResponse()
                    .setResponseCode(200)
                    .addHeader("Content-Type", "application/json")
                    .addHeader("Cache-Control", "no-store")
                    .setBody(previewJson().toString()),
            )
            val ok = repo.loadArtifactHtmlPreview(host, artifact(), "s1", "m1")
            assertTrue(ok.isSuccess)
            val req1 = server.takeRequest(2, TimeUnit.SECONDS)
            assertEquals("/api/artifacts/$art1?view=html-preview&sessionId=s1&itemId=m1", req1?.path)
            assertEquals("no-store", req1?.getHeader("Cache-Control"))

            server.enqueue(
                MockResponse()
                    .setResponseCode(413)
                    .addHeader("Content-Type", "application/json")
                    .setBody("""{"error":{"code":"preview_too_large","message":"too large"},"rawSource":"<script>secret</script>"}"""),
            )
            val tooLarge = repo.loadArtifactHtmlPreview(host, artifact(), "s1", "m1")
            val err413 = tooLarge.exceptionOrNull() as SessionHtmlPreviewError
            assertEquals(413, err413.httpStatus)
            assertEquals("preview_too_large", err413.errorCode)
            assertEquals("파일이 커서 미리 볼 수 없어요. 데스크톱에서 원본 파일을 확인해 주세요.", err413.message)
            assertFalse(err413.message.orEmpty().contains("secret"))

            server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
                override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    return when {
                        path.startsWith("/api/artifacts?") -> MockResponse()
                            .setResponseCode(500)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"error":{"code":"internal","message":"boom"}}""")
                        path.endsWith("/diff") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"files":[{"path":"A.kt","additions":1,"deletions":0}]}""")
                        path.endsWith("/flow") -> MockResponse()
                            .setResponseCode(404)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{}""")
                        path.endsWith("/github") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{}""")
                        else -> MockResponse()
                            .setResponseCode(401)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"error":{"code":"unauthorized","message":"expired"},"rawSource":"<script>secret</script>"}""")
                    }
                }
            }
            val prevWithArtifact = SessionOverviewData(
                sessionId = "s1",
                artifacts = listOf(artifact()),
                diff = SessionDiffSummary(additions = 1, deletions = 0, fileCount = 1),
            )
            val partialFail = repo.loadOverview(host, "s1", previous = prevWithArtifact).getOrThrow()
            assertEquals(listOf(art1), partialFail.artifacts.map { it.id })
            assertTrue(partialFail.artifactsRefreshFailed)

            server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
                override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    return when {
                        path.startsWith("/api/artifacts?") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""[]""")
                        path.endsWith("/diff") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"files":[{"path":"A.kt","additions":1,"deletions":0}]}""")
                        path.endsWith("/flow") -> MockResponse()
                            .setResponseCode(404)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{}""")
                        path.endsWith("/github") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{}""")
                        else -> MockResponse()
                            .setResponseCode(401)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"error":{"code":"unauthorized","message":"expired"},"rawSource":"<script>secret</script>"}""")
                    }
                }
            }
            val authoritativeEmpty = repo.loadOverview(host, "s1", previous = prevWithArtifact).getOrThrow()
            assertTrue(authoritativeEmpty.artifacts.isEmpty())
            assertFalse(authoritativeEmpty.artifactsRefreshFailed)

            server.dispatcher = object : okhttp3.mockwebserver.Dispatcher() {
                override fun dispatch(request: okhttp3.mockwebserver.RecordedRequest): MockResponse {
                    val path = request.path.orEmpty()
                    return when {
                        path.startsWith("/api/artifacts?") -> MockResponse()
                            .setResponseCode(403)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"error":{"code":"forbidden","message":"denied"}}""")
                        path.endsWith("/diff") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"files":[{"path":"A.kt","additions":1,"deletions":0}]}""")
                        path.endsWith("/flow") -> MockResponse()
                            .setResponseCode(404)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{}""")
                        path.endsWith("/github") -> MockResponse()
                            .setResponseCode(200)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{}""")
                        else -> MockResponse()
                            .setResponseCode(401)
                            .addHeader("Content-Type", "application/json")
                            .setBody("""{"error":{"code":"unauthorized","message":"expired"},"rawSource":"<script>secret</script>"}""")
                    }
                }
            }
            val forbiddenCleared = repo.loadOverview(host, "s1", previous = prevWithArtifact).getOrThrow()
            assertTrue(forbiddenCleared.artifacts.isEmpty())
            assertFalse(forbiddenCleared.artifactsRefreshFailed)

            val unauth = repo.loadArtifactHtmlPreview(host, artifact(), "s1", "m1")
            assertTrue(unauth.exceptionOrNull() is UnauthorizedSessionException)
            assertTrue(expiry.isExpired(host))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun deskMappersPreservesThreadIdAndCancelledInterruptedFilesAnchor() {
        val dto = SessionDetailResponseDto(
            items = listOf(
                SessionItemDto(
                    sessionId = "s1",
                    threadId = "t1",
                    turnId = "turn-1",
                    position = 1,
                    item = Json.parseToJsonElement(
                        """{"id":"interrupted-files:turn-1","kind":"assistant_message","status":"cancelled","text":""}""",
                    ),
                ),
            ),
        )
        val messages = DeskMappers.mapSessionDetail(dto, fallbackSessionId = "s1").messages
        assertEquals(1, messages.size)
        assertEquals("interrupted-files:turn-1", messages[0].messageId)
        assertEquals("t1", messages[0].threadId)
        assertEquals(BotChatRole.ASSISTANT, messages[0].role)
    }

    @Test
    fun viewModelDiscardsRawAndRejectsStaleResponsesOnSwitchOfflineRevokeAndExpiry() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val previewFirst = CompletableDeferred<Result<ArtifactHtmlPreview>>()
            val previewSecond = CompletableDeferred<Result<ArtifactHtmlPreview>>()
            var previewCalls = 0
            var currentArt = artifact()
            var failOverview = false
            val resumeOverviewDeferred = CompletableDeferred<Result<SessionOverviewData>>()
            var holdNextOverview = false
            val repo = object : SessionOverviewRepository {
                override suspend fun loadOverview(
                    host: HostProfile,
                    sessionId: String,
                    previous: SessionOverviewData?,
                ): Result<SessionOverviewData> {
                    if (holdNextOverview) {
                        holdNextOverview = false
                        return resumeOverviewDeferred.await()
                    }
                    if (failOverview) return Result.failure(java.io.IOException("boom"))
                    return Result.success(
                        SessionOverviewData(
                            sessionId = sessionId,
                            artifacts = listOf(currentArt),
                            diff = SessionDiffSummary(additions = 5, deletions = 1, fileCount = 1),
                        ),
                    )
                }

                override suspend fun loadArtifactHtmlPreview(
                    host: HostProfile,
                    artifact: SessionArtifactSummary,
                    sessionId: String,
                    itemId: String,
                ): Result<ArtifactHtmlPreview> {
                    previewCalls += 1
                    return when (previewCalls) {
                        2 -> previewFirst.await()
                        3 -> previewSecond.await()
                        else -> Result.success(previewModel(title = artifact.name))
                    }
                }
            }

            val vm = SessionOverviewViewModel(repo)
            vm.bindSession(hostA, "s1")
            advanceUntilIdle()
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Loaded)
            assertEquals(1, previewCalls)
            val epochAfterLoad = vm.state.value.htmlPreviewEpoch

            vm.onRealtimeEvent(DeskRealtimeEvent.PersonalAccessRevoked(10L))
            assertFalse(vm.state.value.isRevoked)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Loaded)
            assertEquals(epochAfterLoad, vm.state.value.htmlPreviewEpoch)

            vm.refresh()
            advanceUntilIdle()
            assertEquals(1, previewCalls)
            assertEquals(epochAfterLoad, vm.state.value.htmlPreviewEpoch)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Loaded)

            vm.openArtifactsSheet()
            vm.onRealtimeEvent(DeskRealtimeEvent.Disconnected("lost", 11L))
            assertTrue(vm.state.value.isOffline)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId.isEmpty())
            assertEquals(5, vm.state.value.data.diff?.additions)
            assertTrue(vm.state.value.artifactsSheetOpen)

            vm.onRealtimeEvent(DeskRealtimeEvent.Reconnected("back", 12L))
            advanceUntilIdle()
            assertFalse(vm.state.value.isOffline)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Loading)

            currentArt = artifact(sha256 = "b".repeat(64), name = "updated.html")
            vm.onRealtimeEvent(DeskRealtimeEvent.ArtifactCreated(art1, "p1", "s1", 13L))
            advanceUntilIdle()
            previewSecond.complete(Result.success(previewModel(title = "updated.html")))
            advanceUntilIdle()
            previewFirst.complete(Result.success(previewModel(title = "stale.html")))
            advanceUntilIdle()
            assertEquals(
                "updated.html",
                (vm.state.value.htmlPreviewsByArtifactId[art1] as SessionHtmlPreviewState.Loaded).preview.title,
            )

            failOverview = true
            vm.refresh()
            advanceUntilIdle()
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Error)

            failOverview = false
            vm.setForeground(false)
            vm.setSessionAccessible(false)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId.isEmpty())
            assertFalse(vm.state.value.isLoading)

            val callsWhileHidden = previewCalls
            vm.refresh()
            vm.onRealtimeEvent(DeskRealtimeEvent.ArtifactCreated(art1, "p1", "s1", 14L))
            vm.onRealtimeEvent(DeskRealtimeEvent.Reconnected("back", 15L))
            vm.setSessionAccessible(true)
            advanceUntilIdle()
            assertEquals(callsWhileHidden, previewCalls)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId.isEmpty())
            assertFalse(vm.state.value.isLoading)

            holdNextOverview = true
            vm.setForeground(true)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Loading)
            resumeOverviewDeferred.complete(
                Result.success(
                    SessionOverviewData(
                        sessionId = "s1",
                        artifacts = listOf(currentArt),
                        diff = SessionDiffSummary(additions = 5, deletions = 1, fileCount = 1),
                    ),
                ),
            )
            advanceUntilIdle()
            assertTrue(vm.state.value.htmlPreviewsByArtifactId[art1] is SessionHtmlPreviewState.Loaded)
            assertFalse(vm.state.value.isLoading)

            vm.bindSession(hostA.copy(environmentId = "env-b"), "s1")
            advanceUntilIdle()
            assertTrue(vm.state.value.htmlPreviewEpoch > epochAfterLoad)

            vm.bindSession(hostA.copy(environmentId = "env-b"), "s1", revoked = true)
            assertTrue(vm.state.value.isRevoked)
            assertTrue(vm.state.value.htmlPreviewsByArtifactId.isEmpty())
            assertTrue(vm.state.value.data.artifacts.isEmpty())
        } finally {
            Dispatchers.resetMain()
        }
    }

    @Test
    fun projectSessionScreenCoexistsWithReportV1TogglesRawExpandsAndClearsOnInvalidate() {
        val reportEntry = buildJsonObject {
            put("blockId", "wire-test:0")
            put("fenceIndex", 0)
            put("presentation", "report.v1")
            put(
                "block",
                buildJsonObject {
                    put("kind", "table")
                    put("title", "주간 보고 표")
                    put("columns", JsonArray(listOf(JsonPrimitive("지표"), JsonPrimitive("값"))))
                    put("rows", JsonArray(listOf(JsonArray(listOf(JsonPrimitive("완료"), JsonPrimitive("3건"))))))
                },
            )
            put(
                "a2ui",
                buildJsonObject {
                    put("version", "1.0")
                    put("surfaceId", "wire-test:0")
                    put("catalogId", "agentflow.a2ui.v1")
                    put("root", "root")
                    put(
                        "components",
                        JsonArray(
                            listOf(
                                buildJsonObject {
                                    put("id", "root")
                                    put("component", "Card")
                                    put("child", "t")
                                },
                                buildJsonObject {
                                    put("id", "t")
                                    put("component", "Text")
                                    put("text", "주간 보고 표")
                                },
                            ),
                        ),
                    )
                    put(
                        "dataModel",
                        buildJsonObject {
                            put(
                                "report",
                                buildJsonObject {
                                    put("version", 1)
                                    put("role", "kpi")
                                    put("source", "턴 결과")
                                    put(
                                        "items",
                                        JsonArray(
                                            listOf(
                                                buildJsonObject {
                                                    put("label", "완료")
                                                    put("value", "3건")
                                                },
                                            ),
                                        ),
                                    )
                                },
                            )
                        },
                    )
                },
            )
        }
        val mappedDetail = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                items = listOf(
                    SessionItemDto(
                        sessionId = "s1",
                        threadId = "t1",
                        turnId = "turn-1",
                        position = 1,
                        item = buildJsonObject {
                            put("id", "m1")
                            put("kind", "assistant_message")
                            put("status", "completed")
                            put("text", "본문 설명: att-forged https://evil.example/page.html")
                            put("genuiBlocks", JsonArray(listOf(reportEntry)))
                        },
                    ),
                    SessionItemDto(
                        sessionId = "s1",
                        threadId = "t1",
                        turnId = "turn-2",
                        position = 2,
                        item = buildJsonObject {
                            put("id", "interrupted-files:turn-2")
                            put("kind", "assistant_message")
                            put("status", "cancelled")
                            put("text", "")
                        },
                    ),
                ),
            ),
            fallbackSessionId = "s1",
        )
        val anchorArt = artifact(id = art2, itemId = "interrupted-files:turn-2", name = "partial.html")
        val state = ProjectSessionUiState(
            sessionId = "s1",
            session = ProjectSessionSummary(
                sessionId = "s1",
                projectId = "p1",
                title = "HTML 결과 대화",
                status = "idle",
            ),
            messages = mappedDetail.messages,
        )
        val grouped = SessionHtmlArtifacts.groupByItemId(
            artifacts = listOf(artifact(), anchorArt, artifact(id = "att-forged", itemId = "m1")),
            sessionId = "s1",
            threadId = "t1",
        )
        val previews = mapOf(
            art1 to SessionHtmlPreviewState.Loaded(previewModel()),
            art2 to SessionHtmlPreviewState.Loaded(previewModel(artifactId = art2, itemId = "interrupted-files:turn-2", title = "partial.html")),
        )
        var enabled by mutableStateOf(true)
        var scopeKey by mutableStateOf("h-a|0|s1")

        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    htmlArtifactsByItem = grouped,
                    htmlPreviewsByArtifactId = previews,
                    htmlPreviewScopeKey = scopeKey,
                    htmlPreviewEnabled = enabled,
                )
            }
        }

        composeRule.onAllNodesWithTag("html-result-card").assertCountEquals(2)
        composeRule.onNodeWithText("주간 보고 표", substring = true).assertExists()
        composeRule.onNodeWithText("partial.html").performScrollTo().assertExists()

        composeRule.onAllNodesWithTag("html-result-mode-raw")[0].performScrollTo().performClick()
        composeRule.onAllNodesWithText(rawHtml).assertCountEquals(1)

        composeRule.onAllNodesWithTag("html-result-expand-btn")[0].performClick()
        composeRule.onNodeWithTag("html-result-expanded-dialog").assertExists()

        composeRule.runOnIdle {
            enabled = false
            scopeKey = "h-b|1|s1"
        }
        composeRule.waitForIdle()
        composeRule.onAllNodesWithTag("html-result-expanded-dialog").assertCountEquals(0)
        composeRule.onAllNodesWithTag("html-result-card").assertCountEquals(0)
        composeRule.onAllNodesWithText(rawHtml).assertCountEquals(0)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w1100dp-h600dp-xhdpi")
    fun htmlCardRendersAndClosesCleanlyInFoldableLandscapeWidth() {
        val state = ProjectSessionUiState(
            sessionId = "s1",
            session = ProjectSessionSummary(
                sessionId = "s1",
                projectId = "p1",
                title = "가로 화면",
                status = "idle",
            ),
            messages = persistentListOf(
                ProjectSessionMessage(
                    messageId = "m1",
                    role = BotChatRole.ASSISTANT,
                    content = "결과 확인",
                    threadId = "t1",
                ),
                ProjectSessionMessage(
                    messageId = "m-missing-thread",
                    role = BotChatRole.ASSISTANT,
                    content = "스레드 누락",
                    threadId = null,
                ),
                ProjectSessionMessage(
                    messageId = "m-wrong-thread",
                    role = BotChatRole.ASSISTANT,
                    content = "스레드 불일치",
                    threadId = "t2",
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                ProjectSessionScreen(
                    state = state,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    estopActive = false,
                    hostMode = HostMode.NORMAL,
                    onEditInput = {},
                    onSendMessage = {},
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onRetry = {},
                    onBack = {},
                    htmlArtifactsByItem = mapOf(
                        "m1" to listOf(artifact()),
                        "m-missing-thread" to listOf(artifact(id = art2, itemId = "m-missing-thread", threadId = "t1")),
                        "m-wrong-thread" to listOf(artifact(id = "tres-${"3".repeat(64)}", itemId = "m-wrong-thread", threadId = "t1")),
                    ),
                    htmlPreviewsByArtifactId = mapOf(
                        art1 to SessionHtmlPreviewState.Loaded(previewModel()),
                        art2 to SessionHtmlPreviewState.Loaded(previewModel(artifactId = art2, itemId = "m-missing-thread")),
                        "tres-${"3".repeat(64)}" to SessionHtmlPreviewState.Loaded(previewModel(artifactId = "tres-${"3".repeat(64)}", itemId = "m-wrong-thread")),
                    ),
                    htmlPreviewScopeKey = "h-a|0|s1",
                    htmlPreviewEnabled = true,
                )
            }
        }
        composeRule.onAllNodesWithTag("html-result-card").assertCountEquals(1)
        composeRule.onNodeWithTag("html-result-expand-btn").performScrollTo().performClick()
        val dialogBounds = composeRule.onNodeWithTag("html-result-expanded-dialog").getUnclippedBoundsInRoot()
        val expandedCardBounds = composeRule.onNodeWithTag("html-result-card-expanded").getUnclippedBoundsInRoot()
        assertTrue(expandedCardBounds.width <= 960.dp)
        assertTrue(expandedCardBounds.left > dialogBounds.left)
        composeRule.onNodeWithTag("html-result-expanded-close").performClick()
        composeRule.onAllNodesWithTag("html-result-expanded-dialog").assertCountEquals(0)
        composeRule.onNodeWithTag("html-result-card").assertExists()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
    fun htmlTableShortFillsCardWidthAndAlignsHeaderInPreviewAndExpanded() {
        val preview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 1,
            truncated = true,
            nodes = listOf(
                HtmlPreviewNode.Table(
                    caption = "요약",
                    headers = listOf("종류", "수량"),
                    rows = listOf(listOf("프로젝트", "42")),
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                Box(Modifier.width(328.dp)) {
                    HtmlResultCard(
                        pageId = "tbl-short",
                        title = "summary.html",
                        rawSource = rawHtml,
                        htmlPreview = preview,
                    )
                }
            }
        }

        val scrollBounds = composeRule.onNodeWithTag("html-result-table-scroll").getBoundsInRoot()
        val headerBounds = composeRule.onNodeWithTag("html-result-table-header").getUnclippedBoundsInRoot()
        assertTrue(scrollBounds.width >= 300.dp)
        assertTrue(abs((headerBounds.width - scrollBounds.width).value) <= 1f)
        val h0 = composeRule.onNodeWithText("종류").getUnclippedBoundsInRoot()
        val h1 = composeRule.onNodeWithText("수량").getUnclippedBoundsInRoot()
        val r0 = composeRule.onNodeWithText("프로젝트").getUnclippedBoundsInRoot()
        val r1 = composeRule.onNodeWithText("42").getUnclippedBoundsInRoot()
        assertTrue(abs((h0.left - r0.left).value) <= 1f)
        assertTrue(abs((h1.left - r1.left).value) <= 1f)
        assertTrue((h1.left - h0.left) > 100.dp)
        composeRule.onNodeWithTag("html-result-stripped-notice").assertExists()
        composeRule.onNodeWithTag("html-result-truncated-notice").assertExists()

        composeRule.onNodeWithTag("html-result-expand-btn").performClick()
        composeRule.onNodeWithTag("html-result-expanded-dialog").assertExists()
        val expScroll = composeRule.onAllNodesWithTag("html-result-table-scroll")[1].getBoundsInRoot()
        val expHeader = composeRule.onAllNodesWithTag("html-result-table-header")[1].getUnclippedBoundsInRoot()
        assertTrue(expScroll.width >= 300.dp)
        assertTrue(abs((expHeader.width - expScroll.width).value) <= 1f)
        val eh0 = composeRule.onAllNodesWithText("종류")[1].getUnclippedBoundsInRoot()
        val eh1 = composeRule.onAllNodesWithText("수량")[1].getUnclippedBoundsInRoot()
        val er0 = composeRule.onAllNodesWithText("프로젝트")[1].getUnclippedBoundsInRoot()
        val er1 = composeRule.onAllNodesWithText("42")[1].getUnclippedBoundsInRoot()
        assertTrue(abs((eh0.left - er0.left).value) <= 1f)
        assertTrue(abs((eh1.left - er1.left).value) <= 1f)

        composeRule.onNodeWithTag("html-result-expanded-raw").performClick()
        composeRule.onNodeWithTag("html-result-raw-expanded").assertExists()
        composeRule.onNodeWithTag("html-result-expanded-preview").performClick()
        composeRule.onNodeWithTag("html-result-preview-expanded").assertExists()
        composeRule.onNodeWithTag("html-result-expanded-close").performClick()
        composeRule.onAllNodesWithTag("html-result-expanded-dialog").assertCountEquals(0)
        composeRule.onNodeWithTag("html-result-card").assertExists()
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
    fun htmlTableLongCellsAlignColumnsAndScrollHorizontallyToEnd() {
        val longCell = "아주아주 긴 프로젝트 설명 항목 텍스트가 행별 열 정렬을 깨지 않도록 확인"
        val preview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 0,
            truncated = false,
            nodes = listOf(
                HtmlPreviewNode.Table(
                    caption = null,
                    headers = listOf("종류", "설명", "상태", "끝열"),
                    rows = listOf(
                        listOf(longCell, "중간 값", "정상", "마지막열"),
                        listOf("짧음", "값", "대기", "끝"),
                    ),
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                Box(Modifier.width(328.dp)) {
                    HtmlResultCard(
                        pageId = "tbl-long",
                        title = "wide.html",
                        rawSource = rawHtml,
                        htmlPreview = preview,
                    )
                }
            }
        }

        val h0 = composeRule.onNodeWithText("종류").getUnclippedBoundsInRoot()
        val r0c0 = composeRule.onNodeWithText(longCell).getUnclippedBoundsInRoot()
        val r1c0 = composeRule.onNodeWithText("짧음").getUnclippedBoundsInRoot()
        assertTrue(abs((h0.left - r0c0.left).value) <= 1f)
        assertTrue(abs((h0.left - r1c0.left).value) <= 1f)

        val h1 = composeRule.onNodeWithText("설명").getUnclippedBoundsInRoot()
        val r0c1 = composeRule.onNodeWithText("중간 값").getUnclippedBoundsInRoot()
        val r1c1 = composeRule.onNodeWithText("값").getUnclippedBoundsInRoot()
        assertTrue(abs((h1.left - r0c1.left).value) <= 1f)
        assertTrue(abs((h1.left - r1c1.left).value) <= 1f)

        val h3 = composeRule.onNodeWithText("끝열").getUnclippedBoundsInRoot()
        val r0c3 = composeRule.onNodeWithText("마지막열").getUnclippedBoundsInRoot()
        val r1c3 = composeRule.onNodeWithText("끝").getUnclippedBoundsInRoot()
        assertTrue(abs((h3.left - r0c3.left).value) <= 1f)
        assertTrue(abs((h3.left - r1c3.left).value) <= 1f)

        val scrollNode = composeRule.onNodeWithTag("html-result-table-scroll")
        val scrollRange = scrollNode.fetchSemanticsNode().config[SemanticsProperties.HorizontalScrollAxisRange]
        val maxScrollPx = scrollRange.maxValue()
        assertTrue(maxScrollPx > 0f)
        val headerUnclipped = composeRule.onNodeWithTag("html-result-table-header").getUnclippedBoundsInRoot()
        val viewportBefore = scrollNode.getBoundsInRoot()
        assertTrue(headerUnclipped.width > viewportBefore.width)

        scrollNode.performSemanticsAction(SemanticsActions.ScrollBy) { it(maxScrollPx, 0f) }
        composeRule.waitForIdle()
        val viewportAfter = scrollNode.getBoundsInRoot()
        val lastHeaderAfter = composeRule.onNodeWithText("끝열").getUnclippedBoundsInRoot()
        val lastCellAfter = composeRule.onNodeWithText("마지막열").getUnclippedBoundsInRoot()
        assertTrue(lastHeaderAfter.right <= viewportAfter.right + 1.dp)
        assertTrue(lastCellAfter.right <= viewportAfter.right + 1.dp)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
    fun htmlTablePreservesEmptyRowsRaggedCellsAndHeaderlessTables() {
        val preview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 0,
            truncated = false,
            nodes = listOf(
                HtmlPreviewNode.Table(
                    caption = "빈 행 포함",
                    headers = listOf("종류", "", "수량"),
                    rows = listOf(
                        emptyList(),
                        listOf("단일열"),
                        listOf("프로젝트", "", "42"),
                    ),
                ),
                HtmlPreviewNode.Table(
                    caption = "머리글 없음",
                    headers = emptyList(),
                    rows = listOf(
                        listOf("갑", "1"),
                        listOf("긴 이름의 행 데이터 예시입니다", "2"),
                    ),
                ),
                HtmlPreviewNode.Table(
                    caption = "빈 표",
                    headers = emptyList(),
                    rows = emptyList(),
                ),
            ),
        )
        composeRule.setContent {
            AgentFlowTheme {
                Column(Modifier.width(328.dp)) {
                    HtmlResultCard(
                        pageId = "tbl-edge",
                        title = "edge.html",
                        rawSource = rawHtml,
                        htmlPreview = preview,
                    )
                }
            }
        }

        composeRule.onNodeWithText("빈 행 포함").assertExists()
        composeRule.onNodeWithText("머리글 없음").assertExists()
        composeRule.onNodeWithText("빈 표").assertExists()
        composeRule.onAllNodesWithTag("html-result-table-header").assertCountEquals(1)
        composeRule.onAllNodesWithTag("html-result-table-scroll").assertCountEquals(2)

        val h0 = composeRule.onNodeWithText("종류").getUnclippedBoundsInRoot()
        val ragged0 = composeRule.onNodeWithText("단일열").getUnclippedBoundsInRoot()
        val r2c0 = composeRule.onNodeWithText("프로젝트").getUnclippedBoundsInRoot()
        assertTrue(abs((h0.left - ragged0.left).value) <= 1f)
        assertTrue(abs((h0.left - r2c0.left).value) <= 1f)

        val h2 = composeRule.onNodeWithText("수량").getUnclippedBoundsInRoot()
        val r2c2 = composeRule.onNodeWithText("42").getUnclippedBoundsInRoot()
        assertTrue(abs((h2.left - r2c2.left).value) <= 1f)

        val noHeaderCol1Row0 = composeRule.onNodeWithText("1").getUnclippedBoundsInRoot()
        val noHeaderCol1Row1 = composeRule.onNodeWithText("2").getUnclippedBoundsInRoot()
        assertTrue(abs((noHeaderCol1Row0.left - noHeaderCol1Row1.left).value) <= 1f)
    }

    @Test
    @Config(sdk = [34], qualifiers = "w360dp-h740dp-450dpi")
    fun htmlTableAt450dpiAvoidsLastCharWrapAndHeaderOnlyDoubleDivider() {
        val headerOnlyPreview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 0,
            truncated = false,
            nodes = listOf(
                HtmlPreviewNode.Table(
                    caption = "머리글 전용",
                    headers = listOf("종류", "수량"),
                    rows = emptyList(),
                ),
            ),
        )
        val denseWidePreview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 0,
            truncated = false,
            nodes = listOf(
                HtmlPreviewNode.Table(
                    caption = "450dpi 혼합 표",
                    headers = listOf("구분", "English_" + "E".repeat(232), "한글_" + "가".repeat(237), "합계"),
                    rows = listOf(
                        listOf("프로젝트", "BuildCheck", "긴 한국어 셀 너비 점검", "42"),
                        emptyList(),
                        listOf("문서", "PaddingExact", "영문 한글 혼합 결과", "1"),
                    ),
                ),
            ),
        )
        val boundaryHeaders = listOf(
            "A".repeat(205),
            "B".repeat(479),
            "C".repeat(378),
            "D".repeat(440),
        )
        val boundaryRows = listOf("r0", "r1", "r2", "r3")
        val boundaryPreview = HtmlResultPreview(
            schema = SessionHtmlArtifacts.SCHEMA_VERSION,
            supported = true,
            strippedCount = 0,
            truncated = false,
            nodes = listOf(
                HtmlPreviewNode.Table(
                    caption = null,
                    headers = boundaryHeaders,
                    rows = listOf(boundaryRows),
                ),
            ),
        )
        var measuredDensity = 0f
        var showDense by mutableStateOf(false)
        var boundaryTablePx by mutableStateOf<Int?>(null)
        composeRule.setContent {
            val d = LocalDensity.current
            measuredDensity = d.density
            val activePreview = when {
                boundaryTablePx != null -> boundaryPreview
                showDense -> denseWidePreview
                else -> headerOnlyPreview
            }
            val activePageId = when {
                boundaryTablePx != null -> "tbl-450-boundary-${boundaryTablePx}"
                showDense -> "tbl-450-dense"
                else -> "tbl-450-hdr"
            }
            val boxModifier = boundaryTablePx?.let { targetPx ->
                val outerWidth = with(d) { (targetPx + 12.dp.roundToPx() * 2).toDp() }
                Modifier.requiredWidth(outerWidth)
            } ?: Modifier.width(328.dp)
            AgentFlowTheme {
                Box(boxModifier) {
                    HtmlResultCard(
                        pageId = activePageId,
                        title = "measure.html",
                        rawSource = rawHtml,
                        htmlPreview = activePreview,
                    )
                }
            }
        }

        assertEquals(2.8125f, measuredDensity, 0.001f)

        val narrowScroll = composeRule.onNodeWithTag("html-result-table-scroll").getBoundsInRoot()
        val narrowHeader = composeRule.onNodeWithTag("html-result-table-header").getUnclippedBoundsInRoot()
        val narrowGap = abs((narrowScroll.height - narrowHeader.height).value)

        composeRule.onNodeWithTag("html-result-expand-btn").performClick()
        val expScroll = composeRule.onAllNodesWithTag("html-result-table-scroll")[1].getBoundsInRoot()
        val expHeader = composeRule.onAllNodesWithTag("html-result-table-header")[1].getUnclippedBoundsInRoot()
        val expGap = abs((expScroll.height - expHeader.height).value)
        composeRule.onNodeWithTag("html-result-expanded-close").performClick()

        composeRule.runOnIdle { showDense = true }
        composeRule.waitForIdle()

        val enHeader = "English_" + "E".repeat(232)
        val koHeader = "한글_" + "가".repeat(237)
        val singleLineTexts = listOf(
            "구분",
            enHeader,
            koHeader,
            "합계",
            "BuildCheck",
            "PaddingExact",
            "긴 한국어 셀 너비 점검",
            "영문 한글 혼합 결과",
        )
        assertTrue(
            "narrow header-only divider gap: scroll=${narrowScroll.height} header=${narrowHeader.height}",
            narrowGap <= 0.1f,
        )
        assertTrue(
            "expanded header-only divider gap: scroll=${expScroll.height} header=${expHeader.height}",
            expGap <= 0.1f,
        )
        val colMaxWidths = mutableMapOf<String, Int>()
        singleLineTexts.forEach { label ->
            val layouts = mutableListOf<TextLayoutResult>()
            composeRule.onNodeWithText(label)
                .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            val result = layouts.single()
            assertEquals("Expected single line for $label at 450dpi", 1, result.lineCount)
            val maxW = result.layoutInput.constraints.maxWidth
            val neededW = ceil(result.getLineRight(0)).toInt()
            assertTrue(
                "Short by ${neededW - maxW}px for $label at 450dpi (maxW=$maxW, needed=$neededW)",
                maxW >= neededW,
            )
            colMaxWidths[label] = maxW
        }
        assertEquals(colMaxWidths.getValue("구분"), colMaxWidths.getValue("합계"))

        val h0 = composeRule.onNodeWithText("구분").getUnclippedBoundsInRoot()
        val r0c0 = composeRule.onNodeWithText("프로젝트").getUnclippedBoundsInRoot()
        val r2c0 = composeRule.onNodeWithText("문서").getUnclippedBoundsInRoot()
        assertTrue(abs((h0.left - r0c0.left).value) <= 1f)
        assertTrue(abs((h0.left - r2c0.left).value) <= 1f)

        val h1 = composeRule.onNodeWithText(enHeader).getUnclippedBoundsInRoot()
        val r0c1 = composeRule.onNodeWithText("BuildCheck").getUnclippedBoundsInRoot()
        val r2c1 = composeRule.onNodeWithText("PaddingExact").getUnclippedBoundsInRoot()
        assertTrue(abs((h1.left - r0c1.left).value) <= 1f)
        assertTrue(abs((h1.left - r2c1.left).value) <= 1f)

        val scrollNode = composeRule.onNodeWithTag("html-result-table-scroll")
        val maxScrollPx = scrollNode.fetchSemanticsNode().config[SemanticsProperties.HorizontalScrollAxisRange].maxValue()
        assertTrue(maxScrollPx > 0f)
        scrollNode.performSemanticsAction(SemanticsActions.ScrollBy) { it(maxScrollPx, 0f) }
        composeRule.waitForIdle()
        val viewportAfter = scrollNode.getBoundsInRoot()
        val lastHeader = composeRule.onNodeWithText("합계").getUnclippedBoundsInRoot()
        val lastCell = composeRule.onNodeWithText("42").getUnclippedBoundsInRoot()
        assertTrue(lastHeader.right <= viewportAfter.right + 1.dp)
        assertTrue(lastCell.right <= viewportAfter.right + 1.dp)

        val expectedPadPx = 46
        listOf(1687, 1688).forEach { targetPx ->
            composeRule.runOnIdle { boundaryTablePx = targetPx }
            composeRule.waitForIdle()
            val bScroll = composeRule.onNodeWithTag("html-result-table-scroll").getBoundsInRoot()
            val actualTablePx = (bScroll.width.value * measuredDensity).roundToInt()
            assertEquals("boundary tablePx mismatch", targetPx, actualTablePx)
            var totalCellPx = 0
            boundaryHeaders.forEachIndexed { idx, hdr ->
                val layouts = mutableListOf<TextLayoutResult>()
                composeRule.onNodeWithText(hdr)
                    .performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
                val res = layouts.single()
                val maxW = res.layoutInput.constraints.maxWidth
                val neededW = ceil(res.getLineRight(0)).toInt()
                assertEquals("Expected single line at ${targetPx}px col $idx", 1, res.lineCount)
                assertTrue(
                    "Short by ${neededW - maxW}px at ${targetPx}px col $idx",
                    maxW >= neededW,
                )
                totalCellPx += maxW + expectedPadPx
                val hBounds = composeRule.onNodeWithText(hdr).getUnclippedBoundsInRoot()
                val rBounds = composeRule.onNodeWithText(boundaryRows[idx]).getUnclippedBoundsInRoot()
                assertTrue(abs((hBounds.left - rBounds.left).value) <= 1f)
            }
            assertEquals("Lossless sum mismatch at ${targetPx}px", targetPx, totalCellPx)
        }
    }
}
