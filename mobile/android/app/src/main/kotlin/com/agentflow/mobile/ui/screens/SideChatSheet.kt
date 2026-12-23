package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ProjectSessionSummary
import com.agentflow.mobile.ui.components.AskAside
import com.agentflow.mobile.ui.components.UnifiedChatComposer
import com.agentflow.mobile.viewmodel.SessionParityUiState
import com.agentflow.mobile.viewmodel.SideChatUiState
import kotlinx.collections.immutable.ImmutableList

@Immutable
internal data class SideChatUi(
    val state: SideChatUiState,
    val past: ImmutableList<ProjectSessionSummary>,
    val entry: AskAside,
    val onClose: () -> Unit,
    val onEdit: (String) -> Unit,
    val onAsk: () -> Unit,
    val onShow: (String?) -> Unit,
    val onReload: () -> Unit,
    val answers: SessionParityUiState,
    val onAnswer: (String, Map<String, List<String>>) -> Unit,
)

internal fun sideChatBlockedReason(available: Boolean?, provider: String?, withoutReadOnly: Set<String>): String? = when {
    available == false -> "이 컴퓨터의 AgentFlow는 따로 물어보기를 지원하지 않아요."
    provider?.trim()?.lowercase() in withoutReadOnly -> "이 대화의 AI는 읽기만 하게 할 수 없어서 따로 물어볼 수 없어요."
    else -> null
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SideChatSheet(ui: SideChatUi, lockNotice: String?) {
    val tokens = AgentFlowTokens.colors
    val state = ui.state
    val list = rememberLazyListState()
    val isWriting = state.isAnswering && state.messages.none { it.userQuestion?.isPending == true }
    val rows = state.messages.size + if (isWriting) 1 else 0
    LaunchedEffect(state.sessionId, rows) {
        if (rows > 0) list.scrollToItem(rows - 1)
    }
    ModalBottomSheet(
        onDismissRequest = ui.onClose,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = tokens.s1,
        contentColor = tokens.fg,
        modifier = Modifier.testTag("side-chat-sheet"),
    ) {
        Column(Modifier.fillMaxWidth().imePadding()) {
            Column(
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                Text("잠깐 물어보기", style = MaterialTheme.typography.titleMedium, modifier = Modifier.semantics { heading() })
                Text(
                    "지금 대화 내용을 읽을 수 있지만 파일은 바꾸지 않아요. 작업은 계속돼요.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                )
            }
            LazyColumn(
                state = list,
                modifier = Modifier
                    .weight(1f, fill = false)
                    .fillMaxWidth()
                    .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u)
                    .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md)),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            ) {
                if (state.sessionId == null) {
                    if (ui.past.isNotEmpty()) {
                        item { SectionLabel("이 대화에서 물어본 것", Modifier.padding(horizontal = AgentFlowSpacing.s3u)) }
                        items(ui.past, key = { it.sessionId }) { past ->
                            SettingsRow(
                                past.title,
                                Modifier.testTag("side-chat-past-${past.sessionId}"),
                                onClick = if (state.isSending) null else ({ ui.onShow(past.sessionId) }),
                            )
                        }
                    }
                } else {
                    items(state.messages, key = { it.messageId }) { message ->
                        Column(Modifier.padding(AgentFlowSpacing.s2u)) {
                            val question = message.userQuestion
                            if (question == null) {
                                SessionMessageRow(message, onChoiceSubmit = null)
                            } else {
                                SessionQuestionCard(
                                    userQuestion = question,
                                    disabledReason = lockNotice,
                                    isSending = question.requestId in ui.answers.answeringRequestIds,
                                    isSent = question.requestId in ui.answers.answeredRequestIds,
                                    errorMessage = ui.answers.questionErrors[question.requestId],
                                    onAnswer = { ui.onAnswer(question.requestId, it) },
                                )
                            }
                        }
                    }
                    if (isWriting || state.isLoading) {
                        item(key = "side-chat-progress") {
                            Text(
                                if (state.isLoading) "대화를 불러오는 중…" else "답을 쓰고 있어요…",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg2,
                                modifier = Modifier
                                    .padding(AgentFlowSpacing.s3u)
                                    .semantics { liveRegion = LiveRegionMode.Polite },
                            )
                        }
                    }
                }
            }
            val problem = state.error ?: if (state.isTooLong) "질문이 너무 길어요. 16,000자 안으로 줄여 주세요." else null
            problem?.let {
                NoticeBox(
                    title = "확인해 주세요",
                    body = it,
                    tone = NoticeTone.WARN,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u).testTag("side-chat-error"),
                )
            }
            FlowRow(Modifier.padding(horizontal = AgentFlowSpacing.s2u)) {
                if (state.canReload) TextButton(ui.onReload) { Text("다시 불러오기") }
                if (state.sessionId != null) {
                    TextButton({ ui.onShow(null) }, enabled = !state.isSending, modifier = Modifier.testTag("side-chat-new")) { Text("새로 묻기") }
                }
                TextButton(ui.onClose, modifier = Modifier.testTag("side-chat-close")) { Text("닫기") }
            }
            if (lockNotice == null) {
                UnifiedChatComposer(
                    value = state.input,
                    placeholder = if (state.sessionId == null) "따로 물어볼 내용을 입력하세요…" else "이어서 물어보세요…",
                    canSend = state.canAsk,
                    isSending = state.isSending,
                    onEdit = ui.onEdit,
                    onSend = ui.onAsk,
                    showModelPicker = false,
                    voiceContext = listOf("side-chat", state.parentSessionId, state.sessionId),
                    modifier = Modifier.testTag("side-chat-composer"),
                )
            } else {
                Text(
                    lockNotice,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s3u),
                )
            }
        }
    }
}
