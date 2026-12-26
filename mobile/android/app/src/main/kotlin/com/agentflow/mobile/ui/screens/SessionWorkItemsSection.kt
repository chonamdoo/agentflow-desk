package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemHistoryEntry
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SessionWorkItemsSection(
    sessionId: String,
    state: SessionWorkItemsUiState,
    canEdit: Boolean,
    lockReason: ProjectSessionComposerLockReason?,
    isArchived: Boolean = false,
    actions: SessionWorkItemsActions,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var showComposer by remember(sessionId) { mutableStateOf(false) }
    var draftTitle by remember(sessionId) { mutableStateOf("") }
    var draftAssignee by remember(sessionId) { mutableStateOf("") }
    var draftConstraint by remember(sessionId) { mutableStateOf("") }
    var handledCreateSeq by remember(sessionId) { mutableLongStateOf(state.createSuccessSeq) }

    LaunchedEffect(sessionId, state.createSuccessSeq) {
        if (state.createSuccessSeq > handledCreateSeq) {
            handledCreateSeq = state.createSuccessSeq
            if (!state.createSuccessFromTodoSheet) {
                draftTitle = ""
                draftAssignee = ""
                draftConstraint = ""
                showComposer = false
            }
        }
    }

    val openCount = state.items.count { !it.status.isTerminal }
    val totalCount = state.items.size
    val summaryText = if (totalCount == 0) "0건" else "미완료 $openCount / 전체 $totalCount"
    val summaryTone = when {
        totalCount == 0 -> StatusTone.IDLE
        openCount == 0 -> StatusTone.DONE
        else -> StatusTone.RUNNING
    }

    DsCard(modifier = modifier.fillMaxWidth().testTag("session_work_items_card")) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text(
                    text = "할 일",
                    style = MaterialTheme.typography.titleSmall,
                    color = tokens.fg,
                )
                Text(
                    text = if (state.isRunDoneTruth) {
                        "원장 권한: ${state.completionAuthority}"
                    } else {
                        "완료 판정(run.done) · 보고 TODO · 봇 B2 체크리스트와 분리됨"
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            StatusPill(text = summaryText, tone = summaryTone)
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        ) {
            SecondaryActionButton(
                label = if (state.showHistory) "이력 닫기" else "감사 이력",
                onClick = { actions.onToggleHistory(null) },
                modifier = Modifier.weight(1f).testTag("work_items_history_btn"),
            )
            SecondaryActionButton(
                label = "새로고침",
                onClick = actions.onRefresh,
                enabled = !state.isLoading && !state.isMutating,
                modifier = Modifier.weight(1f).testTag("work_items_refresh_btn"),
            )
        }

        if (state.errorMessage != null) {
            NoticeBox(
                title = "작업 체크리스트 확인 필요",
                body = state.errorMessage,
                tone = NoticeTone.DANGER,
            )
        } else if (state.noticeMessage != null) {
            NoticeBox(
                title = "동기화 안내",
                body = state.noticeMessage,
                tone = NoticeTone.INFO,
            )
        }

        if (!canEdit) {
            val readOnlyBody = workItemsReadOnlyBody(lockReason, isArchived)
            if (readOnlyBody != null) {
                Text(
                    text = readOnlyBody,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("work_items_lock_notice"),
                )
            }
        }

        if (state.isLoading && state.items.isEmpty()) {
            Text(
                text = "작업 체크리스트를 불러오는 중…",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        } else if (state.items.isEmpty()) {
            Text(
                text = "등록된 세션 작업 항목이 없습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("work_items_empty_text"),
            )
        } else {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                state.items.forEach { item ->
                    SessionWorkItemRow(
                        sessionId = sessionId,
                        item = item,
                        canEdit = canEdit && !state.isMutating,
                        transitionSuccessSeq = state.transitionSuccessSeq,
                        lastTransitionedItemId = state.lastTransitionedItemId,
                        onTransition = { nextStatus, evidenceRef ->
                            actions.onTransitionItem(item.id, nextStatus, evidenceRef)
                        },
                        onShowHistory = { actions.onToggleHistory(item.id) },
                    )
                }
            }
        }

        if (canEdit) {
            if (!showComposer) {
                SecondaryActionButton(
                    label = "작업 항목 추가",
                    onClick = { showComposer = true },
                    enabled = !state.isMutating,
                    modifier = Modifier.fillMaxWidth().testTag("work_items_open_add_btn"),
                )
            } else {
                HorizontalDivider(color = tokens.line)
                val fieldShape = RoundedCornerShape(AgentFlowRadius.md)
                val fieldColors = OutlinedTextFieldDefaults.colors(
                    focusedTextColor = tokens.fg,
                    unfocusedTextColor = tokens.fg,
                    focusedBorderColor = tokens.action,
                    unfocusedBorderColor = tokens.line2,
                    focusedContainerColor = tokens.s1,
                    unfocusedContainerColor = tokens.s1,
                )
                OutlinedTextField(
                    value = draftTitle,
                    onValueChange = { draftTitle = it },
                    label = { Text("작업 제목") },
                    singleLine = true,
                    shape = fieldShape,
                    colors = fieldColors,
                    modifier = Modifier.fillMaxWidth().testTag("work_items_title_input"),
                )
                OutlinedTextField(
                    value = draftAssignee,
                    onValueChange = { draftAssignee = it },
                    label = { Text("담당 (선택)") },
                    singleLine = true,
                    shape = fieldShape,
                    colors = fieldColors,
                    modifier = Modifier.fillMaxWidth().testTag("work_items_assignee_input"),
                )
                OutlinedTextField(
                    value = draftConstraint,
                    onValueChange = { draftConstraint = it },
                    label = { Text("제약·종결 조건 (선택)") },
                    singleLine = true,
                    shape = fieldShape,
                    colors = fieldColors,
                    modifier = Modifier.fillMaxWidth().testTag("work_items_constraint_input"),
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    SecondaryActionButton(
                        label = "취소",
                        onClick = { showComposer = false },
                        enabled = !state.isMutating,
                        modifier = Modifier.weight(1f),
                    )
                    PrimaryActionButton(
                        label = if (state.isMutating) "저장 중…" else "저장",
                        onClick = {
                            val title = draftTitle.trim()
                            if (title.isNotEmpty()) {
                                actions.onCreateItem(
                                    title,
                                    draftAssignee.trim().ifEmpty { null },
                                    draftConstraint.trim().ifEmpty { null },
                                )
                            }
                        },
                        enabled = !state.isMutating && draftTitle.trim().isNotEmpty(),
                        modifier = Modifier.weight(1f).testTag("work_items_save_btn"),
                    )
                }
            }
        }

        if (state.showHistory) {
            HorizontalDivider(color = tokens.line)
            SessionWorkItemsHistoryBlock(
                entries = state.history,
                isLoading = state.isLoadingHistory,
                filterItemId = state.historyFilterItemId,
            )
        }
    }
}

