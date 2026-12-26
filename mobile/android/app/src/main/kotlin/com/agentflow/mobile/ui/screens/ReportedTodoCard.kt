package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ActiveTodoPlan
import com.agentflow.mobile.core.model.ReportedTodoList
import com.agentflow.mobile.core.model.ReportedTodoStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.TodoOuterTurnState

internal enum class TodoMarkerKind { OPEN, RUNNING, BLOCKED, DONE }

internal fun LazyListScope.reportedTodoItem(todoList: ReportedTodoList?, onOpenList: () -> Unit) {
    if (todoList == null || todoList.todos.isEmpty()) return
    item(key = "session-reported-todo") {
        ReportedTodoCard(todoList = todoList, onOpenList = onOpenList)
    }
}

internal fun LazyListScope.activeTodoPlanItem(
    plan: ActiveTodoPlan?,
    outerTurnState: TodoOuterTurnState = TodoOuterTurnState.ACTIVE,
    onOpenList: () -> Unit,
) {
    if (plan == null) return
    item(key = "session-active-todo-plan") {
        ActiveTodoPlanCard(plan = plan, outerTurnState = outerTurnState, onOpenList = onOpenList)
    }
}

@Composable
internal fun ActiveTodoPlanCard(
    plan: ActiveTodoPlan,
    outerTurnState: TodoOuterTurnState = TodoOuterTurnState.ACTIVE,
    onOpenList: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    if (plan.isExplicitClear) {
        DsCard(modifier = Modifier.testTag("active_todo_plan_cleared")) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "AI 계획이 비워졌어요",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                    modifier = Modifier.weight(1f),
                )
                TodoLinkButton(
                    label = "목록",
                    onClick = onOpenList,
                    trailingIcon = DsIcons.Chevron,
                    modifier = Modifier.testTag("reported_todo_open_list"),
                )
            }
        }
        return
    }
    DsCard(modifier = Modifier.testTag("reported_todo_card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "할 일 ${plan.completedCount}/${plan.activeCount}",
                style = MaterialTheme.typography.titleSmall,
                color = tokens.fg,
                modifier = Modifier.weight(1f).semantics { heading() },
            )
            if (outerTurnState != TodoOuterTurnState.ACTIVE) {
                StatusPill(
                    text = outerTurnState.labelKo,
                    tone = if (outerTurnState == TodoOuterTurnState.INTERRUPTED) StatusTone.NEEDS else StatusTone.IDLE,
                    modifier = Modifier.testTag("active_todo_outer_turn_badge"),
                )
            }
            TodoLinkButton(
                label = "목록",
                onClick = onOpenList,
                trailingIcon = DsIcons.Chevron,
                modifier = Modifier.testTag("reported_todo_open_list"),
            )
        }
        Column {
            plan.entries.forEachIndexed { index, entry ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = AgentFlowSpacing.s7u)
                        .semantics(mergeDescendants = true) { stateDescription = entry.status.labelKo }
                        .testTag("reported_todo_row_$index"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TodoMarker(
                        when (entry.status) {
                            ReportedTodoStatus.COMPLETED -> TodoMarkerKind.DONE
                            ReportedTodoStatus.IN_PROGRESS -> TodoMarkerKind.RUNNING
                            ReportedTodoStatus.PENDING,
                            ReportedTodoStatus.CANCELLED,
                            ReportedTodoStatus.UNKNOWN,
                            -> TodoMarkerKind.OPEN
                        },
                    )
                    Text(
                        text = entry.text,
                        style = MaterialTheme.typography.bodyMedium,
                        color = if (entry.status == ReportedTodoStatus.PENDING) tokens.fg2 else tokens.fg,
                        modifier = Modifier.weight(1f),
                    )
                    if (entry.status != ReportedTodoStatus.PENDING) {
                        Text(
                            text = entry.status.labelKo,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg2,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ReportedTodoCard(todoList: ReportedTodoList, onOpenList: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = Modifier.testTag("reported_todo_card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "할 일 ${todoList.completedCount}/${todoList.activeCount}",
                style = MaterialTheme.typography.titleSmall,
                color = tokens.fg,
                modifier = Modifier.weight(1f).semantics { heading() },
            )
            TodoLinkButton(
                label = "목록",
                onClick = onOpenList,
                trailingIcon = DsIcons.Chevron,
                modifier = Modifier.testTag("reported_todo_open_list"),
            )
        }
        Column {
            todoList.todos.forEachIndexed { index, todo ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = AgentFlowSpacing.s7u)
                        .semantics(mergeDescendants = true) { stateDescription = todo.status.labelKo }
                        .testTag("reported_todo_row_$index"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TodoMarker(
                        when (todo.status) {
                            ReportedTodoStatus.COMPLETED -> TodoMarkerKind.DONE
                            ReportedTodoStatus.IN_PROGRESS -> TodoMarkerKind.RUNNING
                            ReportedTodoStatus.PENDING,
                            ReportedTodoStatus.CANCELLED,
                            ReportedTodoStatus.UNKNOWN,
                            -> TodoMarkerKind.OPEN
                        },
                    )
                    Text(
                        text = todo.text,
                        style = MaterialTheme.typography.bodyMedium,
                        color = if (todo.status == ReportedTodoStatus.PENDING) tokens.fg2 else tokens.fg,
                        modifier = Modifier.weight(1f),
                    )
                    if (todo.status != ReportedTodoStatus.PENDING) {
                        Text(
                            text = todo.status.labelKo,
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg2,
                        )
                    }
                }
            }
        }
    }
}

@Composable
internal fun TodoMarker(kind: TodoMarkerKind) {
    val tokens = AgentFlowTokens.colors
    val shape = CircleShape
    val base = Modifier.size(AgentFlowLegacySpacing.dp18)
    val styled = when (kind) {
        TodoMarkerKind.OPEN -> base.border(AgentFlowBorder.focus, tokens.line2, shape)
        TodoMarkerKind.RUNNING -> base.border(AgentFlowLegacySpacing.dp5, tokens.running, shape)
        TodoMarkerKind.BLOCKED -> base.border(AgentFlowBorder.thick, tokens.fg2, shape)
        TodoMarkerKind.DONE -> base.background(tokens.done, shape)
    }
    Box(modifier = styled, contentAlignment = Alignment.Center) {
        if (kind == TodoMarkerKind.DONE) {
            Icon(
                imageVector = DsIcons.Check,
                contentDescription = null,
                tint = tokens.s1,
                modifier = Modifier.size(AgentFlowSpacing.s3u),
            )
        }
    }
}

@Composable
internal fun TodoLinkButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    leadingIcon: ImageVector? = null,
    trailingIcon: ImageVector? = null,
    enabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val color = if (enabled) tokens.fg2 else tokens.fg4
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = AgentFlowSpacing.s8u)
            .widthIn(min = AgentFlowSpacing.s8u)
            .padding(horizontal = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        leadingIcon?.let {
            Icon(it, contentDescription = null, tint = color, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
        }
        Text(text = label, style = MaterialTheme.typography.labelLarge, color = color)
        trailingIcon?.let {
            Icon(it, contentDescription = null, tint = color, modifier = Modifier.size(AgentFlowComponentSize.iconSm))
        }
    }
}
