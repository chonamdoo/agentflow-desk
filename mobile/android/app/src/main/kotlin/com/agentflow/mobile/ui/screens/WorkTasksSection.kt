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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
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
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskBoard
import com.agentflow.mobile.core.model.WorkTaskReview
import com.agentflow.mobile.ui.components.SheetHeaderBar
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.WorkTasksUiState
import kotlinx.collections.immutable.persistentListOf

@Immutable
class WorkTasksUi(
    val state: WorkTasksUiState,
    val nowMs: Long,
    val onOpenTask: (WorkTask) -> Unit,
    val onOpenPm: () -> Unit,
    val onResume: (WorkTask) -> Unit,
    val onReload: () -> Unit,
    val onReloadDetail: () -> Unit,
    val onAnswer: (task: WorkTask, requestId: String, answer: WorkTaskAnswer) -> Unit,
) {
    fun taskFor(sessionId: String): WorkTask? = state.board?.tasks?.firstOrNull { it.sessionId == sessionId }
}

@Composable
private fun StatusDot(tone: StatusTone) {
    Box(Modifier.size(AgentFlowSpacing.s2u).background(AgentFlowTokens.colors.toneColor(tone), CircleShape))
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun WorkTasksStrip(ui: WorkTasksUi, currentSessionId: String, lockedReason: String?, modifier: Modifier = Modifier) {
    WorkTasksUnavailable(
        ui.state.refused,
        ui.state.loadError,
        ui.onReload,
        modifier.padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u),
    )
    val board = ui.state.board
    if (board == null || !board.isShown) return
    val tokens = AgentFlowTokens.colors
    var open by rememberSaveable(board.sessionId) { mutableStateOf(false) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u)
            .clip(shape)
            .background(tokens.s1)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .clickable(role = Role.Button, onClickLabel = "작업 보기") { open = true }
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .padding(horizontal = AgentFlowSpacing.s3u)
            .testTag("work-tasks-strip"),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        StatusDot(board.stripStatus.tone)
        Text(
            board.stripLabel,
            Modifier.weight(1f),
            style = MaterialTheme.typography.titleSmall,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Icon(DsIcons.ChevronUp, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(AgentFlowComponentSize.iconSm))
    }
    if (open) {
        val close = { open = false }
        AgentFlowModalBottomSheet(onDismissRequest = close) {
            Column(
                Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = AgentFlowSpacing.s3u)
                    .testTag("work-tasks-sheet"),
            ) {
                SheetHeaderBar(title = "작업", onClose = close)
                WorkTaskList(ui, board, currentSessionId, lockedReason, close)
            }
        }
    }
}

@Composable
internal fun WorkTasksUnavailable(
    refused: Boolean,
    error: String?,
    onReload: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    if (!refused && error == null) return
    Column(
        modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (refused) {
            NoticeBox(
                "작업을 볼 수 없어요",
                "이 휴대폰에는 이 프로젝트의 작업을 볼 권한이 없어요.",
                Modifier.testTag("work-tasks-refused"),
                tone = NoticeTone.WARN,
            )
        } else if (error != null) {
            NoticeBox("작업을 불러오지 못했어요", error, Modifier.testTag("work-tasks-failed"), tone = NoticeTone.WARN)
            SecondaryActionButton("다시 불러오기", onReload, Modifier.testTag("work-tasks-retry"), enabled = enabled)
        }
    }
}

@Composable
private fun WorkTaskList(ui: WorkTasksUi, board: WorkTaskBoard, currentSessionId: String, lockedReason: String?, close: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    var showDone by rememberSaveable(board.sessionId) { mutableStateOf(board.active.isEmpty()) }
    val row: @Composable (WorkTask) -> Unit = { task ->
        WorkTaskRow(
            title = task.title,
            note = task.note,
            tone = task.status.tone,
            trailing = listOfNotNull(task.progressLabel, task.elapsedLabel(ui.nowMs)).joinToString(" "),
            selected = task.sessionId == currentSessionId,
            onClick = task.sessionId?.let { { close(); ui.onOpenTask(task) } },
            modifier = Modifier.testTag("work-task-${task.id}"),
        )
        if (task.canResume) {
            TextButton(
                onClick = { ui.onResume(task) },
                enabled = lockedReason == null && ui.state.resumingTaskId == null,
                modifier = Modifier.testTag("work-task-resume-${task.id}"),
            ) { Text(if (ui.state.resumingTaskId == task.id) "시작하는 중" else "이어서") }
        }
    }
    Text(board.summary, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
    WorkTasksUnavailable(ui.state.refused, ui.state.loadError, ui.onReload)
    ui.state.error?.let { NoticeBox("작업을 확인해 주세요", it, tone = NoticeTone.WARN) }
    if (lockedReason != null && board.tasks.any { it.canResume }) {
        NoticeBox(
            "지금은 이어서 할 수 없어요",
            lockedReason,
            Modifier.testTag("work-tasks-resume-locked"),
            tone = NoticeTone.WARN,
            emphasized = false,
        )
    }
    WorkTaskRow(
        title = "PM 대화",
        note = if (ui.state.unreadPmAnswers > 0) "새 답 ${ui.state.unreadPmAnswers}개가 있어요" else "일을 나누고 결과를 모아요",
        tone = null,
        trailing = "",
        selected = board.sessionId == currentSessionId,
        onClick = { close(); ui.onOpenPm() },
        modifier = Modifier.testTag("work-tasks-pm"),
    )
    if (board.planned.isNotEmpty()) ProposedPlan(board.planned, ui.state.plans)
    board.active.forEach { row(it) }
    if (board.waiting.isNotEmpty()) {
        SectionLabel("기다리는 작업 ${board.waiting.size}", Modifier.padding(vertical = AgentFlowSpacing.s2u))
        board.waiting.forEach { row(it) }
    }
    if (board.done.isNotEmpty()) {
        TextButton({ showDone = !showDone }, Modifier.testTag("work-tasks-done-toggle")) {
            Text("끝난 작업 ${board.done.size}" + if (showDone) " 접기" else " 보기")
        }
        if (showDone) board.done.forEach { row(it) }
    }
}

@Composable
private fun WorkTaskRow(
    title: String,
    note: String,
    tone: StatusTone?,
    trailing: String,
    selected: Boolean,
    onClick: (() -> Unit)?,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(AgentFlowRadius.md))
            .then(if (selected) Modifier.background(tokens.s2) else Modifier)
            .semantics(mergeDescendants = true) { this.selected = selected }
            .then(if (onClick == null) Modifier else Modifier.clickable(role = Role.Button, onClick = onClick))
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (tone != null) StatusDot(tone)
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleSmall, color = tokens.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(note, style = MaterialTheme.typography.bodySmall, color = tokens.fg2, maxLines = 2, overflow = TextOverflow.Ellipsis)
        }
        if (trailing.isNotEmpty()) Text(trailing, style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
    }
}

