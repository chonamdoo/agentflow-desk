package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.WorkChoice
import com.agentflow.mobile.core.model.WorkPlan
import com.agentflow.mobile.core.model.WorkPlanItem
import com.agentflow.mobile.core.model.WorkTask
import com.agentflow.mobile.core.model.WorkTaskAnswer
import com.agentflow.mobile.core.model.WorkTaskOutcome
import com.agentflow.mobile.core.model.WorkTaskReview

@Composable
internal fun WorkTaskReviewCard(
    title: String,
    requestId: String,
    review: WorkTaskReview,
    disabledReason: String?,
    isSending: Boolean,
    isSent: Boolean,
    errorMessage: String?,
    onAnswer: (WorkTaskAnswer) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    var chosen by rememberSaveable(requestId) { mutableStateOf<String?>(null) }
    var comment by rememberSaveable(requestId) { mutableStateOf("") }
    val note = comment.trim().ifEmpty { null }
    val enabled = disabledReason == null && !isSending
    DsCard(Modifier.testTag("work-task-review")) {
        SectionLabel(if (review is WorkTaskReview.Send) "보내기 전에 확인" else "결과 확인")
        Text(title, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        when (review) {
            is WorkTaskReview.Choice -> {
                review.summary?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2) }
                review.choices.forEach { choice ->
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .selectable(chosen == choice.id, enabled = enabled && !isSent, role = Role.RadioButton) { chosen = choice.id }
                            .heightIn(min = AgentFlowComponentSize.controlLg)
                            .testTag("work-choice-${choice.id}"),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = chosen == choice.id, onClick = null, enabled = enabled && !isSent)
                        Text(choice.title, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                    }
                    WorkDocumentView(choice.document, choice.title)
                }
            }
            is WorkTaskReview.Approval -> {
                review.summary?.let { Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2) }
                WorkDocumentView(review.document, title)
            }
            is WorkTaskReview.Send -> WorkSendFacts(review)
        }
        if (isSent) {
            Text("답을 보냈어요.", style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
            return@DsCard
        }
        disabledReason?.let { NoticeBox("지금은 답할 수 없습니다", it, tone = NoticeTone.WARN, emphasized = false) }
        errorMessage?.let { NoticeBox("답을 보내지 못했어요", it, tone = NoticeTone.DANGER) }
        OutlinedTextField(
            value = comment,
            onValueChange = { comment = it },
            label = { Text("고칠 점") },
            enabled = enabled,
            maxLines = 4,
            modifier = Modifier.fillMaxWidth().testTag("work-task-comment"),
        )
        when (review) {
            is WorkTaskReview.Choice -> {
                PrimaryActionButton(
                    label = "이 결과로 정하기",
                    onClick = { chosen?.let { onAnswer(WorkTaskAnswer.Choose(it)) } },
                    modifier = Modifier.fillMaxWidth().testTag("work-task-accept"),
                    enabled = enabled && chosen != null,
                )
                SecondaryActionButton(
                    label = "고쳐 달라고 하기",
                    onClick = { note?.let { onAnswer(WorkTaskAnswer.Revise(it)) } },
                    modifier = Modifier.fillMaxWidth().testTag("work-task-decline"),
                    enabled = enabled && note != null,
                )
            }
            is WorkTaskReview.Approval -> {
                PrimaryActionButton(
                    label = "승인",
                    onClick = { onAnswer(WorkTaskAnswer.Approve) },
                    modifier = Modifier.fillMaxWidth().testTag("work-task-accept"),
                    enabled = enabled,
                )
                SecondaryActionButton(
                    label = "고쳐 달라고 하기",
                    onClick = { onAnswer(WorkTaskAnswer.Deny(note)) },
                    modifier = Modifier.fillMaxWidth().testTag("work-task-decline"),
                    enabled = enabled && note != null,
                )
            }
            is WorkTaskReview.Send -> {
                PrimaryActionButton(
                    label = "보내기 승인",
                    onClick = { onAnswer(WorkTaskAnswer.Approve) },
                    modifier = Modifier.fillMaxWidth().testTag("work-task-accept"),
                    enabled = enabled,
                )
                SecondaryActionButton(
                    label = "보내지 않기",
                    onClick = { onAnswer(WorkTaskAnswer.Deny(note)) },
                    modifier = Modifier.fillMaxWidth().testTag("work-task-decline"),
                    enabled = enabled,
                )
            }
        }
    }
}

