package com.agentflow.mobile

import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.ui.screens.openTasksOf
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Test

class ArchiveOpenTasksTest {
    private val sessions = listOf(
        ProjectSessionSummary(sessionId = "s-pm", projectId = "p", title = "대화", status = "idle", role = "pm"),
        ProjectSessionSummary(sessionId = "s-copy", projectId = "p", title = "문구", status = "idle", role = "worker", parentSessionId = "s-pm"),
    )

    private val board = WorkTaskBoard(
        sessionId = "s-pm",
        revision = "1",
        pmAnswerCount = 0,
        tasks = persistentListOf(
            WorkTask(id = "t-copy", title = "문구", status = WorkTaskStatus.RUNNING, sessionId = "s-copy"),
            WorkTask(id = "t-dev", title = "화면", status = WorkTaskStatus.PAUSED, reason = "user"),
            WorkTask(id = "t-old", title = "조사", status = WorkTaskStatus.DONE),
        ),
    )

    @Test
    fun aTaskConversationIsAskedOnlyAboutItsOwnTask() = runBlocking {
        val asked = mutableListOf<String>()
        val load: suspend (String) -> Result<WorkTaskBoard?> = {
            asked += it
            Result.success(board)
        }

        assertEquals(listOf("t-copy"), openTasksOf(true, sessions, "s-copy", load).getOrThrow().map { it.id })
        assertEquals(listOf("t-copy", "t-dev"), openTasksOf(true, sessions, "s-pm", load).getOrThrow().map { it.id })
        assertEquals(emptyList<String>(), openTasksOf(false, sessions, "s-pm", load).getOrThrow().map { it.id })
        assertEquals(listOf("s-pm", "s-pm"), asked)
    }
}
