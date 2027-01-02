package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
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
import com.agentflow.mobile.core.designsystem.components.nara.NaraApprovalWarning
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDanger
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDangerItem
import com.agentflow.mobile.core.designsystem.components.nara.NaraConfirmDangerModel
import com.agentflow.mobile.core.designsystem.components.nara.buildUnifiedApprovalWarningModel
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.ParityPermissionPolicy
import com.agentflow.mobile.core.model.PlanApprovalGuard
import com.agentflow.mobile.core.model.SecurityWarningText
import com.agentflow.mobile.core.model.SessionToolApproval
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.ToolApprovalRiskLevel
import com.agentflow.mobile.ui.components.hidesScrollToEnd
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
    showNotices: Boolean = true,
) {
    var confirming by remember { mutableStateOf(false) }
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
        SecondaryActionButton(
            label = if (isCompacting) "세션 압축 중" else "세션 압축",
            onClick = { confirming = true },
            enabled = enabled && !isCompacting,
            modifier = Modifier.testTag("project-session-compact-button"),
        )
        if (showNotices) {
            SessionCompactNotices(
                enabled = enabled,
                blockedReason = blockedReason,
                noticeMessage = noticeMessage,
                errorMessage = errorMessage,
            )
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

@Composable
fun SessionCompactNotices(
    enabled: Boolean,
    blockedReason: String?,
    noticeMessage: String?,
    errorMessage: String?,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val showBlocked = !enabled && !blockedReason.isNullOrBlank()
    if (!showBlocked && noticeMessage == null && errorMessage == null) return
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
        if (showBlocked) {
            Text(
                text = blockedReason.orEmpty(),
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
            )
        }
        noticeMessage?.let { msg ->
            NoticeBox("세션 압축 완료", msg)
        }
        errorMessage?.let { err ->
            NoticeBox("세션 압축 실패", err, tone = NoticeTone.DANGER)
        }
    }
}

@Composable
internal fun ToolApprovalSecurityWarningBanner(
    warning: String?,
    modifier: Modifier = Modifier,
    testTag: String = "tool-approval-security-warning",
    requestId: String = "tool-approval",
    inspectedTexts: List<String?> = emptyList(),
) {
    val model = buildUnifiedApprovalWarningModel(
        requestId = requestId,
        securityWarning = warning,
        inspectedTexts = inspectedTexts,
        testTag = testTag,
    ) ?: return
    NaraApprovalWarning(
        model = model,
        modifier = modifier,
    )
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
    PlanApprovalGuard.isEmptyPlanApprovalBlocked(approval) -> PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO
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
            NoticeBox("처리 결과", msg)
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
            val emptyPlanBlocked = PlanApprovalGuard.isEmptyPlanApprovalBlocked(approval)
            val canApprove = !offline && !authExpired && ParityPermissionPolicy.canApproveTool(
                scope = scope,
                approval = approval,
                nowEpochMs = nowMs,
            )
            val canDeny = !offline && !authExpired && ParityPermissionPolicy.canDenyTool(scope, approval, nowMs)
            val tone = when (approval.riskLevel) {
                ToolApprovalRiskLevel.LOW -> StatusTone.DONE
                ToolApprovalRiskLevel.MEDIUM -> StatusTone.NEEDS
                ToolApprovalRiskLevel.HIGH,
                ToolApprovalRiskLevel.CRITICAL,
                ToolApprovalRiskLevel.UNKNOWN,
                -> StatusTone.FAILED
            }
            DsCard(Modifier.hidesScrollToEnd(true).testTag("tool-approval-${approval.approvalId}")) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                    Text(approval.toolName, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    StatusPill("위험: ${approval.riskLevel.wire}", tone)
                    val inputSummary = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
                    ToolApprovalSecurityWarningBanner(
                        warning = approval.securityWarning,
                        requestId = approval.approvalId,
                        inspectedTexts = listOf(approval.toolName, inputSummary),
                    )
                    KeyValueRow("제공자", approval.provider)
                    Text(
                        com.agentflow.mobile.core.model.HiddenCharScanner.scan(inputSummary).escapedText,
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                        modifier = Modifier.testTag("tool-approval-input-${approval.approvalId}"),
                    )
                    if (emptyPlanBlocked) {
                        NoticeBox(
                            title = "빈 계획 승인 차단",
                            body = PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
                            tone = NoticeTone.WARN,
                            modifier = Modifier.testTag("tool-approval-empty-plan-guard-${approval.approvalId}"),
                        )
                    } else if (!canApprove) {
                        val reason = toolApprovalBlockedReason(
                            approval = approval,
                            scope = scope,
                            offline = offline,
                            nowMs = nowMs,
                            authExpired = authExpired,
                        )
                        if (reason.isNotBlank()) {
                            Text(
                                reason,
                                style = MaterialTheme.typography.bodySmall,
                                color = tokens.fg3,
                            )
                        }
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        SecondaryActionButton(
                            label = "거절",
                            onClick = { pendingDecision = approval to "deny" },
                            enabled = canDeny && !busy,
                            modifier = Modifier
                                .weight(1f)
                                .testTag("tool-approval-deny-${approval.approvalId}"),
                        )
                        PrimaryActionButton(
                            label = "승인",
                            onClick = { pendingDecision = approval to "approve" },
                            enabled = canApprove && !busy,
                            modifier = Modifier
                                .weight(1f)
                                .testTag("tool-approval-approve-${approval.approvalId}"),
                        )
                    }
                }
            }
        }
    }
    pendingDecision?.takeIf { (asked, _) -> state.toolApprovals.any { it.approvalId == asked.approvalId } }?.let { (approval, decision) ->
        val isApprove = decision == "approve"
        val inputText = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
        val escapedInput = com.agentflow.mobile.core.model.HiddenCharScanner.scan(inputText).escapedText
        NaraConfirmDanger(
            model = NaraConfirmDangerModel(
                title = if (isApprove) "도구 실행을 승인할까요?" else "도구 실행을 거절할까요?",
                items = listOf(
                    NaraConfirmDangerItem("도구", approval.toolName),
                    NaraConfirmDangerItem("제공자", approval.provider),
                    NaraConfirmDangerItem("위험 등급", approval.riskLevel.wire),
                ),
                warningModel = buildUnifiedApprovalWarningModel(
                    requestId = "${approval.approvalId}:confirm",
                    securityWarning = approval.securityWarning,
                    inspectedTexts = listOf(approval.toolName, inputText),
                    testTag = "tool-approval-confirm-warning",
                ),
                codePreview = escapedInput,
                confirmLabel = if (isApprove) "승인 실행" else "거절 실행",
                cancelLabel = "취소",
                testTag = "tool-approval-confirm",
            ),
            onConfirm = {
                pendingDecision = null
                onDecide(approval, decision)
            },
            onCancel = { pendingDecision = null },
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
            NoticeBox("처리 결과", msg)
        }
        errorMessage?.let { err ->
            NoticeBox("도구 승인 알림", err, tone = NoticeTone.DANGER)
        }
        approvals.forEach { approval ->
            val busy = approval.approvalId in busyIds
            val emptyPlanBlocked = PlanApprovalGuard.isEmptyPlanApprovalBlocked(approval)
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
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                    Text(approval.toolName, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    StatusPill("위험: ${approval.riskLevel.wire}", tone)
                    val inputSummary = approval.toolInput?.toString()?.takeIf { it.isNotBlank() } ?: "입력 없음"
                    ToolApprovalSecurityWarningBanner(
                        warning = approval.securityWarning,
                        requestId = approval.approvalId,
                        inspectedTexts = listOf(approval.toolName, inputSummary),
                    )
                    KeyValueRow("제공자", approval.provider)
                    KeyValueRow("대화", approval.sessionId)
                    Text(
                        com.agentflow.mobile.core.model.HiddenCharScanner.scan(inputSummary).escapedText,
                        style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                        color = tokens.fg2,
                    )
                    if (emptyPlanBlocked) {
                        NoticeBox(
                            title = "빈 계획 승인 차단",
                            body = PlanApprovalGuard.EMPTY_PLAN_BLOCKED_REASON_KO,
                            tone = NoticeTone.WARN,
                            modifier = Modifier.testTag("global-tool-approval-empty-plan-guard-${approval.approvalId}"),
                        )
                    } else if (!canApprove) {
                        Text(
                            toolApprovalBlockedReason(approval, scope, offline, nowMs, authExpired),
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg3,
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        SecondaryActionButton(
                            label = "거절",
                            onClick = { pendingDecision = approval to "deny" },
                            enabled = canDeny && !busy,
                            modifier = Modifier.weight(1f),
                        )
                        PrimaryActionButton(
                            label = "승인",
                            onClick = { pendingDecision = approval to "approve" },
                            enabled = canApprove && !busy,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    if (onOpenSession != null) {
                        TextButton(onClick = { onOpenSession(approval.sessionId) }, modifier = Modifier.fillMaxWidth()) {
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
        val escapedInput = com.agentflow.mobile.core.model.HiddenCharScanner.scan(inputText).escapedText
        NaraConfirmDanger(
            model = NaraConfirmDangerModel(
                title = if (isApprove) "도구 실행을 승인할까요?" else "도구 실행을 거절할까요?",
                items = listOf(
                    NaraConfirmDangerItem("대화", approval.sessionId),
                    NaraConfirmDangerItem("도구", approval.toolName),
                    NaraConfirmDangerItem("제공자", approval.provider),
                    NaraConfirmDangerItem("위험 등급", approval.riskLevel.wire),
                ),
                warningModel = buildUnifiedApprovalWarningModel(
                    requestId = "${approval.approvalId}:global-confirm",
                    securityWarning = approval.securityWarning,
                    inspectedTexts = listOf(approval.toolName, inputText),
                    testTag = "global-tool-approval-confirm-warning",
                ),
                codePreview = escapedInput,
                confirmLabel = if (isApprove) "승인 실행" else "거절 실행",
                cancelLabel = "취소",
                testTag = "global-tool-approval-confirm",
            ),
            onConfirm = {
                pendingDecision = null
                onDecide(approval, decision)
            },
            onCancel = { pendingDecision = null },
        )
    }
}
