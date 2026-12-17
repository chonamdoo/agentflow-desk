package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ConnectorHealthSummary
import com.agentflow.mobile.core.model.ExternalConnectorKind

private val channels = listOf(
    ExternalConnectorKind.TELEGRAM,
    ExternalConnectorKind.SLACK,
    ExternalConnectorKind.DISCORD,
    ExternalConnectorKind.WHATSAPP,
)

internal data class InboundDraft(
    val channel: ExternalConnectorKind = channels.first(),
    val sender: String = "",
    val destination: String = "",
    val message: String = "",
    val preview: Boolean = false,
) {
    val ready get() = sender.isNotBlank() && destination.isNotBlank() && message.isNotBlank()
}

@Composable
private fun PreviewHeader(title: String, description: String, action: String, onClick: () -> Unit) {
    val colors = AgentFlowTokens.colors
    val heading: @Composable (Modifier) -> Unit = { modifier ->
        Column(modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = colors.fg)
            Text(description, style = MaterialTheme.typography.bodySmall, color = colors.fg2)
        }
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        if (maxWidth < AgentFlowComponentSize.controlMd * 6 * LocalDensity.current.fontScale) {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                heading(Modifier)
                SecondaryActionButton(action, onClick)
            }
        } else {
            Row(horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u), verticalAlignment = Alignment.CenterVertically) {
                heading(Modifier.weight(1f))
                SecondaryActionButton(action, onClick)
            }
        }
    }
}

@Composable
private fun PreviewResult(text: String) {
    val colors = AgentFlowTokens.colors
    Text(
        text,
        Modifier.fillMaxWidth().background(colors.s2, RoundedCornerShape(AgentFlowRadius.lg))
            .padding(AgentFlowSpacing.s4u).semantics { liveRegion = LiveRegionMode.Polite },
        style = MaterialTheme.typography.bodySmall,
        color = colors.fg2,
    )
}

@Composable
internal fun TicketPreview(example: Boolean, toggle: () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        DsCard {
            PreviewHeader(
                "채널 ActionTicket",
                "지정한 발신자가 한 번 사용할 수 있습니다.",
                if (example) "예시 티켓 폐기" else "발급 미리보기",
                toggle,
            )
        }
        if (example) PreviewResult("예시 티켓 · 사용 전 · 실제 코드는 발급하지 않았습니다.")
    }
}

@Composable
private fun InboundField(label: String, value: String, multiLine: Boolean = false, onChange: (String) -> Unit) {
    val colors = AgentFlowTokens.colors
    Text(label, style = MaterialTheme.typography.labelLarge, color = colors.fg2)
    OutlinedTextField(
        value,
        onChange,
        modifier = Modifier.fillMaxWidth().semantics { contentDescription = label },
        singleLine = !multiLine,
        minLines = if (multiLine) 3 else 1,
        maxLines = if (multiLine) 5 else 1,
        shape = RoundedCornerShape(AgentFlowRadius.md),
        colors = OutlinedTextFieldDefaults.colors(
            focusedContainerColor = colors.bg,
            unfocusedContainerColor = colors.bg,
            focusedBorderColor = colors.ring,
            unfocusedBorderColor = colors.line,
            focusedTextColor = colors.fg,
            unfocusedTextColor = colors.fg,
            cursorColor = colors.ring,
        ),
    )
}

@Composable
internal fun InboundPreview(
    accounts: Result<List<ConnectorHealthSummary>>?,
    draft: InboundDraft,
    update: (InboundDraft) -> Unit,
    findConnections: () -> Unit,
) {
    val colors = AgentFlowTokens.colors
    val focus = LocalFocusManager.current
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val count = accounts?.getOrNull()?.count { it.kind == draft.channel && it.transportMode.equals("webhook", true) }
    DsCard {
        Text("웹훅 및 테스트", style = MaterialTheme.typography.titleMedium, color = colors.fg)
        PreviewHeader(
            "웹훅 주소와 서명",
            when {
                accounts == null -> "불러오는 중"
                count == null -> "연결 정보를 불러오지 못했습니다."
                count == 0 -> "선택한 채널에 웹훅 연결이 없습니다."
                else -> "웹훅 연결 ${count}개 · 서명 확인은 데스크톱에서 진행하세요."
            },
            "연결 찾기",
            findConnections,
        )
        HorizontalDivider(color = colors.line)
        Text("채널", style = MaterialTheme.typography.labelLarge, color = colors.fg2)
        ChoiceMenu(
            channels, draft.channel.labelKo, { it.labelKo }, "채널",
            modifier = Modifier.fillMaxWidth().background(colors.bg, shape).border(AgentFlowBorder.hairline, colors.line, shape),
            field = true,
        ) { if (it != draft.channel) update(InboundDraft(channel = it)) }
        InboundField("발신자 ID", draft.sender) { update(draft.copy(sender = it, preview = false)) }
        InboundField("채널 ID", draft.destination) { update(draft.copy(destination = it, preview = false)) }
        InboundField("수신 메시지", draft.message, multiLine = true) { update(draft.copy(message = it, preview = false)) }
        Text("입력한 내용은 이 기기에서만 확인합니다. 실제 전송과 테스트는 데스크톱에서 진행하세요.",
            style = MaterialTheme.typography.bodySmall, color = colors.fg2)
        if (draft.preview && draft.ready) {
            PreviewResult("${draft.channel.labelKo} · ${draft.sender.trim()} → ${draft.destination.trim()}\n${draft.message}")
        }
        FlowRow(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            SecondaryActionButton("입력 지우기", { focus.clearFocus(); update(InboundDraft(channel = draft.channel)) })
            PrimaryActionButton(
                "수신 미리보기",
                { focus.clearFocus(); update(draft.copy(preview = true)) },
                enabled = draft.ready,
            )
        }
    }
}
