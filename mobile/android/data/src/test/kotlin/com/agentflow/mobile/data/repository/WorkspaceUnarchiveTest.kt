package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.network.dto.SessionDetailResponseDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.data.mapper.DeskMappers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WorkspaceUnarchiveTest {
    @Test
    fun archivedAtMarksSessionArchivedEvenWhenStatusIsIdle() {
        val archived = DeskMappers.mapProjectSession(
            SessionDto(
                id = "s-arch",
                projectId = "p-1",
                title = "보관 대화",
                status = "idle",
                archivedAt = "2026-12-26T01:02:03.000Z",
            ),
        )
        assertTrue(archived.isArchived)
        assertEquals("2026-12-26T01:02:03.000Z", archived.archivedAt)

        val detail = DeskMappers.mapSessionDetail(
            SessionDetailResponseDto(
                session = SessionDto(
                    id = "s-arch",
                    projectId = "p-1",
                    title = "보관 대화",
                    status = "completed",
                    archivedAt = "2026-12-26T01:02:03.000Z",
                ),
            ),
            "s-arch",
        )
        assertTrue(detail.session.isArchived)

        val active = DeskMappers.mapProjectSession(
            SessionDto(id = "s-open", projectId = "p-1", status = "idle", archivedAt = "   "),
        )
        assertFalse(active.isArchived)
        assertNull(active.archivedAt)
    }

    @Test
    fun unarchiveFailureMessageMapsWorktreeIdentityMismatchAndOtherErrors() {
        assertEquals(
            "작업 폴더가 다른 것으로 바뀌어서 되돌릴 수 없어요.",
            unarchiveFailureMessage(
                409,
                """{"error":{"code":"worktree_identity_mismatch","message":"worktree changed"}}""",
            ),
        )
        assertEquals(
            "다른 충돌 사유",
            unarchiveFailureMessage(
                409,
                """{"error":{"code":"conflict","message":"다른 충돌 사유"}}""",
            ),
        )
        assertEquals(
            "보관을 해제할 수 없어요. 목록을 새로 고치세요.",
            unarchiveFailureMessage(409, ""),
        )
        assertEquals(
            "읽기 전용 기기",
            unarchiveFailureMessage(403, """{"error":{"code":"mobile_readonly","message":"읽기 전용 기기"}}"""),
        )
        assertEquals(
            "보관된 대화를 찾을 수 없어요. 목록을 새로 고치세요.",
            unarchiveFailureMessage(404, null),
        )
        assertEquals(
            "서버 오류",
            unarchiveFailureMessage(500, """{"error":{"code":"internal","message":"서버 오류"}}"""),
        )
        assertEquals(
            "보관을 해제하지 못했어요 (HTTP 500).",
            unarchiveFailureMessage(500, null),
        )
    }
}
