package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraBackHandler
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SessionWorkItem
import com.agentflow.mobile.core.model.SessionWorkItemStatus
import com.agentflow.mobile.viewmodel.SessionWorkItemsActions
import com.agentflow.mobile.viewmodel.SessionWorkItemsUiState

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SessionTodoSheet(
    sessionId: String,
    state: SessionWorkItemsUiState,
    canEdit: Boolean,
    lockReason: ProjectSessionComposerLockReason?,
    isArchived: Boolean,
    actions: SessionWorkItemsActions,
    onDismiss: () -> Unit,
    streamNote: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    val controller = LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    val sheetId = "session-todo:$sessionId"
    var admitted by remember(controller, sheetId) { mutableStateOf(controller == null) }
    DisposableEffect(controller, sheetId) {
        if (controller != null) {
            admitted = controller.openSheet(sheetId) { currentOnDismiss() }
        }
        onDispose {
            if (controller != null && admitted) {
                controller.clearSheetSlot(sheetId)
            }
        }
    }
    if (!admitted) return
    val dismissAction: () -> Unit = {
        if (controller != null) controller.closeSheet(sheetId) else currentOnDismiss()
    }
    LocalNaraBackHandler.current?.invoke(true, dismissAction)
    AgentFlowModalBottomSheet(onDismissRequest = dismissAction) {
        Column(modifier = Modifier.fillMaxWidth().imePadding().testTag("session_todo_sheet")) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(start = AgentFlowSpacing.s4u, end = AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "할 일",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f).semantics { heading() },
                )
                Box(
                    modifier = Modifier
                        .size(AgentFlowSpacing.s8u)
                        .clip(RoundedCornerShape(AgentFlowRadius.md))
                        .clickable(role = Role.Button, onClick = dismissAction)
                        .semantics { contentDescription = "할 일 창 닫기" }
                        .testTag("session_todo_close"),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = DsIcons.Close,
                        contentDescription = null,
                        tint = tokens.fg,
                        modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                    )
                }
            }
            HorizontalDivider(color = tokens.line)
            Column(
                modifier = Modifier
                    .weight(1f, fill = false)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                streamNote?.let {
                    Text(
                        text = it,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        modifier = Modifier.testTag("session_todo_stream_unsupported"),
                    )
                }
                SessionTodoContent(sessionId, state, canEdit, lockReason, isArchived, actions)
            }
        }
    }
}

