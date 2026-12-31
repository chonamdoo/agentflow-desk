package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotChatRole
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.ProjectSessionSummary
import kotlinx.collections.immutable.ImmutableList

@Composable
internal fun SideChatSheet(
    draft: String,
    activeChildSessionId: String?,
    messages: ImmutableList<ProjectSessionMessage>,
    history: ImmutableList<ProjectSessionSummary>,
    isSending: Boolean,
    errorMessage: String?,
    onEditDraft: (String) -> Unit,
    onSelectHistory: (String) -> Unit,
    onNewQuestion: () -> Unit,
    onSend: () -> Unit,
    onDismiss: () -> Unit,
    sendEnabled: Boolean = true,
    sendBlockedReason: String? = null,
    onInsertIntoParent: ((String) -> Unit)? = null,
) {
    NaraSheet(
        title = "잠깐 물어보기",
        sheetId = "side-chat",
        onDismiss = onDismiss,
        primaryLabel = if (isSending) "보내는 중…" else "보내기",
        primaryEnabled = sendEnabled && draft.trim().isNotEmpty() && !isSending,
        onPrimary = onSend,
        modifier = Modifier.testTag("side-chat-sheet"),
    ) {
        SideChatSheetBody(
            draft = draft,
            activeChildSessionId = activeChildSessionId,
            messages = messages,
            history = history,
            isSending = isSending,
            errorMessage = errorMessage,
            onEditDraft = onEditDraft,
            onSelectHistory = onSelectHistory,
            onNewQuestion = onNewQuestion,
            sendEnabled = sendEnabled,
            sendBlockedReason = sendBlockedReason,
            onInsertIntoParent = onInsertIntoParent,
            modifier = Modifier.weight(1f, fill = false),
        )
    }
}

@Composable
internal fun SideChatSheetBody(
    draft: String,
    activeChildSessionId: String?,
    messages: ImmutableList<ProjectSessionMessage>,
    history: ImmutableList<ProjectSessionSummary>,
    isSending: Boolean,
    errorMessage: String?,
    onEditDraft: (String) -> Unit,
    onSelectHistory: (String) -> Unit,
    onNewQuestion: () -> Unit,
    modifier: Modifier = Modifier,
    sendEnabled: Boolean = true,
    sendBlockedReason: String? = null,
    onInsertIntoParent: ((String) -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val inputShape = RoundedCornerShape(AgentFlowRadius.md)
    Column(
        modifier = modifier.verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
    ) {
        NoticeBox(
            title = "읽기 전용 질문",
            body = "원래 대화는 멈추지 않으며 이 질문은 따로 기록됩니다.",
            tone = NoticeTone.INFO,
        )
        if (history.isNotEmpty()) {
            SectionLabel("이 대화의 지난 질문")
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                FilterPill(
                    label = "새 질문",
                    selected = activeChildSessionId == null,
                    onClick = onNewQuestion,
                )
                history.forEach { item ->
                    FilterPill(
                        label = item.title.take(18),
                        selected = item.sessionId == activeChildSessionId,
                        onClick = { onSelectHistory(item.sessionId) },
                    )
                }
            }
        }
        if (messages.isNotEmpty()) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                messages.forEach { msg ->
                    val isUser = msg.role == BotChatRole.USER
                    val isErrorMsg = msg.isError || msg.role == BotChatRole.SYSTEM
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(inputShape)
                            .background(if (isUser) tokens.s2 else tokens.s1, inputShape)
                            .padding(AgentFlowSpacing.s3u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
                    ) {
                        Text(
                            text = when {
                                isUser -> "질문"
                                isErrorMsg -> "오류"
                                else -> "답변"
                            },
                            style = MaterialTheme.typography.labelSmall,
                            color = if (isErrorMsg) tokens.failed else tokens.fg3,
                        )
                        Text(
                            text = msg.displayContent,
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg,
                        )
                        if (!isUser && !isErrorMsg && onInsertIntoParent != null && msg.displayContent.isNotBlank()) {
                            TextButton(
                                onClick = { onInsertIntoParent(msg.messageId) },
                                modifier = Modifier
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .testTag("side-chat-insert-${msg.messageId}"),
                            ) {
                                Text("본 대화에 넣기", style = MaterialTheme.typography.labelLarge, color = tokens.fg)
                            }
                        }
                    }
                }
            }
        }
        if (!sendEnabled && !sendBlockedReason.isNullOrBlank()) {
            NaraNote(
                title = "지금은 보낼 수 없어요",
                reason = sendBlockedReason,
                isError = false,
                modifier = Modifier.testTag("side-chat-blocked-notice"),
            )
        }
        if (!errorMessage.isNullOrBlank()) {
            NaraNote(
                title = "보내지 못했어요",
                reason = errorMessage,
                isError = true,
                modifier = Modifier.testTag("side-chat-error"),
            )
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = NaraTouchMetrics.touchTarget)
                .clip(inputShape)
                .background(tokens.sunk, inputShape)
                .border(AgentFlowBorder.hairline, tokens.line2, inputShape)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2_5u),
            contentAlignment = Alignment.CenterStart,
        ) {
            if (draft.isEmpty()) {
                Text(
                    text = if (activeChildSessionId == null) "따로 물어볼 내용을 적어 주세요" else "이어서 물어볼 내용을 적어 주세요",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg4,
                )
            }
            BasicTextField(
                value = draft,
                onValueChange = onEditDraft,
                enabled = !isSending,
                textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                cursorBrush = SolidColor(tokens.ring),
                maxLines = 5,
                modifier = Modifier.fillMaxWidth().testTag("side-chat-input"),
            )
        }
    }
}
