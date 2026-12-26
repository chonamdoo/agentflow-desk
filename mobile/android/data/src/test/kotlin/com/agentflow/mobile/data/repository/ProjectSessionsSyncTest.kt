package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.core.network.dto.AfProjectStateDto
import com.agentflow.mobile.core.network.dto.AfRunDto
import com.agentflow.mobile.core.network.dto.AfStateDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.ProjectMaterialKindDto
import com.agentflow.mobile.core.network.dto.ProjectMaterialKindsDto
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionItemDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.HostBinding
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.RecentSessionLogin
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import okhttp3.OkHttpClient
import okhttp3.ResponseBody.Companion.toResponseBody
import okhttp3.mockwebserver.MockWebServer
import retrofit2.Response
import java.io.IOException

class ProjectSessionsSyncTest {

    private val json = Json { ignoreUnknownKeys = true }

    @Test
    fun snapshotMapsRegisteredPcProjectsAndActiveSessionsWithoutAfRuns() = runTest {
        val rawSnapshot = """
            {
              "seq": 42,
              "serverVersion": "0.8.0",
              "generatedAt": "2026-11-30T02:50:00Z",
              "projects": [
                {
                  "id": "proj-desk",
                  "name": "agentflow-desk",
                  "path": "/Users/dev/agentflow-desk",
                  "defaultProvider": "claude",
                  "defaultModel": "claude-sonnet-4",
                  "archivedAt": null
                },
                {
                  "id": "proj-trading",
                  "name": "ai_bot_trading",
                  "path": "/Users/dev/ai_bot_trading",
                  "archivedAt": null
                },
                {
                  "id": "proj-old",
                  "name": "archived-proj",
                  "path": "/Users/dev/archived",
                  "archivedAt": "2026-11-29T00:00:00Z"
                }
              ],
              "sessions": [
                {
                  "id": "sess-older",
                  "projectId": "proj-desk",
                  "title": "초기 설정",
                  "status": "idle",
                  "role": "agent",
                  "provider": "claude",
                  "updatedAt": "2026-11-30T01:00:00Z",
                  "archivedAt": null
                },
                {
                  "id": "sess-latest",
                  "projectId": "proj-desk",
                  "title": "하잉",
                  "status": "running",
                  "role": "pm",
                  "provider": "codex",
                  "model": "gpt-5",
                  "updatedAt": "2026-11-30T02:45:00Z",
                  "archivedAt": null
                },
                {
                  "id": "sess-archived",
                  "projectId": "proj-desk",
                  "title": "보관된 대화",
                  "status": "idle",
                  "updatedAt": "2026-11-30T02:49:00Z",
                  "archivedAt": "2026-11-30T02:49:30Z"
                }
              ],
              "af": null
            }
        """.trimIndent()

        val decoded = json.decodeFromString(SnapshotResponseDto.serializer(), rawSnapshot)
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> = Response.success(decoded)
        }
        val repo = DeskSnapshotRepositoryImpl(FakeHostRepo("mobile:standard"), api)
        val snapshot = repo.fetchSnapshot().getOrThrow()