@Composable
private fun SessionTodoContent(
    sessionId: String,
    state: SessionWorkItemsUiState,
    canEdit: Boolean,
    lockReason: ProjectSessionComposerLockReason?,
    isArchived: Boolean,
    actions: SessionWorkItemsActions,
) {
    val tokens = AgentFlowTokens.colors
    var adding by rememberSaveable(sessionId) { mutableStateOf(false) }
    val addFormState = rememberSaveableStateHolder()
    var expandedId by rememberSaveable(sessionId) { mutableStateOf<String?>(null) }
    val evidenceDrafts = remember(sessionId) { mutableStateMapOf<String, String>() }
    var handledCreateSeq by remember(sessionId) { mutableLongStateOf(state.createSuccessSeq) }
    var handledTransitionSeq by remember(sessionId) { mutableLongStateOf(state.transitionSuccessSeq) }

    LaunchedEffect(sessionId, state.createSuccessSeq) {
        if (state.createSuccessSeq > handledCreateSeq) {
            handledCreateSeq = state.createSuccessSeq
            if (state.createSuccessFromTodoSheet) {
                adding = false
                addFormState.removeState(sessionId)
            }
        }
    }
    LaunchedEffect(sessionId, state.transitionSuccessSeq) {
        if (state.transitionSuccessSeq > handledTransitionSeq) {
            handledTransitionSeq = state.transitionSuccessSeq
            state.lastTransitionedItemId?.let { evidenceDrafts.remove(it) }
            if (expandedId == state.lastTransitionedItemId) expandedId = null
        }
    }

    val doneCount = state.items.count { it.status == SessionWorkItemStatus.VERIFIED_DONE }
    val liveCount = state.items.count { it.status != SessionWorkItemStatus.DROPPED_BY_USER }
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            text = "$doneCount/$liveCount",
            style = MaterialTheme.typography.titleSmall,
            color = tokens.fg,
            modifier = Modifier.weight(1f).semantics { heading() },
        )
        if (canEdit) {
            TodoLinkButton(
                label = if (adding) "닫기" else "추가",
                onClick = {
                    adding = !adding
                    if (!adding) addFormState.removeState(sessionId)
                },
                leadingIcon = if (adding) DsIcons.Close else DsIcons.Plus,
                modifier = Modifier.testTag("session_todo_add_btn"),
            )
        }
    }

    Text(
        text = "직접 관리하는 목록이에요. 대화에 보이는 AI의 할 일과 따로 저장돼요.",
        style = MaterialTheme.typography.bodySmall,
        color = tokens.fg3,
        modifier = Modifier.testTag("session_todo_source_note"),
    )

    if (state.errorMessage != null) {
        NoticeBox(title = "작업 체크리스트 확인 필요", body = state.errorMessage, tone = NoticeTone.DANGER)
    } else if (state.noticeMessage != null) {
        NoticeBox(title = "동기화 안내", body = state.noticeMessage, tone = NoticeTone.INFO)
    }
    if (!canEdit) {
        workItemsReadOnlyBody(lockReason, isArchived)?.let { body ->
            Text(
                text = body,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
                modifier = Modifier.testTag("session_todo_lock_notice"),
            )
        }
    }

    if (canEdit && adding) {
        addFormState.SaveableStateProvider(sessionId) {
            SessionTodoAddForm(sessionId, state.isMutating, actions.onCreateTodoSheetItem)
        }
    }

    if (state.items.isEmpty()) {
        Text(
            text = if (state.isLoading) "작업 체크리스트를 불러오는 중…" else "등록된 세션 작업 항목이 없습니다.",
            style = MaterialTheme.typography.bodySmall,
            color = tokens.fg3,
        )
    } else {
        Column {
            state.items.forEach { item ->
                SessionTodoRow(
                    item = item,
                    expanded = expandedId == item.id,
                    canEdit = canEdit,
                    isMutating = state.isMutating,
                    evidence = evidenceDrafts[item.id].orEmpty(),
                    onEvidenceChange = { evidenceDrafts[item.id] = it },
                    onToggle = { expandedId = if (expandedId == item.id) null else item.id },
                    onTransition = { status, evidence -> actions.onTransitionItem(item.id, status, evidence) },
                    onShowHistory = { actions.onToggleHistory(item.id) },
                )
            }
        }
    }

    HorizontalDivider(color = tokens.line)
    val loadedCount = state.history.size.takeIf { it > 0 && state.showHistory && state.historyFilterItemId == null }
    TodoLinkButton(
        label = listOfNotNull("바뀐 기록", loadedCount?.toString()).joinToString(" "),
        onClick = { actions.onToggleHistory(null) },
        trailingIcon = if (state.showHistory) DsIcons.ChevronDown else DsIcons.Chevron,
        modifier = Modifier.fillMaxWidth().testTag("session_todo_history_btn"),
    )
    if (state.showHistory) {
        Box(modifier = Modifier.testTag("session_todo_history_panel")) {
            SessionWorkItemsHistoryBlock(
                entries = state.history,
                isLoading = state.isLoadingHistory,
                filterItemId = state.historyFilterItemId,
            )
        }
    }
    TodoLinkButton(
        label = "새로고침",
        onClick = actions.onRefresh,
        enabled = !state.isLoading && !state.isMutating,
        leadingIcon = DsIcons.Retry,
        modifier = Modifier.fillMaxWidth().testTag("session_todo_refresh_btn"),
    )
}

@Composable
private fun SessionTodoAddForm(
    sessionId: String,
    isMutating: Boolean,
    onCreate: (title: String, assignee: String?, constraint: String?) -> Unit,
) {
    var title by rememberSaveable(sessionId) { mutableStateOf("") }
    var assignee by rememberSaveable(sessionId) { mutableStateOf("") }
    var constraint by rememberSaveable(sessionId) { mutableStateOf("") }
    SessionTodoField(title, { title = it }, "할 일", "session_todo_title_input")
    SessionTodoField(constraint, { constraint = it }, "지킬 것 (선택)", "session_todo_constraint_input")
    SessionTodoField(assignee, { assignee = it }, "담당 (선택)", "session_todo_assignee_input")
    PrimaryActionButton(
        label = if (isMutating) "저장 중…" else "저장",
        onClick = {
            onCreate(title.trim(), assignee.trim().ifEmpty { null }, constraint.trim().ifEmpty { null })
        },
        enabled = !isMutating && title.isNotBlank(),
        modifier = Modifier.fillMaxWidth().testTag("session_todo_save_btn"),
    )
}

@Composable
private fun SessionTodoField(value: String, onValueChange: (String) -> Unit, hint: String, tag: String) {
    val tokens = AgentFlowTokens.colors
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        placeholder = { Text(hint) },
        singleLine = true,
        shape = RoundedCornerShape(AgentFlowRadius.md),
        colors = OutlinedTextFieldDefaults.colors(
            focusedTextColor = tokens.fg,
            unfocusedTextColor = tokens.fg,
            focusedBorderColor = tokens.action,
            unfocusedBorderColor = tokens.line2,
            focusedContainerColor = tokens.s1,
            unfocusedContainerColor = tokens.s1,
        ),
        modifier = Modifier
            .fillMaxWidth()
            .semantics { contentDescription = hint }
            .testTag(tag),
    )
}

