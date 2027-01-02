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
import com.agentflow.mobile.core.designsystem.components.MonoTag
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
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskAttempt
import com.agentflow.mobile.core.model.WorkTaskChildItem
import com.agentflow.mobile.core.model.WorkTaskChildrenCounts
import com.agentflow.mobile.core.model.WorkTaskCompletion
import com.agentflow.mobile.core.model.WorkTaskDetailSnapshot
import com.agentflow.mobile.core.model.WorkTaskItem
import com.agentflow.mobile.core.model.WorkTaskPmSummary
import com.agentflow.mobile.core.model.WorkTaskRequestContent
import com.agentflow.mobile.core.model.WorkTaskRequestDetail
import com.agentflow.mobile.core.model.WorkTaskRequestType
import com.agentflow.mobile.core.model.WorkTaskResultVerification
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryChannel
import com.agentflow.mobile.core.model.WorkTaskSkillDeliveryStatus
import com.agentflow.mobile.core.model.WorkTaskSkillEvidence
import com.agentflow.mobile.core.model.WorkTaskStatus
import com.agentflow.mobile.core.model.WorkTaskTeamState
import com.agentflow.mobile.core.model.WorkTaskTeamSummary
import com.agentflow.mobile.core.model.WorkTaskTodoProgress
import com.agentflow.mobile.core.model.WorkTaskUnblockTarget
import com.agentflow.mobile.core.model.resolveScopedSkillEvidence
import com.agentflow.mobile.core.model.resolveWorkTaskDetailResultVerification
import com.agentflow.mobile.core.model.resolveWorkTaskEvidence
import com.agentflow.mobile.core.model.sanitizeWorkTaskEvidenceText
import com.agentflow.mobile.core.model.splitApprovedWorkTaskPlans
import com.agentflow.mobile.core.model.summarizeWorkTaskResults
import com.agentflow.mobile.core.model.workTaskContinueBlockedReasonKo
import com.agentflow.mobile.core.model.workTaskSkillSourceLabelKo
import com.agentflow.mobile.core.model.workTaskSkillUnobservableNoteKo
import com.agentflow.mobile.viewmodel.PmWorkTasksUiState
import com.agentflow.mobile.viewmodel.WorkTaskListFilter
import java.util.Locale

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
private fun workTaskToneColor(tone: StatusTone): Color {
    val tokens = AgentFlowTokens.colors
    return when (tone) {
        StatusTone.NEEDS -> tokens.needs
        StatusTone.RUNNING -> tokens.fg
        StatusTone.DONE -> tokens.done
        StatusTone.FAILED -> tokens.failed
        StatusTone.IDLE -> tokens.fg3
        else -> tokens.accessibleToneTextColor(tone)
    }
}

@Composable
private fun PmWorkTaskStatusLabel(
    label: String,
    tone: StatusTone,
    modifier: Modifier = Modifier,
) {
    Text(
        text = label,
        style = MaterialTheme.typography.labelMedium,
        fontWeight = FontWeight.Medium,
        color = workTaskToneColor(tone),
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
    pmSummary: WorkTaskPmSummary? = null,
) {
    val tokens = AgentFlowTokens.colors
    val pmTeam = pmSummary?.team
    val triggerLabel = when {
        loadFailed -> "작업 목록 다시 시도"
        taskCount > 0 -> "작업 $taskCount"
        pmTeam != null -> "팀 ${pmTeam.state.labelKo}"
        pmSummary?.hasTeamInfo == true -> "팀 상태"
        else -> "작업 $taskCount"
    }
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
                    text = triggerLabel,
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
    continueDisabledReason: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    var menuOpen by remember { mutableStateOf(false) }
    val limitStoppedTask = task?.takeIf { !isPastAttempt && !isUnverified && it.team?.isLimitStopped == true }
    val barContinueBlockedReason = limitStoppedTask?.let { stoppedTask ->
        workTaskContinueBlockedReasonKo(stoppedTask) ?: if (!canResume) continueDisabledReason else null
    }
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
                    task != null -> PmWorkTaskStatusLabel(task.displayStatusLabelKo, task.displayStatusTone)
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
                if (limitStoppedTask != null) {
                    PrimaryActionButton(
                        label = if (isBusy) "이어 하는 중…" else "이어 하기",
                        enabled = canResume && !isBusy && limitStoppedTask.canResume,
                        onClick = onResume,
                        modifier = Modifier.testTag("work-task-session-continue"),
                    )
                } else if (!isPastAttempt && !isUnverified && task != null && (canPause || canResume)) {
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
        if (!barContinueBlockedReason.isNullOrBlank()) {
            Text(
                text = barContinueBlockedReason,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u)
                    .testTag("work-task-session-continue-reason"),
            )
        }
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
    }
}

