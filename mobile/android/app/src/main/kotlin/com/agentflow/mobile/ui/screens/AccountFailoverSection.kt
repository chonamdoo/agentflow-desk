package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.*
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.*

val LocalAccountFailoverComposeObserver = staticCompositionLocalOf<((String) -> Unit)?> { null }

@Composable
fun AccountFailoverSectionPanel(
    stateProvider: () -> AccountFailoverUiState,
    onRetryLoad: () -> Unit,
    onToggleAutoSwitch: (AccountFailoverProvider, Boolean) -> Unit,
    onMoveBackup: (AccountFailoverProvider, String, Int) -> Unit,
    onAddBackup: (AccountFailoverProvider, String) -> Unit,
    onRemoveBackup: (AccountFailoverProvider, String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = stateProvider(); val tokens = AgentFlowTokens.colors
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u)) {
        AccountFailoverHeader()
        if (state.isLoading && state.slices.all { it.backupAccounts.isEmpty() && it.availableAccounts.isEmpty() }) {
            Text("프로바이더 계정 설정을 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
        state.errorMessage?.let { error ->
            NoticeBox(title = "계정 전환 설정을 불러오지 못했습니다", body = error, tone = NoticeTone.WARN)
            TextButton(onClick = onRetryLoad, modifier = Modifier.testTag("failover-retry")) { Text("다시 불러오기") }
        }
        for (slice in state.slices) {
            key(slice.provider.wire) {
                val onToggle = remember(slice.provider, onToggleAutoSwitch) { { enabled: Boolean -> onToggleAutoSwitch(slice.provider, enabled) } }
                val onMove = remember(slice.provider, onMoveBackup) { { id: String, delta: Int -> onMoveBackup(slice.provider, id, delta) } }
                val onAdd = remember(slice.provider, onAddBackup) { { id: String -> onAddBackup(slice.provider, id) } }
                val onRemove = remember(slice.provider, onRemoveBackup) { { id: String -> onRemoveBackup(slice.provider, id) } }
                ProviderFailoverCard(slice, onToggle, onMove, onAdd, onRemove)
            }
        }
    }
}

@Composable
fun AccountFailoverHeader(modifier: Modifier = Modifier) {
    val observer = LocalAccountFailoverComposeObserver.current
    if (observer != null) SideEffect { observer("header") }
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        SectionLabel(FailoverNoticeCopy.SECTION_TITLE)
        NoticeBox(title = FailoverNoticeCopy.AUTO_SWITCH_LABEL, body = "${FailoverNoticeCopy.DO_NOT_ASK_AGAIN_NOTICE}\n${FailoverNoticeCopy.HANDOFF_NOTICE}", icon = DsIcons.Info, emphasized = false)
    }
}

@Composable
fun ProviderFailoverCard(
    slice: ProviderFailoverSlice, onToggleAutoSwitch: (Boolean) -> Unit, onMoveBackup: (String, Int) -> Unit,
    onAddBackup: (String) -> Unit, onRemoveBackup: (String) -> Unit, modifier: Modifier = Modifier,
) {
    val observer = LocalAccountFailoverComposeObserver.current
    if (observer != null) SideEffect { observer("provider:${slice.provider.wire}") }
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = modifier.testTag("failover-card-${slice.provider.wire}"), contentPadding = 14) {
        SettingsRow(
            title = slice.provider.displayName,
            subtitle = if (slice.autoSwitchOnLimit) "자동 전환 켜짐 · 백업 ${slice.backupAccounts.size}개" else "자동 전환 꺼짐 (기본값) · 한도 도달 시 확인",
            trailing = {
                DsSwitch(
                    checked = slice.autoSwitchOnLimit, onCheckedChange = onToggleAutoSwitch, enabled = !slice.isSaving,
                    modifier = Modifier.testTag("failover-toggle-${slice.provider.wire}").semantics { stateDescription = if (slice.autoSwitchOnLimit) "켜짐" else "꺼짐" },
                )
            },
        )
        slice.errorMessage?.let { Text(text = it, style = MaterialTheme.typography.bodyMedium, color = tokens.failed) }
        HorizontalDivider(color = tokens.line)
        Text("백업 계정 순서", style = MaterialTheme.typography.labelLarge, color = tokens.fg2)
        if (slice.backupAccounts.isEmpty()) {
            Text("설정된 백업 계정이 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            slice.backupAccounts.forEachIndexed { index, account ->
                key(account.id) {
                    val onUp = remember(account.id, onMoveBackup) { { onMoveBackup(account.id, -1) } }
                    val onDown = remember(account.id, onMoveBackup) { { onMoveBackup(account.id, 1) } }
                    val onRemove = remember(account.id, onRemoveBackup) { { onRemoveBackup(account.id) } }
                    BackupAccountRow(account, index + 1, index > 0 && !slice.isSaving, index < slice.backupAccounts.lastIndex && !slice.isSaving, !slice.isSaving, onUp, onDown, onRemove)
                }
            }
        }
        if (slice.availableAccounts.isNotEmpty()) {
            HorizontalDivider(color = tokens.line)
            Text("백업에 추가할 수 있는 계정", style = MaterialTheme.typography.labelLarge, color = tokens.fg3)
            slice.availableAccounts.forEach { account ->
                key("avail-${account.id}") {
                    val onAdd = remember(account.id, onAddBackup) { { onAddBackup(account.id) } }
                    AvailableAccountRow(account, !slice.isSaving, onAdd)
                }
            }
        }
    }
}

