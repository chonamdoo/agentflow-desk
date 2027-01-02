package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.SettingsRow
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.model.U19HostDisplayFormatter

@Composable
internal fun RegisteredHostsCard(
    hosts: List<HostProfile>,
    activeHostId: String?,
    busy: Boolean,
    onSwitchHost: (String) -> Unit,
    onRemoveHost: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    var removingId by rememberSaveable { mutableStateOf<String?>(null) }
    val allHostNames = hosts.map { it.displayName }
    DsCard(modifier.testTag("settings-registered-hosts"), contentPadding = 0) {
        Column(Modifier.padding(horizontal = AgentFlowSpacing.s3_5u)) {
            hosts.forEachIndexed { index, profile ->
                val active = profile.id == activeHostId
                val hostLabel = U19HostDisplayFormatter.formatHostLabel(
                    name = profile.displayName,
                    hostId = profile.id,
                    allNames = allHostNames,
                )
                if (index > 0) HorizontalDivider(color = tokens.line)
                SettingsRow(
                    title = hostLabel,
                    subtitle = profile.baseUrl,
                    subtitleMono = true,
                    trailing = if (active) {
                        { StatusPill("사용 중", StatusTone.DONE) }
                    } else {
                        null
                    },
                )
                FlowRow(
                    modifier = Modifier.fillMaxWidth().padding(bottom = AgentFlowSpacing.s2u),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u, Alignment.End),
                ) {
                    if (!active) {
                        TextButton(
                            onClick = { onSwitchHost(profile.id) },
                            enabled = !busy,
                            modifier = Modifier.testTag("settings-host-switch-${profile.id}"),
                        ) { Text(if (busy) "처리 중" else "이 컴퓨터로 바꾸기") }
                    }
                    TextButton(
                        onClick = {
                            val body = buildString {
                                append("이 휴대폰에 저장된 연결 정보만 지웁니다. 다시 쓰려면 새 QR로 연결해야 합니다. ")
                                append("그 컴퓨터에 남은 이 기기의 등록은 그 컴퓨터의 기기 목록에서 따로 해제해 주세요.")
                                if (profile.id == activeHostId) {
                                    append(
                                        if (hosts.size > 1) " 지금 쓰는 컴퓨터라서 지우면 다른 등록 컴퓨터로 바뀝니다."
                                        else " 지금 쓰는 컴퓨터라서 지우면 연결이 끊깁니다.",
                                    )
                                }
                            }
                            val spec = NaraAlertSpec(
                                title = "${profile.displayName} 컴퓨터를 목록에서 지울까요?",
                                body = body,
                                confirmLabel = "지우기",
                                cancelLabel = "취소",
                                onConfirm = { onRemoveHost(profile.id) },
                            )
                            if (sheetController != null) {
                                sheetController.openAlert(spec)
                            } else {
                                removingId = profile.id
                            }
                        },
                        enabled = !busy,
                        modifier = Modifier.testTag("settings-host-remove-${profile.id}"),
                    ) { Text("목록에서 지우기", color = if (busy) tokens.fg4 else tokens.fg) }
                }
            }
        }
    }
    hosts.firstOrNull { it.id == removingId }?.let { target ->
        val body = buildString {
            append("이 휴대폰에 저장된 연결 정보만 지웁니다. 다시 쓰려면 새 QR로 연결해야 합니다. ")
            append("그 컴퓨터에 남은 이 기기의 등록은 그 컴퓨터의 기기 목록에서 따로 해제해 주세요.")
            if (target.id == activeHostId) {
                append(
                    if (hosts.size > 1) " 지금 쓰는 컴퓨터라서 지우면 다른 등록 컴퓨터로 바뀝니다."
                    else " 지금 쓰는 컴퓨터라서 지우면 연결이 끊깁니다.",
                )
            }
        }
        val spec = NaraAlertSpec(
            title = "${target.displayName} 컴퓨터를 목록에서 지울까요?",
            body = body,
            confirmLabel = "지우기",
            cancelLabel = "취소",
            onConfirm = {
                removingId = null
                onRemoveHost(target.id)
            },
            onDismiss = { removingId = null },
        )
        NaraAlert(
            spec = spec,
            onConfirm = spec.onConfirm,
            onDismiss = spec.onDismiss,
        )
    }
}
