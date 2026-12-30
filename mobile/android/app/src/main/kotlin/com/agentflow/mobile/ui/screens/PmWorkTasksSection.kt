package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.TextAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraAskCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskAttempt
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskRequestContent
import com.agentflow.mobile.core.model.WorkTaskRequestDetail
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.WorkTaskTodoProgress
import com.agentflow.mobile.viewmodel.PmWorkTasksUiState
import com.agentflow.mobile.viewmodel.WorkTaskListFilter

internal fun formatWorkTaskElapsedKo(elapsedMs: Long?): String? {
    if (elapsedMs == null || elapsedMs < 0L) return null
    val totalSec = elapsedMs / 1000L
    if (totalSec < 60L) return "${totalSec}초"
    val totalMin = totalSec / 60L
    if (totalMin < 60L) return "${totalMin}분"
    val hours = totalMin / 60L
    val remMin = totalMin % 60L
    return if (remMin > 0L) "${hours}시간 ${remMin}분" else "${hours}시간"
}

@Composable
private fun workTaskStatusColor(status: WorkTaskStatus): Color {
    val tokens = AgentFlowTokens.colors
    return when (status.tone) {
        StatusTone.NEEDS -> tokens.needs
        StatusTone.RUNNING -> tokens.fg
        StatusTone.DONE -> tokens.done
        StatusTone.FAILED -> tokens.failed
        StatusTone.IDLE -> tokens.fg3
        else -> tokens.accessibleToneTextColor(status.tone)
    }
}

@Composable
private fun PmWorkTaskStatusLabel(
    status: WorkTaskStatus,
    modifier: Modifier = Modifier,
) {
    Text(
        text = status.labelKo,
        style = MaterialTheme.typography.labelMedium,
        fontWeight = FontWeight.Medium,
        color = workTaskStatusColor(status),
        maxLines = 1,
        modifier = modifier,
    )
}

@Composable
fun PmWorkTasksMobileTriggerLine(
    taskCount: Int,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    loadFailed: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            onClick = onClick,
            shape = RoundedCornerShape(AgentFlowRadius.pill),
            color = tokens.lift,
            shadowElevation = 2.dp,
            modifier = Modifier
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .testTag("pm-work-tasks-mobile-trigger"),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s3_5u),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = if (loadFailed) "작업 목록 다시 시도" else "작업 $taskCount",
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.Medium,
                    color = if (loadFailed) tokens.failed else tokens.fg,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
fun PmWorkTasksBackBar(
    task: WorkTaskItem?,
    isPastAttempt: Boolean,
    newPmAnswerCount: Int,
    canPause: Boolean,
    canResume: Boolean,
    isBusy: Boolean,
    onBackToPm: () -> Unit,
    onPause: () -> Unit,
    onResume: () -> Unit,
    modifier: Modifier = Modifier,
    isUnverified: Boolean = false,
    showListToggle: Boolean = false,
    taskCount: Int = 0,
    onOpenList: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    var menuOpen by remember { mutableStateOf(false) }
    Column(modifier = modifier.fillMaxWidth().background(tokens.bg)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                modifier = Modifier.weight(1f, fill = false),
            ) {
                Row(
                    modifier = Modifier
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .clickable(onClick = onBackToPm)
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .padding(horizontal = AgentFlowSpacing.s2u)
                        .testTag("work-task-back-to-pm"),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    Icon(
                        imageVector = DsIcons.Back,
                        contentDescription = null,
                        tint = tokens.fg2,
                        modifier = Modifier.size(16.dp),
                    )
                    Text(
                        text = "PM 대화",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg2,
                        maxLines = 1,
                    )
                    if (newPmAnswerCount > 0) {
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(AgentFlowRadius.pill))
                                .background(tokens.action)
                                .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowBorder.hairline)
                                .testTag("work-task-back-to-pm-count"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = "+$newPmAnswerCount",
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.actionInk,
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    }
                }
                when {
                    isPastAttempt -> StatusPill("지난 시도 · 읽기 전용", StatusTone.IDLE)
                    isUnverified -> StatusPill("확인 중 · 읽기 전용", StatusTone.IDLE)
                    task != null -> PmWorkTaskStatusLabel(task.status)
                }
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                if (showListToggle && onOpenList != null && taskCount > 0) {
                    SecondaryActionButton(
                        label = "작업 $taskCount",
                        onClick = onOpenList,
                        modifier = Modifier.testTag("pm-work-tasks-toggle"),
                    )
                }
                if (!isPastAttempt && !isUnverified && task != null && (canPause || canResume)) {
                    Box {
                        IconButton(
                            onClick = { menuOpen = true },
                            enabled = !isBusy,
                            modifier = Modifier
                                .size(NaraTouchMetrics.touchTarget)
                                .testTag("pm-task-more-${task.id}")
                                .semantics { contentDescription = "작업 관리" },
                        ) {
                            Icon(
                                imageVector = DsIcons.Dots,
                                contentDescription = null,
                                tint = tokens.fg2,
                            )
                        }
                        DropdownMenu(
                            expanded = menuOpen,
                            onDismissRequest = { menuOpen = false },
                        ) {
                            if (canPause) {
                                DropdownMenuItem(
                                    text = { Text("멈추기") },
                                    onClick = {
                                        menuOpen = false
                                        onPause()
                                    },
                                )
                            }
                            if (canResume) {
                                DropdownMenuItem(
                                    text = { Text("이어 가기") },
                                    onClick = {
                                        menuOpen = false
                                        onResume()
                                    },
                                )
                            }
                        }
                    }
                }
            }
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
    }
}

