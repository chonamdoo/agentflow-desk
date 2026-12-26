package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.ButtonPhase
import com.agentflow.mobile.core.designsystem.components.PhasedActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AfActionAnswer
import com.agentflow.mobile.core.model.AfActionRef
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.ActionButtonState
import com.agentflow.mobile.domain.mvi.WorkActionAttempt
import com.agentflow.mobile.domain.mvi.WorkActionWait

internal fun workActionsBlockedReason(scope: String, offline: Boolean, authExpired: Boolean = false): String? = when {
    authExpired -> ""
    offline -> "연결이 끊겨 지금은 실행할 수 없어요. 다시 연결되면 할 수 있어요."
    !MobileScope.isMobileOwner(scope) -> "이 기기는 보기만 할 수 있어요. 실행하려면 승인·검토 권한으로 다시 연결해 주세요."
    else -> null
}

internal fun LazyListScope.workActions(
    actions: List<AfActionRef>,
    attempt: WorkActionAttempt?,
    blockedReason: String?,
    onReread: () -> Unit,
    onAct: (AfActionRef, AfActionAnswer) -> Unit,
) {
    if (actions.isEmpty()) return
    items(actions, key = { "work-action-${it.index}-${it.actionKey}" }) { action ->
        WorkAction(action, attempt, blockedReason == null, onAct)
    }
    item(key = "work-actions-status") {
        val tokens = AgentFlowTokens.colors
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            (attempt?.button as? ActionButtonState.Refused)?.let { StatusPill(it.detail, StatusTone.REFUSAL) }
            if (attempt?.wait == WorkActionWait.UNCONFIRMED || attempt?.wait == WorkActionWait.ASKED) {
                Text(
                    "작업 상태가 아직 그대로예요. 잠시 뒤 다시 확인해 주세요.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
                SecondaryActionButton("다시 확인", onReread, Modifier.fillMaxWidth().testTag("work-action-reread"))
            }
            val footerText = when {
                blockedReason == null -> "모바일은 데스크톱이 허용한 조치만 그대로 실행합니다."
                blockedReason.isNotBlank() -> blockedReason
                else -> null
            }
            if (footerText != null) {
                Text(
                    footerText,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
    }
}

@Composable
private fun WorkAction(
    action: AfActionRef,
    attempt: WorkActionAttempt?,
    allowed: Boolean,
    onAct: (AfActionRef, AfActionAnswer) -> Unit,
) {
    val ready = allowed && attempt?.isWaiting != true
    val phase = when {
        attempt?.action?.actionKey != action.actionKey -> ButtonPhase.IDLE
        attempt?.button is ActionButtonState.Submitting -> ButtonPhase.SUBMITTING
        attempt?.wait == WorkActionWait.CONFIRMING -> ButtonPhase.WAITING_SNAPSHOT
        else -> ButtonPhase.IDLE
    }
    Column(
        modifier = Modifier.fillMaxWidth().testTag("work-action-${action.index}"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        action.question?.let {
            Text(it, style = MaterialTheme.typography.bodyLarge, color = AgentFlowTokens.colors.fg)
        }
        when {
            !action.isSendable -> {
                PrimaryActionButton(action.label, {}, Modifier.fillMaxWidth(), enabled = false)
                Text(
                    "이 앱이 모르는 조치라 보낼 수 없어요. 앱과 컴퓨터를 최신 버전으로 맞춰 주세요.",
                    style = MaterialTheme.typography.bodySmall,
                    color = AgentFlowTokens.colors.fg3,
                )
            }
            action.takesText -> TextAnswer(action, ready) { onAct(action, AfActionAnswer(text = it)) }
            action.op == "decide" -> action.choices.forEach { choice ->
                SecondaryActionButton(
                    label = choice.label,
                    onClick = { onAct(action, AfActionAnswer(choice = choice)) },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = ready,
                )
            }
            !ready && phase == ButtonPhase.IDLE || !allowed ->
                PrimaryActionButton(action.label, {}, Modifier.fillMaxWidth(), enabled = false)
            else -> PhasedActionButton(
                label = action.label,
                phase = phase,
                onClick = { onAct(action, AfActionAnswer()) },
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun TextAnswer(action: AfActionRef, ready: Boolean, onSend: (String) -> Unit) {
    var text by rememberSaveable(action.actionKey) { mutableStateOf("") }
    OutlinedTextField(
        value = text,
        onValueChange = { text = it },
        label = { Text("답변 입력") },
        enabled = ready,
        modifier = Modifier.fillMaxWidth().testTag("work-action-text-${action.index}"),
    )
    PrimaryActionButton(
        label = "답변 보내기",
        onClick = { onSend(text) },
        modifier = Modifier.fillMaxWidth(),
        enabled = ready && text.isNotBlank(),
    )
}
