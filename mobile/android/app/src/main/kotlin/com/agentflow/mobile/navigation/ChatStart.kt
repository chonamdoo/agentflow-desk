package com.agentflow.mobile.navigation

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.prefs.LastChat
import com.agentflow.mobile.ui.screens.activeProjectSessions

@Immutable
internal data class ChatStart(val project: RegisteredProject, val session: ProjectSessionSummary?)

internal fun resolveChatStart(projects: List<RegisteredProject>, last: LastChat?): ChatStart? {
    val lastProject = projects.firstOrNull { it.projectId == last?.projectId }
    val scope = lastProject?.let(::listOf) ?: projects
    val sessions = scope.flatMap { project -> project.activeProjectSessions().map { ChatStart(project, it) } }
    val tasks = scope.flatMap { project -> project.taskSessions.map { ChatStart(project, it) } }
    return (sessions + tasks).firstOrNull { it.session?.sessionId == last?.sessionId }
        ?: sessions.filter { it.session?.sideChatOf == null && it.session?.parentSessionId == null }.maxByOrNull { it.session?.updatedAtEpochMs ?: 0L }
        ?: (lastProject ?: projects.firstOrNull())?.let { ChatStart(it, null) }
}
