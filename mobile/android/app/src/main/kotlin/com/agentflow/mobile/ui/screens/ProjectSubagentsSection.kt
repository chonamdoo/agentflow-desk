package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.WorkingElapsedFormatter
import com.agentflow.mobile.core.designsystem.components.nara.NaraLoadState
import com.agentflow.mobile.core.designsystem.components.nara.NaraRun
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.SubagentControlPolicy
import com.agentflow.mobile.core.model.SubagentItem
import com.agentflow.mobile.core.model.SubagentStatus
import com.agentflow.mobile.domain.subagent.SubagentItemNotice
import com.agentflow.mobile.domain.subagent.SubagentUiState
import com.agentflow.mobile.ui.components.ProgressRing
import com.agentflow.mobile.viewmodel.ProjectSessionSubagentActions

@Composable
internal fun ProjectSubagentsSection(
    state: SubagentUiState,
    canWrite: Boolean,
    isOffline: Boolean,
    authExpired: Boolean,
    isArchived: Boolean,
    actions: ProjectSessionSubagentActions,
    modifier: Modifier = Modifier,
    parentTurnActive: Boolean = true,
) {
    if (state.items.isEmpty()) return
    val runningCount = state.items.count { it.isActivelyRunning(parentTurnActive) }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .testTag("project_subagents_section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        val doneCount = state.items.count { it.status == SubagentStatus.COMPLETED }
        NaraRun(
            summary = if (runningCount > 0) {
                "분담 작업 $doneCount/${state.items.size} · 실행 중 $runningCount"
            } else {
                "분담 작업 $doneCount/${state.items.size}"
            },
            timeLabel = "${state.items.size}건",
            state = when {
                runningCount > 0 -> NaraLoadState.RUNNING
                state.items.any { it.status == SubagentStatus.FAILED } -> NaraLoadState.FAILED
                else -> NaraLoadState.DONE
            },
            detail = state.items.joinToString("\n") { "${it.title} · ${it.effectiveStatusLabelKo(parentTurnActive)}" },
        )
        state.items.forEach { item ->
            val isStopping = item.itemId in state.stoppingItemIds
            val isStopRequested = item.itemId in state.stopRequestedItemIds
            val isStopUnknown = item.itemId in state.stopUnknownItemIds
            val showStopButton = SubagentControlPolicy.canShowStopControl(
                item = item,
                canWrite = canWrite,
                isOffline = isOffline,
                authExpired = authExpired,
                isArchived = isArchived,
                isStopping = isStopping,
                isStopRequested = isStopRequested,
                isStopUnknown = isStopUnknown,
                parentTurnActive = parentTurnActive,
            )
            SubagentItemCard(
                item = item,
                parentTurnActive = parentTurnActive,
                showStopButton = showStopButton,
                isStopping = isStopping,
                isStopRequested = isStopRequested,
                isStopUnknown = isStopUnknown,
                notice = state.noticesByItemId[item.itemId],
                onStop = { actions.onStopSubagent(item.itemId) },
                onDismissNotice = { actions.onDismissNotice(item.itemId) },
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SubagentItemCard(
    item: SubagentItem,
    parentTurnActive: Boolean,
    showStopButton: Boolean,
    isStopping: Boolean,
    isStopRequested: Boolean,
    isStopUnknown: Boolean,
    notice: SubagentItemNotice?,
    onStop: () -> Unit,
    onDismissNotice: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val effectivelyUnconfirmed = item.isEffectivelyUnconfirmed(parentTurnActive)
    val activelyRunning = item.isActivelyRunning(parentTurnActive)
    DsCard(
        modifier = Modifier
            .fillMaxWidth()
            .testTag("subagent_card_${item.itemId}"),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = item.title,
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
                StatusPill(
                    text = item.effectiveStatusLabelKo(parentTurnActive),
                    tone = item.effectiveStatusTone(parentTurnActive),
                    modifier = Modifier.testTag("subagent_status_${item.itemId}"),
                )
            }

            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                item.agentType?.let { MonoTag(it) }
                item.model?.let { MonoTag(it) }
                if (!effectivelyUnconfirmed) {
                    item.waiting?.let { waitingKind ->
                        if (item.status != SubagentStatus.IN_PROGRESS) {
                            StatusPill(
                                text = waitingKind.labelKo,
                                tone = StatusTone.NEEDS,
                                modifier = Modifier.testTag("subagent_waiting_${item.itemId}"),
                            )
                        }
                    }
                }
                if (activelyRunning && !showStopButton && !isStopping && !isStopRequested && !isStopUnknown) {
                    StatusPill(
                        text = "관찰 전용",
                        tone = StatusTone.IDLE,
                        modifier = Modifier.testTag("subagent_observe_only_${item.itemId}"),
                    )
                }
                if (isStopRequested) {
                    StatusPill(
                        text = NaraStoppedWorkCopy.STOP_REQUESTED,
                        tone = StatusTone.NEEDS,
                        modifier = Modifier.testTag("subagent_stop_requested_${item.itemId}"),
                    )
                }
                if (isStopUnknown) {
                    StatusPill(
                        text = NaraStoppedWorkCopy.STOP_UNKNOWN,
                        tone = StatusTone.FAILED,
                        modifier = Modifier.testTag("subagent_stop_unknown_${item.itemId}"),
                    )
                }
            }

            item.summary?.let { summaryText ->
                Text(
                    text = summaryText,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                )
            }

            item.stats?.let { stats ->
                val parts = buildList {
                    stats.toolUses?.let { add("도구 ${it}회") }
                    stats.totalTokens?.let { add("${it} tok") }
                    stats.durationMs?.let { ms ->
                        if (ms >= 1_000L) add(WorkingElapsedFormatter.format(ms)) else add("${ms}ms")
                    }
                }
                if (parts.isNotEmpty()) {
                    Text(
                        text = parts.joinToString(" · "),
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg3,
                    )
                }
            }

            if (isStopping) {
                Row(
                    modifier = Modifier.testTag("subagent_stopping_${item.itemId}"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ProgressRing(
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.fg3,
                    )
                    Text(
                        text = "중지 요청 중…",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg2,
                    )
                }
            } else if (showStopButton) {
                SecondaryActionButton(
                    label = "중지",
                    onClick = onStop,
                    modifier = Modifier.testTag("subagent_stop_btn_${item.itemId}"),
                )
            }

            notice?.let { itemNotice ->
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
                    NoticeBox(
                        title = if (itemNotice.isError) "하위 에이전트 중지 안내" else "중지 요청 접수",
                        body = itemNotice.message,
                        tone = if (itemNotice.isError) NoticeTone.DANGER else NoticeTone.INFO,
                        modifier = Modifier.testTag("subagent_notice_${item.itemId}"),
                    )
                    SecondaryActionButton(
                        label = "안내 닫기",
                        onClick = onDismissNotice,
                        modifier = Modifier.testTag("subagent_notice_dismiss_${item.itemId}"),
                    )
                }
            }
        }
    }
}