@Composable
fun PmWorkTasksListContent(
    state: PmWorkTasksUiState,
    activeSessionId: String?,
    showHeader: Boolean,
    onSelectFilter: (WorkTaskListFilter) -> Unit,
    onOpenTask: (WorkTaskItem) -> Unit,
    onRetry: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val tasks = state.tasks
    val needsCount = tasks.count {
        it.status == WorkTaskStatus.NEEDS_REVIEW || it.status == WorkTaskStatus.UNKNOWN
    }
    val runningCount = tasks.count { it.status == WorkTaskStatus.RUNNING }
    val filtered = state.filteredTasks

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("pm-work-tasks-panel"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (showHeader) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "작업 목록",
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.fg,
                )
                Text(
                    text = "${tasks.size}",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            FilterPill(
                label = "전체 ${tasks.size}",
                selected = state.filter == WorkTaskListFilter.ALL,
                onClick = { onSelectFilter(WorkTaskListFilter.ALL) },
            )
            FilterPill(
                label = "확인 필요 $needsCount",
                selected = state.filter == WorkTaskListFilter.NEEDS_REVIEW,
                onClick = { onSelectFilter(WorkTaskListFilter.NEEDS_REVIEW) },
            )
            FilterPill(
                label = "진행 중 $runningCount",
                selected = state.filter == WorkTaskListFilter.RUNNING,
                onClick = { onSelectFilter(WorkTaskListFilter.RUNNING) },
            )
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        when {
            state.isLoading && tasks.isEmpty() -> {
                NaraRow(title = "", state = NaraLoadState.LOADING)
            }
            state.loadError != null && tasks.isEmpty() -> {
                NaraNote(
                    title = "작업 목록을 불러오지 못했어요",
                    reason = state.loadError,
                    actionLabel = if (onRetry != null) "다시 시도" else null,
                    onAction = onRetry,
                    isError = true,
                )
            }
            filtered.isEmpty() -> {
                Text(
                    text = "표시할 작업이 없습니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier.padding(vertical = AgentFlowSpacing.s3u),
                )
            }
            else -> {
                Column(modifier = Modifier.fillMaxWidth()) {
                    filtered.forEach { task ->
                        val isActive = task.id == state.activeTaskId ||
                            (activeSessionId != null && task.sessionId == activeSessionId)
                        val meta = buildList {
                            if (task.provider.isNotBlank()) add(task.provider)
                            task.todo?.let { add("할 일 ${it.done}/${it.total}") }
                            formatWorkTaskElapsedKo(task.elapsedMs)?.let { add(it) }
                        }.joinToString(" · ")
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(if (isActive) tokens.sel else Color.Transparent)
                                .clickable { onOpenTask(task) }
                                .heightIn(min = NaraTouchMetrics.touchTarget)
                                .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s2_5u)
                                .testTag("pm-work-task-row-${task.id}"),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = task.title,
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = FontWeight.SemiBold,
                                    color = tokens.fg,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
                                )
                                PmWorkTaskStatusLabel(
                                    status = task.status,
                                    modifier = Modifier.testTag("pm-work-task-status-${task.id}"),
                                )
                            }
                            if (meta.isNotEmpty()) {
                                Text(
                                    text = meta,
                                    style = MaterialTheme.typography.labelSmall,
                                    color = tokens.fg3,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                    }
                }
            }
        }
    }
}

