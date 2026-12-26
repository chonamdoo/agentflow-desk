package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.SessionQueuedMessage
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.viewmodel.ProjectSessionUiState
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SessionParityViewModel
import kotlinx.coroutines.flow.Flow

@Composable
fun SessionCompactAction(
    enabled: Boolean,
    isCompacting: Boolean,
    noticeMessage: String?,
    errorMessage: String?,
    onCompact: () -> Unit,
    modifier: Modifier = Modifier,
    blockedReason: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    var confirming by remember { mutableStateOf(false) }
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
        SecondaryActionButton(
            label = if (isCompacting) "세션 압축 중" else "세션 압축",
            onClick = { confirming = true },
            enabled = enabled && !isCompacting,
            modifier = Modifier.testTag("project-session-compact-button"),
        )
        if (!enabled && !blockedReason.isNullOrBlank()) {
            Text(
                text = blockedReason,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        noticeMessage?.let { msg ->
            NoticeBox("세션 압축 완료", msg, emphasized = false)
        }
        errorMessage?.let { err ->
            NoticeBox("세션 압축 실패", err, tone = NoticeTone.DANGER)
        }
    }
    if (confirming) {
        val spec = NaraAlertSpec(
            title = "이 세션을 압축할까요?",
            body = "실행 중인 턴을 중단하고 재개 토큰을 제거합니다. 실행 중이었다면 줄 선 말을 압축한 뒤 차례로 보냅니다.",
            confirmLabel = "압축 실행",
            cancelLabel = "취소",
            onConfirm = {
                confirming = false
                onCompact()
            },
            onDismiss = { confirming = false },
        )
        NaraAlert(
            spec = spec,
            onConfirm = {
                confirming = false
                onCompact()
            },
            onDismiss = { confirming = false },
        )
    }
}

internal fun toolApprovalBlockedReason(
    approval: SessionToolApproval,
    scope: String,
    offline: Boolean,
    nowMs: Long,
    authExpired: Boolean = false,
): String = when {
    authExpired -> ""
    offline -> "연결이 끊겨 지금은 답할 수 없어요. 다시 연결되면 답할 수 있어요."
    !ParityPermissionPolicy.isWritable(scope) -> "이 기기는 보기만 할 수 있어요. 답하려면 승인·검토 권한으로 다시 연결해 주세요."
    ParityPermissionPolicy.isExpired(approval.expiresAt, nowMs) -> "답할 시간이 지났어요."
    else -> "현재 위험 등급(${approval.riskLevel.wire}) 또는 정책에 따라 모바일 승인이 차단됩니다."
}

internal val ProjectSessionUiState.lastQuestionId: String?
    get() = messages.lastOrNull { it.role == BotChatRole.USER }?.messageId

@Composable
internal fun FollowSessionToolApprovals(
    host: HostProfile?,
    sessionId: String,
    lastQuestionId: String?,
    changes: Flow<String>,
    viewModel: SessionParityViewModel,
) {
    LaunchedEffect(host, sessionId) {
        viewModel.bind(host, sessionId)
        changes.collect { if (it == sessionId) viewModel.refreshToolApprovals() }
    }
    LaunchedEffect(host, sessionId, lastQuestionId) {
        viewModel.followQuestion(sessionId, lastQuestionId)
    }
}

@Composable
fun SessionToolApprovalsSection(
    state: SessionParityUiState,
    scope: String,
    nowMs: Long,
    onRefresh: () -> Unit,
    onDecide: (SessionToolApproval, String) -> Unit,
    modifier: Modifier = Modifier,
    offline: Boolean = false,
    authExpired: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    var pendingDecision by remember { mutableStateOf<Pair<SessionToolApproval, String>?>(null) }
    Column(
        modifier = modifier.fillMaxWidth().testTag("session-tool-approvals-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            SectionLabel("세션 도구 승인")
            TextButton(onClick = onRefresh, enabled = !state.loadingApprovals) {
                Text(if (state.loadingApprovals) "불러오는 중" else "새로고침")
            }
        }
        state.approvalNotice?.let { msg ->
            NoticeBox("처리 결과", msg, emphasized = false)
        }
        state.approvalsError?.let { err ->
            NoticeBox("도구 승인 알림", err, tone = NoticeTone.DANGER)
        }
        if (state.toolApprovals.isEmpty()) {
            Text("대기 중인 도구 승인이 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            return@Column
        }
        state.toolApprovals.forEach { approval ->
            val busy = approval.approvalId in state.busyApprovalIds
            val canApprove = !offline && !authExpired && ParityPermissionPolicy.canApproveTool(scope, approval, nowMs)
            val canDeny = !offline && !authExpired && ParityPermissionPolicy.canDenyTool(scope, approval, nowMs)
            val tone = when (approval.riskLevel) {
                ToolApprovalRiskLevel.LOW -> StatusTone.DONE
                ToolApprovalRiskLevel.MEDIUM -> StatusTone.NEEDS
                ToolApprovalRiskLevel.HIGH,
                ToolApprovalRiskLevel.CRITICAL,
                ToolApprovalRiskLevel.UNKNOWN,
                -> StatusTone.FAILED
            }
            DsCard(Modifier.testTag("tool-approval-${approval.approvalId}")) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(approval.toolName, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    StatusPill("위험: ${approval.riskLevel.wire}", tone)
                }
                KeyValueRow("제공자", approval.provider)
                val inputSummary = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
                Text(
                    inputSummary,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg2,
                    modifier = Modifier.testTag("tool-approval-input-${approval.approvalId}"),
                )
                if (!canApprove) {
                    val reason = toolApprovalBlockedReason(approval, scope, offline, nowMs, authExpired)
                    if (reason.isNotBlank()) {
                        Text(
                            reason,
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    PrimaryActionButton(
                        label = "승인",
                        onClick = { pendingDecision = approval to "approve" },
                        enabled = canApprove && !busy,
                    )
                    SecondaryActionButton(
                        label = "거절",
                        onClick = { pendingDecision = approval to "deny" },
                        enabled = canDeny && !busy,
                    )
                }
            }
        }
    }
    pendingDecision?.takeIf { (asked, _) -> state.toolApprovals.any { it.approvalId == asked.approvalId } }?.let { (approval, decision) ->
        val isApprove = decision == "approve"
        val inputText = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
        AlertDialog(
            onDismissRequest = { pendingDecision = null },
            containerColor = tokens.s1,
            titleContentColor = tokens.fg,
            textContentColor = tokens.fg2,
            title = { Text(if (isApprove) "도구 실행을 승인할까요?" else "도구 실행을 거절할까요?") },
            text = {
                Column(
                    modifier = Modifier
                        .heightIn(max = AgentFlowComponentSize.composerPanel)
                        .verticalScroll(rememberScrollState())
                        .testTag("tool-approval-confirm-scroll"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    KeyValueRow("도구", approval.toolName)
                    KeyValueRow("제공자", approval.provider)
                    KeyValueRow("위험 등급", approval.riskLevel.wire)
                    Text(
                        inputText,
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
            },
            confirmButton = {
                if (isApprove) {
                    PrimaryActionButton(
                        label = "승인 실행",
                        onClick = {
                            pendingDecision = null
                            onDecide(approval, decision)
                        },
                    )
                } else {
                    DangerActionButton(
                        label = "거절 실행",
                        onClick = {
                            pendingDecision = null
                            onDecide(approval, decision)
                        },
                    )
                }
            },
            dismissButton = {
                SecondaryActionButton(
                    label = "취소",
                    onClick = { pendingDecision = null },
                )
            },
        )
    }
}

@Composable
fun SessionQueuedMessagesSection(
    messages: List<SessionQueuedMessage>,
    busyIds: Set<String>,
    canEdit: Boolean,
    blockedReason: String?,
    noticeMessage: String?,
    errorMessage: String?,
    onSendNow: (String) -> Unit,
    onDelete: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var pendingDelete by remember { mutableStateOf<SessionQueuedMessage?>(null) }
    if (messages.isEmpty() && noticeMessage == null && errorMessage == null) return
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2u)
            .testTag("session-queued-messages-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        if (messages.isNotEmpty()) {
            SectionLabel("대기 중인 메시지 ${messages.size}개")
        }
        noticeMessage?.let { msg ->
            NoticeBox("대기열 처리", msg, emphasized = false)
        }
        errorMessage?.let { err ->
            NoticeBox("대기 메시지 안내", err, tone = NoticeTone.DANGER)
        }
        if (!canEdit && !blockedReason.isNullOrBlank() && messages.isNotEmpty()) {
            Text(blockedReason, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
        }
        messages.forEach { queued ->
            val busy = queued.id in busyIds
            val senderLabel = when (queued.sender?.lowercase()) {
                null, "user", "owner" -> "나"
                "pm" -> "PM"
                "orchestrator" -> "홈"
                else -> queued.sender.orEmpty()
            }
            DsCard(Modifier.testTag("queued-message-${queued.id}")) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(senderLabel, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                    StatusPill("대기 중", StatusTone.NEEDS)
                }
                Text(queued.text, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    PrimaryActionButton(
                        label = if (busy) "처리 중…" else "지금 보내기",
                        onClick = { onSendNow(queued.id) },
                        enabled = canEdit && !busy,
                        modifier = Modifier.testTag("queued-send-now-${queued.id}"),
                    )
                    SecondaryActionButton(
                        label = "삭제",
                        onClick = { pendingDelete = queued },
                        enabled = canEdit && !busy,
                        modifier = Modifier.testTag("queued-delete-${queued.id}"),
                    )
                }
            }
        }
    }
    pendingDelete?.takeIf { asked -> messages.any { it.id == asked.id } }?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingDelete = null },
            title = { Text("이 대기 메시지를 삭제할까요?") },
            text = { Text(target.text) },
            confirmButton = {
                TextButton(onClick = {
                    pendingDelete = null
                    onDelete(target.id)
                }) { Text("삭제", color = tokens.failed) }
            },
            dismissButton = {
                TextButton(onClick = { pendingDelete = null }) { Text("취소") }
            },
        )
    }
}

@Composable
fun GlobalToolApprovalsSection(
    approvals: List<SessionToolApproval>,
    loading: Boolean,
    busyIds: Set<String>,
    scope: String,
    nowMs: Long,
    errorMessage: String?,
    noticeMessage: String?,
    offline: Boolean,
    authExpired: Boolean,
    onRefresh: () -> Unit,
    onDecide: (SessionToolApproval, String) -> Unit,
    onOpenSession: ((String) -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var pendingDecision by remember { mutableStateOf<Pair<SessionToolApproval, String>?>(null) }
    if (approvals.isEmpty() && errorMessage == null && noticeMessage == null) return
    Column(
        modifier = modifier.fillMaxWidth().testTag("global-tool-approvals-section"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            SectionLabel("도구 승인 대기 ${approvals.size}건")
            TextButton(onClick = onRefresh, enabled = !loading) {
                Text(if (loading) "불러오는 중" else "새로고침")
            }
        }
        noticeMessage?.let { msg ->
            NoticeBox("처리 결과", msg, emphasized = false)
        }
        errorMessage?.let { err ->
            NoticeBox("도구 승인 알림", err, tone = NoticeTone.DANGER)
        }
        approvals.forEach { approval ->
            val busy = approval.approvalId in busyIds
            val canApprove = !offline && !authExpired && ParityPermissionPolicy.canApproveTool(scope, approval, nowMs)
            val canDeny = !offline && !authExpired && ParityPermissionPolicy.canDenyTool(scope, approval, nowMs)
            val tone = when (approval.riskLevel) {
                ToolApprovalRiskLevel.LOW -> StatusTone.DONE
                ToolApprovalRiskLevel.MEDIUM -> StatusTone.NEEDS
                ToolApprovalRiskLevel.HIGH,
                ToolApprovalRiskLevel.CRITICAL,
                ToolApprovalRiskLevel.UNKNOWN,
                -> StatusTone.FAILED
            }
            DsCard(Modifier.testTag("global-tool-approval-${approval.approvalId}")) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(approval.toolName, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    StatusPill("위험: ${approval.riskLevel.wire}", tone)
                }
                KeyValueRow("제공자", approval.provider)
                KeyValueRow("대화", approval.sessionId)
                val inputSummary = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
                Text(
                    inputSummary,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg2,
                )
                if (!canApprove) {
                    Text(
                        toolApprovalBlockedReason(approval, scope, offline, nowMs, authExpired),
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    PrimaryActionButton(
                        label = "승인",
                        onClick = { pendingDecision = approval to "approve" },
                        enabled = canApprove && !busy,
                    )
                    SecondaryActionButton(
                        label = "거절",
                        onClick = { pendingDecision = approval to "deny" },
                        enabled = canDeny && !busy,
                    )
                    if (onOpenSession != null) {
                        TextButton(onClick = { onOpenSession(approval.sessionId) }) {
                            Text("대화 열기")
                        }
                    }
                }
            }
        }
    }
    pendingDecision?.takeIf { (asked, _) -> approvals.any { it.approvalId == asked.approvalId } }?.let { (approval, decision) ->
        val isApprove = decision == "approve"
        val inputText = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
        AlertDialog(
            onDismissRequest = { pendingDecision = null },
            title = { Text(if (isApprove) "도구 실행을 승인할까요?" else "도구 실행을 거절할까요?") },
            text = {
                Column(
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    KeyValueRow("대화", approval.sessionId)
                    KeyValueRow("도구", approval.toolName)
                    KeyValueRow("제공자", approval.provider)
                    KeyValueRow("위험 등급", approval.riskLevel.wire)
                    Text(
                        inputText,
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    pendingDecision = null
                    onDecide(approval, decision)
                }) { Text(if (isApprove) "승인 실행" else "거절 실행") }
            },
            dismissButton = {
                TextButton(onClick = { pendingDecision = null }) { Text("취소") }
            },
        )
    }
}
