package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.KeyValueRow
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.ConnectionExpiredNotice
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ConnectionExpiredLine
import com.agentflow.mobile.ui.components.ScreenList

@Composable
fun GlobalHaltScreen(
    state: GlobalHaltUiState,
    connected: Boolean,
    onEngage: () -> Unit,
    onConfirmStepOne: () -> Unit,
    onRequestBiometricRelease: () -> Unit,
    onResetRelease: () -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onReconnectExpired: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val active = state.estop.active
    ScreenList(modifier = modifier) {
        item { BackHeader(onBack = onBack, label = "뒤로") }
        if (onReconnectExpired != null) {
            item(key = "connection-expired") { ConnectionExpiredLine(onReconnectExpired) }
        }
        item { ScreenTitle(if (active) "전체 정지 중" else "전체 정지") }
        if (!connected) {
            if (onReconnectExpired == null) item { NoticeBox("데스크톱에 연결돼 있지 않습니다", "연결해야 멈춤 상태를 보내고 확인할 수 있습니다.") }
            return@ScreenList
        }
        if (active) {
            item {
                val activeShape = RoundedCornerShape(AgentFlowRadius.lg)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(activeShape)
                        .background(tokens.s1, activeShape)
                        .background(tokens.failed.copy(alpha = 0.10f), activeShape)
                        .innerTopHighlight(
                            highlightColor = tokens.hl,
                            shape = activeShape,
                            borderColor = tokens.failed.copy(alpha = 0.46f),
                        )
                        .padding(AgentFlowLegacySpacing.dp15),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            DsIcons.Warning,
                            contentDescription = null,
                            tint = tokens.accessibleToneTextColor(StatusTone.FAILED),
                            modifier = Modifier.size(16.dp),
                        )
                        Text(
                            "눌린 채 고정",
                            style = MaterialTheme.typography.labelMedium.copy(
                                fontWeight = FontWeight.Bold,
                                letterSpacing = 0.8.sp,
                            ),
                            color = tokens.accessibleToneTextColor(StatusTone.FAILED),
                        )
                    }
                    Text(
                        "전체 정지 작동 중",
                        style = MaterialTheme.typography.titleMedium,
                        color = tokens.accessibleToneTextColor(StatusTone.FAILED),
                    )
                    Text(
                        "전 봇 턴과 브로커 토큰, 루틴 디스패치가 중단됐습니다. 대기 승인과 티켓은 전량 폐기됐습니다.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg2,
                    )
                }
            }
        }
        item {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                BotAvatar(
                    seed = "agentflow-halt",
                    state = if (active) BotCharacterState.ESTOPPED else BotCharacterState.IDLE,
                    size = 84.dp,
                    ground = tokens.bg,
                )
                if (active) {
                    Text(
                        "캐릭터의 빈 눈이 정지 상태를 그대로 말합니다.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                } else {
                    StatusPill("정상", tokens.fg3)
                }
            }
        }
        item {
            DsCard {
                KeyValueRow("격리 등급", state.estop.containmentGrade ?: "확인할 수 없음")
                KeyValueRow("상태", if (active) "전체 정지" else "정상")
            }
        }
        state.errorMessage?.takeUnless { onReconnectExpired != null && it == ConnectionExpiredNotice.MESSAGE_KO }
            ?.let { item { NoticeBox("처리하지 못했습니다", it, tone = NoticeTone.DANGER) } }
        if (!active) {
            item {
                Text(
                    "누르면 모든 봇의 작업을 멈춥니다. 서버가 접수하기 전에는 멈춤 상태로 보지 않습니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
            item {
                DangerActionButton(
                    "전체 정지",
                    onEngage,
                    Modifier.fillMaxWidth(),
                    enabled = !state.isSubmitting,
                    icon = DsIcons.Stop,
                )
            }
        } else {
            item {
                DsCard {
                    Text(
                        "다시 켜면 재개되는 항목",
                        style = MaterialTheme.typography.titleSmall,
                        color = tokens.fg,
                    )
                    KeyValueRow("예약 루틴", "멈춤 해제 시 재개")
                    KeyValueRow("봇 복구 단계", "멈춤 해제 시 재개")
                    KeyValueRow("자동 알림 대기열", "멈춤 해제 시 재개")
                    Text(
                        "조회와 승인은 지금도 됩니다. 자동 실행만 멈춰 있습니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            }
            item { StatusPill("멈춤 해제 2단계", tokens.fg2) }
            if (!state.releaseStepOneConfirmed) {
                item {
                    NoticeBox("1단계: 멈춤 해제 확인", "해제하면 멈춘 봇이 다시 작업을 시작할 수 있습니다.", tone = NoticeTone.WARN)
                }
                item { PrimaryActionButton("멈춤 해제 진행", onConfirmStepOne, Modifier.fillMaxWidth(), enabled = !state.isSubmitting) }
            } else {
                item {
                    NoticeBox(
                        "2단계: 지문으로 전체 정지 해제",
                        "지문 인증 뒤 서버에 해제를 요청합니다. 서버가 거부하면 멈춤 상태가 유지됩니다.",
                        icon = DsIcons.Fingerprint,
                        tone = NoticeTone.WARN,
                    )
                }
                item {
                    PrimaryActionButton(
                        "전체 정지 해제",
                        onRequestBiometricRelease,
                        Modifier.fillMaxWidth(),
                        enabled = !state.isSubmitting,
                        icon = DsIcons.Fingerprint,
                    )
                }
                item { SecondaryActionButton("1단계로 돌아가기", onResetRelease, Modifier.fillMaxWidth()) }
            }
            item {
                NoticeBox(
                    title = "안전 경계",
                    body = "전체 정지는 실행 중인 원장을 직접 고치지 않습니다. 개별 코딩 작업 중단은 데스크톱이나 터미널에서 수행합니다.",
                    icon = DsIcons.Info,
                    tone = NoticeTone.DANGER,
                )
            }
        }
    }
}
