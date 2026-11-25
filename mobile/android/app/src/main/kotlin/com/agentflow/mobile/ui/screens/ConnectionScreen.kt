package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.domain.mvi.ConnectionUiState

@Composable
fun ConnectionScreen(
    state: ConnectionUiState,
    darkTheme: Boolean,
    onToggleTheme: () -> Unit,
    onUpdatePairingInput: (String) -> Unit,
    onSubmitPairing: () -> Unit,
    onConfirmPendingPairing: () -> Unit,
    onDismissPendingPairing: () -> Unit,
    onUpdateManualName: (String) -> Unit,
    onUpdateManualHost: (String) -> Unit,
    onUpdateManualToken: (String) -> Unit,
    onSubmitManual: () -> Unit,
    onSwitchHost: (String) -> Unit,
    onRemoveHost: (String) -> Unit,
    onProbeActive: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors

    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("Tailscale 원격 연결 & 설정", style = MaterialTheme.typography.headlineSmall, color = tokens.fg)
                Text(
                    "MagicDNS (*.ts.net), Tailscale VPN (100.64.0.0/10), LAN 폴백 및 Android Keystore 토큰 저장",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1, RoundedCornerShape(16.dp))
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("VPN 전송 계층 상태", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                    Text(
                        text = if (state.vpnState.vpnInterfaceActive) "TRANSPORT_VPN 활성" else "VPN 미감지",
                        style = MaterialTheme.typography.labelLarge,
                        color = if (state.vpnState.vpnInterfaceActive) tokens.done else tokens.needs,
                    )
                }
                Text(
                    text = state.vpnState.activeTransportLabel,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
                state.activeProfile?.let { active ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("활성 호스트: ${active.displayName}", style = MaterialTheme.typography.labelLarge, color = tokens.fg)
                            Text("${active.baseUrl} (${active.transportKind.labelKo})", style = MaterialTheme.typography.labelSmall, color = tokens.fg3)
                        }
                        SecondaryActionButton(
                            label = if (state.isBusy) "확인 중…" else "연결 확인",
                            enabled = !state.isBusy,
                            onClick = onProbeActive,
                        )
                    }
                }
                state.statusMessage?.let { msg ->
                    Text(msg, style = MaterialTheme.typography.labelMedium, color = tokens.done)
                }
                state.errorMessage?.let { err ->
                    Text(err, style = MaterialTheme.typography.labelMedium, color = tokens.refusal)
                }
            }
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1, RoundedCornerShape(16.dp))
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("QR / 딥링크 페어링 (agentflow://pair)", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                OutlinedTextField(
                    value = state.pairingInput,
                    onValueChange = onUpdatePairingInput,
                    label = { Text("agentflow://pair?... 또는 afdesk-pair://v1?...") },
                    modifier = Modifier.fillMaxWidth(),
                )
                PrimaryActionButton(
                    label = "페어링 적용",
                    enabled = state.pairingInput.isNotBlank() && !state.isBusy,
                    onClick = onSubmitPairing,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1, RoundedCornerShape(16.dp))
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text("호스트 직접 등록", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                OutlinedTextField(
                    value = state.manualNameInput,
                    onValueChange = onUpdateManualName,
                    label = { Text("표시 이름 (예: Mac Studio)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = state.manualHostInput,
                    onValueChange = onUpdateManualHost,
                    label = { Text("호스트 (box.tail.ts.net / 100.64.x.x:3000 / LAN)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = state.manualTokenInput,
                    onValueChange = onUpdateManualToken,
                    label = { Text("Bearer 토큰 (Keystore AES-GCM 암호화 저장)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                PrimaryActionButton(
                    label = "저장 후 연결",
                    enabled = state.manualHostInput.isNotBlank() && !state.isBusy,
                    onClick = onSubmitManual,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }

        if (state.profiles.isNotEmpty()) {
            item {
                Text("저장된 호스트 (원탭 전환)", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            }
            items(state.profiles, key = { it.id }) { profile ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(if (profile.isActive) tokens.s2 else tokens.s1)
                        .border(
                            width = 1.dp,
                            color = if (profile.isActive) tokens.fg.copy(alpha = 0.30f) else tokens.line,
                            shape = RoundedCornerShape(12.dp),
                        )
                        .clickable { onSwitchHost(profile.id) }
                        .padding(12.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            text = if (profile.isActive) "${profile.displayName} · 활성" else profile.displayName,
                            style = MaterialTheme.typography.labelLarge,
                            color = tokens.fg,
                        )
                        Text(
                            text = "${profile.baseUrl} · ${profile.transportKind.labelKo}",
                            style = MaterialTheme.typography.labelSmall,
                            color = tokens.fg3,
                        )
                    }
                    DangerActionButton(label = "삭제", onClick = { onRemoveHost(profile.id) })
                }
            }
        }

        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(tokens.s1, RoundedCornerShape(16.dp))
                    .border(1.dp, tokens.line, RoundedCornerShape(16.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column {
                        Text("다크 테마", style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                        Text("AgentFlow v2 슬레이트 토큰", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                    }
                    Switch(checked = darkTheme, onCheckedChange = { onToggleTheme() })
                }
                Text(
                    text = "모바일 경계: 등급·guard 편집, 금고 평문 열람, 원시 백업, 인계, 음성 승인은 데스크톱 로컬 전용이며 모바일에서 영구 차단됩니다.",
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
            }
        }
    }

    state.pendingPairingConfirmation?.let { pending ->
        AlertDialog(
            onDismissRequest = onDismissPendingPairing,
            containerColor = tokens.s1,
            titleContentColor = tokens.fg,
            textContentColor = tokens.fg2,
            title = {
                Text("호스트 페어링 확인", style = MaterialTheme.typography.titleLarge, color = tokens.fg)
            },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = "대상 호스트: ${pending.payload.primaryBaseUrl}",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg,
                    )
                    Text(
                        text = "전송 경로: ${pending.payload.transportKind.labelKo}",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg2,
                    )
                    Text(
                        text = "권한 범위: ${pending.payload.scope}",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                    if (pending.willOverwriteExistingProfile) {
                        Text(
                            text = "경고: 기존 프로필(${pending.existingProfile?.displayName})과 저장된 자격 증명을 덮어씁니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.refusal,
                        )
                    }
                    if (pending.willSwitchActiveHost) {
                        Text(
                            text = "주의: 현재 활성 호스트(${pending.activeProfile?.displayName}, ${pending.activeProfile?.baseUrl})에서 새 호스트로 전환됩니다. 이후 승인 및 전역 정지(E-Stop) 요청이 새 호스트로 전송됩니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.needs,
                        )
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = onConfirmPendingPairing) {
                    Text("확인 및 연결", color = tokens.fg)
                }
            },
            dismissButton = {
                TextButton(onClick = onDismissPendingPairing) {
                    Text("취소", color = tokens.fg3)
                }
            },
        )
    }
}
