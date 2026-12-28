package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.NotificationProjection
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject

internal const val PRIORITY_GROUP_LIMIT: Int = 5

internal enum class ProjectListFilter(val label: String) {
    ALL("전체"),
    RECENT("최근"),
    PINNED("고정"),
}

internal enum class ConversationFilter(val label: String, val tagSuffix: String) {
    ALL("전체", "all"),
    RUNNING("진행 중", "running"),
    WAITING("답 기다림", "waiting"),
    UNREAD("안 읽음", "unread"),
}

internal data class PrioritizedSessionItem(
    val project: RegisteredProject,
    val session: ProjectSessionSummary,
    val requestTitle: String?,
    val needsYou: Boolean,
    val isRunning: Boolean,
    val isUnread: Boolean,
)

internal data class ConversationFilterCounts(
    val all: Int,
    val running: Int,
    val waiting: Int,
    val unread: Int,
) {
    fun countFor(filter: ConversationFilter): Int = when (filter) {
        ConversationFilter.ALL -> all
        ConversationFilter.RUNNING -> running
        ConversationFilter.WAITING -> waiting
        ConversationFilter.UNREAD -> unread
    }
}

internal data class ProjectWorkspaceProjection(
    val counts: ConversationFilterCounts,
    val needsYou: List<PrioritizedSessionItem>,
    val running: List<PrioritizedSessionItem>,
    val filteredProjects: List<Pair<RegisteredProject, List<ProjectSessionSummary>>>,
    val matchedSessionCount: Int,
)

private val WAITING_SESSION_STATUSES = setOf("waiting", "needs_you", "waiting_approval")

