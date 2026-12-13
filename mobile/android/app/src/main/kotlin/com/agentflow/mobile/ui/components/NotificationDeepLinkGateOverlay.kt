package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState

@Composable
fun NotificationDeepLinkGateOverlay(
    gate: NotificationDeepLinkGateState,
    onAuthenticate: () -> Unit,
    onRetryAuth: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (gate !is NotificationDeepLinkGateState.LockedPendingAuth &&
        gate !is NotificationDeepLinkGateState.Blocked
    ) {
        return
    }
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                onClick = {},
            )
            .safeDrawingPadding()
            .padding(20.dp)
            .testTag("notif-deeplink-lock-overlay"),
        contentAlignment = Alignment.Center,
    ) {
        when (gate) {
            is NotificationDeepLinkGateState.LockedPendingAuth -> {
                DsCard(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("notif-deeplink-locked-card"),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(
                            text = "알림 대상 열기 전 본인 확인",
                            style = MaterialTheme.typography.titleLarge,
                            color = tokens.fg,
                        )
                        Text(
                            text = "생체 인증이 끝나기 전에는 대화 본문과 승인 버튼을 표시하지 않습니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                        PrimaryActionButton(
                            label = "지문으로 열기",
                            onClick = onAuthenticate,
                            icon = DsIcons.Fingerprint,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("notif-deeplink-auth-btn"),
                        )
                        SecondaryActionButton(
                            label = "취소",
                            onClick = onDismiss,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("notif-deeplink-dismiss-btn"),
                        )
                    }
                }
            }
            is NotificationDeepLinkGateState.Blocked -> {
                DsCard(
                    modifier = Modifier
                        .fillMaxWidth()
                        .testTag("notif-deeplink-blocked-card"),
                ) {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        NoticeBox(
                            title = gate.reason.titleKo,
                            body = gate.reason.detailKo,
                            icon = DsIcons.Lock,
                            tone = NoticeTone.DANGER,
                            modifier = Modifier.testTag("notif-deeplink-blocked-notice"),
                        )
                        if (gate.canRetryAuth) {
                            PrimaryActionButton(
                                label = "다시 인증",
                                onClick = onRetryAuth,
                                icon = DsIcons.Fingerprint,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .testTag("notif-deeplink-retry-auth-btn"),
                            )
                        }
                        SecondaryActionButton(
                            label = "닫기",
                            onClick = onDismiss,
                            modifier = Modifier
                                .fillMaxWidth()
                                .testTag("notif-deeplink-dismiss-btn"),
                        )
                    }
                }
            }
            else -> Unit
        }
    }
}
