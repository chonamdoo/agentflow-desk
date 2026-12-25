package com.agentflow.mobile.data.repository

import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.dto.SnapshotResponseDto
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import retrofit2.Response

class UnknownInboxValuesTest {
    private fun inboxRow(id: String, kind: String, notify: String, title: String) =
        """{"attempts":1,"automationRunId":null,"body":null,"createdAt":"2026-12-23T01:00:00Z","id":"$id","issue":null,""" +
            """"itemId":null,"kind":"$kind","notify":"$notify","pr":null,"priority":"normal","projectId":null,""" +
            """"requestId":null,"resolution":null,"resolvedAt":null,"sessionId":null,"status":"open","threadId":null,""" +
            """"title":"$title","updatedAt":"2026-12-23T01:00:00Z"}"""

    private fun load(vararg rows: String): DeskSnapshot = runBlocking {
        val body = NetworkModule.provideJson().decodeFromString(
            SnapshotResponseDto.serializer(),
            """{"seq":5,"serverVersion":"9.0.0","generatedAt":"2026-12-23T01:00:00Z","afInboxVersion":1,""" +
                """"inbox":[${rows.joinToString(",")}],""" +
                """"projects":[{"id":"p1","name":"위젯","path":"/work/widget","kind":"local","pinned":false,"archivedAt":null}],""" +
                """"sessions":[{"id":"s1","projectId":"p1","provider":"a-provider-from-later","role":"worker",""" +
                """"status":"idle","title":"위젯 대화","updatedAt":"2026-12-23T01:00:00Z"}],""" +
                """"capabilities":{"schema":1,"items":{}}}""",
        )
        val api = object : StubApiService() {
            override suspend fun getSnapshot(): Response<SnapshotResponseDto> = Response.success(body)
        }
        DeskSnapshotRepositoryImpl(FakeHostRepository(), api).fetchSnapshot().getOrThrow()
    }

    @Test
    fun anUnknownKindAndNotifyStayInTheListWithoutHidingAnythingElse() {
        val snapshot = load(
            inboxRow("new-kind", "a_kind_from_a_newer_server", "a_notify_from_a_newer_server", "처음 보는 종류"),
            inboxRow("known", "question", "needs_you", "배포 질문"),
            inboxRow("failed", "run_failed", "a_notify_from_a_newer_server", "실패한 작업"),
        )

        assertEquals(listOf("new-kind", "known", "failed"), snapshot.notifications.map { it.id })
        val unknown = snapshot.notifications.first()
        assertEquals("처음 보는 종류", unknown.title)
        assertEquals("알림", unknown.kindTag)
        assertEquals(CardState.IDLE, unknown.cardState)
        assertTrue(unknown.isOpen)
        assertFalse(unknown.isError)
        assertEquals(CardState.NEEDS_YOU, snapshot.notifications[1].cardState)
        assertTrue(snapshot.notifications[2].isError)
        assertEquals("위젯", snapshot.projects.single().name)
        assertEquals("위젯 대화", snapshot.projects.single().sessions.single().title)
    }

    @Test
    fun anUnknownRowWithoutATitleIsNamedANotice() {
        val snapshot = load(inboxRow("blank", "a_kind_from_a_newer_server", "a_notify_from_a_newer_server", ""))

        assertEquals("알림", snapshot.notifications.single().title)
    }
}