internal fun projectWorkspaceSessions(
    projects: List<RegisteredProject>,
    notifications: List<NotificationEntry>,
    approvals: List<BotApprovalItem>,
    query: String,
    conversationFilter: ConversationFilter,
    projectFilter: ProjectListFilter,
    pins: Set<String>,
    lastReadEpochMs: Long = 0L,
): ProjectWorkspaceProjection {
    val term = query.trim()
    val openNeedBySession = notifications
        .filter { it.isOpen && it.cardState == CardState.NEEDS_YOU && !it.sessionId.isNullOrBlank() }
        .sortedByDescending { it.createdAtEpochMs }
        .groupBy { it.sessionId.orEmpty() }
    val unreadSessionIds = notifications
        .filter { !it.sessionId.isNullOrBlank() && NotificationProjection.isUnread(it, lastReadEpochMs) }
        .mapTo(mutableSetOf()) { it.sessionId.orEmpty() }
    val approvalByRun = approvals
        .filter { it.runId.isNotBlank() && it.cardState == CardState.NEEDS_YOU }
        .associateBy { it.runId }

    val projectScoped = projects.map { p -> p to p.activeProjectSessions() }.filter { (p, sessions) ->
        term.isEmpty() || p.name.contains(term, true) || sessions.any { s ->
            val needTitle = openNeedBySession[s.sessionId]?.firstOrNull()?.title.orEmpty()
            val runApproval = s.afRun?.let { approvalByRun[it] }
            val approvalTitle = runApproval?.summary?.target?.takeIf { it.isNotBlank() }
                ?: runApproval?.descriptor?.target.orEmpty()
            s.title.contains(term, true) ||
                needTitle.contains(term, true) ||
                approvalTitle.contains(term, true)
        }
    }
    val orderedByProjectFilter = when (projectFilter) {
        ProjectListFilter.ALL -> projectScoped.sortedByDescending { it.first.pinned }
        ProjectListFilter.RECENT -> projectScoped
            .filter { it.second.isNotEmpty() }
            .sortedByDescending { entry -> entry.second.maxOf { it.updatedAtEpochMs } }
        ProjectListFilter.PINNED -> projectScoped.filter { (p, sessions) ->
            p.pinned || sessions.any { it.sessionId in pins }
        }
    }

    val allItems = orderedByProjectFilter.flatMap { (project, sessions) ->
        sessions.mapNotNull { session ->
            val needEntry = openNeedBySession[session.sessionId]?.firstOrNull()
            val runApproval = session.afRun?.let { approvalByRun[it] }
            val approvalTitle = runApproval?.summary?.target?.takeIf { it.isNotBlank() }
                ?: runApproval?.descriptor?.target?.takeIf { it.isNotBlank() }
            val matchesTerm = term.isEmpty() ||
                project.name.contains(term, true) ||
                session.title.contains(term, true) ||
                needEntry?.title?.contains(term, true) == true ||
                approvalTitle?.contains(term, true) == true
            if (!matchesTerm) return@mapNotNull null
            val needsYou = needEntry != null ||
                runApproval != null ||
                session.linkedCardState == CardState.NEEDS_YOU ||
                session.status.trim().lowercase() in WAITING_SESSION_STATUSES
            val isRunning = session.isActiveTurn
            val isUnread = session.sessionId in unreadSessionIds
            val requestTitle = needEntry?.title?.takeIf { it.isNotBlank() }
                ?: approvalTitle
            PrioritizedSessionItem(
                project = project,
                session = session,
                requestTitle = if (needsYou) requestTitle else null,
                needsYou = needsYou,
                isRunning = isRunning,
                isUnread = isUnread,
            )
        }
    }

    val counts = ConversationFilterCounts(
        all = allItems.size,
        running = allItems.count { it.isRunning },
        waiting = allItems.count { it.needsYou },
        unread = allItems.count { it.isUnread },
    )

    val filteredItems = when (conversationFilter) {
        ConversationFilter.ALL -> allItems
        ConversationFilter.RUNNING -> allItems.filter { it.isRunning }
        ConversationFilter.WAITING -> allItems.filter { it.needsYou }
        ConversationFilter.UNREAD -> allItems.filter { it.isUnread }
    }

    val needsYouGroup = filteredItems
        .filter { it.needsYou }
        .sortedByDescending { it.session.updatedAtEpochMs }
    val runningGroup = filteredItems
        .filter { it.isRunning && !it.needsYou }
        .sortedByDescending { it.session.updatedAtEpochMs }

    val filteredProjects = if (conversationFilter == ConversationFilter.ALL) {
        orderedByProjectFilter
    } else {
        val byProject = filteredItems.groupBy { it.project.projectId }
        orderedByProjectFilter.mapNotNull { (project, _) ->
            val matchedSessions = byProject[project.projectId]?.map { it.session }.orEmpty()
            if (matchedSessions.isEmpty()) null else project to matchedSessions
        }
    }

    return ProjectWorkspaceProjection(
        counts = counts,
        needsYou = needsYouGroup,
        running = runningGroup,
        filteredProjects = filteredProjects,
        matchedSessionCount = filteredItems.size,
    )
}

@Composable
internal fun NaraConversationFilterCapsules(
    selectedFilter: ConversationFilter,
    counts: ConversationFilterCounts,
    onSelect: (ConversationFilter) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .testTag("project-filter-capsules"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ConversationFilter.entries.forEach { filter ->
            val isSelected = filter == selectedFilter
            val count = counts.countFor(filter)
            val interactionSource = remember { MutableInteractionSource() }
            val focused by interactionSource.collectIsFocusedAsState()
            Row(
                modifier = Modifier
                    .heightIn(min = NaraTouchMetrics.minTouchTarget)
                    .clip(shape)
                    .background(if (isSelected) tokens.action else tokens.s2, shape)
                    .naraFocusBorder(focused, shape)
                    .semantics { selected = isSelected }
                    .clickable(
                        interactionSource = interactionSource,
                        indication = null,
                        role = Role.Tab,
                    ) { onSelect(filter) }
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u)
                    .testTag("project-filter-${filter.tagSuffix}"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text(
                    text = filter.label,
                    style = MaterialTheme.typography.labelLarge.copy(
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                    ),
                    color = if (isSelected) tokens.actionInk else tokens.fg2,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = count.toString(),
                    style = MaterialTheme.typography.labelMedium,
                    color = if (isSelected) tokens.actionInk.copy(alpha = 0.78f) else tokens.fg3,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}