@Composable
private fun PmWorkTaskResultsSummaryCard(
    tasks: List<WorkTaskItem>,
    resultVerification: (WorkTaskItem) -> WorkTaskResultVerification = { WorkTaskResultVerification.PRESENT },
    modifier: Modifier = Modifier,
) {
    val (current, earlier) = splitApprovedWorkTaskPlans(tasks)
    if (current.isEmpty()) return
    val tokens = AgentFlowTokens.colors
    val counts = summarizeWorkTaskResults(current, resultVerification)
    val earlierCounts = summarizeWorkTaskResults(earlier, resultVerification)
    val hasEarlier = earlier.isNotEmpty()
    val gateLabel = if (hasEarlier) "최근 계획 완료" else "전체 완료"
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val cells = listOf(
        Triple("required", "필수", counts.required to StatusTone.IDLE),
        Triple("succeeded", "성공", counts.succeeded to StatusTone.DONE),
        Triple("failed", "실패", counts.failed to if (counts.failed > 0) StatusTone.FAILED else StatusTone.IDLE),
        Triple("deferred", "보류", counts.deferred to if (counts.deferred > 0) StatusTone.NEEDS else StatusTone.IDLE),
        Triple("missing", "누락", counts.missing to if (counts.missing > 0) StatusTone.NEEDS else StatusTone.IDLE),
    )

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.lift, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s2_5u)
            .testTag("pm-results-summary-card"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "작업 결과와 근거",
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                color = tokens.fg,
            )
            StatusPill(
                text = if (counts.allComplete) gateLabel else "$gateLabel 아님",
                tone = if (counts.allComplete) StatusTone.DONE else StatusTone.NEEDS,
                modifier = Modifier.testTag("pm-results-overall-gate"),
            )
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .testTag("pm-results-totals"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            cells.forEach { (key, label, valueAndTone) ->
                val (value, tone) = valueAndTone
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                        .background(tokens.s2)
                        .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s1u)
                        .testTag("pm-results-total-$key"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                ) {
                    Text(
                        text = label,
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = "$value",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        color = workTaskToneColor(tone),
                        maxLines = 1,
                    )
                }
            }
        }
        val sumPrefix = if (counts.sum == counts.required) {
            "합계 ${counts.sum} / 필수 ${counts.required} · 코드 작업은 run.done, 비개발 작업은 사람 선택·승인으로 구분합니다."
        } else {
            "합계 불일치 (${counts.sum} / 필수 ${counts.required})"
        }
        Text(
            text = "$sumPrefix 결과 없는 작업과 미검증 요약은 완료로 세지 않습니다.",
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
        )
        if (hasEarlier) {
            Text(
                text = "이전 계획은 따로 셌어요. 성공 ${earlierCounts.succeeded} · 실패 ${earlierCounts.failed} · 보류 ${earlierCounts.deferred} · 누락 ${earlierCounts.missing}",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg2,
                modifier = Modifier.testTag("pm-results-earlier-plans"),
            )
        }
    }
}

internal fun formatWorkTaskChildrenSummaryKo(
    children: WorkTaskChildrenCounts?,
    isChildrenUnobserved: Boolean,
): String? {
    if (isChildrenUnobserved) return "팀원 확인할 수 없음"
    if (children == null || !children.hasAny) return null
    val parts = buildList {
        if (children.running > 0) add("진행 ${children.running}")
        if (children.waiting > 0) add("대기 ${children.waiting}")
        if (children.blocked > 0) add("한도 막힘 ${children.blocked}")
        if (children.done > 0) add("완료 ${children.done}")
        if (children.failed > 0) add("실패 ${children.failed}")
        if (children.cancelled > 0) add("취소 ${children.cancelled}")
        if (children.unconfirmed > 0) add("확인할 수 없음 ${children.unconfirmed}")
    }
    return if (parts.isEmpty()) null else "팀원 ${parts.joinToString(" · ")}"
}

