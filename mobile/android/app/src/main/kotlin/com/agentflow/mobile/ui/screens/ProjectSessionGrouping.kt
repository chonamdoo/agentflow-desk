package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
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
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraPinIconButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.viewmodel.isPinEligible
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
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
internal const val PINNED_COLLAPSE_THRESHOLD: Int = 5

internal data class PinnedSessionEntry(
    val projectId: String,
    val projectName: String?,
    val session: ProjectSessionSummary,
    val requestTitle: String? = null,
    val needsYou: Boolean = false,
    val isRunning: Boolean = false,
) {
    val openProjectName: String
        get() = projectName ?: if (session.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
}

internal fun collectPinnedSessions(
    projects: List<RegisteredProject>,
    projectlessSessions: List<ProjectSessionSummary> = emptyList(),
    query: String = "",
    allowedSessionIds: Set<String>? = null,
): List<PinnedSessionEntry> {
    val term = query.trim()
    val byId = LinkedHashMap<String, PinnedSessionEntry>()
    projects.forEach { project ->
        project.sessions.forEach { session ->
            if (session.isPinned && !session.isSideChat && session.sessionId !in byId) {
                val isProjectBound = session.projectId.isNotBlank()
                byId[session.sessionId] = PinnedSessionEntry(
                    projectId = if (isProjectBound) project.projectId else "",
                    projectName = if (isProjectBound) project.name else null,
                    session = session,
                )
            }
        }
    }
    projectlessSessions.forEach { session ->
        if (session.isPinned && !session.isSideChat && session.sessionId !in byId) {
            byId[session.sessionId] = PinnedSessionEntry(
                projectId = "",
                projectName = null,
                session = session,
            )
        }
    }
    return byId.values
        .filter { entry ->
            if (allowedSessionIds != null) {
                entry.session.sessionId in allowedSessionIds
            } else {
                term.isEmpty() ||
                    entry.session.displayTitle.contains(term, true) ||
                    entry.session.title.contains(term, true) ||
                    entry.projectName?.contains(term, true) == true
            }
        }
        .sortedWith { a, b -> ProjectSessionSummary.pinnedComparator.compare(a.session, b.session) }
}

internal fun sortProjectDetailSessions(sessions: List<ProjectSessionSummary>): List<ProjectSessionSummary> {
    val (pinned, unpinned) = sessions.partition { it.isPinned }
    return pinned.sortedWith(ProjectSessionSummary.pinnedComparator) +
        unpinned.sortedWith(compareByDescending<ProjectSessionSummary> { it.updatedAtEpochMs }.thenBy { it.sessionId })
}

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
    val pinnedSessions: List<PinnedSessionEntry>,
    val needsYou: List<PrioritizedSessionItem>,
    val running: List<PrioritizedSessionItem>,
    val generalSessions: List<ProjectSessionSummary>,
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
    projectlessSessions: List<ProjectSessionSummary> = emptyList(),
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
            s.displayTitle.contains(term, true) ||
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
            p.pinned || sessions.any { it.isPinned && !it.isSideChat }
        }
    }

    val seenProjectSessionIds = mutableSetOf<String>()
    val projectItems = orderedByProjectFilter.flatMap { (project, sessions) ->
        sessions.mapNotNull { session ->
            val needEntry = openNeedBySession[session.sessionId]?.firstOrNull()
            val runApproval = session.afRun?.let { approvalByRun[it] }
            val approvalTitle = runApproval?.summary?.target?.takeIf { it.isNotBlank() }
                ?: runApproval?.descriptor?.target?.takeIf { it.isNotBlank() }
            val matchesTerm = term.isEmpty() ||
                project.name.contains(term, true) ||
                session.displayTitle.contains(term, true) ||
                session.title.contains(term, true) ||
                needEntry?.title?.contains(term, true) == true ||
                approvalTitle?.contains(term, true) == true
            if (!matchesTerm) return@mapNotNull null
            seenProjectSessionIds.add(session.sessionId)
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

    val activeProjectless = projectlessSessions
        .filter { !it.isArchived && !it.isSideChat && !it.isEmptyInternalOrchestrator && it.sessionId !in seenProjectSessionIds }
        .filter { projectFilter != ProjectListFilter.PINNED || it.isPinned }
        .distinctBy { it.sessionId }
    val projectlessItems = activeProjectless.mapNotNull { session ->
        val label = if (session.role.equals("orchestrator", ignoreCase = true)) "총괄" else "일반"
        val needEntry = openNeedBySession[session.sessionId]?.firstOrNull()
        val runApproval = session.afRun?.let { approvalByRun[it] }
        val approvalTitle = runApproval?.summary?.target?.takeIf { it.isNotBlank() }
            ?: runApproval?.descriptor?.target?.takeIf { it.isNotBlank() }
        val matchesTerm = term.isEmpty() ||
            label.contains(term, true) ||
            session.displayTitle.contains(term, true) ||
            needEntry?.title?.contains(term, true) == true ||
            approvalTitle?.contains(term, true) == true
        if (!matchesTerm) return@mapNotNull null
        val needsYou = needEntry != null ||
            runApproval != null ||
            session.linkedCardState == CardState.NEEDS_YOU ||
            session.status.trim().lowercase() in WAITING_SESSION_STATUSES
        val isRunning = session.isActiveTurn
        val isUnread = session.sessionId in unreadSessionIds
        val requestTitle = needEntry?.title?.takeIf { it.isNotBlank() } ?: approvalTitle
        PrioritizedSessionItem(
            project = RegisteredProject(projectId = "", name = label),
            session = session,
            requestTitle = if (needsYou) requestTitle else null,
            needsYou = needsYou,
            isRunning = isRunning,
            isUnread = isUnread,
        )
    }

    val allItems = projectItems + projectlessItems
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
    val filteredById = filteredItems.associateBy { it.session.sessionId }
    val pinnedEntries = collectPinnedSessions(
        projects = orderedByProjectFilter.map { it.first },
        projectlessSessions = activeProjectless,
        query = term,
        allowedSessionIds = filteredById.keys,
    ).map { entry ->
        val prioritized = filteredById[entry.session.sessionId]
        if (prioritized != null) {
            entry.copy(
                requestTitle = prioritized.requestTitle,
                needsYou = prioritized.needsYou,
                isRunning = prioritized.isRunning,
            )
        } else {
            entry
        }
    }
    val pinnedIds = pinnedEntries.mapTo(mutableSetOf()) { it.session.sessionId }

    val needsYouGroup = filteredItems
        .filter { it.needsYou && it.session.sessionId !in pinnedIds }
        .sortedByDescending { it.session.updatedAtEpochMs }
    val runningGroup = filteredItems
        .filter { it.isRunning && !it.needsYou && it.session.sessionId !in pinnedIds }
        .sortedByDescending { it.session.updatedAtEpochMs }
    val priorityIds = buildSet {
        needsYouGroup.forEach { add(it.session.sessionId) }
        runningGroup.forEach { add(it.session.sessionId) }
    }
    val generalGroup = filteredItems
        .filter {
            it.project.projectId.isBlank() &&
                it.session.sessionId !in pinnedIds &&
                it.session.sessionId !in priorityIds
        }
        .map { it.session }
        .sortedWith(compareByDescending<ProjectSessionSummary> { it.updatedAtEpochMs }.thenBy { it.sessionId })

    val filteredProjects = if (conversationFilter == ConversationFilter.ALL) {
        orderedByProjectFilter
    } else {
        val byProject = filteredItems.filter { it.project.projectId.isNotBlank() }.groupBy { it.project.projectId }
        orderedByProjectFilter.mapNotNull { (project, _) ->
            val matchedSessions = byProject[project.projectId]?.map { it.session }.orEmpty()
            if (matchedSessions.isEmpty()) null else project to matchedSessions
        }
    }

    return ProjectWorkspaceProjection(
        counts = counts,
        pinnedSessions = pinnedEntries,
        needsYou = needsYouGroup,
        running = runningGroup,
        generalSessions = generalGroup,
        filteredProjects = filteredProjects,
        matchedSessionCount = filteredItems.size,
    )
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun PinnedSessionListRow(
    title: String,
    subtitle: String?,
    pinned: Boolean,
    onOpen: () -> Unit,
    onTogglePin: () -> Unit,
    onOverflow: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
    pinEnabled: Boolean = true,
    showPinButton: Boolean = true,
    selected: Boolean = false,
    trailing: String? = null,
    trailingIsWaitingCount: Boolean = false,
    state: NaraLoadState = NaraLoadState.READY,
) {
    val tokens = AgentFlowTokens.colors
    val rowModifier = if (onOverflow != null) {
        modifier
            .fillMaxWidth()
            .combinedClickable(
                role = Role.Button,
                onClick = onOpen,
                onLongClickLabel = "대화 옵션",
                onLongClick = onOverflow,
            )
    } else {
        modifier.fillMaxWidth()
    }
    Row(
        modifier = rowModifier,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        NaraRow(
            title = title,
            subtitle = subtitle,
            trailing = trailing,
            trailingIsWaitingCount = trailingIsWaitingCount,
            selected = selected,
            state = state,
            leading = {
                Icon(
                    imageVector = DsIcons.TabBriefing,
                    contentDescription = null,
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            },
            onClick = if (onOverflow == null) onOpen else null,
            modifier = Modifier.weight(1f),
        )
        if (showPinButton) {
            NaraPinIconButton(
                pinned = pinned,
                enabled = pinEnabled,
                onClick = onTogglePin,
            )
        }
        if (onOverflow != null) {
            Box(
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .clip(RoundedCornerShape(AgentFlowRadius.pill))
                    .clickable(role = Role.Button, onClickLabel = "대화 옵션", onClick = onOverflow)
                    .testTag("session-overflow-button"),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = DsIcons.Dots,
                    contentDescription = "대화 옵션",
                    tint = tokens.fg3,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
        }
    }
}

@Composable
internal fun SessionOverflowSheet(
    session: ProjectSessionSummary,
    onDismiss: () -> Unit,
    onTogglePin: () -> Unit,
    pinEnabled: Boolean = true,
    onRename: (() -> Unit)? = null,
    onArchive: (() -> Unit)? = null,
) {
    val hasAnyAction = isPinEligible(session) || onRename != null || onArchive != null
    if (!hasAnyAction) {
        androidx.compose.runtime.LaunchedEffect(session.sessionId) { onDismiss() }
        return
    }
    val tokens = AgentFlowTokens.colors
    NaraSheet(
        title = session.displayTitle.ifBlank { "대화" },
        sheetId = "session-overflow:${session.sessionId}",
        onDismiss = onDismiss,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            if (isPinEligible(session)) {
                NaraRow(
                    title = if (session.isPinned) "고정 해제" else "고정하기",
                    leading = {
                        Icon(
                            imageVector = if (session.isPinned) DsIcons.PinFilled else DsIcons.Pin,
                            contentDescription = null,
                            tint = tokens.fg2,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = if (pinEnabled) {
                        {
                            onDismiss()
                            onTogglePin()
                        }
                    } else {
                        null
                    },
                    modifier = Modifier.testTag("session-overflow-pin"),
                )
            }
            if (onRename != null) {
                NaraRow(
                    title = "이름 변경",
                    leading = {
                        Icon(
                            imageVector = DsIcons.EditNote,
                            contentDescription = null,
                            tint = tokens.fg2,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = {
                        onDismiss()
                        onRename()
                    },
                )
            }
            if (onArchive != null) {
                NaraRow(
                    title = "보관",
                    leading = {
                        Icon(
                            imageVector = DsIcons.Close,
                            contentDescription = null,
                            tint = tokens.fg2,
                            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        )
                    },
                    onClick = {
                        onDismiss()
                        onArchive()
                    },
                )
            }
        }
    }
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
    val rows = remember { ConversationFilter.entries.chunked(2) }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("project-filter-capsules"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        rows.forEach { pair ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                pair.forEach { filter ->
                    val isSelected = filter == selectedFilter
                    val count = counts.countFor(filter)
                    val interactionSource = remember { MutableInteractionSource() }
                    val focused by interactionSource.collectIsFocusedAsState()
                    Row(
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = NaraTouchMetrics.minTouchTarget)
                            .clip(shape)
                            .background(
                                if (isSelected) {
                                    if (tokens.isDark) tokens.s3 else tokens.sel
                                } else {
                                    tokens.s1
                                },
                                shape,
                            )
                            .naraFocusBorder(focused, shape)
                            .semantics { selected = isSelected }
                            .clickable(
                                interactionSource = interactionSource,
                                indication = null,
                                role = Role.Tab,
                            ) { onSelect(filter) }
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
                            .testTag("project-filter-${filter.tagSuffix}"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
                    ) {
                        Text(
                            text = filter.label,
                            style = MaterialTheme.typography.labelMedium.copy(
                                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                            ),
                            color = if (isSelected) tokens.fg else tokens.fg3,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = count.toString(),
                            style = MaterialTheme.typography.labelSmall,
                            color = if (isSelected) tokens.fg2 else tokens.fg4,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
        }
    }
}