        assertTrue(snapshot.evidence.isEmpty())
        assertEquals(listOf("agentflow-desk", "ai_bot_trading"), snapshot.projects.map { it.name })
        assertEquals(2, snapshot.projects[0].sessions.size)
        assertEquals(listOf("하잉", "초기 설정"), snapshot.projects[0].sessions.map { it.title })
        assertEquals("실행 중", snapshot.projects[0].sessions[0].statusLabelKo)
        assertEquals(StatusTone.RUNNING, snapshot.projects[0].sessions[0].statusTone)
        assertNull(snapshot.projects[0].sessions[0].linkedCardState)
        assertEquals("codex", snapshot.projects[0].sessions[0].provider)
        assertEquals("대기", snapshot.projects[0].sessions[1].statusLabelKo)
        assertEquals(StatusTone.IDLE, snapshot.projects[0].sessions[1].statusTone)
        assertNull(snapshot.projects[0].sessions[1].linkedCardState)
        assertTrue(snapshot.projects[1].sessions.isEmpty())
        assertEquals(
            setOf("sess-older", "sess-latest", "sess-archived"),
            snapshot.knownSessionIds,
        )
    }

    @Test
    fun mapsSessionDetailMessagesAndHandlesSendAndReadonlyRefusal() = runTest {
        val rawDetail = """
            {
              "session": {
                "id": "sess-1",
                "projectId": "proj-desk",
                "title": "하잉",
                "status": "idle",
                "provider": "claude",
                "model": "claude-sonnet-4"
              },
              "items": [
                {
                  "sessionId": "sess-1",
                  "turnId": "t1",
                  "position": 1,
                  "item": { "id": "i1", "kind": "user_message", "input": { "text": "하잉" } },
                  "createdAt": "2026-11-30T02:40:00Z"
                },
                {
                  "sessionId": "sess-1",
                  "turnId": "t1",
                  "position": 2,
                  "item": { "id": "i2", "kind": "tool_call", "text": "ignore-tool" }
                },
                {
                  "sessionId": "sess-1",
                  "turnId": "t1",
                  "position": 3,
                  "item": { "id": "i3", "kind": "assistant_message", "text": "안녕하세요! 무엇을 도와드릴까요?" },
                  "createdAt": "2026-11-30T02:40:05Z"
                },
                {
                  "sessionId": "sess-1",
                  "turnId": "t2",
                  "position": 4,
                  "item": { "id": "i4", "kind": "error", "error": { "message": "시간 초과" } }
                }
              ]
            }
        """.trimIndent()
        val detailDto = json.decodeFromString(SessionDetailResponseDto.serializer(), rawDetail)
        var capturedRequest: SendMessageRequestDto? = null
        val api = object : StubApiService() {
            override suspend fun getSessionDetail(sessionId: String): Response<SessionDetailResponseDto> {
                assertEquals("sess-1", sessionId)
                return Response.success(detailDto)
            }

            override suspend fun sendSessionMessage(
                sessionId: String,
                request: SendMessageRequestDto,
            ): Response<SendMessageResponseDto> {
                assertEquals("sess-1", sessionId)
                capturedRequest = request
                return Response.success(SendMessageResponseDto(status = "running"))
            }
        }

        val standardRepo = ProjectSessionRepositoryImpl(FakeHostRepo("mobile:standard"), api)
        val detail = standardRepo.loadSession("sess-1").getOrThrow()
        assertEquals("하잉", detail.session.title)
        assertEquals(3, detail.messages.size)
        assertEquals(BotChatRole.USER, detail.messages[0].role)
        assertEquals("하잉", detail.messages[0].content)
        assertEquals(BotChatRole.ASSISTANT, detail.messages[1].role)
        assertEquals("안녕하세요! 무엇을 도와드릴까요?", detail.messages[1].content)
        assertEquals(BotChatRole.SYSTEM, detail.messages[2].role)
        assertTrue(detail.messages[2].isError)
        assertEquals("시간 초과", detail.messages[2].content)

        val status = standardRepo.sendMessage("sess-1", "  계속 진행해줘  ").getOrThrow()
        assertEquals("running", status)
        assertEquals("계속 진행해줘", capturedRequest?.input?.text)
        assertEquals("queue", capturedRequest?.whenBusy)

        val readonlyRepo = ProjectSessionRepositoryImpl(FakeHostRepo("mobile:readonly"), api)
        val readonlyResult = readonlyRepo.sendMessage("sess-1", "test")
        assertTrue(readonlyResult.isFailure)
        assertFalse(readonlyResult.exceptionOrNull()?.message.isNullOrBlank())
    }

    @Test
    fun mapRegisteredProjectsUsesPurposeAndProjectFallbackTitle() {
        val projects = listOf(ProjectDto(id = "p1", name = "", path = "/tmp/my-repo"))
        val sessions = listOf(
            SessionDto(id = "s1", projectId = "p1", title = null, purpose = "버그 조사"),
            SessionDto(id = "s2", projectId = "p1", title = null, purpose = null),
        )
        val mapped = DeskMappers.mapRegisteredProjects(projects, sessions)
        assertEquals(1, mapped.size)
        assertEquals("my-repo", mapped[0].name)
        assertEquals(setOf("버그 조사", "my-repo 대화"), mapped[0].sessions.map { it.title }.toSet())
    }

    @Test
    fun sessionStatesUseNeutralLabelsAndOnlyLinkAfCardStatesWhenAfRunMatches() {
        val projects = listOf(ProjectDto(id = "p1", name = "desk", path = "/tmp/desk"))
        val sessions = listOf(
            SessionDto(id = "s-done", projectId = "p1", title = "완료 대화", status = "completed"),
            SessionDto(id = "s-stop", projectId = "p1", title = "중단 대화", status = "stopped"),
            SessionDto(id = "s-fail", projectId = "p1", title = "오류 대화", status = "failed"),
            SessionDto(id = "s-linked", projectId = "p1", title = "연결 대화", status = "completed", afRun = "run_42"),
        )
        val af = AfStateDto(
            projects = listOf(
                AfProjectStateDto(
                    id = "p1",
                    runs = listOf(AfRunDto(run = "run_42", project = "p1", cardState = "PR_OPEN")),
                ),
            ),
        )
        val mapped = DeskMappers.mapRegisteredProjects(projects, sessions, af)
        val byId = mapped.single().sessions.associateBy { it.sessionId }

        assertEquals("완료", byId.getValue("s-done").statusLabelKo)
        assertEquals(StatusTone.DONE, byId.getValue("s-done").statusTone)
        assertNull(byId.getValue("s-done").linkedCardState)

        assertEquals("중단", byId.getValue("s-stop").statusLabelKo)
        assertEquals(StatusTone.IDLE, byId.getValue("s-stop").statusTone)
        assertNull(byId.getValue("s-stop").linkedCardState)

        assertEquals("오류", byId.getValue("s-fail").statusLabelKo)
        assertEquals(StatusTone.FAILED, byId.getValue("s-fail").statusTone)
        assertNull(byId.getValue("s-fail").linkedCardState)

        assertEquals("완료", byId.getValue("s-linked").statusLabelKo)
        assertEquals(CardState.PR_OPEN, byId.getValue("s-linked").linkedCardState)
    }

    @Test
    fun mapsAttachmentOnlySessionMessagesWithReadableLabels() {
        val rawDetail = """
            {
              "session": { "id": "sess-att", "projectId": "p1", "title": "첨부", "status": "idle" },
              "items": [
                {
                  "sessionId": "sess-att",
                  "turnId": "t1",
                  "position": 1,
                  "item": {
                    "id": "m1",
                    "kind": "user_message",
                    "input": {
                      "text": "",
                      "attachments": [{ "name": "trace.log", "kind": "file" }]
                    }
                  }
                },
                {
                  "sessionId": "sess-att",
                  "turnId": "t1",
                  "position": 2,
                  "item": {
                    "id": "m2",
                    "kind": "user_message",
                    "input": {
                      "text": "   ",
                      "attachments": [{}, {}]
                    }
                  }
                },
                {
                  "sessionId": "sess-att",
                  "turnId": "t1",
                  "position": 3,
                  "item": {
                    "id": "m3",
                    "kind": "user_message",
                    "input": {
                      "text": "확인해줘",
                      "attachments": [{ "path": "/tmp/logs/crash.txt" }]
                    }
                  }
                },
                {
                  "sessionId": "sess-att",
                  "turnId": "t1",
                  "position": 4,
                  "item": {
                    "id": "m4",
                    "kind": "assistant_message",
                    "text": "",
                    "attachments": [{ "filename": "patch.diff" }]
                  }
                },
                {
                  "sessionId": "sess-att",
                  "turnId": "t1",
                  "position": 5,
                  "item": {
                    "id": "m5",
                    "kind": "user_message",
                    "input": { "text": "   ", "attachments": [] }
                  }
                }
              ]
            }
        """.trimIndent()
        val detailDto = json.decodeFromString(SessionDetailResponseDto.serializer(), rawDetail)
        val mapped = DeskMappers.mapSessionDetail(detailDto, "sess-att")

        assertEquals(4, mapped.messages.size)
        assertEquals("첨부 파일: trace.log", mapped.messages[0].content)
        assertEquals("첨부 파일 2개", mapped.messages[1].content)
        assertEquals("확인해줘\n\n첨부 파일: crash.txt", mapped.messages[2].content)
        assertEquals(BotChatRole.ASSISTANT, mapped.messages[3].role)
        assertEquals("첨부 파일: patch.diff", mapped.messages[3].content)
    }

    @Test
    fun recentLoginCannotFollowAHostSwitchBeforeDispatch() = runTest {
        MockWebServer().use { other ->
            val hosts = FakeHostRepo("mobile:standard")
            val host = requireNotNull(hosts.activeProfile.value)
            val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
            val next = host.copy(id = "other", baseUrl = other.url("/").toString().trimEnd('/'))
            val client = OkHttpClient.Builder()
                .addInterceptor { chain ->
                    val request = chain.request()
                    assertEquals("/api/sessions/recent/snapshot", request.url.encodedPath)
                    assertEquals("turns=1&countEarlier=false", request.url.encodedQuery)
                    assertTrue(request.tag(HostBinding::class.java) === registry.snapshot()?.binding)
                    hosts.activeProfile.value = next
                    registry.update(next.baseUrl, null, next.id, next.pairedAtEpochMs)
                    chain.proceed(request)
                }
                .addInterceptor(DynamicHostInterceptor(registry))
                .build()
            val api = NetworkModule.provideApiService(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = QuickInstructionRepositoryImpl(hosts, api, registry)
            val session = DeskMappers.mapProjectSession(SessionDto(id = "recent", projectId = "p1"))
            val failure = repo.recentSessionLogin(host, session).exceptionOrNull()
            assertEquals(DynamicHostInterceptor.HOST_BINDING_CHANGED_MESSAGE, failure?.message)
            assertEquals(next, hosts.activeProfile.value)
            assertEquals(0, other.requestCount)
        }
    }

    @Test
    fun materialSuggestionRequiresBothProjectIdsAndTheOriginalPairing() = runTest {
        val hosts = FakeHostRepo("mobile:standard")
        val host = requireNotNull(hosts.activeProfile.value)
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
        var item = ProjectMaterialKindDto("project", "code", "변경 기록", "최근 변경 요약")
        var responseProject = "project"
        var replaceBinding = false
        val api = object : StubApiService() {
            override suspend fun getRecentProjectMaterialKind(projectId: String, binding: HostBinding): Response<ProjectMaterialKindsDto> {
                assertEquals("project", projectId)
                assertTrue(registry.snapshot()?.binding === binding)
                if (replaceBinding) registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs + 1)
                return Response.success(ProjectMaterialKindsDto(responseProject, listOf(item)))
            }
        }
        val repo = QuickInstructionRepositoryImpl(hosts, api, registry)
        suspend fun readKind() = repo.recentProjectMaterial(host, "project").getOrThrow()?.kind
        val current = repo.recentProjectMaterial(host, "project").getOrThrow()
        assertEquals("변경 기록", current?.title)
        assertEquals("최근 변경 요약", current?.excerpt)
        assertEquals("code", readKind())
        responseProject = "other"
        assertNull(readKind())
        responseProject = "project"
        item = item.copy(projectId = "other")
        assertNull(readKind())
        item = item.copy(projectId = "project")
        replaceBinding = true
        assertNull(readKind())
    }

    @Test
    fun materialSuggestionClearsOnEmptyOrAuthOrMissingAndFailsOnTransientError() = runTest {
        val hosts = FakeHostRepo("mobile:standard")
        val host = requireNotNull(hosts.activeProfile.value)
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
        var nextResponse: () -> Response<ProjectMaterialKindsDto> = {
            Response.success(ProjectMaterialKindsDto("project", emptyList()))
        }
        val api = object : StubApiService() {
            override suspend fun getRecentProjectMaterialKind(projectId: String, binding: HostBinding): Response<ProjectMaterialKindsDto> =
                nextResponse()
        }
        val repo = QuickInstructionRepositoryImpl(hosts, api, registry)

        val empty = repo.recentProjectMaterial(host, "project")
        assertTrue(empty.isSuccess)
        assertNull(empty.getOrNull())

        for (status in listOf(401, 403, 404, 410)) {
            nextResponse = { Response.error(status, "".toResponseBody()) }
            val result = repo.recentProjectMaterial(host, "project")
            assertTrue("HTTP $status must clear cache", result.isSuccess)
            assertNull(result.getOrNull())
        }

        for (status in listOf(500, 503)) {
            nextResponse = { Response.error(status, "".toResponseBody()) }
            val result = repo.recentProjectMaterial(host, "project")
            assertTrue("HTTP $status must preserve cache", result.isFailure)
        }

        nextResponse = { throw IOException("network down") }
        assertTrue(repo.recentProjectMaterial(host, "project").isFailure)
    }

    @Test
    fun recentLoginChecksTheLastErrorOnlyAndNeverLoadsTheBoard() = runTest {
        val hosts = FakeHostRepo("mobile:standard")
        val host = requireNotNull(hosts.activeProfile.value)
        val session = SessionDto(id = "recent", projectId = "p1", status = "idle", afRun = "run-1")
        val expected = DeskMappers.mapProjectSession(session)
        val error = SessionItemDto(
            sessionId = "recent",
            position = 1,
            item = json.parseToJsonElement(
                """{"kind":"error","error":{"code":"auth_required","message":"OAuth session expired: private"}}""",
            ),
        )
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, null, host.id, host.pairedAtEpochMs) }
        var response = SessionDetailResponseDto(session, listOf(error))
        var rePair = false
        var reads = 0
        var snapshots = 0
        val api = object : StubApiService() {
            override suspend fun getRecentSessionTurn(sessionId: String, binding: HostBinding): Response<SessionDetailResponseDto> {
                reads++
                if (rePair) registry.update(host.baseUrl, null, host.id, host.pairedAtEpochMs + 1)
                return Response.success(response)
            }
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                snapshots++
                return Response.success(SnapshotResponseDto())
            }
        }
        val repo = QuickInstructionRepositoryImpl(hosts, api, registry)
        suspend fun checkLogin() = repo.recentSessionLogin(host, expected).getOrThrow()
        assertEquals(RecentSessionLogin.EXPIRED, checkLogin())
        assertEquals(1, reads)
        response = response.copy(items = listOf(error.copy(item = json.parseToJsonElement(
            """{"kind":"error","error":{"code":"auth_required","message":"로그인이 필요합니다"}}""",
        ))))
        assertEquals(RecentSessionLogin.REQUIRED, checkLogin())
        val ambiguous = listOf(
            "token has not expired",
            "인증이 만료되지 않았습니다",
            "인증이 만료되었거나 로그인이 필요합니다",
            "Your session may have expired.",
            "세션이 곧 만료됩니다.",
            "이용권이 만료되었습니다.",
        )
        val expired = listOf(
            "로그인 세션이 만료되었습니다.",
            "Your session has expired.",
            "Expired token",
            "Failed to authenticate: OAuth session expired and could not be refreshed",
        )
        for (reason in ambiguous + expired) {
            response = response.copy(items = listOf(error.copy(item = json.parseToJsonElement(
                """{"kind":"error","error":{"code":"auth_required","message":"인증이 필요합니다: $reason"}}""",
            ))))
            val expectedLogin = if (reason in expired) RecentSessionLogin.EXPIRED else RecentSessionLogin.REQUIRED
            assertEquals(reason, expectedLogin, checkLogin())
        }
        response = response.copy(items = listOf(error.copy(item = json.parseToJsonElement(
            """{"kind":"error","error":{"code":"tool_failed","message":"로그인 화면 테스트 오류"}}""",
        ))))
        assertNull(checkLogin())
        val success = error.copy(position = 2, item = json.parseToJsonElement("""{"kind":"assistant_message","text":"완료"}"""))
        response = response.copy(items = listOf(success, error))
        assertNull(checkLogin())
        response = response.copy(session = session.copy(projectId = "other"), items = listOf(error))
        assertNull(checkLogin())
        response = SessionDetailResponseDto(session, listOf(error))
        rePair = true
        assertNull(checkLogin())
        hosts.activeProfile.value = host.copy(id = "new-host")
        assertNull(checkLogin())
        assertEquals(6 + ambiguous.size + expired.size, reads)
        assertEquals(0, snapshots)
    }

    @Test
    fun loadSessionResolvesLinkedCardStateFromSnapshotAndFallsBackWhenSnapshotFails() = runTest {
        val rawDetail = """
            {
              "session": {
                "id": "sess-af",
                "projectId": "p1",
                "title": "런 연동",
                "status": "running",
                "afRun": "run_42"
              },
              "items": []
            }
        """.trimIndent()
        val detailDto = json.decodeFromString(SessionDetailResponseDto.serializer(), rawDetail)
        var snapshotCardState = "WORKING"
        var failSnapshot = false
        val api = object : StubApiService() {
            override suspend fun getSessionDetail(sessionId: String): Response<SessionDetailResponseDto> =
                Response.success(detailDto)

            override suspend fun getSnapshot(): Response<SnapshotResponseDto> {
                if (failSnapshot) {
                    throw IllegalStateException("snapshot unavailable")
                }
                return Response.success(
                    SnapshotResponseDto(
                        af = AfStateDto(
                            projects = listOf(
                                AfProjectStateDto(
                                    id = "p1",
                                    runs = listOf(
                                        AfRunDto(run = "run_42", project = "p1", cardState = snapshotCardState),
                                    ),
                                ),
                            ),
                        ),
                    ),
                )
            }
        }

        val repo = ProjectSessionRepositoryImpl(FakeHostRepo("mobile:standard"), api)
        val initial = repo.loadSession("sess-af").getOrThrow()
        assertTrue(initial.hasResolvedCardState)
        assertEquals(CardState.WORKING, initial.session.linkedCardState)

        snapshotCardState = "PR_OPEN"
        val updated = repo.loadSession("sess-af").getOrThrow()
        assertTrue(updated.hasResolvedCardState)
        assertEquals(CardState.PR_OPEN, updated.session.linkedCardState)

        failSnapshot = true
        val fallback = repo.loadSession("sess-af").getOrThrow()
        assertFalse(fallback.hasResolvedCardState)
        assertNull(fallback.session.linkedCardState)
    }

    @Test
    fun loadSessionResolvesCardStateFromTopLevelAfRunsOnly() = runTest {
        val rawDetail = """
            {
              "session": {
                "id": "sess-af-top",
                "projectId": "p1",
                "title": "상위 런 연동",
                "status": "completed",
                "afRun": "run_99"
              },
              "items": []
            }
        """.trimIndent()
        val rawSnapshot = """
            {
              "seq": 50,
              "projects": [
                {
                  "id": "p1",
                  "name": "desk",
                  "path": "/tmp/desk"
                }
              ],
              "sessions": [
                {
                  "id": "sess-af-top",
                  "projectId": "p1",
                  "title": "상위 런 연동",
                  "status": "completed",
                  "afRun": "run_99"
                }
              ],
              "af": {
                "projects": [],
                "runs": [
                  {
                    "run": "run_99",
                    "project": "p1",
                    "card_state": "PR_OPEN"
                  }
                ]
              }
            }
        """.trimIndent()
        val detailDto = json.decodeFromString(SessionDetailResponseDto.serializer(), rawDetail)
        val snapshotDto = json.decodeFromString(SnapshotResponseDto.serializer(), rawSnapshot)
        val api = object : StubApiService() {
            override suspend fun getSessionDetail(sessionId: String): Response<SessionDetailResponseDto> =
                Response.success(detailDto)

            override suspend fun getSnapshot(): Response<SnapshotResponseDto> =
                Response.success(snapshotDto)
        }

        val repo = ProjectSessionRepositoryImpl(FakeHostRepo("mobile:standard"), api)
        val loaded = repo.loadSession("sess-af-top").getOrThrow()
        assertTrue(loaded.hasResolvedCardState)
        assertEquals(CardState.PR_OPEN, loaded.session.linkedCardState)

        val mappedProjects = DeskMappers.mapRegisteredProjects(
            projects = snapshotDto.projects,
            sessions = snapshotDto.sessions,
            af = snapshotDto.af,
        )
        assertEquals(CardState.PR_OPEN, mappedProjects.single().sessions.single().linkedCardState)
    }

    @Test
    fun mapsLivePosition32And33WithFileEvidenceAndSurvivesMalformedItemFields() = runTest {
        val rawDetail = """
            {
              "session": {
                "id": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                "projectId": "299774561c21",
                "title": "하잉",
                "status": "idle",
                "role": "pm",
                "provider": "claude",
                "model": "claude-opus-5-5",
                "updatedAt": "2026-12-03T11:49:41.265127+00:00"
              },
              "items": [
                {
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "threadId": "9b6e4b37-7d12-49cc-afab-f8a5046990ef",
                  "turnId": "2da0367c-ec44-4913-9bfd-04f08a111df4",
                  "position": 31,
                  "item": {
                    "id": "795ac61c-46d9-4c10-8350-7af7b6aaa9e1",
                    "kind": "error",
                    "status": "failed",
                    "error": { "code": "turn_timeout", "message": "Turn timed out after 600s", "recoverable": true },
                    "fileEvidence": { "files": [{ "action": "read", "path": "/tmp/a.tsx", "state": "read" }], "truncated": false }
                  },
                  "createdAt": "2026-12-02T09:09:30.645525+00:00"
                },
                {
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "threadId": "9b6e4b37-7d12-49cc-afab-f8a5046990ef",
                  "turnId": "malformed-turn",
                  "position": 31,
                  "item": {
                    "id": "malformed-id",
                    "kind": "assistant_message",
                    "text": { "unexpected": true },
                    "content": [{ "type": "text", "text": "ignored-block" }]
                  }
                },
                {
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "threadId": "9b6e4b37-7d12-49cc-afab-f8a5046990ef",
                  "turnId": "dup-turn-1",
                  "position": 31,
                  "item": {
                    "id": "dup-id",
                    "kind": "assistant_message",
                    "output": { "text": "첫 중복 항목" }
                  },
                  "createdAt": "2026-12-03T11:47:00.000000+00:00"
                },
                {
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "threadId": "9b6e4b37-7d12-49cc-afab-f8a5046990ef",
                  "turnId": "dup-turn-2",
                  "position": 31,
                  "item": {
                    "id": "dup-id",
                    "kind": "assistant_message",
                    "text": "둘째 중복 항목"
                  },
                  "createdAt": "2026-12-03T11:47:01.000000+00:00"
                },
                {
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "threadId": "9b6e4b37-7d12-49cc-afab-f8a5046990ef",
                  "turnId": "72e5c2a4-f419-496c-8d53-ae80babd4c03",
                  "position": 32,
                  "item": {
                    "id": "655d8bfc-167d-4bac-b6ac-bb60026b6307",
                    "input": { "attachments": [], "text": "아" },
                    "kind": "user_message",
                    "status": "completed"
                  },
                  "createdAt": "2026-12-03T11:48:08.529698+00:00"
                },
                {
                  "sessionId": "ff9e4068-5639-4b2b-91d9-12c9cad17a65",
                  "threadId": "9b6e4b37-7d12-49cc-afab-f8a5046990ef",
                  "turnId": "72e5c2a4-f419-496c-8d53-ae80babd4c03",
                  "position": 33,
                  "item": {
                    "fileEvidence": {
                      "files": [
                        { "action": "read", "patchTruncated": false, "path": "/repo/MarkdownText.swift", "state": "read" }
                      ],
                      "truncated": false
                    },
                    "id": "4628b85a-1c3d-417e-a422-902c72c2bdf2",
                    "kind": "assistant_message",
                    "status": "completed",
                    "text": "**아니요, 아직 완료가 아니에요.**\n\n- **마크다운 표시:** 정상 반영"
                  },
                  "createdAt": "2026-12-03T11:49:41.265127+00:00"
                }
              ]
            }
        """.trimIndent()

        val detailDto = json.decodeFromString(SessionDetailResponseDto.serializer(), rawDetail)
        val detail = DeskMappers.mapSessionDetail(detailDto, "ff9e4068-5639-4b2b-91d9-12c9cad17a65")

        assertEquals("idle", detail.session.status)
        assertFalse(detail.session.isActiveTurn)
        assertEquals(5, detail.messages.size)
        assertEquals(5, detail.messages.map { it.messageId }.toSet().size)
        assertEquals("정해진 시간 안에 끝나지 않아 멈췄습니다.", detail.messages[0].content)
        assertTrue(detail.messages[0].isError)
        assertEquals("dup-id", detail.messages[1].messageId)
        assertEquals("첫 중복 항목", detail.messages[1].content)
        assertTrue(detail.messages[2].messageId.startsWith("dup-id#"))
        assertEquals("둘째 중복 항목", detail.messages[2].content)
        assertEquals("아", detail.messages[3].content)
        assertEquals(BotChatRole.USER, detail.messages[3].role)
        assertEquals("4628b85a-1c3d-417e-a422-902c72c2bdf2", detail.messages[4].messageId)
        assertEquals(BotChatRole.ASSISTANT, detail.messages[4].role)
        assertTrue(detail.messages[4].content.startsWith("**아니요, 아직 완료가 아니에요.**"))
    }

    @Test
    fun interruptSessionDispatchesForOwnerAndRefusesReadonly() = runTest {
        var interruptedId: String? = null
        val api = object : StubApiService() {
            override suspend fun interruptSession(
                sessionId: String,
                body: com.agentflow.mobile.core.network.dto.EmptyJsonBodyDto,
            ): Response<SendMessageResponseDto> {
                interruptedId = sessionId
                return Response.success(SendMessageResponseDto(status = "interrupted"))
            }
        }

        val ownerRepo = ProjectSessionRepositoryImpl(FakeHostRepo("mobile:standard"), api)
        assertEquals("interrupted", ownerRepo.interruptSession("ff9e4068").getOrThrow())
        assertEquals("ff9e4068", interruptedId)

        val readonlyRepo = ProjectSessionRepositoryImpl(FakeHostRepo("mobile:readonly"), api)
        assertTrue(readonlyRepo.interruptSession("ff9e4068").isFailure)
    }

    @Test
    fun mappersPreserveSideChatMetadataAndSeparateQueuedTurns() {
        val projects = listOf(
            ProjectDto(id = "p1", name = "Main", path = "/tmp/p1"),
        )
        val sessions = listOf(
            SessionDto(id = "s-main", projectId = "p1", title = "일반 대화", status = "idle"),
            SessionDto(
                id = "s-side",
                projectId = "p1",
                title = "곁가지 대화",
                status = "idle",
                forkedFrom = com.agentflow.mobile.core.network.dto.SessionForkedFromDto(
                    sessionId = "s-main",
                    kind = "side_chat",
                ),
            ),
        )
        val mappedProjects = DeskMappers.mapRegisteredProjects(projects, sessions)
        val mappedSessions = mappedProjects.single().sessions
        assertEquals(listOf("s-main", "s-side"), mappedSessions.map { it.sessionId })
        val mappedSide = mappedSessions.first { it.sessionId == "s-side" }
        assertTrue(mappedSide.isSideChat)
        assertEquals("s-main", mappedSide.parentSessionId)
        assertTrue(DeskMappers.mapProjectSession(sessions[1]).isSideChat)

        val json = NetworkModule.provideJson()
        val detailDto = json.decodeFromString(
            SessionDetailResponseDto.serializer(),
            """
            {
              "session": {"id": "s-main", "projectId": "p1", "status": "running"},
              "turns": [
                {"id": "t-done", "sessionId": "s-main", "status": "completed"},
                {"id": "t-queued", "sessionId": "s-main", "status": "queued"},
                {"id": "t-cancelled", "sessionId": "s-main", "status": "cancelled"}
              ],
              "queuedMessages": [
                {"id": "turn-t-queued", "sessionId": "s-main", "input": {"text": "줄 선 질문"}, "sender": "user", "createdAt": "2026-01-01T00:00:00Z"}
              ],
              "items": [
                {"sessionId": "s-main", "turnId": "t-done", "position": 1, "item": {"kind": "user_message", "id": "m1", "input": {"text": "보낸 질문"}}},
                {"sessionId": "s-main", "turnId": "t-queued", "position": 2, "item": {"kind": "user_message", "id": "m2", "input": {"text": "줄 선 질문"}}},
                {"sessionId": "s-main", "turnId": "t-cancelled", "position": 3, "item": {"kind": "user_message", "id": "m3", "input": {"text": "취소된 질문"}}}
              ]
            }
            """.trimIndent(),
        )
        val detail = DeskMappers.mapSessionDetail(detailDto, "s-main")
        assertEquals(listOf("m1", "m3", "m2"), detail.messages.map { it.messageId })
        assertEquals(listOf("turn-t-queued"), detail.queuedMessages.map { it.messageId })
    }

    private class FakeHostRepo(scope: String) : HostConnectionRepository {
        private val profile = HostProfile(
            id = "pair-1",
            displayName = "desk.tail.ts.net",
            baseUrl = "https://desk.tail.ts.net",
            transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
            scope = scope,
            isActive = true,
        )
        override val profiles = MutableStateFlow(listOf(profile))
        override val activeProfile = MutableStateFlow<HostProfile?>(profile)
        override val vpnState = MutableStateFlow(VpnTransportState())
        override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
        override suspend fun switchActiveHost(profileId: String) = profile
        override suspend fun removeProfile(profileId: String) = Unit
        override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String) = Result.success(profile)
        override suspend fun probeHost(baseUrl: String, bearerToken: String?) =
            com.agentflow.mobile.core.model.HostProbeResult(reachable = true)
        override suspend fun activeBearerToken(): String = "tok"
        override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
        override suspend fun previewHost(baseUrl: String) = com.agentflow.mobile.core.model.HostPreview()
    }
}
