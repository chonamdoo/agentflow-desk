package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.SessionDerivedCapabilities
import com.agentflow.mobile.core.model.SessionPromoteGate
import com.agentflow.mobile.core.model.SessionPromoteOutcome
import com.agentflow.mobile.core.model.SessionPromoteRequest
import com.agentflow.mobile.core.model.SessionPromoteTarget
import com.agentflow.mobile.core.model.SessionRestoreGate
import com.agentflow.mobile.core.model.SessionRestoreOutcome
import com.agentflow.mobile.core.model.SessionRestoreRequest
import com.agentflow.mobile.core.network.api.SessionCheckpointDto
import com.agentflow.mobile.core.network.api.SessionPromoteResponseDto
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.CapabilitiesSnapshotDto
import com.agentflow.mobile.core.network.dto.CapabilityEntryDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.core.network.dto.SessionForkedFromDto
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.domain.repository.SessionExpiry
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class SessionDerivedActionsTest {
    @get:Rule val folder = TemporaryFolder()
    private val hosts = FakeHostRepository()
    private val host = requireNotNull(hosts.activeProfile.value).copy(pairedAtEpochMs = 10L)
    private val notes by lazy { WorkspaceNotes(folder.root, { it }, { it }) }

    private fun codingSession(
        status: String = "idle",
        autonomy: String? = "supervised",
        effectiveAutonomy: String? = "supervised",
        archivedAt: String? = null,
        afRun: String? = null,
        forkKind: String? = null,
        sessionMode: String? = null,
        worktreeRemovedAt: String? = null,
    ) = ProjectSessionSummary(
        sessionId = "s1",
        projectId = "p1",
        title = "작업",
        status = status,
        autonomy = autonomy,
        effectiveAutonomy = effectiveAutonomy,
        archivedAt = archivedAt,
        afRun = afRun,
        forkKind = forkKind,
        sessionMode = sessionMode,
        worktreeRemovedAt = worktreeRemovedAt,
    )

    @Test
    fun restoreAndPromoteGatesBlockEveryUnsafeCondition() {
        val fullCaps = SessionDerivedCapabilities(supportsCheckpoints = true, supportsPromote = true)
        val noCaps = SessionDerivedCapabilities(supportsCheckpoints = false, supportsPromote = false)
        assertNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession()))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, true, codingSession()))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_READONLY.wire, fullCaps, false, codingSession()))
        assertNotNull(SessionRestoreGate.blockReasonKo("unknown", fullCaps, false, codingSession()))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, noCaps, false, codingSession()))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, null))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(status = "running")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(status = "waiting")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(archivedAt = "2026-12-01T00:00:00Z")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(effectiveAutonomy = "read_only")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(autonomy = "read_only")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(afRun = "run-1")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession().copy(sessionId = "af:run-1")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(forkKind = "side_chat")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(forkKind = "review")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(sessionMode = "ideation")))
        assertNotNull(SessionRestoreGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(worktreeRemovedAt = "2026-12-01T00:00:00Z")))

        val everyday = codingSession(sessionMode = "general").copy(projectId = "")
        assertTrue(everyday.isEverydayMode)
        assertNull(SessionPromoteGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, everyday))
        assertNotNull(SessionPromoteGate.blockReasonKo(MobileScope.MOBILE_READONLY.wire, fullCaps, false, everyday))
        assertNotNull(SessionPromoteGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, noCaps, false, everyday))
        assertNotNull(SessionPromoteGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, codingSession(sessionMode = "code")))
        assertNotNull(SessionPromoteGate.blockReasonKo(MobileScope.MOBILE_STANDARD.wire, fullCaps, false, everyday.copy(archivedAt = "2026-12-01T00:00:00Z")))

        assertEquals("파일 2개를 되돌렸어요 (기록 저장은 실패했어요)", SessionRestoreGate.successMessageKo(SessionRestoreOutcome(1, listOf("a"), listOf("b"), true)))
        assertEquals("노트를 저장했어요: memo.md", SessionPromoteGate.successMessageKo(SessionPromoteOutcome(SessionPromoteTarget.NOTE, fileName = "memo.md", path = "/tmp/memo.md")).first)
        assertFalse(SessionRestoreRequest(turnId = "t1", index = 0).isValid)
        assertTrue(SessionRestoreRequest.forIndex(0).isValid)
        assertTrue(SessionRestoreRequest.forTurn("t1").isValid)
    }

    @Test
    fun mapperPinsCheckpointsAndFiltersEverydaySessions() {
        val caps = com.agentflow.mobile.data.mapper.SessionDerivedActionMapper.mapCapabilities(
            CapabilitiesSnapshotDto(
                schema = 1,
                items = mapOf(
                    "sessions.checkpoints" to CapabilityEntryDto(state = "available"),
                    "sessions.promote" to CapabilityEntryDto(state = "unavailable"),
                ),
            ),
        )
        assertTrue(caps.supportsCheckpoints)
        assertFalse(caps.supportsPromote)

        val mapped = com.agentflow.mobile.data.mapper.SessionDerivedActionMapper.mapCheckpoints(
            "s1",
            listOf(
                SessionCheckpointDto(sessionId = "s2", index = 0, ref = "r0", commit = "aaaaaaa"),
                SessionCheckpointDto(sessionId = "s1", index = 2, ref = "r2", commit = "ccccccc"),
                SessionCheckpointDto(sessionId = "s1", index = 1, ref = "r1", commit = "bbbbbbb"),
                SessionCheckpointDto(sessionId = "s1", index = -1, ref = "bad", commit = "ddddddd"),
            ),
        )
        assertEquals(listOf(1, 2), mapped.map { it.index })
        assertTrue(mapped.all { it.sessionId == "s1" })

        val everyday = com.agentflow.mobile.data.mapper.SessionDerivedActionMapper.mapEverydaySessions(
            listOf(
                SessionDto(id = "e1", title = "older", sessionMode = "ideation", updatedAt = "2026-12-01T00:00:00Z"),
                SessionDto(id = "e2", title = "newer", sessionMode = "doc", updatedAt = "2026-12-02T00:00:00Z"),
                SessionDto(id = "p1", projectId = "proj", sessionMode = "general"),
                SessionDto(id = "c1", sessionMode = "code"),
                SessionDto(id = "a1", sessionMode = "general", archivedAt = "2026-12-01T00:00:00Z"),
                SessionDto(id = "sc1", sessionMode = "general", forkedFrom = SessionForkedFromDto(kind = "side_chat")),
                SessionDto(id = "af:1", sessionMode = "general"),
                SessionDto(id = "ar1", sessionMode = "general", afRun = "run-1"),
                SessionDto(id = "pm1", sessionMode = "general", role = "pm"),
            ),
        )
        assertEquals(listOf("e2", "e1"), everyday.map { it.sessionId })

        assertNull(
            com.agentflow.mobile.data.mapper.SessionDerivedActionMapper.mapPromoteOutcome(
                SessionPromoteTarget.NOTE,
                SessionPromoteResponseDto(target = "note", fileName = "x.md", path = ""),
            ),
        )
    }

    @Test
    fun repositorySendsExactPayloadsAndMapsErrorsAndReadOnlyBlocks() = runBlocking {
        MockWebServer().use { server ->
            val current = host.copy(baseUrl = server.url("/").toString().trimEnd('/'))
            hosts.activeProfile.value = current
            val registry = ActiveHostRegistry().apply { update(current.baseUrl, null, current.id, current.pairedAtEpochMs) }
            val client = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
            val api = NetworkModule.provideWorkspaceApi(NetworkModule.provideRetrofit(client, NetworkModule.provideJson()))
            val repo = WorkspaceRepository(hosts, registry, api, SessionExpiry()) { notes }

            server.enqueue(
                MockResponse().setBody(
                    """
                    {
                      "checkpoints": [
                        {"sessionId":"s1","index":0,"ref":"refs/codeden/checkpoints/s1/0","commit":"11111112222222","turnId":"t0","createdAt":"2026-12-01T00:00:00Z"},
                        {"sessionId":"foreign","index":1,"ref":"refs/codeden/checkpoints/foreign/1","commit":"99999998888888"}
                      ]
                    }
                    """.trimIndent(),
                ),
            )
            val list = repo.sessionCheckpoints(current, "s1").getOrThrow()
            assertEquals("/api/sessions/s1/checkpoints", server.takeRequest().path)
            assertEquals(1, list.size)
            assertEquals("s1", list.single().sessionId)

            server.enqueue(MockResponse().setBody("""{"index":0,"restored":["a.txt"],"deleted":[],"lessonCaptureFailed":false}"""))
            val outcome = repo.restoreSessionFiles(current, "s1", SessionRestoreRequest.forIndex(0)).getOrThrow()
            val restoreReq = server.takeRequest()
            assertEquals("POST /api/sessions/s1/restore", "${restoreReq.method} ${restoreReq.path}")
            val bodyJson = Json.parseToJsonElement(restoreReq.body.readUtf8()).jsonObject
            assertTrue("index" in bodyJson && "turnId" !in bodyJson && "paths" !in bodyJson)
            assertEquals(1, outcome.changedCount)

            server.enqueue(MockResponse().setResponseCode(409).setBody("""{"error":{"code":"turn_running","message":"busy"}}"""))
            val conflict = repo.restoreSessionFiles(current, "s1", SessionRestoreRequest.forIndex(0))
            assertTrue(conflict.isFailure)
            assertEquals("답변이 진행 중이에요. 멈추거나 끝난 뒤에 되돌리세요.", conflict.exceptionOrNull()?.message)
            server.takeRequest()

            server.enqueue(MockResponse().setBody("""{"target":"note","fileName":"idea.md","path":"/tmp/notes/idea.md","markdown":"# Idea"}"""))
            val promoted = repo.promoteSession(current, "e1", SessionPromoteRequest(SessionPromoteTarget.NOTE)).getOrThrow()
            val promoteReq = server.takeRequest()
            assertEquals("POST /api/sessions/e1/promote", "${promoteReq.method} ${promoteReq.path}")
            assertEquals("""{"target":"note"}""", promoteReq.body.readUtf8())
            assertEquals("idea.md", promoted.fileName)

            server.enqueue(MockResponse().setResponseCode(500).setBody("""{"error":{"code":"db_error","message":"boom"}}"""))
            val listErr = repo.sessionCheckpoints(current, "s1")
            assertTrue(listErr.isFailure)
            assertEquals("체크포인트 목록을 불러오지 못했습니다: boom", listErr.exceptionOrNull()?.message)
            server.takeRequest()

            server.enqueue(MockResponse().setResponseCode(403).setBody(""))
            val list403 = repo.sessionCheckpoints(current, "s1")
            assertTrue(list403.isFailure)
            assertEquals("보기 전용 연결에서는 체크포인트 목록을 볼 수 없어요.", list403.exceptionOrNull()?.message)
            server.takeRequest()

            server.enqueue(MockResponse().setResponseCode(403).setBody("forbidden"))
            val restore403 = repo.restoreSessionFiles(current, "s1", SessionRestoreRequest.forIndex(0))
            assertTrue(restore403.isFailure)
            assertEquals("보기 전용 연결에서는 파일을 되돌릴 수 없어요.", restore403.exceptionOrNull()?.message)
            server.takeRequest()

            server.enqueue(MockResponse().setResponseCode(403).setBody(""))
            val promote403 = repo.promoteSession(current, "e1", SessionPromoteRequest(SessionPromoteTarget.NOTE))
            assertTrue(promote403.isFailure)
            assertEquals("보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요.", promote403.exceptionOrNull()?.message)
            server.takeRequest()

            val reader = current.copy(scope = MobileScope.MOBILE_READONLY.wire)
            hosts.activeProfile.value = reader
            assertTrue(repo.restoreSessionFiles(reader, "s1", SessionRestoreRequest.forIndex(0)).isFailure)
            assertTrue(repo.promoteSession(reader, "e1", SessionPromoteRequest(SessionPromoteTarget.NOTE)).isFailure)
            assertEquals(8, server.requestCount)
        }
    }
}
