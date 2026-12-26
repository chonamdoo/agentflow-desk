package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.DeviceOverview
import com.agentflow.mobile.core.model.PairedDevice
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.UiFormat

/** Phones paired with this desktop, as the host lists them. This phone can revoke only itself; other devices are revoked on the desktop. */
@Composable
fun DevicesSection(
    state: Loadable<DeviceOverview>,
    nowMs: Long,
    onRetry: () -> Unit,
    onRevokeCurrent: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    var confirmRevoke by rememberSaveable { mutableStateOf(false) }
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        SectionLabel("이 데스크톱에 연결된 기기")
        when (state) {
            Loadable.Idle, Loadable.Loading ->
                Text("불러오는 중", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            is Loadable.Failed -> {
                NoticeBox("기기 목록을 불러오지 못했습니다", state.message, tone = NoticeTone.DANGER)
                SecondaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth())
            }
            is Loadable.Loaded -> {
                val overview = state.value
                if (overview.devices.isEmpty()) {
                    NoticeBox("목록에 기기가 없습니다", "", emphasized = false)
                }
                overview.devices.forEach { device -> DeviceCard(device, nowMs) }
                if (overview.devices.any { it.isCurrent }) {
                    SecondaryActionButton(
                        "이 기기 연결 해제",
                        {
                            val spec = NaraAlertSpec(
                                title = "이 기기의 연결을 해제할까요?",
                                body = "호스트가 이 기기의 세션을 끊습니다. 다시 연결하려면 새 QR이 필요합니다.",
                                confirmLabel = "연결 해제",
                                cancelLabel = "취소",
                                destructive = true,
                                onConfirm = onRevokeCurrent,
                            )
                            if (sheetController != null) {
                                sheetController.openAlert(spec)
                            } else {
                                confirmRevoke = true
                            }
                        },
                        Modifier.fillMaxWidth(),
                    )
                }
                Text(
                    "다른 기기를 해제하는 일은 데스크톱에서 합니다. " +
                        "푸시 알림: " + pushLabel(overview),
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        }
    }
    if (confirmRevoke) {
        val spec = NaraAlertSpec(
            title = "이 기기의 연결을 해제할까요?",
            body = "호스트가 이 기기의 세션을 끊습니다. 다시 연결하려면 새 QR이 필요합니다.",
            confirmLabel = "연결 해제",
            cancelLabel = "취소",
            destructive = true,
            onConfirm = {
                confirmRevoke = false
                onRevokeCurrent()
            },
            onDismiss = { confirmRevoke = false },
        )
        NaraAlert(
            spec = spec,
            onConfirm = spec.onConfirm,
            onDismiss = spec.onDismiss,
        )
    }
}

internal fun pushLabel(overview: DeviceOverview): String = when {
    overview.fcmEnabled && overview.apnsEnabled -> "서버에서 FCM·APNs 켜짐"
    overview.fcmEnabled -> "서버에서 FCM 켜짐"
    overview.apnsEnabled -> "서버에서 APNs 켜짐 (이 기기는 FCM)"
    else -> "서버에 푸시 설정 없음"
}

@Composable
private fun DeviceCard(device: PairedDevice, nowMs: Long) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Row(
            horizontalArrangement = Arrangement.SpaceBetween,
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(device.label, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                val seen = if (device.lastSeenEpochMs > 0) UiFormat.relativeAgo(nowMs, device.lastSeenEpochMs) else "마지막 접속 미확인"
                Text(
                    "$seen · ${PrimaryUiLabels.mobileScopeLabelKo(device.scope)}",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
            if (device.isCurrent) StatusPill("현재", StatusTone.DONE)
        }
    }
}
