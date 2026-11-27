package com.agentflow.mobile.ui.screens

import android.app.Activity
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.MicOff
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BriefingSummary
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun BriefingScreen(
    home: HomeUiState,
    state: BriefingUiState,
    unreadCount: Int,
    pendingConfirmCount: Int,
    estopActive: Boolean,
    nowMs: Long,
    onEdit: (String) -> Unit,
    onSend: (String?) -> Unit,
    onRetry: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenPairing: () -> Unit,
    onOpenApprovals: () -> Unit,
    hostStatus: com.agentflow.mobile.core.model.HostStatus? = null,
    activeScope: String = "mobile:readonly",
    isResumingHost: Boolean = false,
    pendingQaCount: Int = 0,
    onResumeHost: () -> Unit = {},
    onOpenHostDetail: () -> Unit = {},
    onOpenQaList: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val contentState = HomeContentState.from(home)
    val sessionId = (contentState as? HomeContentState.Loaded)?.snapshot?.orchestratorSessionId
    val canSend = BriefingReducer.canSend(state, sessionId)
    val voice = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == Activity.RESULT_OK) {
            result.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let(onEdit)
        }
    }

    ScreenList(modifier = modifier, spacing = 14.dp) {
        item {
            BoardHeader(
                unreadCount = unreadCount,
                estopActive = estopActive,
                onOpenSettings = onOpenSettings,
                onOpenNotifications = onOpenNotifications,
                onOpenHalt = onOpenHalt,
            )
        }
        item { ScreenTitle("홈") }
        item {
            HostModeBanner(
                status = hostStatus,
                scope = activeScope,
                isResuming = isResumingHost,
                onResume = onResumeHost,
                onOpenDetail = onOpenHostDetail,
            )
        }

        when (contentState) {
            HomeContentState.Unpaired -> {
                item {
                    EmptyStateCard(
                        title = "연결된 Desk가 없습니다",
                        body = "기기를 연결하면 오늘의 요약과 최근 작업이 여기에 표시됩니다.",
                        actionLabel = "기기 연결",
                        onAction = onOpenPairing,
                    )
                }
            }
            is HomeContentState.AuthExpired -> {
                item {
                    EmptyStateCard(
                        title = "다시 연결이 필요합니다",
                        body = contentState.message,
                        actionLabel = "기기 다시 연결",
                        onAction = onOpenPairing,
                        secondaryActionLabel = "다시 시도",
                        onSecondaryAction = onRetry,
                    )
                }
            }
            is HomeContentState.Unreachable -> {
                item {
                    EmptyStateCard(
                        title = "Desk에 연결할 수 없습니다",
                        body = "${contentState.message}\n데스크톱이 켜져 있는지 확인하거나 기기를 다시 연결하세요.",
                        actionLabel = "다시 시도",
                        onAction = onRetry,
                        secondaryActionLabel = "기기 연결",
                        onSecondaryAction = onOpenPairing,
                    )
                }
            }
            HomeContentState.Loading -> {
                item {
                    DsCard(contentPadding = 18) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(18.dp),
                                strokeWidth = 2.dp,
                                color = tokens.fg3,
                            )
                            Text(
                                "현재 상태를 불러오는 중입니다.",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg2,
                            )
                        }
                    }
                }
            }
            is HomeContentState.Loaded -> {
                val snapshot = contentState.snapshot
                item {
                    DsCard(contentPadding = 18) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text("오늘 요약", style = MaterialTheme.typography.labelLarge, color = tokens.fg4)
                            if (pendingConfirmCount > 0) {
                                Text(
                                    "확인 ${pendingConfirmCount}건 보기",
                                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                                    color = tokens.accessibleToneTextColor(StatusTone.NEEDS),
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(AgentFlowRadius.sm))
                                        .clickable(role = Role.Button, onClick = onOpenApprovals)
                                        .padding(horizontal = 6.dp, vertical = 4.dp),
                                )
                            }
                        }
                        BriefingSummary.lines(snapshot.boardCards, snapshot.approvals, nowMs).forEach {
                            Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                        }
                        Text(
                            "에이전트 보고(미검증) — 상태가 아니라 요약입니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg4,
                        )
                    }
                }
                item {
                    QaEntryCard(
                        pendingApprovalCount = pendingQaCount,
                        onOpenQaList = onOpenQaList,
                    )
                }
            }
        }

        item { SectionLabel("빠른 지시") }
        item {
            QuickInstructionComposer(
                value = state.input,
                canSend = canSend,
                isSending = state.isSending,
                onEdit = onEdit,
                onSend = { onSend(sessionId) },
                onLaunchVoice = {
                    voice.launch(
                        Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                            .putExtra(RecognizerIntent.EXTRA_LANGUAGE, "ko-KR"),
                    )
                },
            )
        }
        state.resultMessage?.let { message ->
            item {
                NoticeBox(
                    title = message,
                    body = "",
                    tone = if (state.resultIsError) NoticeTone.DANGER else NoticeTone.INFO,
                    icon = if (state.resultIsError) null else DsIcons.CheckCircle,
                    emphasized = state.resultIsError,
                )
            }
        }
        item {
            NoticeBox(
                title = "음성으로는 승인할 수 없습니다",
                body = "음성 입력은 지시만 받습니다. 승인·거절·정지 해제는 화면에서 직접 눌러야 합니다.",
                tone = NoticeTone.WARN,
                icon = Icons.Outlined.MicOff,
                emphasized = true,
            )
        }
    }
}

@Composable
private fun QuickInstructionComposer(
    value: String,
    canSend: Boolean,
    isSending: Boolean,
    onEdit: (String) -> Unit,
    onSend: () -> Unit,
    onLaunchVoice: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val inputShape = RoundedCornerShape(AgentFlowRadius.md)
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 48.dp)
                .clip(inputShape)
                .background(tokens.sunk, inputShape)
                .border(1.dp, tokens.line2, inputShape)
                .padding(start = 14.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Box(
                modifier = Modifier.weight(1f).padding(vertical = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) {
                    Text(
                        "지시를 말하거나 입력하세요",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg4,
                    )
                }
                BasicTextField(
                    value = value,
                    onValueChange = onEdit,
                    modifier = Modifier.fillMaxWidth(),
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.fg),
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { if (canSend) onSend() }),
                )
            }
            Box(
                modifier = Modifier
                    .size(40.dp)
                    .clip(CircleShape)
                    .clickable(role = Role.Button, onClickLabel = "음성으로 입력", onClick = onLaunchVoice),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.Mic,
                    contentDescription = "음성으로 입력",
                    tint = tokens.fg3,
                    modifier = Modifier.size(19.dp),
                )
            }
        }
        val sendBg = if (canSend) tokens.action else tokens.s2
        val sendFg = if (canSend) tokens.actionInk else tokens.fg4
        val sendShape = RoundedCornerShape(AgentFlowRadius.pill)
        Box(
            modifier = Modifier
                .size(48.dp)
                .clip(sendShape)
                .background(sendBg, sendShape)
                .then(
                    if (canSend) {
                        Modifier.clickable(role = Role.Button, onClickLabel = "보내기", onClick = onSend)
                    } else {
                        Modifier.border(1.dp, tokens.line, sendShape)
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (isSending) {
                CircularProgressIndicator(
                    modifier = Modifier.size(18.dp),
                    strokeWidth = 2.dp,
                    color = sendFg,
                )
            } else {
                Icon(
                    Icons.Rounded.ArrowUpward,
                    contentDescription = "보내기",
                    tint = sendFg,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}
