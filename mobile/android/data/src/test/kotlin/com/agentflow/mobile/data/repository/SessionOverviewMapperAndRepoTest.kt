package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.SessionArtifactSummary
import com.agentflow.mobile.core.model.SessionDiffSummary
import com.agentflow.mobile.core.model.SessionFlowSnapshot
import com.agentflow.mobile.core.model.SessionFlowStep
import com.agentflow.mobile.core.model.SessionFlowStepState
import com.agentflow.mobile.core.model.SessionGithubIssueSummary
import com.agentflow.mobile.core.model.SessionGithubLinks
import com.agentflow.mobile.core.model.SessionOverviewData
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.ArtifactResponseDto
import com.agentflow.mobile.core.network.dto.DiffFileDto
import com.agentflow.mobile.core.network.dto.DiffRequestDto
import com.agentflow.mobile.core.network.dto.DiffResultDto
import com.agentflow.mobile.core.network.dto.SessionFlowResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.data.mapper.SessionOverviewMapper
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import java.util.concurrent.Executors
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.ResponseBody
import okhttp3.ResponseBody.Companion.toResponseBody
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class SessionOverviewMapperAndRepoTest {
    @Test
    fun decodesExactO1SessionFlowFixtureAndLegacyFallback() {
        val o1Fixture = """
            {
              "sessionId": "s-42",
              "editable": true,
              "steps": [
                {
                  "id": "st-1",
                  "label": "계획",
                  "status": "done",
                  "ownerKind": "bot",
                  "ownerName": "플래너",
                  "providerId": "claude"
                },
                {
                  "id": "st-2",
                  "label": "구현",
                  "status": "active",
                  "ownerKind": "bot",
                  "ownerName": "빌더",
                  "providerId": "codex"
                },
                {
                  "id": "st-3",
                  "label": "사람 검토",
                  "status": "waiting_human",
                  "ownerKind": "human",
                  "ownerName": "나",
                  "providerId": null
                }
              ]
            }
        """.trimIndent()
        val o1Decoded = SessionOverviewMapper.decodeFlow(o1Fixture)
        assertEquals("s-42", o1Decoded.sessionId)
        assertTrue(o1Decoded.editable)
        assertTrue(o1Decoded.shouldRender)
        assertEquals(3, o1Decoded.steps.size)
        assertEquals("st-1", o1Decoded.steps[0].id)
        assertEquals("계획", o1Decoded.steps[0].title)
        assertEquals("플래너", o1Decoded.steps[0].owner)
        assertEquals("bot", o1Decoded.steps[0].ownerKind)
        assertEquals("claude", o1Decoded.steps[0].providerId)
        assertEquals(SessionFlowStepState.DONE, o1Decoded.steps[0].state)
        assertEquals(SessionFlowStepState.RUNNING, o1Decoded.steps[1].state)
        assertEquals(SessionFlowStepState.WAITING, o1Decoded.steps[2].state)
        assertEquals("human", o1Decoded.steps[2].ownerKind)
        assertEquals("", o1Decoded.steps[2].providerId)

        val legacy = """
            {
              "steps": [
                {"title": "계획", "owner": "봇", "state": "done"},
                {"title": "검토", "owner": "나", "status": "waiting"},
                {"title": "   ", "owner": "무시", "state": "running"}
              ]
            }
        """.trimIndent()
        val decoded = SessionOverviewMapper.decodeFlow(legacy)
        assertTrue(decoded.shouldRender)
        assertEquals(2, decoded.steps.size)
        assertEquals(SessionFlowStepState.DONE, decoded.steps[0].state)
        assertEquals(SessionFlowStepState.WAITING, decoded.steps[1].state)
        assertEquals(0, SessionOverviewMapper.decodeFlow("{broken").steps.size)
        assertFalse(SessionOverviewMapper.decodeFlow("""{"steps":[]}""").shouldRender)
    }

    @Test
    fun decodesFlatSessionArtifactsWithFailClosedExecutableDetection() {
        val raw = """
            [
              {
                "id": "art-1",
                "kind": "file",
                "name": "summary.md",
                "mediaType": "text/markdown",
                "path": "s1/artifacts/summary.md",
                "sizeBytes": 4096,
                "createdAt": "2026-12-29T00:00:00Z",
                "isExecutable": false
              },
              {
                "id": "art-2",
                "kind": "file",
                "name": "run.sh",
                "sizeBytes": -10,
                "isExecutable": false
              },
              {
                "id": "art-3",
                "kind": "executable",
                "name": "mystery",
                "mediaType": "application/octet-stream",
                "isExecutable": false
              },
              {
                "id": "art-4",
                "kind": "file",
                "name": "payload",
                "mediaType": "application/x-executable",
                "isExecutable": false
              },
              {
                "id": "",
                "name": "ignored.txt"
              }
            ]
        """.trimIndent()
        val items = SessionOverviewMapper.decodeArtifacts(raw)
        assertEquals(4, items.size)
        assertFalse(items[0].isExecutable)
        assertTrue(items[1].isExecutable)
        assertEquals(0L, items[1].sizeBytes)
        assertTrue(items[2].isExecutable)
        assertTrue(items[3].isExecutable)
        assertTrue(SessionOverviewMapper.decodeArtifacts("invalid").isEmpty())
    }

    @Test
    fun mapsNullDiffDistinctFromMeasuredEmptyDiff() {
        assertNull(SessionOverviewMapper.mapDiff(null))
        val empty = SessionOverviewMapper.mapDiff(DiffResultDto(files = emptyList()))
        assertNotNull(empty)
        assertEquals(SessionDiffSummary(0, 0, 0), empty)
        assertFalse(empty!!.hasChanges)
    }

    @Test
    fun decodesSessionGithubLinksAndHandlesNulls() {
        val raw = """
            {
              "connection": {"connected": true},
              "issue": {"number": 101, "url": "https://github.com/org/repo/issues/101", "title": "개선"},
              "pr": {"id": "p1:202", "number": 202, "title": "Overview wiring", "url": "https://github.com/org/repo/pull/202", "state": "open", "headBranch": "feat/o5", "baseBranch": "main"}
            }
        """.trimIndent()
        val links = SessionOverviewMapper.decodeGithub(raw)
        assertEquals(2, links.count)
        assertEquals(101, links.issue?.number)
        assertEquals("개선", links.issue?.title)
        assertEquals(202, links.pr?.number)
        assertEquals("feat/o5", links.pr?.headBranch)

        val empty = SessionOverviewMapper.decodeGithub("""{"issue":null,"pr":null}""")
        assertEquals(0, empty.count)
        assertNull(empty.issue)
        assertNull(empty.pr)
        assertEquals(0, SessionOverviewMapper.decodeGithub("{bad").count)
    }

    @Test
    fun repositoryFallsBackGracefullyOnFlow404AndRetainsPriorDataOnErrors() = runTest {
        val server = MockWebServer()
        server.enqueue(
            MockResponse()
                .setResponseCode(200)
                .setBody("""{"issue":{"number":7,"url":"https://github.com/o/r/issues/7","title":"Fix"},"pr":{"id":"p:8","number":8,"title":"PR 8","url":"https://github.com/o/r/pull/8","state":"open","headBranch":"feat","baseBranch":"main"}}"""),
        )
        server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"boom"}}"""))
        server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"boom"}}"""))
        server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"boom"}}"""))
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = HostProfile(
                id = "h1",
                displayName = "desk",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isActive = true,
                pairedAtEpochMs = 100L,
            )
            val renamedSameHost = host.copy(displayName = "desk-renamed")
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs)
            val hostRepo = object : HostConnectionRepository by FakeHostRepository() {
                override val activeProfile = MutableStateFlow<HostProfile?>(renamedSameHost)
            }
            var failAll = false
            var failFlowAndDiff = false
            val seenBindings = mutableListOf<HostBinding>()
            val api = object : StubApiService() {
                override suspend fun getSessionFlow(host: HostBinding, sessionId: String): Response<SessionFlowResponseDto> {
                    seenBindings += host
                    return if (failAll || failFlowAndDiff) {
                        Response.error(500, "{}".toResponseBody("application/json".toMediaType()))
                    } else {
                        Response.error(404, "{}".toResponseBody("application/json".toMediaType()))
                    }
                }

                override suspend fun getTurnArtifacts(
                    host: HostBinding,
                    sessionId: String,
                    origin: String,
                ): Response<List<ArtifactResponseDto>> {
                    seenBindings += host
                    return if (failAll) {
                        Response.error(500, "{}".toResponseBody("application/json".toMediaType()))
                    } else {
                        Response.success(listOf(ArtifactResponseDto(id = "a1", kind = "file", name = "out.txt", mediaType = "text/plain", sizeBytes = 128L)))
                    }
                }

                override suspend fun getSessionDiff(
                    sessionId: String,
                    request: DiffRequestDto,
                    host: HostBinding?,
                ): Response<DiffResultDto> {
                    if (host != null) seenBindings += host
                    return if (failAll || failFlowAndDiff) {
                        Response.error(500, "{}".toResponseBody("application/json".toMediaType()))
                    } else {
                        Response.success(
                            DiffResultDto(
                                files = listOf(
                                    DiffFileDto(path = "A.kt", additions = 30, deletions = 10),
                                    DiffFileDto(path = "B.kt", additions = 12, deletions = 7),
                                ),
                            ),
                        )
                    }
                }

                override suspend fun getArtifactContent(
                    host: HostBinding,
                    artifactId: String,
                ): Response<ResponseBody> =
                    Response.success("hello preview".toResponseBody("text/plain".toMediaType()))
            }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
            val workspace = WorkspaceRepository(hostRepo, registry, workspaceApi, SessionExpiry()) { error("unused") }
            val repo = SessionOverviewRepositoryImpl(hostRepo, api, workspace, registry, SessionExpiry())
            val first = repo.loadOverview(host, "s-1").getOrThrow()

            assertFalse(first.flow.shouldRender)
            assertEquals(1, first.artifacts.size)
            assertEquals(2, first.github.count)
            assertEquals(42, first.diff?.additions)
            assertEquals(17, first.diff?.deletions)
            assertEquals(2, first.diff?.fileCount)
            assertEquals(3, seenBindings.size)
            assertTrue(seenBindings.all { it === registry.snapshot()!!.binding })
            assertEquals("/api/sessions/s-1/github", server.takeRequest().path)

            val preview = repo.loadArtifactPreview(host, first.artifacts.first()).getOrThrow()
            assertEquals("hello preview", preview.textContent)

            val blockedPreview = repo.loadArtifactPreview(
                host,
                SessionArtifactSummary(id = "exec-1", name = "run.sh", kind = "file", isExecutable = false),
            ).getOrThrow()
            assertNotNull(blockedPreview.unsupportedReason)
            assertNull(blockedPreview.textContent)

            failAll = true
            val prior = first.copy(
                flow = SessionFlowSnapshot(
                    listOf(
                        SessionFlowStep("계획", "봇", SessionFlowStepState.DONE),
                        SessionFlowStep("실행", "봇", SessionFlowStepState.RUNNING),
                    ),
                ),
                github = SessionGithubLinks(issue = SessionGithubIssueSummary(number = 7)),
            )
            failAll = false
            failFlowAndDiff = true
            val partial = repo.loadOverview(host, "s-1", previous = prior).getOrThrow()
            assertEquals(2, partial.flow.steps.size)
            assertEquals(1, partial.artifacts.size)
            assertEquals(1, partial.github.count)
            assertEquals(42, partial.diff?.additions)

            failAll = true
            val afterError = repo.loadOverview(host, "s-1", previous = prior)
            assertTrue(afterError.isFailure)

            val freshError = repo.loadOverview(host, "s-fresh", previous = SessionOverviewData(sessionId = "s-fresh"))
            assertTrue(freshError.isFailure)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun artifactPreviewRevalidatesContentTypeClosesStreamAndShortCircuitsLargeImages() = runTest {
        val server = MockWebServer()
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = HostProfile(
                id = "h1",
                displayName = "desk",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isActive = true,
                pairedAtEpochMs = 100L,
            )
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs)
            val hostRepo = object : HostConnectionRepository by FakeHostRepository() {
                override val activeProfile = MutableStateFlow<HostProfile?>(host)
            }
            var contentCalls = 0
            var execClosed = false
            var octetClosed = false
            var endpointChangedClosed = false
            var nextMode = "exec"
            val api = object : StubApiService() {
                override suspend fun getArtifactContent(
                    host: HostBinding,
                    artifactId: String,
                ): Response<ResponseBody> {
                    contentCalls += 1
                    return when (nextMode) {
                        "exec" -> Response.success(
                            object : ResponseBody() {
                                override fun contentType() = "application/x-executable".toMediaType()
                                override fun contentLength() = 4L
                                override fun source() = error("stream must not be read")
                                override fun close() {
                                    execClosed = true
                                }
                            },
                        )
                        "octet" -> Response.success(
                            object : ResponseBody() {
                                override fun contentType() = "application/octet-stream".toMediaType()
                                override fun contentLength() = 4L
                                override fun source() = error("stream must not be read")
                                override fun close() {
                                    octetClosed = true
                                }
                            },
                        )
                        else -> {
                            registry.update("https://other.example", "tok2", "h2", 200L)
                            Response.success(
                                object : ResponseBody() {
                                    override fun contentType() = "text/plain".toMediaType()
                                    override fun contentLength() = 4L
                                    override fun source() = error("stream must not be read")
                                    override fun close() {
                                        endpointChangedClosed = true
                                    }
                                },
                            )
                        }
                    }
                }
            }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
            val workspace = WorkspaceRepository(hostRepo, registry, workspaceApi, SessionExpiry()) { error("unused") }
            val repo = SessionOverviewRepositoryImpl(hostRepo, api, workspace, registry, SessionExpiry())

            val spoofedTextArtifact = SessionArtifactSummary(
                id = "a-spoof",
                kind = "file",
                name = "readme.txt",
                mediaType = "text/plain",
                sizeBytes = 64L,
                isExecutable = false,
            )

            nextMode = "exec"
            val execPreview = repo.loadArtifactPreview(host, spoofedTextArtifact).getOrThrow()
            assertNotNull(execPreview.unsupportedReason)
            assertNull(execPreview.textContent)
            assertTrue(execClosed)

            nextMode = "octet"
            val octetPreview = repo.loadArtifactPreview(host, spoofedTextArtifact).getOrThrow()
            assertNotNull(octetPreview.unsupportedReason)
            assertNull(octetPreview.textContent)
            assertTrue(octetClosed)

            val callsBeforeHugeImage = contentCalls
            val hugeImage = SessionArtifactSummary(
                id = "img-huge",
                kind = "image",
                name = "huge.png",
                mediaType = "image/png",
                sizeBytes = 6L * 1024L * 1024L,
                isExecutable = false,
            )
            val hugePreview = repo.loadArtifactPreview(host, hugeImage).getOrThrow()
            assertNotNull(hugePreview.unsupportedReason)
            assertNull(hugePreview.imageBytes)
            assertEquals(callsBeforeHugeImage, contentCalls)

            nextMode = "endpoint-change"
            val changedResult = repo.loadArtifactPreview(host, spoofedTextArtifact)
            assertTrue(changedResult.isFailure)
            assertTrue(endpointChangedClosed)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun artifactPreviewRunsApiValidationReadAndCloseOnIoDispatcher() = runTest {
        val callerExecutor = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "test-caller-thread")
        }
        val ioExecutor = Executors.newSingleThreadExecutor { runnable ->
            Thread(runnable, "test-io-thread")
        }
        val callerDispatcher = callerExecutor.asCoroutineDispatcher()
        val ioDispatcher = ioExecutor.asCoroutineDispatcher()
        val server = MockWebServer()
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = HostProfile(
                id = "h1",
                displayName = "desk",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isActive = true,
                pairedAtEpochMs = 100L,
            )
            val registry = ActiveHostRegistry()
            val hostRepo = object : HostConnectionRepository by FakeHostRepository() {
                override val activeProfile = MutableStateFlow<HostProfile?>(host)
            }
            val events = mutableListOf<Pair<String, String>>()
            var mode = "exec"
            val api = object : StubApiService() {
                override suspend fun getArtifactContent(
                    host: HostBinding,
                    artifactId: String,
                ): Response<ResponseBody> {
                    events += "api" to Thread.currentThread().name
                    return when (mode) {
                        "exec" -> Response.success(
                            object : ResponseBody() {
                                override fun contentType() = "application/x-executable".toMediaType()
                                override fun contentLength() = 4L
                                override fun source() = error("stream must not be read")
                                override fun close() {
                                    events += "close-exec" to Thread.currentThread().name
                                }
                            },
                        )
                        "octet" -> Response.success(
                            object : ResponseBody() {
                                override fun contentType() = "application/octet-stream".toMediaType()
                                override fun contentLength() = 4L
                                override fun source() = error("stream must not be read")
                                override fun close() {
                                    events += "close-octet" to Thread.currentThread().name
                                }
                            },
                        )
                        "http-error" -> Response.error(
                            500,
                            object : ResponseBody() {
                                override fun contentType() = "text/plain".toMediaType()
                                override fun contentLength() = 4L
                                override fun source() = error("error stream must not be read")
                                override fun close() {
                                    events += "close-error" to Thread.currentThread().name
                                }
                            },
                        )
                        else -> {
                            registry.update("https://other.example", "tok2", "h2", 200L)
                            Response.success(
                                object : ResponseBody() {
                                    override fun contentType() = "text/plain".toMediaType()
                                    override fun contentLength() = 4L
                                    override fun source() = error("stream must not be read")
                                    override fun close() {
                                        events += "close-endpoint-change" to Thread.currentThread().name
                                    }
                                },
                            )
                        }
                    }
                }
            }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
            val workspace = WorkspaceRepository(hostRepo, registry, workspaceApi, SessionExpiry()) { error("unused") }
            val repo = SessionOverviewRepositoryImpl(hostRepo, api, workspace, registry, SessionExpiry(), ioDispatcher)
            val artifact = SessionArtifactSummary(
                id = "a-thread",
                kind = "file",
                name = "readme.txt",
                mediaType = "text/plain",
                sizeBytes = 64L,
                isExecutable = false,
            )

            withContext(callerDispatcher) {
                registry.update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs)
                mode = "exec"
                assertNotNull(repo.loadArtifactPreview(host, artifact).getOrThrow().unsupportedReason)

                mode = "octet"
                assertNotNull(repo.loadArtifactPreview(host, artifact).getOrThrow().unsupportedReason)

                mode = "http-error"
                assertTrue(repo.loadArtifactPreview(host, artifact).isFailure)

                mode = "endpoint-change"
                assertTrue(repo.loadArtifactPreview(host, artifact).isFailure)
            }

            assertEquals(
                listOf(
                    "api",
                    "close-exec",
                    "api",
                    "close-octet",
                    "api",
                    "close-error",
                    "api",
                    "close-endpoint-change",
                ),
                events.map { it.first },
            )
            assertTrue(events.all { it.second == "test-io-thread" })
        } finally {
            callerDispatcher.close()
            ioDispatcher.close()
            callerExecutor.shutdownNow()
            ioExecutor.shutdownNow()
            server.shutdown()
        }
    }

    @Test
    fun diffConflict409TreatsOnlyNonGitCodesAsEmptyAndPreservesPriorDiffOnOtherConflict() = runTest {
        val server = MockWebServer()
        server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"boom"}}"""))
        server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"boom"}}"""))
        server.start()
        try {
            val baseUrl = server.url("/").toString().trimEnd('/')
            val host = HostProfile(
                id = "h1",
                displayName = "desk",
                baseUrl = baseUrl,
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isActive = true,
                pairedAtEpochMs = 100L,
            )
            val registry = ActiveHostRegistry()
            registry.update(host.baseUrl, "tok", host.id, host.pairedAtEpochMs)
            val hostRepo = object : HostConnectionRepository by FakeHostRepository() {
                override val activeProfile = MutableStateFlow<HostProfile?>(host)
            }
            var conflictCode = "session_file_evidence_unavailable"
            val api = object : StubApiService() {
                override suspend fun getSessionFlow(host: HostBinding, sessionId: String): Response<SessionFlowResponseDto> =
                    Response.error(500, "{}".toResponseBody("application/json".toMediaType()))

                override suspend fun getTurnArtifacts(
                    host: HostBinding,
                    sessionId: String,
                    origin: String,
                ): Response<List<ArtifactResponseDto>> =
                    Response.success(emptyList())

                override suspend fun getSessionDiff(
                    sessionId: String,
                    request: DiffRequestDto,
                    host: HostBinding?,
                ): Response<DiffResultDto> =
                    Response.error(
                        409,
                        """{"error":{"code":"$conflictCode","message":"conflict"}}""".toResponseBody("application/json".toMediaType()),
                    )
            }
            val okHttp = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val retrofit = NetworkModule.provideRetrofit(okHttp, NetworkModule.provideJson())
            val workspaceApi = NetworkModule.provideWorkspaceApi(retrofit)
            val workspace = WorkspaceRepository(hostRepo, registry, workspaceApi, SessionExpiry()) { error("unused") }
            val repo = SessionOverviewRepositoryImpl(hostRepo, api, workspace, registry, SessionExpiry())

            val prior = SessionOverviewData(
                sessionId = "s-diff",
                diff = SessionDiffSummary(additions = 12, deletions = 3, fileCount = 1),
            )

            conflictCode = "session_file_evidence_unavailable"
            val nonGit = repo.loadOverview(host, "s-diff", previous = prior).getOrThrow()
            assertEquals(SessionDiffSummary(0, 0, 0), nonGit.diff)

            conflictCode = "other_conflict"
            val otherConflict = repo.loadOverview(host, "s-diff", previous = prior).getOrThrow()
            assertEquals(prior.diff, otherConflict.diff)
        } finally {
            server.shutdown()
        }
    }
}