@Composable
internal fun WorkSendFacts(send: WorkTaskReview.Send) {
    val tokens = AgentFlowTokens.colors
    val fact: @Composable (String, String) -> Unit = { label, value ->
        Column(Modifier.fillMaxWidth()) {
            Text(label, style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
            Text(value, style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
        }
    }
    SelectionContainer(Modifier.testTag("work-send-facts")) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            fact("보내는 계정", send.account)
            fact("받는 곳 ${send.recipients.size}", send.recipients.joinToString("\n"))
            fact("제목", send.subject ?: "없음")
            send.threadId?.let { fact("이어지는 글", it) }
            fact("본문", send.body)
        }
    }
}

@Composable
internal fun WorkTaskOutcomeCard(outcome: WorkTaskOutcome) {
    val tokens = AgentFlowTokens.colors
    val shown = when (val review = outcome.review) {
        is WorkTaskReview.Choice -> review.choices.firstOrNull { it.id == outcome.chosenId } ?: return
        null -> return
        else -> review
    }
    DsCard(Modifier.testTag("work-task-outcome")) {
        SectionLabel(if (shown is WorkTaskReview.Send) "보낸 내용" else "정한 결과")
        when (shown) {
            is WorkChoice -> {
                Text(shown.title, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                WorkDocumentView(shown.document, shown.title)
            }
            is WorkTaskReview.Approval -> {
                Text(outcome.title, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                WorkDocumentView(shown.document, outcome.title)
            }
            is WorkTaskReview.Send -> WorkSendFacts(shown)
        }
    }
}

@Composable
internal fun ProposedPlan(tasks: List<WorkTask>, plans: List<WorkPlan>) {
    val tokens = AgentFlowTokens.colors
    Column(Modifier.testTag("work-plan"), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
        SectionLabel("승인할 계획", Modifier.padding(vertical = AgentFlowSpacing.s2u))
        NoticeBox("Mac에서 승인해 주세요", "휴대폰에서는 계획을 볼 수만 있어요.", tone = NoticeTone.INFO, emphasized = false)
        val readable = plans.map { it.batchId }.toSet()
        plans.forEach { plan -> plan.items.forEach { ProposedPlanItem(plan.batchId, it) } }
        tasks.filter { it.batchId !in readable }.forEach {
            Text(it.title, Modifier.padding(vertical = AgentFlowSpacing.s2u), style = MaterialTheme.typography.titleSmall, color = tokens.fg)
        }
    }
}

@Composable
private fun ProposedPlanItem(batchId: String, item: WorkPlanItem) {
    val tokens = AgentFlowTokens.colors
    var open by rememberSaveable(batchId, item.ref) { mutableStateOf(false) }
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .clickable(role = Role.Button, onClickLabel = if (open) "내용 접기" else "내용 보기") { open = !open }
                .heightIn(min = AgentFlowComponentSize.controlLg)
                .testTag("work-plan-${item.ref}"),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(item.title, style = MaterialTheme.typography.titleSmall, color = tokens.fg)
                val note = listOfNotNull(
                    item.finish,
                    item.after.takeIf { it.isNotEmpty() }?.joinToString(", ", postfix = " 뒤에 시작"),
                ).joinToString(" · ")
                if (note.isNotEmpty()) Text(note, style = MaterialTheme.typography.bodySmall, color = tokens.fg2)
            }
            Icon(
                if (open) DsIcons.ChevronUp else DsIcons.ChevronDown,
                contentDescription = null,
                tint = tokens.fg2,
                modifier = Modifier.size(AgentFlowComponentSize.iconSm),
            )
        }
        if (open) {
            Text(item.goal, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
            item.check?.let {
                Text("검사 명령", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Text(it, style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace), color = tokens.fg)
            }
            if (item.files.isNotEmpty()) {
                Text("고칠 파일", style = MaterialTheme.typography.labelMedium, color = tokens.fg2)
                Text(
                    item.files.joinToString("\n"),
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                )
            }
        }
        HorizontalDivider(color = tokens.line)
    }
}
