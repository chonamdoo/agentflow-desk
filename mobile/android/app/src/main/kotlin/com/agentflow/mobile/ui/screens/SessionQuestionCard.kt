package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.DsCheckbox
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SessionQuestion
import com.agentflow.mobile.core.model.SessionQuestionOption
import com.agentflow.mobile.core.model.SessionUserQuestion
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.hidesScrollToEnd

@Composable
fun SessionQuestionCard(
    userQuestion: SessionUserQuestion,
    disabledReason: String?,
    isSending: Boolean,
    isSent: Boolean,
    errorMessage: String?,
    onAnswer: (Map<String, List<String>>) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val requestId = userQuestion.requestId
    val answerable = userQuestion.isPending && !isSent
    var selected by rememberSaveable(requestId) { mutableStateOf(emptyMap<String, List<String>>()) }
    var typed by rememberSaveable(requestId) { mutableStateOf(emptyMap<String, String>()) }
    var typingLastAnswer by remember(requestId) { mutableStateOf(false) }
    val submitRequester = remember { BringIntoViewRequester() }
    val imeBottom = WindowInsets.ime.getBottom(LocalDensity.current)
    LaunchedEffect(typingLastAnswer, imeBottom, typed) {
        if (typingLastAnswer) {
            withFrameNanos { }
            submitRequester.bringIntoView()
        }
    }
    DsCard(modifier.hidesScrollToEnd(answerable && disabledReason == null).testTag("session-question-$requestId")) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SectionLabel("에이전트의 질문")
                if (userQuestion.questions.size > 1) {
                    Text(
                        text = "${userQuestion.questions.size}건",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg4,
                    )
                }
            }
            when {
                userQuestion.status == "completed" -> StatusPill("답변 완료", StatusTone.DONE)
                !userQuestion.isPending -> StatusPill("종료", StatusTone.IDLE)
                isSent -> StatusPill("답변 전송됨", StatusTone.DONE)
                else -> StatusPill("답변 필요", StatusTone.NEEDS)
            }
            userQuestion.questions.forEach { question ->
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    question.header?.let {
                        Text(it, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                    }
                    Text(question.question, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    if (answerable) {
                        SessionQuestionInput(
                            requestId = requestId,
                            question = question,
                            selectedOptionIds = selected[question.id].orEmpty(),
                            text = typed[question.id].orEmpty(),
                            enabled = disabledReason == null && !isSending,
                            onSelect = { optionIds ->
                                selected = selected + (question.id to optionIds)
                                if (!question.multiSelect) typed = typed - question.id
                            },
                            onType = { text ->
                                typed = typed + (question.id to text)
                                if (!question.multiSelect && text.isNotBlank()) selected = selected - question.id
                            },
                            onTypingChange = { typing ->
                                if (question == userQuestion.questions.last()) typingLastAnswer = typing
                            },
                        )
                    } else {
                        userQuestion.answers[question.id]?.takeIf { it.isNotEmpty() }?.let { values ->
                            Text(
                                "답변: ${question.displayAnswer(values)}",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg2,
                            )
                        }
                    }
                }
            }
            when {
                answerable -> {
                    Text(
                        "제한 시간 안에 답하지 않으면 거절로 처리됩니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                    disabledReason?.takeIf { it.isNotBlank() }?.let {
                        NoticeBox("지금은 답할 수 없습니다", it, tone = NoticeTone.WARN)
                    }
                    errorMessage?.let {
                        NoticeBox("답변을 보내지 못했습니다", it, tone = NoticeTone.DANGER)
                    }
                    val answers = userQuestion.questions.mapNotNull { question ->
                        question.answerValues(
                            selectedOptionIds = selected[question.id].orEmpty(),
                            text = typed[question.id].orEmpty(),
                        )?.let { question.id to it }
                    }.toMap()
                    val complete = answers.size == userQuestion.questions.size
                    if (disabledReason == null && !isSending && !complete) {
                        Text(
                            if (userQuestion.questions.size > 1) {
                                "모든 질문에 답하면 보낼 수 있습니다."
                            } else {
                                "답을 고르거나 입력하면 보낼 수 있습니다."
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = tokens.fg2,
                            modifier = Modifier.testTag("session-question-incomplete-$requestId"),
                        )
                    }
                    PrimaryActionButton(
                        label = when {
                            isSending -> "답변 보내는 중"
                            errorMessage != null -> "답변 다시 보내기"
                            else -> "답변 보내기"
                        },
                        onClick = { onAnswer(answers) },
                        modifier = Modifier
                            .fillMaxWidth()
                            .bringIntoViewRequester(submitRequester)
                            .testTag("session-question-submit-$requestId"),
                        enabled = disabledReason == null && !isSending && complete,
                    )
                }
                userQuestion.isPending -> Text(
                    "답변을 보냈습니다. 에이전트가 이어서 진행합니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
                userQuestion.status != "completed" -> Text(
                    "답변 없이 끝난 질문입니다.",
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                )
            }
            if (!answerable && !isSent) {
                errorMessage?.let {
                    NoticeBox("답변을 보내지 못했습니다", it, tone = NoticeTone.DANGER)
                }
            }
        }
    }
}

@Composable
private fun SessionQuestionInput(
    requestId: String,
    question: SessionQuestion,
    selectedOptionIds: List<String>,
    text: String,
    enabled: Boolean,
    onSelect: (List<String>) -> Unit,
    onType: (String) -> Unit,
    onTypingChange: (Boolean) -> Unit,
) {
    question.options.forEach { option ->
        SessionQuestionOptionRow(
            option = option,
            selected = option.id in selectedOptionIds,
            multiSelect = question.multiSelect,
            enabled = enabled,
            onClick = {
                onSelect(
                    when {
                        !question.multiSelect -> listOf(option.id)
                        option.id in selectedOptionIds -> selectedOptionIds - option.id
                        else -> selectedOptionIds + option.id
                    },
                )
            },
            modifier = Modifier.testTag("session-question-option-$requestId-${option.id}"),
        )
    }
    if (question.allowFreeText) {
        OutlinedTextField(
            value = text,
            onValueChange = onType,
            label = { Text(if (question.options.isEmpty()) "답변 입력" else "직접 입력") },
            enabled = enabled,
            maxLines = 3,
            modifier = Modifier
                .fillMaxWidth()
                .onFocusChanged { onTypingChange(it.isFocused) }
                .testTag("session-question-text-$requestId-${question.id}"),
        )
    }
}

@Composable
private fun SessionQuestionOptionRow(
    option: SessionQuestionOption,
    selected: Boolean,
    multiSelect: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interaction = if (multiSelect) {
        Modifier.toggleable(selected, enabled = enabled, role = Role.Checkbox) { onClick() }
    } else {
        Modifier.selectable(selected, enabled = enabled, role = Role.RadioButton, onClick = onClick)
    }
    Row(
        modifier = modifier.fillMaxWidth().then(interaction).heightIn(min = NaraTouchMetrics.touchTarget),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (multiSelect) {
            DsCheckbox(checked = selected, enabled = enabled)
        } else {
            RadioButton(selected = selected, onClick = null, enabled = enabled)
        }
        Column(Modifier.weight(1f)) {
            Text(option.label, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
            option.description?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
            }
        }
    }
}