internal fun workItemsReadOnlyBody(
    lockReason: ProjectSessionComposerLockReason?,
    isArchived: Boolean,
): String? = when {
    lockReason == ProjectSessionComposerLockReason.READ_ONLY ->
        "보기만 권한(mobile:readonly)에서는 작업 항목 조회와 이력 확인만 가능합니다."
    lockReason == ProjectSessionComposerLockReason.AUTH_EXPIRED ->
        "기기 인증이 해제되거나 만료되어 작업 항목을 변경할 수 없습니다."
    lockReason == ProjectSessionComposerLockReason.OFFLINE ->
        "오프라인 상태에서는 작업 항목을 수정할 수 없습니다."
    lockReason == ProjectSessionComposerLockReason.ESTOP ->
        "전체 정지 중에는 작업 항목을 수정할 수 없습니다."
    lockReason == ProjectSessionComposerLockReason.HOST_MAINTENANCE ->
        "호스트 점검 중에는 작업 항목을 수정할 수 없습니다."
    lockReason == ProjectSessionComposerLockReason.SYNCING ->
        "세션 상태를 동기화하고 있습니다…"
    isArchived ->
        "보관된 세션에서는 작업 항목 조회와 이력 확인만 가능합니다."
    else -> null
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SessionWorkItemRow(
    sessionId: String,
    item: SessionWorkItem,
    canEdit: Boolean,
    transitionSuccessSeq: Long,
    lastTransitionedItemId: String?,
    onTransition: (SessionWorkItemStatus, String?) -> Unit,
    onShowHistory: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var evidenceDraft by remember(sessionId, item.id) { mutableStateOf("") }
    var handledTransitionSeq by remember(sessionId, item.id) { mutableLongStateOf(transitionSuccessSeq) }

    LaunchedEffect(sessionId, item.id, transitionSuccessSeq, lastTransitionedItemId) {
        if (transitionSuccessSeq > handledTransitionSeq) {
            handledTransitionSeq = transitionSuccessSeq
            if (lastTransitionedItemId == item.id) {
                evidenceDraft = ""
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = AgentFlowSpacing.s1u)
            .testTag("work_item_row_${item.id}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        HorizontalDivider(color = tokens.line)
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = item.title,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
            StatusPill(text = item.status.labelKo, tone = item.status.tone)
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
        ) {
            MonoTag("r${item.revision}")
            if (item.pinned) {
                MonoTag("고정")
            }
            if (item.humanProtected) {
                MonoTag("사용자 보호")
            }
            item.lastEditor?.let { actor ->
                MonoTag("최근 편집:${actor.labelKo}")
            }
            item.assignee?.takeIf { it.isNotBlank() }?.let { MonoTag("담당:$it") }
            if (item.dependsOn.isNotEmpty()) {
                MonoTag("의존:${item.dependsOn.joinToString(",")}")
            }
        }
        item.verbatimConstraint?.takeIf { it.isNotBlank() }?.let { constraint ->
            Text(
                text = "제약: $constraint",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        item.evidenceRef?.takeIf { it.isNotBlank() }?.let { evidence ->
            Text(
                text = "종결 근거: $evidence",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
            )
        }
        if (canEdit && !item.status.isTerminal) {
            val fieldShape = RoundedCornerShape(AgentFlowRadius.md)
            val fieldColors = OutlinedTextFieldDefaults.colors(
                focusedTextColor = tokens.fg,
                unfocusedTextColor = tokens.fg,
                focusedBorderColor = tokens.action,
                unfocusedBorderColor = tokens.line2,
                focusedContainerColor = tokens.s1,
                unfocusedContainerColor = tokens.s1,
            )
            val trimmedEvidence = evidenceDraft.trim()
            OutlinedTextField(
                value = evidenceDraft,
                onValueChange = { evidenceDraft = it },
                label = { Text("종결 근거 (완료 확인 시 필수)") },
                singleLine = true,
                shape = fieldShape,
                colors = fieldColors,
                modifier = Modifier.fillMaxWidth().testTag("work_item_evidence_input_${item.id}"),
            )
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    if (item.status != SessionWorkItemStatus.IN_PROGRESS) {
                        SecondaryActionButton(
                            label = "진행",
                            onClick = { onTransition(SessionWorkItemStatus.IN_PROGRESS, null) },
                            modifier = Modifier.weight(1f).testTag("work_item_start_${item.id}"),
                        )
                    }
                    SecondaryActionButton(
                        label = "완료 확인",
                        onClick = { onTransition(SessionWorkItemStatus.VERIFIED_DONE, trimmedEvidence) },
                        enabled = trimmedEvidence.isNotEmpty(),
                        modifier = Modifier.weight(1f).testTag("work_item_verify_${item.id}"),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    SecondaryActionButton(
                        label = "제외",
                        onClick = { onTransition(SessionWorkItemStatus.DROPPED_BY_USER, trimmedEvidence.ifEmpty { null }) },
                        modifier = Modifier.weight(1f).testTag("work_item_drop_${item.id}"),
                    )
                    SecondaryActionButton(
                        label = "항목 이력",
                        onClick = onShowHistory,
                        modifier = Modifier.weight(1f).testTag("work_item_history_${item.id}"),
                    )
                }
            }
        } else {
            if (canEdit) {
                SecondaryActionButton(
                    label = "다시 열기",
                    onClick = { onTransition(SessionWorkItemStatus.OPEN, null) },
                    modifier = Modifier.fillMaxWidth().testTag("work_item_reopen_${item.id}"),
                )
            }
            SecondaryActionButton(
                label = "항목 이력",
                onClick = onShowHistory,
                modifier = Modifier.fillMaxWidth().testTag("work_item_history_${item.id}"),
            )
        }
    }
}

@Composable
internal fun SessionWorkItemsHistoryBlock(
    entries: List<SessionWorkItemHistoryEntry>,
    isLoading: Boolean,
    filterItemId: String?,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier.fillMaxWidth().testTag("work_items_history_panel"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Text(
            text = if (filterItemId == null) "종결·변경 감사 이력" else "항목 감사 이력 ($filterItemId)",
            style = MaterialTheme.typography.titleSmall,
            color = tokens.fg,
        )
        if (isLoading && entries.isEmpty()) {
            Text(
                text = "감사 이력을 불러오는 중…",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        } else if (entries.isEmpty()) {
            Text(
                text = "기록된 작업 변경 이력이 없습니다.",
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        } else {
            entries.forEach { entry ->
                val fromStatus = entry.fromStatus
                val transition = if (fromStatus != null) {
                    "${fromStatus.labelKo} → ${entry.toStatus.labelKo}"
                } else {
                    entry.toStatus.labelKo
                }
                val evidencePart = entry.evidenceRef?.takeIf { it.isNotBlank() }?.let { " · 근거:$it" }.orEmpty()
                Text(
                    text = "[r${entry.revision}] ${entry.title} · ${entry.actionLabelKo} ($transition) · ${entry.actorLabelKo}$evidencePart",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                )
            }
        }
    }
}
