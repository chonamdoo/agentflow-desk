package com.agentflow.mobile.data.mapper

import com.agentflow.mobile.core.network.dto.SessionDto
import org.junit.Assert.assertEquals
import org.junit.Test

class ThinkMapperTest {
    private fun session(
        id: String,
        mode: String? = "ideation",
        project: String? = null,
        archivedAt: String? = null,
        title: String? = id,
        provider: String? = "claude",
    ) = SessionDto(
        id = id,
        sessionMode = mode,
        projectId = project,
        archivedAt = archivedAt,
        title = title,
        provider = provider,
        updatedAt = "2026-12-23T01:00:00Z",
    )

    @Test
    fun onlyEverydayConversationsWithoutAProjectAreListedNewestFirst() {
        val rows = ThinkMapper.recent(
            listOf(
                session("general", mode = "general"),
                session("ideation", provider = "local-llm"),
                session("doc", mode = "doc"),
                session("code", mode = "code"),
                session("unknown", mode = "a-mode-from-later"),
                session("none", mode = null),
                session("project", project = "p1"),
                session("archived", archivedAt = "2026-12-22T01:00:00Z"),
            ),
        )

        assertEquals(listOf("doc", "ideation", "general"), rows.map { it.sessionId })
        assertEquals(ThinkMapper.recent(listOf(session("doc"))).single().updatedAtEpochMs, rows.first().updatedAtEpochMs)
    }

    @Test
    fun conversationsOfEveryProviderAreListedTheSameWay() {
        val providers = listOf("claude", "codex", "agy", "local-llm")

        val rows = ThinkMapper.recent(providers.map { session(it, provider = it) })

        assertEquals(providers.reversed(), rows.map { it.sessionId })
    }

    @Test
    fun onlyTheFiveNewestAreKeptAndAnEmptyListStaysEmpty() {
        val six = (1..6).map { session("s$it") }

        assertEquals(listOf("s6", "s5", "s4", "s3", "s2"), ThinkMapper.recent(six).map { it.sessionId })
        assertEquals(emptyList<Any>(), ThinkMapper.recent(emptyList()))
    }

    @Test
    fun aConversationWithoutATitleStillHasAReadableRow() {
        assertEquals("제목 없는 대화", ThinkMapper.recent(listOf(session("s", title = "  "))).single().title)
    }
}
