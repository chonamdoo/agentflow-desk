package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.EstopState

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun GlobalHaltSheet(
    estop: EstopState,
    releaseStepOneConfirmed: Boolean,
    isSubmitting: Boolean,
    errorMessage: String?,
    onEngageHalt: () -> Unit,
    onConfirmReleaseStepOne: () -> Unit,
    onRequestBiometricRelease: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = tokens.s1,
        contentColor = tokens.fg,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 20.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = if (estop.active) "전역 정지 작동 중 (눌린 채 고정)" else "전역 정지 (E-Stop)",
                style = MaterialTheme.typography.headlineSmall,
                color = if (estop.active) tokens.failed else tokens.fg,
            )
            Text(
                text = if (estop.active) {
                    "대기 승인과 티켓, 브로커 토큰이 폐기되었으며 재기동해도 fail-closed로 부팅합니다."
                } else {
                    "모든 봇 디스패치와 대기 승인을 즉시 중단합니다. 코딩 원장은 af abort 정식 동사로만 중단됩니다."
                },
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg2,
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.sunk, RoundedCornerShape(10.dp))
                    .border(1.dp, tokens.line, RoundedCornerShape(10.dp))
                    .padding(12.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    text = "범위 등급 ${estop.containmentGrade}",
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg2,
                )
                Text(
                    text = "전역 정지는 실행 중인 원장 파일을 직접 수정하지 않습니다. 해제에는 2단계 확인이 필요합니다.",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }

            if (errorMessage != null) {
                Text(
                    text = errorMessage,
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.refusal,
                )
            }

            if (!estop.active) {
                DangerActionButton(
                    label = if (isSubmitting) "정지 요청 중…" else "전역 정지 즉시 작동",
                    enabled = !isSubmitting,
                    onClick = onEngageHalt,
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    SecondaryActionButton(
                        label = if (releaseStepOneConfirmed) "1단계 확인됨" else "1단계 · 해제 의사 확인",
                        enabled = !releaseStepOneConfirmed && !isSubmitting,
                        onClick = onConfirmReleaseStepOne,
                        modifier = Modifier.weight(1f),
                    )
                    PrimaryActionButton(
                        label = if (isSubmitting) "해제 중…" else "2단계 · 인증으로 해제",
                        enabled = releaseStepOneConfirmed && !isSubmitting,
                        onClick = onRequestBiometricRelease,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
        }
    }
}
