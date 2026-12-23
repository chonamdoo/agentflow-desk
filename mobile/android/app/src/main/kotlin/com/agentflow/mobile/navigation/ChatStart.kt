package com.agentflow.mobile.navigation

import androidx.compose.runtime.Immutable
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.prefs.LastChat
import com.agentflow.mobile.ui.screens.activeProjectSessions

internal const val WAITS_FOR_SEND = "보내는 중이에요. 다 보내면 고를 수 있어요."

internal fun waitsForSend(
    projectId: String?,
    isSending: Boolean,
    sendingFrom: String?,
    opensConversationIn: List<RegisteredProject> = emptyList(),
): Boolean = isSending && projectId != sendingFrom &&
    resolveChatStart(opensConversationIn.filter { it.projectId == projectId }, null)?.session == null

@Immutable
internal data class ChatStart(val project: RegisteredProject, val session: ProjectSessionSummary?)

internal fun resolveChatStart(projects: List<RegisteredProject>, last: LastChat?): ChatStart? {
    val lastProject = projects.firstOrNull { it.projectId == last?.projectId }
    val all = projects.flatMap { project -> project.activeProjectSessions().map { ChatStart(project, it) } }
    val sessions = all.filter { it.project.projectId == lastProject?.projectId }.ifEmpty { all }
    val scope = lastProject?.let(::listOf) ?: projects
    val tasks = scope.flatMap { project -> project.taskSessions.map { ChatStart(project, it) } }
    return (sessions + tasks).firstOrNull { it.session?.sessionId == last?.sessionId }
        ?: sessions.filter { it.session?.sideChatOf == null && it.session?.parentSessionId == null }.maxByOrNull { it.session?.updatedAtEpochMs ?: 0L }
        ?: (lastProject ?: projects.firstOrNull())?.let { ChatStart(it, null) }
}