@Composable
private fun BackupAccountRow(
    account: ProviderAccountItem, orderNumber: Int, canMoveUp: Boolean, canMoveDown: Boolean, canRemove: Boolean,
    onMoveUp: () -> Unit, onMoveDown: () -> Unit, onRemove: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Row(modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("failover-backup-${account.provider.wire}-${account.id}"), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
        Text("$orderNumber.", style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace), color = tokens.fg3)
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(account.displayLabel, style = MaterialTheme.typography.bodyLarge, color = tokens.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(FailoverNoticeCopy.quotaBadgeLabel(account.remainingPercent, account.isLimited), style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace), color = if (account.isLimited) tokens.accessibleToneTextColor(StatusTone.FAILED) else tokens.fg3)
        }
        BackupIconButton(DsIcons.ChevronUp, "${account.displayLabel} 위로 이동", "failover-up-${account.provider.wire}-${account.id}", canMoveUp, if (canMoveUp) tokens.fg else tokens.fg4, onMoveUp)
        BackupIconButton(DsIcons.ChevronDown, "${account.displayLabel} 아래로 이동", "failover-down-${account.provider.wire}-${account.id}", canMoveDown, if (canMoveDown) tokens.fg else tokens.fg4, onMoveDown)
        BackupIconButton(DsIcons.Close, "${account.displayLabel} 백업에서 빼기", "failover-remove-${account.provider.wire}-${account.id}", canRemove, if (canRemove) tokens.fg2 else tokens.fg4, onRemove)
    }
}

@Composable
private fun BackupIconButton(icon: ImageVector, contentDescription: String, tag: String, enabled: Boolean, tint: Color, onClick: () -> Unit) {
    IconButton(onClick = onClick, enabled = enabled, modifier = Modifier.size(44.dp).testTag(tag)) { Icon(icon, contentDescription = contentDescription, tint = tint) }
}

@Composable
private fun AvailableAccountRow(account: ProviderAccountItem, enabled: Boolean, onAdd: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    Row(modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
            Text(account.displayLabel, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(FailoverNoticeCopy.quotaBadgeLabel(account.remainingPercent, account.isLimited), style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
        TextButton(onClick = onAdd, enabled = enabled, modifier = Modifier.testTag("failover-add-${account.provider.wire}-${account.id}")) { Text("백업 추가") }
    }
}

@Composable
fun FailoverToastBanner(event: DeskRealtimeEvent.ProviderFailover, onOpenSettings: () -> Unit, onDismiss: () -> Unit, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val providerName = AccountFailoverProvider.fromWire(event.fromProvider)?.displayName ?: event.fromProvider
    val fromLabel = event.fromAccountLabel?.takeIf { it.isNotBlank() } ?: providerName
    val toLabel = event.toAccountLabel?.takeIf { it.isNotBlank() } ?: event.toProvider?.let { AccountFailoverProvider.fromWire(it)?.displayName ?: it } ?: "백업 계정"
    val body = event.body?.takeIf { it.isNotBlank() } ?: FailoverNoticeCopy.failoverToastBody(providerName, fromLabel, toLabel, event.resetsAt)
    DsCard(modifier = modifier.testTag("failover-toast-banner"), borderColorOverride = tokens.needs.copy(alpha = 0.4f)) {
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text(event.title?.takeIf { it.isNotBlank() } ?: FailoverNoticeCopy.FAILOVER_TOAST_TITLE, style = MaterialTheme.typography.titleMedium, color = tokens.fg, modifier = Modifier.weight(1f))
            StatusPill("자동 전환", StatusTone.RUNNING)
        }
        Text(body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onOpenSettings) { Text(FailoverNoticeCopy.OPEN_SETTINGS_LABEL) }
            TextButton(onClick = onDismiss) { Text(FailoverNoticeCopy.DISMISS_LABEL) }
        }
    }
}

@Composable
fun LimitNoticeDialog(notice: DeskRealtimeEvent.ProviderLimitReached, onEnableAutoSwitch: () -> Unit, onOpenSettings: () -> Unit, onDismiss: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val providerDisplay = AccountFailoverProvider.fromWire(notice.provider)?.displayName ?: notice.provider
    var doNotAskAgain by remember(notice.sessionId, notice.provider, notice.accountId, notice.timestampEpochMs) { mutableStateOf(false) }
    val title = if (notice.allBackupsLimited) FailoverNoticeCopy.allBackupsLimitedTitle(providerDisplay) else "$providerDisplay 사용 한도에 도달했습니다"
    val body = if (notice.allBackupsLimited) FailoverNoticeCopy.allBackupsLimitedBody(providerDisplay, notice.resetsAt) else buildString {
        append(notice.message.ifBlank { "사용 한도에 도달했습니다." })
        notice.resetsAt?.takeIf { it.isNotBlank() }?.let { append("\n초기화 예정: ").append(it) }
    }
    AlertDialog(
        onDismissRequest = onDismiss, title = { Text(title) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
                Text(body, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                Text(FailoverNoticeCopy.HANDOFF_NOTICE, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                if (!notice.allBackupsLimited) {
                    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                        Checkbox(checked = doNotAskAgain, onCheckedChange = { doNotAskAgain = it }, modifier = Modifier.testTag("limit-modal-do-not-ask"))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(FailoverNoticeCopy.doNotAskAgainLabel(providerDisplay), style = MaterialTheme.typography.bodyMedium, color = tokens.fg)
                            Text(FailoverNoticeCopy.DO_NOT_ASK_AGAIN_NOTICE, style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                        }
                    }
                }
            }
        },
        confirmButton = {
            if (!notice.allBackupsLimited && doNotAskAgain) TextButton(onClick = onEnableAutoSwitch) { Text("자동 전환 켜기") }
            else TextButton(onClick = onOpenSettings) { Text(FailoverNoticeCopy.OPEN_SETTINGS_LABEL) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(FailoverNoticeCopy.DISMISS_LABEL) } },
    )
}
