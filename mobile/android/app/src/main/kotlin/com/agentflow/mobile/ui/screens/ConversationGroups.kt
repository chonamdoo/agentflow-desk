package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.NotificationEntry
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ToolApprovalWait

internal enum class ConversationGroup(val label: String, val tone: StatusTone) {
    NEEDS_YOU("확인 필요", StatusTone.NEEDS),
    RUNNING("진행 중", StatusTone.RUNNING),
}

@Immutable
internal data class ConversationRow(val project: RegisteredProject, val session: ProjectSessionSummary, val note: String)

private const val COLLAPSED_ROWS = 5

internal fun conversationGroups(
    projects: List<RegisteredProject>,
    notifications: List<NotificationEntry>,
    query: String = "",
    approvals: List<ToolApprovalWait> = emptyList(),
): Map<ConversationGroup, List<ConversationRow>> {
    val tasks = projects.flatMap { it.taskSessions }
    val parents = tasks.associate { it.sessionId to it.parentSessionId }
    val waiting = tasks.filter { it.statusTone == StatusTone.NEEDS }.mapNotNullTo(mutableSetOf()) { it.parentSessionId }
    fun row(sessionId: String?) = parents[sessionId] ?: sessionId
    val asked = notifications.filter { it.needsYou }.map { Triple(it.sessionId, it.title, it.createdAtEpochMs) }
    val tools = approvals.map { Triple(it.sessionId, it.title, it.createdAtEpochMs) }
    val requests = (asked + tools).sortedByDescending { it.third }.distinctBy { row(it.first) }.associate { row(it.first) to it.second }
    val term = query.trim()
    return projects.flatMap { project -> project.activeProjectSessions().map { project to it } }
        .filter { (project, session) -> project.name.contains(term, true) || session.title.contains(term, true) }
        .sortedByDescending { it.second.updatedAtEpochMs }
        .mapNotNull { (project, session) ->
            val request = requests[session.sessionId]
            when {
                request != null -> ConversationGroup.NEEDS_YOU to ConversationRow(project, session, request)
                session.statusTone == StatusTone.NEEDS || session.sessionId in waiting ->
                    ConversationGroup.NEEDS_YOU to ConversationRow(project, session, ConversationGroup.NEEDS_YOU.label)
                session.isActiveTurn -> ConversationGroup.RUNNING to ConversationRow(project, session, session.statusLabelKo)
                else -> null
            }
        }
        .groupBy({ it.first }, { it.second })
        .toSortedMap()
}

internal fun LazyListScope.conversationGroupItems(
    groups: Map<ConversationGroup, List<ConversationRow>>,
    onOpen: (ConversationRow) -> Unit,
) {
    for ((group, rows) in groups) {
        item(key = "group:${group.name}") {
            var expanded by rememberSaveable { mutableStateOf(false) }
            Column(Modifier.padding(bottom = AgentFlowSpacing.s2u).testTag("conversation-group-${group.name.lowercase()}")) {
                SectionLabel("${group.label} ${rows.size}", Modifier.padding(vertical = AgentFlowSpacing.s2u))
                val visible = if (expanded) rows else rows.take(COLLAPSED_ROWS)
                Column(
                    Modifier.clip(RoundedCornerShape(AgentFlowRadius.lg)).background(AgentFlowTokens.colors.s1),
                ) {
                    visible.forEachIndexed { index, row ->
                        if (index > 0) HorizontalDivider(color = AgentFlowTokens.colors.line)
                        ConversationStatusRow(row, group.tone) { onOpen(row) }
                    }
                }
                if (rows.size > COLLAPSED_ROWS) {
                    TextButton({ expanded = !expanded }) {
                        Text(if (expanded) "접기" else "${rows.size - COLLAPSED_ROWS}개 더 보기")
                    }
                }
            }
        }
    }
}

@Composable
private fun ConversationStatusRow(row: ConversationRow, tone: StatusTone, onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u)
            .testTag("conversation-row-${row.session.sessionId}"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(AgentFlowSpacing.s2u).background(tokens.toneColor(tone), CircleShape))
        Column(Modifier.weight(1f)) {
            Text(
                text = row.session.title.ifBlank { "제목 없는 대화" },
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = "${row.project.name} · ${row.note}",
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Icon(DsIcons.Chevron, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowComponentSize.iconSm))
    }
}