@Composable
private fun SessionTodoRow(
    item: SessionWorkItem,
    expanded: Boolean,
    canEdit: Boolean,
    isMutating: Boolean,
    evidence: String,
    onEvidenceChange: (String) -> Unit,
    onToggle: () -> Unit,
    onTransition: (SessionWorkItemStatus, String?) -> Unit,
    onShowHistory: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val statusLabel = when (item.status) {
        SessionWorkItemStatus.OPEN -> null
        SessionWorkItemStatus.IN_PROGRESS -> "진행 중"
        SessionWorkItemStatus.BLOCKED -> "막힘"
        SessionWorkItemStatus.VERIFIED_DONE -> "완료"
        SessionWorkItemStatus.DROPPED_BY_USER -> "뺌"
    }
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(AgentFlowRadius.md))
                .background(if (expanded) tokens.s2 else tokens.sheetBg)
                .clickable(role = Role.Button, onClick = onToggle)
                .heightIn(min = AgentFlowSpacing.s8u)
                .semantics { stateDescription = statusLabel ?: "시작 전" }
                .testTag("session_todo_row_${item.id}")
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TodoMarker(
                when (item.status) {
                    SessionWorkItemStatus.VERIFIED_DONE -> TodoMarkerKind.DONE
                    SessionWorkItemStatus.IN_PROGRESS -> TodoMarkerKind.RUNNING
                    SessionWorkItemStatus.BLOCKED -> TodoMarkerKind.BLOCKED
                    SessionWorkItemStatus.OPEN, SessionWorkItemStatus.DROPPED_BY_USER -> TodoMarkerKind.OPEN
                },
            )
            Text(
                text = item.title,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
            statusLabel?.let { Text(text = it, style = MaterialTheme.typography.labelMedium, color = tokens.fg2) }
        }
        if (expanded) {
            SessionTodoDetail(item, canEdit, isMutating, evidence, onEvidenceChange, onTransition, onShowHistory)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun SessionTodoDetail(
    item: SessionWorkItem,
    canEdit: Boolean,
    isMutating: Boolean,
    evidence: String,
    onEvidenceChange: (String) -> Unit,
    onTransition: (SessionWorkItemStatus, String?) -> Unit,
    onShowHistory: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier.fillMaxWidth().padding(start = AgentFlowLegacySpacing.dp18, top = AgentFlowSpacing.s2u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        val proof = item.evidenceRef?.takeIf { it.isNotBlank() }
        listOfNotNull(
            item.verbatimConstraint?.takeIf { it.isNotBlank() }?.let { "지킬 것" to it },
            item.assignee?.takeIf { it.isNotBlank() }?.let { "담당" to it },
            item.dependsOn.takeIf { it.isNotEmpty() }?.let { "먼저 할 것" to it.joinToString(", ") },
            proof?.let { "근거" to it },
            if (item.status.isTerminal && proof == null) {
                "상태" to if (item.status == SessionWorkItemStatus.DROPPED_BY_USER) "목록에서 뺐어요" else "끝났어요"
            } else {
                null
            },
        ).forEach { (name, value) ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Text(text = name, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                Text(
                    text = value,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
            }
        }
        if (canEdit && !item.status.isTerminal) {
            val trimmed = evidence.trim()
            SessionTodoField(evidence, onEvidenceChange, "끝난 근거. 예: 검사 통과", "session_todo_evidence_${item.id}")
            PrimaryActionButton(
                label = "완료",
                onClick = { onTransition(SessionWorkItemStatus.VERIFIED_DONE, trimmed) },
                enabled = !isMutating && trimmed.isNotEmpty(),
                modifier = Modifier.fillMaxWidth().testTag("session_todo_done_${item.id}"),
            )
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (item.status != SessionWorkItemStatus.IN_PROGRESS) {
                    SecondaryActionButton(
                        label = "진행",
                        onClick = { onTransition(SessionWorkItemStatus.IN_PROGRESS, null) },
                        enabled = !isMutating,
                        modifier = Modifier.weight(1f).testTag("session_todo_start_${item.id}"),
                    )
                }
                if (item.status != SessionWorkItemStatus.BLOCKED) {
                    SecondaryActionButton(
                        label = "막힘",
                        onClick = { onTransition(SessionWorkItemStatus.BLOCKED, null) },
                        enabled = !isMutating,
                        modifier = Modifier.weight(1f).testTag("session_todo_block_${item.id}"),
                    )
                }
                SecondaryActionButton(
                    label = "빼기",
                    onClick = { onTransition(SessionWorkItemStatus.DROPPED_BY_USER, trimmed.ifEmpty { null }) },
                    enabled = !isMutating,
                    modifier = Modifier.weight(1f).testTag("session_todo_drop_${item.id}"),
                )
            }
        } else if (canEdit) {
            SecondaryActionButton(
                label = "다시 열기",
                onClick = { onTransition(SessionWorkItemStatus.OPEN, null) },
                enabled = !isMutating,
                modifier = Modifier.fillMaxWidth().testTag("session_todo_reopen_${item.id}"),
            )
        }
        TodoLinkButton(
            label = "이 항목 기록",
            onClick = onShowHistory,
            modifier = Modifier.testTag("session_todo_item_history_${item.id}"),
        )
    }
}