@Composable
fun PmWorkTasksSheet(
    state: PmWorkTasksUiState,
    activeSessionId: String?,
    onDismiss: () -> Unit,
    onSelectFilter: (WorkTaskListFilter) -> Unit,
    onOpenTask: (WorkTaskItem) -> Unit,
    onRetry: (() -> Unit)? = null,
) {
    NaraSheet(
        title = "작업 목록",
        sheetId = "pm-work-tasks:${state.parentSessionId.orEmpty()}",
        onDismiss = onDismiss,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 520.dp)
                .verticalScroll(rememberScrollState()),
        ) {
            PmWorkTasksListContent(
                state = state,
                activeSessionId = activeSessionId,
                showHeader = false,
                onSelectFilter = onSelectFilter,
                onOpenTask = { task ->
                    onDismiss()
                    onOpenTask(task)
                },
                onRetry = onRetry,
            )
        }
    }
}

@Composable
fun PmWorkTasksRightRail(
    state: PmWorkTasksUiState,
    activeSessionId: String?,
    onSelectFilter: (WorkTaskListFilter) -> Unit,
    onOpenTask: (WorkTaskItem) -> Unit,
    onRetry: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = modifier
            .fillMaxHeight()
            .background(tokens.bg)
            .verticalScroll(rememberScrollState())
            .padding(AgentFlowSpacing.s3u),
    ) {
        PmWorkTasksListContent(
            state = state,
            activeSessionId = activeSessionId,
            showHeader = true,
            onSelectFilter = onSelectFilter,
            onOpenTask = onOpenTask,
            onRetry = onRetry,
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PmWorkTaskDetailHeaderCard(
    task: WorkTaskItem,
    detail: WorkTaskDetailSnapshot?,
    isPastAttempt: Boolean,
    disabledReason: String?,
    isBusy: Boolean,
    actionError: String?,
    actionNotice: String?,
    selectedChoiceId: String?,
    onSelectChoice: (requestId: String, optionId: String) -> Unit,
    onAnswer: (requestId: String, answer: WorkTaskAnswer) -> Unit,
    onOpenPastAttempt: ((WorkTaskAttempt) -> Unit)? = null,
    detailError: String? = null,
    onRetryDetail: (() -> Unit)? = null,
    isUnverified: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        if (isPastAttempt) {
            NoticeBox(
                title = "지난 시도 · 읽기 전용",
                body = "앞 시도의 대화는 읽기만 할 수 있습니다. 새 말·답·멈춤·이어 가기는 할 수 없습니다.",
                tone = NoticeTone.INFO,
            )
        } else if (isUnverified) {
            NoticeBox(
                title = "상태 확인 중 · 읽기 전용",
                body = "작업 상태를 확인하는 중이거나 확인할 수 없어 읽기 전용입니다.",
                tone = NoticeTone.INFO,
            )
        }
        detailError?.let { err ->
            NaraNote(
                title = "작업 상세를 불러오지 못했어요",
                reason = err,
                actionLabel = if (onRetryDetail != null) "다시 시도" else null,
                onAction = onRetryDetail,
                isError = true,
            )
        }
        actionNotice?.let { NoticeBox("처리 완료", it, tone = NoticeTone.INFO) }
        actionError?.let { NoticeBox("처리하지 못했어요", it, tone = NoticeTone.DANGER) }

        val metaParts = buildList {
            if (task.provider.isNotBlank()) add(task.provider)
            task.model?.takeIf { it.isNotBlank() }?.let { add(it) }
            if (task.attempt > 1) add("시도 ${task.attempt}")
            task.changedFiles?.let { add("변경 파일 ${it}개") }
            formatWorkTaskElapsedKo(task.elapsedMs)?.let { add(it) }
        }
        if (metaParts.isNotEmpty()) {
            Text(
                text = metaParts.joinToString(" · "),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
        }

        if (task.waitingFor.isNotEmpty()) {
            NoticeBox(
                title = "앞 작업 대기",
                body = task.waitingFor.joinToString(", ") { it.title },
                tone = NoticeTone.INFO,
            )
        }

        task.activity?.takeIf { it.isNotBlank() }?.let { activity ->
            Text(
                text = activity,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
        }

        task.todo?.let { todo ->
            WorkTaskTodoProgressSection(todo = todo, taskId = task.id)
        }

        val openRequest = detail?.request
        val completedResult = detail?.result
        if (!isPastAttempt && !isUnverified && openRequest != null) {
            WorkTaskRequestCard(
                request = openRequest,
                disabledReason = disabledReason,
                isBusy = isBusy,
                selectedChoiceId = selectedChoiceId,
                onSelectChoice = { optionId -> onSelectChoice(openRequest.id, optionId) },
                onAnswer = { answer -> onAnswer(openRequest.id, answer) },
                taskId = task.id,
            )
        } else if (completedResult != null) {
            NaraAskCard {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = completedResult.title,
                        style = MaterialTheme.typography.titleSmall,
                        color = tokens.fg,
                        modifier = Modifier.weight(1f),
                    )
                    StatusPill("완료", StatusTone.DONE)
                }
                completedResult.choice?.let { picked ->
                    Text(
                        text = "선택한 결과: ${picked.title}",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg2,
                    )
                }
                WorkTaskContentPreview(content = completedResult.content)
            }
        }

        val attempts = detail?.attempts.orEmpty()
        if (attempts.isNotEmpty() && onOpenPastAttempt != null) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text(
                    text = "지난 시도",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                attempts.forEach { attempt ->
                    val label = "시도 ${attempt.attempt} · ${attempt.status.labelKo}"
                    val sub = attempt.reason?.takeIf { it.isNotBlank() }
                    val openable = !attempt.sessionId.isNullOrBlank()
                    NaraRow(
                        title = label,
                        subtitle = sub ?: if (!openable) "대화 없음" else "읽기 전용",
                        onClick = if (openable) {
                            { onOpenPastAttempt(attempt) }
                        } else {
                            null
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun WorkTaskTodoProgressSection(
    todo: WorkTaskTodoProgress,
    taskId: String,
) {
    val tokens = AgentFlowTokens.colors
    val total = todo.total.coerceAtLeast(1)
    val ratio = (todo.done.toFloat() / total.toFloat()).coerceIn(0f, 1f)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("pm-work-task-todos-$taskId"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text("할 일", style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
            Text("${todo.done}/${todo.total}", style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(4.dp)
                .clip(RoundedCornerShape(AgentFlowRadius.pill))
                .background(tokens.s2),
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(ratio)
                    .fillMaxHeight()
                    .background(if (todo.done >= todo.total) tokens.done else tokens.fg),
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WorkTaskRequestCard(
    request: WorkTaskRequestDetail,
    disabledReason: String?,
    isBusy: Boolean,
    selectedChoiceId: String?,
    onSelectChoice: (String) -> Unit,
    onAnswer: (WorkTaskAnswer) -> Unit,
    taskId: String,
) {
    val tokens = AgentFlowTokens.colors
    val canAct = disabledReason == null && !isBusy
    var feedbackText by rememberSaveable(request.id) { mutableStateOf("") }
    var showFeedback by rememberSaveable(request.id) { mutableStateOf(false) }

    NaraAskCard(modifier = Modifier.testTag("pm-task-decision-$taskId")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = request.title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = tokens.fg,
                modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
            )
            StatusPill(
                text = when (request.type) {
                    WorkTaskRequestType.SEND -> "발송 별도 승인"
                    WorkTaskRequestType.SEND_CHECK -> "발송 확인"
                    WorkTaskRequestType.QUESTION -> "질문"
                    else -> "결과 확인"
                },
                tone = StatusTone.NEEDS,
            )
        }

        WorkTaskContentPreview(content = request.content)

        if (!disabledReason.isNullOrBlank()) {
            NoticeBox("지금은 답할 수 없습니다", disabledReason, tone = NoticeTone.WARN)
        }

        when (request.type) {
            WorkTaskRequestType.SEND -> {
                val sendContent = request.content as? WorkTaskRequestContent.Send
                val sendContentReady = sendContent != null &&
                    sendContent.body.isNotBlank() &&
                    (sendContent.recipients.any { it.isNotBlank() } || sendContent.accountLabel.isNotBlank())
                if (!sendContentReady) {
                    NoticeBox(
                        title = "발송 내용을 확인하지 못했어요",
                        body = "받는 곳과 본문이 확인되기 전에는 발송을 승인할 수 없습니다.",
                        tone = NoticeTone.WARN,
                    )
                }
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    PrimaryActionButton(
                        label = "발송 승인",
                        enabled = canAct && sendContentReady,
                        onClick = { onAnswer(WorkTaskAnswer.Approve) },
                        modifier = Modifier.testTag("pm-send-approve-$taskId"),
                    )
                    SecondaryActionButton(
                        label = "거절",
                        enabled = canAct,
                        onClick = { onAnswer(WorkTaskAnswer.Deny()) },
                        modifier = Modifier.testTag("pm-send-deny-$taskId"),
                    )
                }
            }

            WorkTaskRequestType.SEND_CHECK -> {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    PrimaryActionButton(
                        label = "보내졌어요",
                        enabled = canAct,
                        onClick = { onAnswer(WorkTaskAnswer.ConfirmSendCheck(true)) },
                    )
                    SecondaryActionButton(
                        label = "보내지지 않았어요",
                        enabled = canAct,
                        onClick = { onAnswer(WorkTaskAnswer.ConfirmSendCheck(false)) },
                    )
                }
            }

            WorkTaskRequestType.QUESTION -> {
                if (request.options.isNotEmpty()) {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                        request.options.forEach { option ->
                            val selected = selectedChoiceId == option.id
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                    .background(if (selected) tokens.sel else tokens.s2)
                                    .selectable(
                                        selected = selected,
                                        enabled = canAct,
                                        role = Role.RadioButton,
                                        onClick = { onSelectChoice(option.id) },
                                    )
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                RadioButton(selected = selected, onClick = null, enabled = canAct)
                                Text(option.title, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                            }
                        }
                    }
                    val pickedLabel = request.options.firstOrNull { it.id == selectedChoiceId }?.title
                    PrimaryActionButton(
                        label = "답변 보내기",
                        enabled = canAct && pickedLabel != null,
                        onClick = { pickedLabel?.let { onAnswer(WorkTaskAnswer.AnswerQuestion(it)) } },
                    )
                } else {
                    OutlinedTextField(
                        value = feedbackText,
                        onValueChange = { feedbackText = it },
                        enabled = canAct,
                        label = { Text("답변") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    PrimaryActionButton(
                        label = "답변 보내기",
                        enabled = canAct && feedbackText.isNotBlank(),
                        onClick = { onAnswer(WorkTaskAnswer.AnswerQuestion(feedbackText.trim())) },
                    )
                }
            }

            WorkTaskRequestType.RESULT -> {
                val isChoice = request.content is WorkTaskRequestContent.Choice
                if (isChoice) {
                    val options = request.options
                    val effectiveSelected = selectedChoiceId ?: options.firstOrNull()?.id
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                        options.forEach { option ->
                            val selected = effectiveSelected == option.id
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                    .background(if (selected) tokens.sel else tokens.s2)
                                    .border(
                                        width = if (selected) AgentFlowBorder.hairline else 0.dp,
                                        color = if (selected) tokens.edge else Color.Transparent,
                                        shape = RoundedCornerShape(AgentFlowRadius.sm),
                                    )
                                    .selectable(
                                        selected = selected,
                                        enabled = canAct,
                                        role = Role.RadioButton,
                                        onClick = { onSelectChoice(option.id) },
                                    )
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s2u),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                            ) {
                                RadioButton(selected = selected, onClick = null, enabled = canAct)
                                Text(option.title, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                            }
                        }
                    }
                    if (showFeedback) {
                        OutlinedTextField(
                            value = feedbackText,
                            onValueChange = { feedbackText = it },
                            enabled = canAct,
                            label = { Text("고칠 점") },
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    ) {
                        PrimaryActionButton(
                            label = "선택 승인",
                            enabled = canAct && effectiveSelected != null,
                            onClick = {
                                effectiveSelected?.let { onAnswer(WorkTaskAnswer.SelectChoice(it)) }
                            },
                            modifier = Modifier.testTag("pm-choice-approve-$taskId"),
                        )
                        SecondaryActionButton(
                            label = if (showFeedback && feedbackText.isNotBlank()) "수정 요청 보내기" else "수정 요청",
                            enabled = canAct,
                            onClick = {
                                if (!showFeedback) {
                                    showFeedback = true
                                } else if (feedbackText.isNotBlank()) {
                                    onAnswer(WorkTaskAnswer.RequestChoiceRevision(feedbackText.trim()))
                                }
                            },
                            modifier = Modifier.testTag("pm-choice-revise-$taskId"),
                        )
                    }
                } else {
                    if (showFeedback) {
                        OutlinedTextField(
                            value = feedbackText,
                            onValueChange = { feedbackText = it },
                            enabled = canAct,
                            label = { Text("고칠 점") },
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                    ) {
                        PrimaryActionButton(
                            label = "승인",
                            enabled = canAct,
                            onClick = { onAnswer(WorkTaskAnswer.Approve) },
                            modifier = Modifier.testTag("pm-result-approve-$taskId"),
                        )
                        SecondaryActionButton(
                            label = if (showFeedback && feedbackText.isNotBlank()) "수정 요청 보내기" else "수정 요청",
                            enabled = canAct,
                            onClick = {
                                if (!showFeedback) {
                                    showFeedback = true
                                } else if (feedbackText.isNotBlank()) {
                                    onAnswer(WorkTaskAnswer.Deny(feedbackText.trim()))
                                }
                            },
                            modifier = Modifier.testTag("pm-result-revise-$taskId"),
                        )
                    }
                }
            }

            WorkTaskRequestType.UNKNOWN -> {
                Text(
                    text = "이 요청 형식은 현재 앱에서 바로 답할 수 없습니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
        }
    }
}

@Composable
private fun WorkTaskContentPreview(content: WorkTaskRequestContent) {
    val tokens = AgentFlowTokens.colors
    when (content) {
        is WorkTaskRequestContent.Send -> {
            val cleanedRecipients = content.recipients.map { it.trim() }.filter { it.isNotEmpty() }
            val recipientLabel = when {
                cleanedRecipients.isNotEmpty() -> cleanedRecipients.joinToString(", ")
                content.accountLabel.isNotBlank() -> content.accountLabel
                else -> "지정 안 됨"
            }
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                WorkTaskKvRow("보내는 계정", "${content.accountLabel} (${content.kind})")
                WorkTaskKvRow("받는 곳", recipientLabel)
                content.subject?.takeIf { it.isNotBlank() }?.let {
                    WorkTaskKvRow("제목", it)
                }
                content.threadId?.takeIf { it.isNotBlank() }?.let {
                    WorkTaskKvRow("대화 스레드", it)
                }
                Spacer(Modifier.height(AgentFlowSpacing.s0_5u))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2)
                        .padding(AgentFlowSpacing.s2_5u),
                ) {
                    Text(
                        text = content.body,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
        }

        is WorkTaskRequestContent.Approval -> {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                content.summary?.takeIf { it.isNotBlank() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                }
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2)
                        .padding(AgentFlowSpacing.s2_5u),
                ) {
                    Text(
                        text = content.content,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
        }

        is WorkTaskRequestContent.Choice -> {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                content.summary?.takeIf { it.isNotBlank() }?.let {
                    Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                }
                content.options.forEach { opt ->
                    var expanded by rememberSaveable(opt.id, opt.content.length) { mutableStateOf(false) }
                    var hasOverflow by remember(opt.id, opt.content) { mutableStateOf(false) }
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(AgentFlowRadius.sm))
                            .background(tokens.s2)
                            .padding(AgentFlowSpacing.s2u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                    ) {
                        Text(
                            text = "${opt.title} · ${opt.format.wire}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                        )
                        Text(
                            text = opt.content,
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg,
                            maxLines = if (expanded) Int.MAX_VALUE else 4,
                            overflow = TextOverflow.Ellipsis,
                            onTextLayout = { layout ->
                                if (!expanded) {
                                    hasOverflow = layout.hasVisualOverflow
                                }
                            },
                        )
                        if (hasOverflow || expanded) {
                            TextAction(
                                label = if (expanded) "접기" else "전체 보기",
                                onClick = { expanded = !expanded },
                                modifier = Modifier.align(Alignment.End),
                            )
                        }
                    }
                }
            }
        }

        is WorkTaskRequestContent.Question -> {
            content.context?.takeIf { it.isNotBlank() }?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
            }
        }

        is WorkTaskRequestContent.Unknown -> Unit
    }
}

@Composable
private fun WorkTaskKvRow(label: String, value: String) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
            modifier = Modifier.width(68.dp),
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg,
            modifier = Modifier.weight(1f),
        )
    }
}
