package com.agentflow.mobile.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.AuthorityEntry
import com.agentflow.mobile.core.designsystem.components.AuthoritySummaryCard
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.BotProseCard
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.CollapsibleDiagnosticsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraApprovalWarning
import com.agentflow.mobile.core.designsystem.components.nara.NaraAskCard
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionNote
import com.agentflow.mobile.core.designsystem.components.nara.buildUnifiedApprovalWarningModel
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.AfExitCode
import com.agentflow.mobile.core.model.ApprovalFeedState
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OutboundSendPreview
import com.agentflow.mobile.core.model.SkillScriptApproval
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.domain.mvi.formatUserFacingNetworkError
import com.agentflow.mobile.ui.UiFormat
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun ApprovalPanel(
    item: BotApprovalItem,
    inbox: InboxUiState,
    nowMs: Long,
    dispatch: (InboxUiIntent) -> Unit,
    modifier: Modifier = Modifier,
    scope: String = MobileScope.MOBILE_STANDARD.wire,
    estopActive: Boolean = false,
    hostMode: HostMode = HostMode.NORMAL,
    showSkillScriptTitle: Boolean = true,
) {
    if (item.stoppedRun) {
        StoppedRunPanel(item = item, inbox = inbox, dispatch = dispatch, scope = scope, modifier = modifier)
        return
    }
    val tokens = AgentFlowTokens.colors
    val descriptor = item.descriptor
    val skillScript = item.skillScript
    val phase = when {
        item.approvalId in inbox.pendingApprovalIds -> ButtonPhase.SUBMITTING
        item.approvalId in inbox.awaitingSnapshotIds -> ButtonPhase.WAITING_SNAPSHOT
        else -> ButtonPhase.IDLE
    }
    val busy = phase != ButtonPhase.IDLE
    val isReadOnly = !MobileScope.isMobileOwner(scope)
    val sendCard = inbox.outboundSends[item.approvalId]
    val decides = offersDecision(item, sendCard)
    val isTerminal = item.approvalId in inbox.terminalApprovalIds && sendCard == null && !item.awaitingSend
    val isOutboundSend = item.sendPreview != null || descriptor.actionClass == ActionClass.SEND
    val scopeAllowsAction = if (isOutboundSend) {
        BotControlPolicy.canApproveOutboundSend(scope, estopActive, hostMode)
    } else {
        !isReadOnly &&
            !estopActive &&
            !hostMode.isRestricted
    }
    val canAct = !isTerminal && scopeAllowsAction
    val canCheck = MobileScope.isMobileOwner(scope)
    var rejecting by rememberSaveable(item.approvalId) { mutableStateOf(false) }
    val refusal = inbox.lastOutcome?.takeIf { it.approvalId == item.approvalId && !it.accepted }
    val requestedAtMs = item.summary?.createdAtEpochMs?.takeIf { it > 0L }
        ?: item.createdAtEpochMs.takeIf { it > 0L }

    NaraAskCard(
        modifier = modifier,
    ) {
        if (skillScript != null) {
            if (showSkillScriptTitle) {
                Text(
                    text = "스크립트가 든 스킬을 쓸까요?",
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                )
            }
            AuthoritySummaryCard(
                headerTitle = "스크립트 파일 확인",
                entries = buildList {
                    add(AuthorityEntry("스킬", skillScript.skillName.ifBlank { skillScript.skillId }))
                    val botName = item.summary?.botName?.takeIf { it.isNotBlank() }
                        ?: item.botDisplayName.takeIf { it.isNotBlank() }
                    botName?.let { add(AuthorityEntry("봇", it)) }
                    requestedAtMs?.let { add(AuthorityEntry("요청", UiFormat.relativeAgo(nowMs, it))) }
                    add(AuthorityEntry("만료", UiFormat.expiresLabel(nowMs, item.expiresAtEpochMs)))
                },
                footer = {
                    SkillScriptFilesWell(skillScript = skillScript)
                },
            )
        } else {
            AuthoritySummaryCard(
                entries = buildList {
                    add(AuthorityEntry("행동", descriptor.toolName))
                    item.summary?.amount?.let { add(AuthorityEntry("금액", it.display)) }
                    add(AuthorityEntry("분류", descriptor.actionClass.kindLabelKo))
                    add(AuthorityEntry("대상", descriptor.target))
                    item.summary?.botName?.takeIf { it.isNotBlank() }?.let { add(AuthorityEntry("봇", it)) }
                    add(AuthorityEntry("영향", if (descriptor.reversible) "되돌릴 수 있음" else "되돌릴 수 없음"))
                    if (descriptor.tainted) {
                        add(AuthorityEntry("주의", "외부 입력이 포함돼 내용 확인이 필요합니다"))
                    }
                    requestedAtMs?.let {
                        add(AuthorityEntry("요청", UiFormat.relativeAgo(nowMs, it)))
                    }
                    add(AuthorityEntry("만료", UiFormat.expiresLabel(nowMs, item.expiresAtEpochMs)))
                },
            )
            item.sendPreview?.let { preview ->
                OutboundSendPreviewCard(preview = preview)
            }
        }
        val unifiedApprovalWarning = buildUnifiedApprovalWarningModel(
            requestId = item.approvalId,
            securityWarning = if (descriptor.tainted) "외부 입력이 포함돼 내용 확인이 필요합니다." else null,
            inspectedTexts = listOf(descriptor.target, item.botProseNote, item.sendPreview?.bodyPreview),
            testTag = "approval-detail-warning-${item.approvalId}",
        )
        if (unifiedApprovalWarning != null) {
            NaraApprovalWarning(model = unifiedApprovalWarning)
        }
        if (item.botProseNote.isNotBlank()) {
            BotProseCard(text = com.agentflow.mobile.core.model.HiddenCharScanner.scan(item.botProseNote).escapedText)
        }
        if ((!canAct && (decides || offersSend(item, sendCard))) || (!canCheck && offersCheck(sendCard))) {
            val blockReason = when {
                isTerminal -> "이 승인 요청은 이미 처리되었거나 만료되어 다시 실행할 수 없습니다."
                estopActive -> "전체 봇 멈춤이 켜져 있어 승인·거절할 수 없습니다."
                isReadOnly -> "보기만 권한에서는 승인·거절할 수 없습니다."
                isOutboundSend && hostMode == HostMode.BOOT_HOLD -> "재개 대기 중에는 외부 전송을 승인할 수 없습니다."
                else -> "현재 호스트 상태(${hostMode.labelKo})에서는 승인·거절할 수 없습니다."
            }
            NoticeBox(
                title = "실행 잠김",
                body = blockReason,
                icon = DsIcons.Lock,
                tone = NoticeTone.DANGER,
            )
        }
        OutboundSendStatus(item, sendCard, canAct, canCheck, dispatch)
        if (decides && descriptor.actionClass.requiresBiometric) {
            NoticeBox(
                title = "지문 인증 필수",
                body = "승인은 이 기기에서 지문으로만 할 수 있습니다. 음성으로는 승인하지 않습니다.",
                icon = DsIcons.Fingerprint,
                tone = NoticeTone.WARN,
            )
        }
        if (skillScript != null) {
            if (decides && !isReadOnly) {
                val approveLabel = if (descriptor.actionClass.requiresBiometric) "지문으로 승인하고 쓰기" else "승인하고 쓰기"
                val approveIcon = if (descriptor.actionClass.requiresBiometric) DsIcons.Fingerprint else DsIcons.Check
                if (canAct) {
                    PhasedActionButton(
                        label = approveLabel,
                        phase = phase,
                        onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE)) },
                        modifier = Modifier.fillMaxWidth(),
                        icon = approveIcon,
                    )
                    SecondaryActionButton(
                        label = "쓰지 않기",
                        onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)) },
                        modifier = Modifier.fillMaxWidth(),
                        enabled = !busy,
                        icon = DsIcons.Close,
                    )
                } else {
                    PrimaryActionButton(
                        label = approveLabel,
                        onClick = {},
                        enabled = false,
                        modifier = Modifier.fillMaxWidth(),
                        icon = approveIcon,
                    )
                    SecondaryActionButton(
                        label = "쓰지 않기",
                        onClick = {},
                        modifier = Modifier.fillMaxWidth(),
                        enabled = false,
                        icon = DsIcons.Close,
                    )
                }
            }
        } else {
            if (decides && canAct) {
                PhasedActionButton(
                    label = if (descriptor.actionClass.requiresBiometric) "지문으로 승인" else "승인",
                    phase = phase,
                    onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.ONCE)) },
                    modifier = Modifier.fillMaxWidth(),
                    icon = if (descriptor.actionClass.requiresBiometric) DsIcons.Fingerprint else DsIcons.Check,
                )
            } else if (decides) {
                PrimaryActionButton(
                    label = if (descriptor.actionClass.requiresBiometric) "지문으로 승인" else "승인",
                    onClick = {},
                    enabled = false,
                    modifier = Modifier.fillMaxWidth(),
                    icon = if (descriptor.actionClass.requiresBiometric) DsIcons.Fingerprint else DsIcons.Check,
                )
            }
            if (decides && canAct && !busy) {
                Text(
                    text = if (rejecting) {
                        "이어갈 작업이 있으면 거절 이유를 재작업 지시로 보냅니다."
                    } else {
                        "거절을 누르면 이유를 입력할 수 있습니다. 이어갈 작업이 있으면 보낸 이유가 재작업 지시가 됩니다."
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
            AnimatedVisibility(
                visible = decides && rejecting && canAct,
                enter = fadeIn(AgentFlowMotion.springSpec()) + expandVertically(AgentFlowMotion.springSpec()),
                exit = fadeOut(AgentFlowMotion.springSpec()) + shrinkVertically(AgentFlowMotion.springSpec()),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    OutlinedTextField(
                        value = inbox.rejectDraftById[item.approvalId].orEmpty(),
                        onValueChange = { dispatch(InboxUiIntent.UpdateRejectDraft(item.approvalId, it)) },
                        label = { Text("거절 이유") },
                        keyboardOptions = KeyboardOptions.Default,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    SecondaryActionButton(
                        label = "거절 보내기",
                        onClick = { dispatch(InboxUiIntent.RequestDecision(item, ApprovalScopeChoice.REJECT)) },
                        modifier = Modifier.fillMaxWidth(),
                        enabled = !busy && canAct,
                        icon = DsIcons.Close,
                    )
                }
            }
            if (decides && !rejecting) {
                SecondaryActionButton(
                    label = "거절",
                    onClick = { rejecting = true },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = !busy && canAct,
                    icon = DsIcons.Close,
                )
            }
        }
        if (phase == ButtonPhase.WAITING_SNAPSHOT) {
            Text(
                "응답이 접수됐습니다. 서버 상태가 반영되면 이 카드가 사라집니다.",
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg3,
            )
        }
        refusal?.let {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                StatusPill(
                    text = if (it.exitCode == AfExitCode.BUSY) "잠시 바쁨 · 잠시 후 다시" else it.detail,
                    tone = StatusTone.REFUSAL,
                )
            }
        }
        CollapsibleDiagnosticsCard(
            entries = buildList {
                add(AuthorityEntry("approvalId", item.approvalId))
                if (item.runId.isNotBlank()) add(AuthorityEntry("runId", item.runId))
                if (item.actionId.isNotBlank()) add(AuthorityEntry("actionId", item.actionId))
                if (skillScript != null) {
                    if (skillScript.skillId.isNotBlank()) add(AuthorityEntry("skillId", skillScript.skillId))
                    if (skillScript.treeSha256.isNotBlank()) add(AuthorityEntry("treeSha256", skillScript.treeSha256.take(16)))
                }
                add(AuthorityEntry("actionClass", descriptor.actionClass.wireName))
                add(AuthorityEntry("payloadSha256", descriptor.payloadSha256.take(16)))
                add(AuthorityEntry("policyEpoch", descriptor.policyEpoch.toString()))
                item.sendPreview?.let { add(AuthorityEntry("sendPayloadSha256", it.payloadSha256.take(16))) }
            },
        )
    }
}

