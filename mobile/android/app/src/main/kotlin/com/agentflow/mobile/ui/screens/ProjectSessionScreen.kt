package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ArrowUpward
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.MonoTag
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.ChatModelPicker
import com.agentflow.mobile.ui.components.ChatScreenList
import com.agentflow.mobile.viewmodel.ProjectSessionUiState

@Composable
fun ProjectSessionScreen(
    state: ProjectSessionUiState,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    onEditInput: (String) -> Unit,
    onSendMessage: () -> Unit,
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>>,
    onSelectModel: (ChatModelOption?) -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val session = state.session
    val canSendRole = MobileScope.isMobileOwner(scope) &&
        !estopActive &&
        hostMode != HostMode.QUARANTINE &&
        hostMode != HostMode.ADOPTING

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .imePadding(),
    ) {
        ChatScreenList(
            conversationKey = state.sessionId,
            hasMessages = state.messages.isNotEmpty(),
            modifier = Modifier.weight(1f),
        ) {
            item {
                BackHeader(onBack = onBack, label = "프로젝트")
            }
            item {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    ScreenTitle(
                        text = session?.title ?: "프로젝트 대화",
                        subtitle = state.projectName.takeIf { it.isNotBlank() },
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        StatusPill(
                            text = session?.statusLabelKo ?: "대기",
                            tone = session?.statusTone ?: StatusTone.IDLE,
                        )
                        session?.linkedCardState?.let { CardStateBadge(it) }
                        session?.provider?.let { MonoTag(it) }
                        session?.model?.let { MonoTag(it) }
                    }
                }
            }
            if (state.errorMessage != null) {
                item {
                    NoticeBox(
                        title = "대화를 불러오지 못했습니다",
                        body = state.errorMessage,
                        tone = NoticeTone.DANGER,
                    )
                }
                if (state.messages.isEmpty()) {
                    item {
                        PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth())
                    }
                }
            }
            if (state.isLoading && state.messages.isEmpty()) {
                item {
                    Text(
                        "대화 기록을 불러오는 중…",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                    )
                }
            } else if (state.messages.isEmpty() && state.errorMessage == null) {
                item {
                    EmptyStateCard(
                        title = "아직 대화 내용이 없습니다",
                        body = "아래 입력창에서 메시지를 보내 대화를 이어갈 수 있습니다.",
                    )
                }
            }
            items(state.messages.size, key = { state.messages[it].messageId }) { index ->
                SessionMessageRow(state.messages[index])
            }
            if (session?.isActiveTurn == true) {
                item(key = "active-turn-indicator") {
                    DsCard {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(16.dp),
                                strokeWidth = 2.dp,
                                color = tokens.running,
                            )
                            Text(
                                "응답을 생성하고 있습니다…",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg2,
                            )
                        }
                    }
                }
            }
        }
        SessionComposerBar(
            input = state.inputText,
            sessionId = state.sessionId,
            selectedModel = state.selectedModel,
            onLoadModels = onLoadModels,
            onSelectModel = onSelectModel,
            canCompose = canSendRole,
            isSending = state.isSending,
            estopActive = estopActive,
            hostMode = hostMode,
            onEdit = onEditInput,
            onSend = onSendMessage,
        )
    }
}

@Composable
private fun SessionMessageRow(message: ProjectSessionMessage) {
    val tokens = AgentFlowTokens.colors
    when {
        message.role == BotChatRole.USER -> {
            val bubbleShape = RoundedCornerShape(AgentFlowRadius.xl)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
            ) {
                Box(
                    modifier = Modifier
                        .widthIn(max = 312.dp)
                        .clip(bubbleShape)
                        .background(tokens.s2, bubbleShape)
                        .innerTopHighlight(
                            highlightColor = tokens.hl,
                            shape = bubbleShape,
                            borderColor = tokens.line2,
                        )
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                ) {
                    Text(
                        text = message.content,
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg,
                    )
                }
            }
        }
        message.isError -> {
            NoticeBox(
                title = "실행 오류",
                body = message.content,
                tone = NoticeTone.DANGER,
            )
        }
        else -> {
            DsCard {
                Text(
                    text = "어시스턴트",
                    style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                )
                Text(
                    text = message.content,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg,
                )
            }
        }
    }
}

@Composable
private fun SessionComposerBar(
    sessionId: String,
    selectedModel: ChatModelOption?,
    onLoadModels: suspend (String) -> Result<List<ChatModelOption>>,
    onSelectModel: (ChatModelOption?) -> Unit,
    input: String,
    canCompose: Boolean,
    isSending: Boolean,
    estopActive: Boolean,
    hostMode: HostMode,
    onEdit: (String) -> Unit,
    onSend: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val inputShape = RoundedCornerShape(AgentFlowRadius.lg)
    val buttonShape = RoundedCornerShape(AgentFlowRadius.md)
    val canSend = canCompose && !isSending && input.trim().isNotEmpty()

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(tokens.s1)
            .navigationBarsPadding(),
    ) {
        HorizontalDivider(thickness = 1.dp, color = tokens.line)
        if (!canCompose) {
            val noticeText = when {
                estopActive -> "전체 멈춤 중에는 메시지를 보낼 수 없습니다."
                hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING ->
                    "호스트 점검 중에는 메시지를 보낼 수 없습니다."
                else -> "보기만 권한에서는 메시지를 보낼 수 없습니다."
            }
            Text(
                text = noticeText,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg3,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
            )
            return@Column
        }
        ChatModelPicker(sessionId, selectedModel, !isSending, onLoadModels, onSelectModel)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.Bottom,
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .clip(inputShape)
                    .background(tokens.sunk, inputShape)
                    .border(1.dp, tokens.line2, inputShape)
                    .padding(horizontal = 14.dp, vertical = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (input.isEmpty()) {
                    Text(
                        text = "프로젝트 대화에 메시지 보내기",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg4,
                    )
                }
                BasicTextField(
                    value = input,
                    onValueChange = onEdit,
                    modifier = Modifier.fillMaxWidth(),
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.fg),
                    maxLines = 4,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { if (canSend) onSend() }),
                )
            }
            val sendBg = if (canSend) tokens.action else tokens.s2
            val sendFg = if (canSend) tokens.actionInk else tokens.fg4
            Box(
                modifier = Modifier
                    .size(48.dp)
                    .clip(buttonShape)
                    .background(sendBg, buttonShape)
                    .then(
                        if (canSend) {
                            Modifier.clickable(
                                role = Role.Button,
                                onClickLabel = "보내기",
                                onClick = onSend,
                            )
                        } else {
                            Modifier.border(1.dp, tokens.line, buttonShape)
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
                        imageVector = Icons.Rounded.ArrowUpward,
                        contentDescription = "보내기",
                        tint = sendFg,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }
    }
}