@Composable
internal fun AssignedWorkTask(
    ui: WorkTasksUi,
    task: WorkTask,
    canWrite: Boolean,
    disabledReason: String?,
    parity: SessionParityUiState,
    onAnswer: ((requestId: String, answers: Map<String, List<String>>) -> Unit)?,
) {
    val tokens = AgentFlowTokens.colors
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        TextButton(ui.onOpenPm, Modifier.testTag("work-task-back-to-pm")) {
            Icon(DsIcons.Back, contentDescription = null, modifier = Modifier.size(AgentFlowComponentSize.iconSm))
            Text("PM 대화로 돌아가기", Modifier.padding(start = AgentFlowSpacing.s1_5u))
        }
        DsCard(Modifier.testTag("assigned-work-task")) {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
                Text(task.title, Modifier.weight(1f), style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                StatusPill(task.status.label, task.status.tone)
            }
            Text(task.note, style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
            if (task.canResume) {
                SecondaryActionButton(
                    label = if (ui.state.resumingTaskId == task.id) "시작하는 중" else "이어서",
                    onClick = { ui.onResume(task) },
                    enabled = canWrite && ui.state.resumingTaskId == null,
                    modifier = Modifier.testTag("assigned-work-task-resume"),
                )
                if (!canWrite) disabledReason?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg2) }
            }
            ui.state.error?.let { NoticeBox("작업을 확인해 주세요", it, tone = NoticeTone.WARN) }
        }
        val request = task.request
        val question = request?.question
        val detail = ui.state.detail?.takeIf { it.taskId == task.id && it.requestId == request?.id }
        val review = detail?.review
        detail?.context?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2) }
        if (request != null && question != null) {
            (review as? WorkTaskReview.Send)?.let { DsCard { WorkSendFacts(it) } }
            SessionQuestionCard(
                userQuestion = SessionUserQuestion(request.id, "in_progress", persistentListOf(question)),
                disabledReason = disabledReason,
                isSending = request.id in parity.answeringRequestIds,
                isSent = request.id in parity.answeredRequestIds,
                errorMessage = parity.questionErrors[request.id],
                onAnswer = { onAnswer?.invoke(request.id, it) },
                expires = false,
            )
        } else if (request != null && ui.state.detailError != null) {
            NoticeBox("내용을 불러오지 못했어요", ui.state.detailError, tone = NoticeTone.WARN)
            SecondaryActionButton("다시 불러오기", ui.onReloadDetail, Modifier.testTag("work-task-detail-retry"))
        } else if (request != null && detail == null) {
            Text("내용을 불러오는 중", style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
        } else if (request != null && review != null) {
            WorkTaskReviewCard(
                title = request.title,
                requestId = request.id,
                review = review,
                disabledReason = disabledReason,
                isSending = ui.state.answeringRequestId == request.id,
                isSent = ui.state.answeredRequestId == request.id,
                errorMessage = ui.state.answerError,
                onAnswer = { ui.onAnswer(task, request.id, it) },
            )
        } else if (request != null) {
            NoticeBox(
                request.title.ifBlank { "확인이 필요해요" },
                "내용을 보고 정해야 해요. 휴대폰에서는 이 요청에 답할 수 없어요.",
                Modifier.testTag("work-task-review-unshown"),
                tone = NoticeTone.WARN,
            )
            val received = detail?.received
            if (received != null || request.options.isNotEmpty()) {
                DsCard(Modifier.testTag("work-task-request-received")) {
                    received?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg) }
                    if (request.options.isNotEmpty()) {
                        Text("가능한 답", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                        request.options.forEach { Text(it.label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg) }
                    }
                }
            }
        } else {
            detail?.outcome?.let { WorkTaskOutcomeCard(it) }
        }
    }
}