@Composable
private fun SkillScriptFilesWell(
    skillScript: SkillScriptApproval,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val wellShape = RoundedCornerShape(AgentFlowRadius.md)
    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            text = "포함된 스크립트 파일",
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg3,
        )
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(wellShape)
                .background(tokens.sunk, wellShape)
                .border(AgentFlowBorder.hairline, tokens.line, wellShape)
                .padding(AgentFlowSpacing.s3u),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
        ) {
            if (skillScript.files.isEmpty()) {
                Text(
                    text = "포함된 실행 파일 정보가 없습니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            } else {
                skillScript.files.forEach { file ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.Top,
                    ) {
                        Text(
                            text = file.relPath,
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg,
                            modifier = Modifier.weight(1f),
                        )
                        Text(
                            text = UiFormat.bytes(file.bytes),
                            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                            color = tokens.fg3,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
        Text(
            text = "내용이 바뀌면 다시 물어봐요",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
    }
}

@Composable
fun OutboundSendPreviewCard(
    preview: OutboundSendPreview,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val wellShape = RoundedCornerShape(AgentFlowRadius.md)
    AuthoritySummaryCard(
        modifier = modifier,
        headerTitle = "Nara 검증 요약 · 외부 전송 미리보기",
        labelWidth = 78,
        entries = buildList {
            add(AuthorityEntry("채널", preview.channelLabelKo))
            add(AuthorityEntry("계정", preview.accountLabel))
            add(AuthorityEntry("대상/수신자", preview.recipientsOrTarget.joinToString(", ")))
            preview.subject?.takeIf { it.isNotBlank() }?.let {
                add(AuthorityEntry("제목", it))
            }
            if (preview.attachmentCount > 0) {
                val shaHint = preview.attachmentSha256s.firstOrNull()?.take(12)?.let { " · $it" }.orEmpty()
                add(AuthorityEntry("첨부 정보", "${preview.attachmentCount}개$shaHint"))
            }
        },
        footer = {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("본문 미리보기", style = MaterialTheme.typography.labelLarge, color = tokens.fg3)
                    StatusPill(preview.channelLabelKo, StatusTone.HUMAN)
                }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(wellShape)
                        .background(tokens.sunk, wellShape)
                        .border(AgentFlowBorder.hairline, tokens.line, wellShape)
                        .padding(AgentFlowSpacing.s3u),
                ) {
                    Text(
                        text = preview.bodyPreview,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
        },
    )
}

internal fun HomeUiState.approvalReadState(): ApprovalScreenReadState {
    val currentError = errorMessage
    val currentSnapshot = snapshot
    return when {
        authExpired -> ApprovalScreenReadState.AuthExpired
        activeHost == null -> ApprovalScreenReadState.Disconnected
        currentError != null -> ApprovalScreenReadState.Error(
            kind = ApprovalReadFailureKind.OFFLINE,
            message = currentError,
        )
        connectionLost -> if (isLoading) {
            ApprovalScreenReadState.Loading
        } else {
            ApprovalScreenReadState.Error(
                kind = ApprovalReadFailureKind.OFFLINE,
                message = formatUserFacingNetworkError(""),
            )
        }
        currentSnapshot == null -> ApprovalScreenReadState.Loading
        else -> when (val feed = currentSnapshot.approvalFeedState) {
            is ApprovalFeedState.Loaded -> ApprovalScreenReadState.Authoritative
            is ApprovalFeedState.Error -> if (isLoading) {
                ApprovalScreenReadState.Loading
            } else {
                ApprovalScreenReadState.Error(
                    kind = feed.kind,
                    message = feed.message,
                    httpStatus = feed.httpStatus,
                )
            }
        }
    }
}

internal fun resolveApprovalDetailReadState(
    inboxReadState: ApprovalScreenReadState,
    homeState: HomeUiState,
): ApprovalScreenReadState = when {
    inboxReadState == ApprovalScreenReadState.AuthExpired || homeState.authExpired ->
        ApprovalScreenReadState.AuthExpired
    inboxReadState == ApprovalScreenReadState.Disconnected || homeState.activeHost == null ->
        ApprovalScreenReadState.Disconnected
    inboxReadState is ApprovalScreenReadState.Error ->
        if (homeState.isLoading && homeState.errorMessage == null) {
            ApprovalScreenReadState.Loading
        } else {
            inboxReadState
        }
    homeState.errorMessage != null || homeState.connectionLost -> homeState.approvalReadState()
    homeState.snapshot?.approvalFeedState is ApprovalFeedState.Error -> homeState.approvalReadState()
    inboxReadState == ApprovalScreenReadState.Loading && homeState.snapshot != null -> homeState.approvalReadState()
    else -> inboxReadState
}

internal fun formatApprovalReadErrorBody(error: ApprovalScreenReadState.Error): String = when (error.kind) {
    ApprovalReadFailureKind.MALFORMED_RESPONSE -> {
        val raw = error.message.trim()
        val hasParserTrace = raw.isBlank() ||
            raw.contains("Unexpected JSON", ignoreCase = true) ||
            raw.contains("SerializationException", ignoreCase = true) ||
            raw.contains("JsonDecodingException", ignoreCase = true) ||
            raw.contains("kotlinx.serialization", ignoreCase = true) ||
            raw.contains("Expected start of", ignoreCase = true) ||
            raw.contains("Illegal input", ignoreCase = true)
        if (hasParserTrace) "스냅샷 응답 형식을 해석하지 못했습니다. 잠시 후 다시 시도하세요." else raw
    }
    ApprovalReadFailureKind.FORBIDDEN ->
        error.message.trim().ifBlank { "이 기기에는 승인 요청을 조회할 권한이 없습니다." }
    ApprovalReadFailureKind.SERVER_ERROR,
    ApprovalReadFailureKind.OFFLINE,
    -> formatUserFacingNetworkError(error.message)
}

internal fun ApprovalReadFailureKind.titleKo(): String = when (this) {
    ApprovalReadFailureKind.FORBIDDEN -> "승인 요청 권한이 없습니다"
    ApprovalReadFailureKind.OFFLINE -> "승인 서버에 연결할 수 없습니다"
    ApprovalReadFailureKind.SERVER_ERROR -> "승인 요청을 불러오지 못했습니다"
    ApprovalReadFailureKind.MALFORMED_RESPONSE -> "승인 요청 형식을 해석하지 못했습니다"
}

@Composable
fun ApprovalScreen(
    item: BotApprovalItem?,
    inbox: InboxUiState,
    nowMs: Long,
    dispatch: (InboxUiIntent) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    scope: String = MobileScope.MOBILE_STANDARD.wire,
    estopActive: Boolean = false,
    hostMode: HostMode = HostMode.NORMAL,
    readStateOverride: ApprovalScreenReadState? = null,
    onRetry: (() -> Unit)? = null,
    onReconnect: (() -> Unit)? = null,
    toolApprovalsSlot: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val effectiveReadState = readStateOverride ?: inbox.readState
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "확인") }
        when (effectiveReadState) {
            ApprovalScreenReadState.Disconnected -> {
                item {
                    NaraNote(
                        title = "승인 요청",
                        reason = "승인 요청을 보려면 호스트에 연결하세요.",
                    )
                }
                return@ScreenList
            }
            ApprovalScreenReadState.AuthExpired -> {
                item {
                    NaraReconnectionNote(
                        draftCleared = false,
                        onReconnect = onReconnect ?: onRetry ?: {},
                    )
                }
                return@ScreenList
            }
            ApprovalScreenReadState.Loading -> {
                item {
                    NaraNote(
                        title = "승인 요청",
                        reason = "승인 요청을 불러오는 중입니다.",
                    )
                }
                return@ScreenList
            }
            is ApprovalScreenReadState.Error -> {
                val localizedError = formatApprovalReadErrorBody(effectiveReadState)
                item {
                    NaraNote(
                        title = effectiveReadState.kind.titleKo(),
                        reason = localizedError,
                        actionLabel = if (onRetry != null) "다시 시도" else null,
                        onAction = onRetry,
                        isError = effectiveReadState.kind == ApprovalReadFailureKind.FORBIDDEN,
                    )
                }
                return@ScreenList
            }
            ApprovalScreenReadState.Authoritative -> Unit
        }
        if (item == null) {
            item {
                NaraNote(
                    title = "이 확인 요청은 더 이상 대기 중이 아닙니다",
                    reason = "다른 곳에서 처리됐거나 만료됐습니다. 곧 최신 상태로 갱신됩니다.",
                )
            }
            return@ScreenList
        }
        item {
            val skillScript = item.skillScript
            val isLocalWrite = item.descriptor.actionClass == ActionClass.WRITE_LOCAL && item.sendPreview == null &&
                !item.stoppedRun
            Column(
                modifier = Modifier.testTag("approval-detail:${item.approvalId}"),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                ScreenTitle(
                    text = when {
                        skillScript != null -> "스크립트가 든 스킬을 쓸까요?"
                        isLocalWrite -> "로컬 쓰기 승인 대기"
                        else -> "확인 요청"
                    },
                    subtitle = when {
                        skillScript != null -> "${item.botDisplayName} · ${skillScript.skillName.ifBlank { skillScript.skillId }}"
                        item.stoppedRun -> "${item.botDisplayName} 봇"
                        isLocalWrite -> "${item.botDisplayName} · ${item.descriptor.target}"
                        else -> "${item.botDisplayName} 봇 · ${item.descriptor.actionClass.kindLabelKo}"
                    },
                )
                CardStateBadge(item.cardState)
            }
        }
        item {
            ApprovalPanel(
                item = item,
                inbox = inbox,
                nowMs = nowMs,
                dispatch = dispatch,
                scope = scope,
                estopActive = estopActive,
                hostMode = hostMode,
                showSkillScriptTitle = false,
            )
        }
        if (toolApprovalsSlot != null) {
            item {
                toolApprovalsSlot()
            }
        }
        item {
            CollapsibleDiagnosticsCard(
                title = "문제 해결 정보 · 종료 코드 안내",
                subtitle = "서버 응답 코드 원문 보기",
                entries = emptyList(),
                footer = {
                    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
                        AfExitCode.entries.forEach { code ->
                            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
                                Text(
                                    code.code.toString(),
                                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                                    color = tokens.accessibleToneTextColor(code.tone),
                                    modifier = Modifier.width(AgentFlowSpacing.s7u),
                                )
                                Text(code.labelKo, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                            }
                        }
                    }
                },
            )
        }
    }
}