@Composable
fun PmTeamSummaryStrip(
    team: WorkTaskTeamSummary?,
    children: WorkTaskChildrenCounts?,
    isChildrenUnobserved: Boolean,
    title: String = "팀 상태",
    testTag: String = "pm-team-summary",
    canContinueTeam: Boolean = false,
    isContinuingTeam: Boolean = false,
    continueDisabledReason: String? = null,
    continueError: String? = null,
    onContinueTeam: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val childrenText = formatWorkTaskChildrenSummaryKo(children, isChildrenUnobserved)
    if (team == null && childrenText == null) return
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val stateLabel = team?.state?.labelKo ?: "확인할 수 없음"
    val stateTone = team?.state?.tone ?: StatusTone.NEEDS
    val limitStopped = team?.isLimitStopped == true
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s2, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s2_5u)
            .testTag(testTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.SemiBold,
                color = tokens.fg,
            )
            StatusPill(
                text = stateLabel,
                tone = stateTone,
                modifier = Modifier.testTag("$testTag-state"),
            )
        }
        team?.let { t ->
            val teamMeta = buildList {
                add(t.formatUsageLabelKo())
                if (!t.usageComplete) add("확정 전 어림값")
                t.stopReasonLabelKo?.let { add(it) }
            }.joinToString(" · ")
            Text(
                text = teamMeta,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg2,
            )
        }
        childrenText?.let { line ->
            Text(
                text = line,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
        }
        if (limitStopped && onContinueTeam != null) {
            PrimaryActionButton(
                label = if (isContinuingTeam) "이어 하는 중…" else "이어 하기",
                enabled = canContinueTeam && !isContinuingTeam,
                onClick = onContinueTeam,
                modifier = Modifier.testTag("pm-team-continue-btn"),
            )
            if (!canContinueTeam && !continueDisabledReason.isNullOrBlank()) {
                Text(
                    text = continueDisabledReason,
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("pm-team-continue-reason"),
                )
            }
        }
        if (!continueError.isNullOrBlank()) {
            Text(
                text = continueError,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.failed,
                modifier = Modifier.testTag("pm-team-continue-error"),
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun PmWorkTasksListContent(
    state: PmWorkTasksUiState,
    activeSessionId: String?,
    showHeader: Boolean,
    onSelectFilter: (WorkTaskListFilter) -> Unit,
    onOpenTask: (WorkTaskItem) -> Unit,
    onRetry: (() -> Unit)? = null,
    onUnblock: ((WorkTaskUnblockTarget) -> Unit)? = null,
    canContinueTeam: Boolean = false,
    continueTeamDisabledReason: String? = null,
    onContinueTeam: (() -> Unit)? = null,
    canMutateTasks: Boolean = false,
    taskActionDisabledReason: String? = null,
    onResumeTask: ((WorkTaskItem) -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val tasks = state.tasks
    val pmSummary = state.snapshot?.pm
    val needsCount = tasks.count { it.displayStatusTone == StatusTone.NEEDS }
    val runningCount = tasks.count { it.displayStatusTone == StatusTone.RUNNING }
    val buckets = summarizeWorkTaskResults(tasks, state::taskResultVerification)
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
        if (pmSummary != null && pmSummary.hasTeamInfo) {
            PmTeamSummaryStrip(
                team = pmSummary.team,
                children = pmSummary.children,
                isChildrenUnobserved = pmSummary.isChildrenUnobserved,
                canContinueTeam = canContinueTeam,
                isContinuingTeam = state.isContinuingPmTeam,
                continueDisabledReason = continueTeamDisabledReason,
                continueError = state.pmTeamContinueError,
                onContinueTeam = onContinueTeam,
            )
        }
        if (tasks.isNotEmpty()) {
            PmWorkTaskResultsSummaryCard(
                tasks = tasks,
                resultVerification = state::taskResultVerification,
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .testTag("pm-work-tasks-filters"),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                val filterEntries = listOf(
                    WorkTaskListFilter.ALL to "전체 ${tasks.size}",
                    WorkTaskListFilter.NEEDS_REVIEW to "확인 필요 $needsCount",
                    WorkTaskListFilter.RUNNING to "진행 중 $runningCount",
                    WorkTaskListFilter.SUCCEEDED to "성공 ${buckets.succeeded}",
                    WorkTaskListFilter.FAILED to "실패 ${buckets.failed}",
                    WorkTaskListFilter.DEFERRED to "보류 ${buckets.deferred}",
                    WorkTaskListFilter.MISSING to "누락 ${buckets.missing}",
                )
                filterEntries.forEach { (filter, label) ->
                    FilterPill(
                        label = label,
                        selected = state.filter == filter,
                        onClick = { onSelectFilter(filter) },
                        modifier = Modifier.testTag("pm-work-tasks-filter-${filter.name.lowercase()}"),
                    )
                }
            }
            HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        }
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
            tasks.isEmpty() && pmSummary?.hasTeamInfo == true -> {
                val emptyTeamCopy = when (pmSummary.team?.state) {
                    WorkTaskTeamState.STOPPED -> "개별 작업 목록 없이 PM 팀이 멈춰 있습니다."
                    WorkTaskTeamState.FINISHED -> "개별 작업 목록 없이 PM 팀 작업이 끝났습니다."
                    WorkTaskTeamState.STOPPING -> "개별 작업 목록 없이 PM 팀이 멈추고 있습니다."
                    WorkTaskTeamState.RUNNING -> "개별 작업 목록 없이 PM 팀이 동작하고 있습니다."
                    WorkTaskTeamState.UNKNOWN, null -> "개별 작업 목록 없이 PM 팀 상태를 확인하고 있습니다."
                }
                Text(
                    text = emptyTeamCopy,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier
                        .padding(vertical = AgentFlowSpacing.s2u)
                        .testTag("pm-work-tasks-empty-team-copy"),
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
                        val evidence = resolveWorkTaskEvidence(
                            task = task,
                            resultVerification = state.taskResultVerification(task),
                        )
                        val taskBusy = task.id in state.inFlightTaskIds
                        val limitStopped = task.team?.isLimitStopped == true
                        val continueBlockedReason = if (limitStopped) {
                            workTaskContinueBlockedReasonKo(task) ?: if (!canMutateTasks) taskActionDisabledReason else null
                        } else {
                            null
                        }
                        val meta = buildList {
                            if (task.provider.isNotBlank()) add(task.provider)
                            add(evidence.workKindLabel)
                            add("시도 ${task.attempt}")
                            val taskTodo = task.todo
                            if (taskTodo != null) {
                                add("할 일 ${taskTodo.done}/${taskTodo.total}")
                            } else if (task.isTodoUnobserved) {
                                add("할 일 확인할 수 없음")
                            }
                            formatWorkTaskElapsedKo(task.elapsedMs)?.let { add(it) }
                            if (task.isChangedFilesUnobserved) {
                                add("변경 파일 확인할 수 없음")
                            } else if (task.changedFiles != null) {
                                add("변경 파일 ${task.changedFiles}")
                            }
                            formatWorkTaskChildrenSummaryKo(task.children, task.isChildrenUnobserved)?.let { add(it) }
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
                                    text = sanitizeWorkTaskEvidenceText(task.title),
                                    style = MaterialTheme.typography.bodyMedium,
                                    fontWeight = FontWeight.SemiBold,
                                    color = tokens.fg,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s2u),
                                )
                                PmWorkTaskStatusLabel(
                                    label = task.displayStatusLabelKo,
                                    tone = task.displayStatusTone,
                                    modifier = Modifier.testTag("pm-work-task-status-${task.id}"),
                                )
                            }
                            FlowRow(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                            ) {
                                Text(
                                    text = "결과 ${evidence.bucket.labelKo}",
                                    style = MaterialTheme.typography.labelSmall,
                                    fontWeight = FontWeight.Medium,
                                    color = workTaskToneColor(evidence.bucket.tone),
                                    maxLines = 1,
                                    modifier = Modifier
                                        .align(Alignment.CenterVertically)
                                        .testTag("pm-result-outcome-${task.id}"),
                                )
                                if (evidence.submitTone != StatusTone.IDLE) {
                                    StatusPill(
                                        text = evidence.submitChipLabel,
                                        tone = evidence.submitTone,
                                        modifier = Modifier
                                            .align(Alignment.CenterVertically)
                                            .testTag("pm-result-submit-support-${task.id}"),
                                    )
                                }
                                if (meta.isNotEmpty()) {
                                    Text(
                                        text = meta,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = tokens.fg3,
                                        maxLines = 2,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.align(Alignment.CenterVertically),
                                    )
                                }
                            }
                            if (limitStopped) {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                ) {
                                    PrimaryActionButton(
                                        label = if (taskBusy) "이어 하는 중…" else "이어 하기",
                                        enabled = canMutateTasks && task.canResume && !taskBusy && onResumeTask != null,
                                        onClick = { onResumeTask?.invoke(task) },
                                        modifier = Modifier.testTag("pm-work-task-continue-${task.id}"),
                                    )
                                    if (!continueBlockedReason.isNullOrBlank()) {
                                        Text(
                                            text = continueBlockedReason,
                                            style = MaterialTheme.typography.labelSmall,
                                            color = tokens.fg3,
                                            modifier = Modifier
                                                .align(Alignment.CenterVertically)
                                                .testTag("pm-work-task-continue-reason-${task.id}"),
                                        )
                                    }
                                }
                            } else {
                                val unblockTarget = task.unblock
                                if (unblockTarget != null && onUnblock != null) {
                                    SecondaryActionButton(
                                        label = unblockTarget.labelKo,
                                        onClick = { onUnblock(unblockTarget) },
                                        modifier = Modifier.testTag("pm-unblock-${unblockTarget.wire}"),
                                    )
                                }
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
    onUnblock: ((WorkTaskUnblockTarget) -> Unit)? = null,
    canContinueTeam: Boolean = false,
    continueTeamDisabledReason: String? = null,
    onContinueTeam: (() -> Unit)? = null,
    canMutateTasks: Boolean = false,
    taskActionDisabledReason: String? = null,
    onResumeTask: ((WorkTaskItem) -> Unit)? = null,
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
                onUnblock = if (onUnblock != null) {
                    { target ->
                        onDismiss()
                        onUnblock(target)
                    }
                } else {
                    null
                },
                canContinueTeam = canContinueTeam,
                continueTeamDisabledReason = continueTeamDisabledReason,
                onContinueTeam = onContinueTeam,
                canMutateTasks = canMutateTasks,
                taskActionDisabledReason = taskActionDisabledReason,
                onResumeTask = onResumeTask,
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
    onUnblock: ((WorkTaskUnblockTarget) -> Unit)? = null,
    canContinueTeam: Boolean = false,
    continueTeamDisabledReason: String? = null,
    onContinueTeam: (() -> Unit)? = null,
    canMutateTasks: Boolean = false,
    taskActionDisabledReason: String? = null,
    onResumeTask: ((WorkTaskItem) -> Unit)? = null,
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
            onUnblock = onUnblock,
            canContinueTeam = canContinueTeam,
            continueTeamDisabledReason = continueTeamDisabledReason,
            onContinueTeam = onContinueTeam,
            canMutateTasks = canMutateTasks,
            taskActionDisabledReason = taskActionDisabledReason,
            onResumeTask = onResumeTask,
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
    onUnblock: ((WorkTaskUnblockTarget) -> Unit)? = null,
    connectionStale: Boolean = false,
    scopeMatches: Boolean = true,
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

        val effectiveTask = detail?.task?.takeIf {
            it.id == task.id &&
                it.batchId == task.batchId &&
                it.attempt == task.attempt &&
                it.sessionId == task.sessionId
        } ?: task
        val effectiveScopeMatches = scopeMatches &&
            (detail == null || (
                detail.task.id == task.id &&
                    detail.task.batchId == task.batchId &&
                    detail.task.attempt == task.attempt &&
                    detail.task.sessionId == task.sessionId
                ))
        val effectiveStale = connectionStale || detailError != null

        val metaParts = buildList {
            if (effectiveTask.provider.isNotBlank()) add(effectiveTask.provider)
            effectiveTask.model?.takeIf { it.isNotBlank() }?.let { add(sanitizeWorkTaskEvidenceText(it)) }
            if (effectiveTask.attempt > 1) add("시도 ${effectiveTask.attempt}")
            if (effectiveTask.todo == null && effectiveTask.isTodoUnobserved) {
                add("할 일 확인할 수 없음")
            }
            if (effectiveTask.isChangedFilesUnobserved) {
                add("변경 파일 확인할 수 없음")
            } else {
                effectiveTask.changedFiles?.let { add("변경 파일 ${it}개") }
            }
            formatWorkTaskElapsedKo(effectiveTask.elapsedMs)?.let { add(it) }
        }
        if (metaParts.isNotEmpty()) {
            Text(
                text = metaParts.joinToString(" · "),
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
        }

        if (effectiveTask.waitingFor.isNotEmpty()) {
            NoticeBox(
                title = "앞 작업 대기",
                body = effectiveTask.waitingFor.joinToString(", ") { sanitizeWorkTaskEvidenceText(it.title) },
                tone = NoticeTone.INFO,
            )
        }

        effectiveTask.activity?.takeIf { it.isNotBlank() }?.let { activity ->
            Text(
                text = sanitizeWorkTaskEvidenceText(activity),
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
        }

        val unblockTarget = effectiveTask.unblock
        if (unblockTarget != null && onUnblock != null) {
            SecondaryActionButton(
                label = unblockTarget.labelKo,
                onClick = { onUnblock(unblockTarget) },
                modifier = Modifier.testTag("pm-unblock-${unblockTarget.wire}"),
            )
        }

        effectiveTask.todo?.let { todo ->
            WorkTaskTodoProgressSection(todo = todo, taskId = effectiveTask.id)
        }

        WorkTaskEvidenceSection(
            task = effectiveTask,
            detail = detail,
            scopeMatches = effectiveScopeMatches && !isUnverified,
            connectionStale = effectiveStale,
            readError = detailError != null,
        )

        val childItems = detail?.childItems.orEmpty()
        if (effectiveTask.hasTeamInfo || childItems.isNotEmpty()) {
            WorkTaskTeamDetailSection(
                task = effectiveTask,
                childItems = childItems,
            )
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
                        text = sanitizeWorkTaskEvidenceText(completedResult.title),
                        style = MaterialTheme.typography.titleSmall,
                        color = tokens.fg,
                        modifier = Modifier.weight(1f),
                    )
                    StatusPill("완료", StatusTone.DONE)
                }
                completedResult.choice?.let { picked ->
                    Text(
                        text = "선택한 결과: ${sanitizeWorkTaskEvidenceText(picked.title)}",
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
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                Text(
                    text = "지난 시도",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                attempts.forEach { attempt ->
                    val label = "시도 ${attempt.attempt} · ${attempt.status.labelKo}"
                    val sub = attempt.reason?.takeIf { it.isNotBlank() }?.let(::sanitizeWorkTaskEvidenceText)
                    val openable = !attempt.sessionId.isNullOrBlank()
                    val attemptEvidence = resolveScopedSkillEvidence(
                        evidence = attempt.skillEvidence,
                        expectedAttempt = attempt.attempt,
                        expectedSessionId = attempt.sessionId,
                        completion = effectiveTask.completion,
                        scopeMatches = effectiveScopeMatches && !isUnverified,
                        connectionStale = effectiveStale,
                    )
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        NaraRow(
                            title = label,
                            subtitle = sub ?: if (!openable) "대화 없음" else "읽기 전용",
                            onClick = if (openable) {
                                { onOpenPastAttempt(attempt) }
                            } else {
                                null
                            },
                        )
                        WorkTaskSkillEvidenceSection(
                            evidence = attemptEvidence,
                            isChecks = effectiveTask.completion == WorkTaskCompletion.CHECKS,
                            connectionStale = effectiveStale,
                            readError = detailError != null,
                            testTag = "pm-work-task-attempt-evidence-${effectiveTask.id}-${attempt.attempt}",
                            compact = true,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun WorkTaskEvidenceSection(
    task: WorkTaskItem,
    detail: WorkTaskDetailSnapshot?,
    scopeMatches: Boolean,
    connectionStale: Boolean,
    readError: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    val detailUnverified = !scopeMatches || readError || detail == null
    val resultVerification = when {
        readError -> WorkTaskResultVerification.FAILED
        detailUnverified -> WorkTaskResultVerification.PENDING
        else -> resolveWorkTaskDetailResultVerification(task, detail)
    }
    val evidence = resolveWorkTaskEvidence(task, resultVerification = resultVerification)
    val isChecks = task.completion == WorkTaskCompletion.CHECKS
    val scopedSkillEvidence = resolveScopedSkillEvidence(
        evidence = task.skillEvidence,
        expectedAttempt = task.attempt,
        expectedSessionId = task.sessionId,
        completion = task.completion,
        scopeMatches = scopeMatches,
        connectionStale = connectionStale,
    )
    val sourceParts = buildList {
        if (task.provider.isNotBlank()) add(task.provider)
        task.model?.takeIf { it.isNotBlank() }?.let { add(sanitizeWorkTaskEvidenceText(it)) }
        add("시도 ${task.attempt}")
    }
    val completionStateLabel = if (detailUnverified) "미확인" else evidence.completionState
    val resultLabel = if (detailUnverified) "미확인" else evidence.bucket.labelKo
    val resultTone = if (detailUnverified) StatusTone.IDLE else evidence.bucket.tone
    val nextActionLabel = when {
        detailUnverified && readError -> "최신 기록을 불러오지 못했어요."
        detailUnverified -> "최신 결과를 확인해 주세요."
        else -> evidence.nextAction
    }
    val shape = RoundedCornerShape(AgentFlowRadius.md)

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.lift, shape)
            .border(AgentFlowBorder.hairline, tokens.line, shape)
            .padding(AgentFlowSpacing.s2_5u)
            .testTag("pm-result-evidence-${task.id}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Text(
            text = "확인 근거",
            style = MaterialTheme.typography.labelLarge,
            fontWeight = FontWeight.SemiBold,
            color = tokens.fg,
        )
        WorkTaskEvidencePairRow("완료 기준", "${evidence.completionRule} · $completionStateLabel")
        WorkTaskEvidencePairRow(
            label = "제출 지원",
            value = evidence.submitSupport,
            valueColor = workTaskToneColor(evidence.submitTone),
        )
        val runSuffix = if (!detailUnverified && evidence.runRecordLabel != null) " · ${evidence.runRecordLabel}" else ""
        WorkTaskEvidencePairRow(
            label = "실행 결과",
            value = "$resultLabel$runSuffix",
            valueColor = workTaskToneColor(resultTone),
        )
        WorkTaskEvidencePairRow("출처", sourceParts.joinToString(" · "))
        WorkTaskEvidencePairRow("다음 조치", nextActionLabel)
        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
        WorkTaskSkillEvidenceSection(
            evidence = scopedSkillEvidence,
            isChecks = isChecks,
            connectionStale = connectionStale,
            readError = readError,
            testTag = "pm-result-skill-evidence-${task.id}",
            compact = false,
        )
        evidence.reuseNote?.let { note ->
            Text(
                text = note,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
        }
    }
}

@Composable
private fun WorkTaskEvidencePairRow(
    label: String,
    value: String,
    valueColor: Color = AgentFlowTokens.colors.fg,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
            modifier = Modifier.weight(0.32f),
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodySmall,
            color = valueColor,
            modifier = Modifier.weight(0.68f),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WorkTaskSkillEvidenceSection(
    evidence: WorkTaskSkillEvidence?,
    isChecks: Boolean,
    connectionStale: Boolean,
    readError: Boolean,
    testTag: String,
    compact: Boolean,
) {
    val tokens = AgentFlowTokens.colors
    val statusLabel: String
    val statusTone: StatusTone
    val note: String
    val countsText: String?
    val selectiveUnsupported = evidence?.isSelectiveUnsupported == true

    if (evidence == null) {
        statusLabel = "미확인"
        statusTone = StatusTone.IDLE
        note = when {
            readError -> "최신 기록을 불러오지 못했어요."
            connectionStale -> "최신 기록을 확인하고 있어요."
            isChecks -> "코드 작업은 실행 기록에서 확인하세요."
            else -> "이 시도의 전달 기록이 없어요."
        }
        countsText = null
    } else {
        val failureCount = evidence.counts.failureCount
        when (evidence.status) {
            WorkTaskSkillDeliveryStatus.DELIVERED -> {
                statusLabel = "전달 확인"
                statusTone = StatusTone.DONE
                note = "작업자에게 본문을 보냈어요."
            }
            WorkTaskSkillDeliveryStatus.LISTED -> {
                statusLabel = "목록만 제공"
                statusTone = StatusTone.NEEDS
                note = "스킬 목록을 보냈어요."
            }
            WorkTaskSkillDeliveryStatus.FAILED -> {
                statusLabel = "전달 실패"
                statusTone = StatusTone.FAILED
                note = "요청이 거절되었거나 전달 중 오류가 발생했어요."
            }
            WorkTaskSkillDeliveryStatus.UNOBSERVABLE -> {
                statusLabel = "미확인"
                statusTone = StatusTone.IDLE
                note = if (evidence.revokedWithPendingReads) {
                    "전달을 확인하기 전에 연결이 끝났어요."
                } else {
                    workTaskSkillUnobservableNoteKo(evidence.reason)
                }
            }
        }
        val countParts = buildList {
            if (evidence.counts.listAllowedCount > 0) add("목록 ${evidence.counts.listAllowedCount}")
            if (evidence.counts.bodyDeliveredAllowedCount > 0) add("본문 ${evidence.counts.bodyDeliveredAllowedCount}")
            if (evidence.counts.refDeliveredAllowedCount > 0) add("참고 ${evidence.counts.refDeliveredAllowedCount}")
            if (failureCount > 0) add("거절·미일치 $failureCount")
            if (evidence.counts.pendingReadCount > 0) add("대기 ${evidence.counts.pendingReadCount}")
            if (evidence.eventsTruncated) add("기록 일부 생략")
        }
        countsText = countParts.takeIf { it.isNotEmpty() }?.joinToString(" · ")
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag(testTag),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        FlowRow(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            Text(
                text = "스킬 근거",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier.align(Alignment.CenterVertically),
            )
            Text(
                text = statusLabel,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.SemiBold,
                color = workTaskToneColor(statusTone),
                modifier = Modifier.align(Alignment.CenterVertically),
            )
            if (selectiveUnsupported) {
                StatusPill(
                    text = "선택형 미지원",
                    tone = StatusTone.IDLE,
                    modifier = Modifier
                        .align(Alignment.CenterVertically)
                        .testTag("pm-skill-selective-unsupported"),
                )
            }
            Text(
                text = "읽음 미확인",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
                modifier = Modifier
                    .align(Alignment.CenterVertically)
                    .testTag("pm-skill-read-unconfirmed"),
            )
        }
        Text(
            text = note,
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg3,
        )
        if (countsText != null) {
            Text(
                text = countsText,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg2,
            )
        }
        if (!compact && evidence != null && evidence.skills.isNotEmpty()) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                evidence.skills.forEach { skill ->
                    val bodyDelivered = skill.bodyStatus == WorkTaskSkillDeliveryStatus.DELIVERED
                    val refDelivered = skill.referenceStatus == WorkTaskSkillDeliveryStatus.DELIVERED
                    val sentInline = skill.deliveryChannel == WorkTaskSkillDeliveryChannel.INLINE_BODY &&
                        skill.bodyDeliveredToWorker
                    val metaParts = buildList {
                        add(if (skill.missing) "누락" else skill.status.labelKo)
                        skill.deliveryChannel?.let { add(it.labelKo) }
                        if (sentInline) add("본문 직접 전달")
                        if (bodyDelivered || sentInline) {
                            skill.source?.let { add(workTaskSkillSourceLabelKo(it)) }
                            skill.version?.let { add(it) }
                        }
                        if (bodyDelivered) {
                            skill.approvalVersion?.let { add("승인 v$it") }
                            skill.bodyBytes?.let { add("${String.format(Locale.US, "%,d", it)} B") }
                        }
                        if (refDelivered) {
                            skill.referenceBytes?.let { add("참고 ${String.format(Locale.US, "%,d", it)} B") }
                        }
                        if (skill.truncated) add("일부 생략")
                        if (skill.missing || skill.status == WorkTaskSkillDeliveryStatus.FAILED) {
                            skill.reason?.let { add("사유 $it") }
                        }
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(AgentFlowRadius.sm))
                            .background(tokens.s2)
                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = skill.skillId,
                            style = MaterialTheme.typography.labelSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = tokens.fg,
                        )
                        Text(
                            text = metaParts.joinToString(" · "),
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg2,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun WorkTaskTeamDetailSection(
    task: WorkTaskItem,
    childItems: List<WorkTaskChildItem>,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("pm-task-team-${task.id}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        PmTeamSummaryStrip(
            team = task.team,
            children = task.children,
            isChildrenUnobserved = task.isChildrenUnobserved,
            title = "작업 팀",
            testTag = "pm-task-team-summary-${task.id}",
        )
        if (childItems.isNotEmpty()) {
            val parentTeamActive = task.team?.let { team ->
                team.state == WorkTaskTeamState.RUNNING || team.state == WorkTaskTeamState.STOPPING
            } ?: (task.status == WorkTaskStatus.RUNNING)
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                childItems.forEach { child ->
                    val childUnconfirmed = child.isEffectivelyUnconfirmed(parentTeamActive)
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(AgentFlowRadius.sm))
                            .background(tokens.s2)
                            .padding(AgentFlowSpacing.s2u)
                            .testTag("pm-task-child-${child.id}"),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = sanitizeWorkTaskEvidenceText(child.title),
                                style = MaterialTheme.typography.bodySmall,
                                fontWeight = FontWeight.Medium,
                                color = tokens.fg,
                                modifier = Modifier.weight(1f).padding(end = AgentFlowSpacing.s1_5u),
                            )
                            StatusPill(
                                text = child.effectiveStatusLabelKo(parentTeamActive),
                                tone = child.effectiveStatusTone(parentTeamActive),
                                modifier = Modifier.testTag("pm-task-child-status-${child.id}"),
                            )
                        }
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                        ) {
                            if (child.isWatcherRole) {
                                StatusPill(text = "감독", tone = StatusTone.IDLE)
                            } else {
                                child.role?.let { MonoTag(it) }
                            }
                            child.model?.let { MonoTag(sanitizeWorkTaskEvidenceText(it)) }
                            if (!childUnconfirmed && child.status != SubagentStatus.IN_PROGRESS) {
                                child.waiting?.let { StatusPill(text = it.labelKo, tone = StatusTone.NEEDS) }
                            }
                            child.totalTokens?.let { tok ->
                                MonoTag("${String.format(Locale.US, "%,d", tok)} tok")
                            }
                        }
                        child.summary?.let { summaryText ->
                            Text(
                                text = sanitizeWorkTaskEvidenceText(summaryText),
                                style = MaterialTheme.typography.labelSmall,
                                color = tokens.fg2,
                            )
                        }
                    }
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
                text = sanitizeWorkTaskEvidenceText(request.title),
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
