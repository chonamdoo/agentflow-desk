package com.agentflow.mobile

import com.agentflow.mobile.core.network.dto.InboxItemDto
import com.agentflow.mobile.core.network.dto.ProjectDto
import com.agentflow.mobile.core.network.dto.SessionDto
import com.agentflow.mobile.data.mapper.DeskMappers
import com.agentflow.mobile.ui.screens.ConversationGroup
import com.agentflow.mobile.ui.screens.activeProjectSessions
import com.agentflow.mobile.ui.screens.conversationGroups
import com.agentflow.mobile.ui.screens.recentDrawerSessions
import org.junit.Assert.assertEquals
import org.junit.Test

class TaskSessionListingTest {
    private val pm = SessionDto(id = "s-pm", projectId = "p", title = "봄 모집 준비", role = "pm")
    private val task = SessionDto(id = "s-copy", projectId = "p", title = "모집 문구", purpose = "work_task", parentSessionId = "s-pm")
    private val side = SessionDto(id = "s-side", projectId = "p", title = "옆에서 물음", parentSessionId = "s-pm")

    private fun projectsOf(vararg sessions: SessionDto, workTasksAvailable: Boolean = true) = DeskMappers.mapRegisteredProjects(
        listOf(ProjectDto(id = "p", name = "reading-club")),
        sessions.toList(),
        workTasksAvailable = workTasksAvailable,
    )

    private val projects = projectsOf(pm, side, task)

    private fun listed(vararg sessions: SessionDto, workTasksAvailable: Boolean = true) =
        projectsOf(*sessions, workTasksAvailable = workTasksAvailable).single().activeProjectSessions().map { it.sessionId }.toSet()

    @Test
    fun aTaskConversationIsKeptOutOfEveryConversationList() {
        assertEquals(setOf("s-pm", "s-side"), projects.single().activeProjectSessions().map { it.sessionId }.toSet())
        assertEquals(setOf("s-pm", "s-side"), recentDrawerSessions(projects).map { it.second.sessionId }.toSet())
    }

    @Test
    fun everyProviderIsListedTheSameWay() {
        listOf("claude", "codex", "agy", "local-llm").forEach { provider ->
            assertEquals(
                provider,
                setOf("s-pm", "s-side"),
                listed(pm.copy(provider = provider), side.copy(provider = provider), task.copy(provider = provider)),
            )
        }
    }

    @Test
    fun aTaskConversationCanStillBeFoundBySearch() {
        assertEquals(setOf("s-pm", "s-side", "s-copy"), projects.single().allSessions.map { it.sessionId }.toSet())
    }

    @Test
    fun aRequestFromATaskShowsOnItsPmConversation() {
        val request = DeskMappers.mapNotification(
            InboxItemDto(id = "wreq-1", kind = "question", status = "open", notify = "needs_you", title = "말투를 어떻게 할까요?", sessionId = "s-copy"),
        )

        val rows = conversationGroups(projects, listOf(request)).getValue(ConversationGroup.NEEDS_YOU)

        assertEquals(listOf("s-pm"), rows.map { it.session.sessionId })
        assertEquals("말투를 어떻게 할까요?", rows.single().note)
    }

    @Test
    fun aTaskConversationStaysListedWhenTheServerHasNoTaskList() {
        assertEquals(setOf("s-pm", "s-copy"), listed(pm, task, workTasksAvailable = false))
    }

    @Test
    fun aTaskConversationWithoutAReachablePmConversationStaysListed() {
        assertEquals(setOf("s-pm", "s-copy"), listed(pm, task.copy(parentSessionId = null)))
        assertEquals(setOf("s-copy"), listed(task))
        assertEquals(setOf("s-copy"), listed(pm.copy(status = "archived"), task))
        assertEquals(setOf("s-copy"), listed(pm.copy(archivedAt = "2026-12-23T00:00:00Z"), task))
        assertEquals(setOf("s-pm", "s-copy"), listed(pm.copy(role = "agent"), task))
    }
}
