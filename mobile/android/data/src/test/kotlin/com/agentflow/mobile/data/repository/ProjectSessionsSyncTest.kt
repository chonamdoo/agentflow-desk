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
import com.agentflow.mobile.core.network.dto.SendMessageRequestDto
import com.agentflow.mobile.core.network.dto.SendMessageResponseDto
import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.runTest
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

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
