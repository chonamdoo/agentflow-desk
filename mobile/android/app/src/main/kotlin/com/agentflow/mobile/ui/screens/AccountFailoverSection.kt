package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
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
    hostName: String? = null,
    canSwitchConversationAccount: Boolean = false,
    onSelectConversationAccount: ((ProviderAccountItem) -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val state = stateProvider()
    val tokens = AgentFlowTokens.colors
    var selectedAccount by remember { mutableStateOf<ProviderAccountItem?>(null) }
    var showTroubleshoot by remember { mutableStateOf(false) }
    val effectiveSwitchEnabled = canSwitchConversationAccount && onSelectConversationAccount != null

    Column(
        modifier = modifier.fillMaxWidth().testTag("mobile-connected-accounts-panel"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        AccountFailoverHeader(
            hostName = hostName,
            canSwitchConversationAccount = effectiveSwitchEnabled,
            onOpenTroubleshoot = { showTroubleshoot = true },
        )
        if (state.isLoading && state.slices.all { it.allAccounts.isEmpty() }) {
            Text("연결된 컴퓨터의 계정 목록을 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
        state.errorMessage?.let { error ->
            NoticeBox(title = "연결 계정 정보를 불러오지 못했습니다", body = error, tone = NoticeTone.WARN)
            TextButton(onClick = onRetryLoad, modifier = Modifier.testTag("accounts-retry")) { Text("다시 확인") }
        }
        for (slice in state.slices) {
            key(slice.provider.wire) {
                ProviderConnectedAccountsCard(
                    slice = slice,
                    selectedAccountId = state.selectedNewChatAccounts[slice.provider],
                    onSelectAccount = { selectedAccount = it },
                )
            }
        }
    }

    selectedAccount?.let { account ->
        val recovery = AccountRecoveryClassifier.classify(account)
        val displayHost = hostName?.takeIf { it.isNotBlank() } ?: "연결된 컴퓨터"
        val allowPick = effectiveSwitchEnabled && account.isVerified
        val isPicked = state.selectedNewChatAccounts[account.provider] == account.id
        AlertDialog(
            onDismissRequest = { selectedAccount = null },
            title = { Text("${account.provider.displayName} · ${account.displayLabel}") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    if (account.isApiKeyBilling) {
                        Text(
                            "API 키 과금 방식 · 구독 사용량 한도와 분리되어 집계됩니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                    } else if (account.quotaWindows.isNotEmpty()) {
                        account.quotaWindows.forEach { win ->
                            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                                Text(
                                    "${win.label}: ${FailoverNoticeCopy.quotaBadgeLabel(win.remainingPercent, win.isLimited)}",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = if (win.isLimited) tokens.accessibleToneTextColor(StatusTone.FAILED) else tokens.fg2,
                                )
                                win.resetsAt?.takeIf { it.isNotBlank() }?.let { reset ->
                                    Text("초기화 예정: $reset", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                                }
                            }
                        }
                    } else {
                        Text(
                            FailoverNoticeCopy.quotaBadgeLabel(account.remainingPercent, account.isLimited),
                            style = MaterialTheme.typography.bodyMedium,
                            color = if (account.isLimited) tokens.accessibleToneTextColor(StatusTone.FAILED) else tokens.fg2,
                        )
                        account.resetsAt?.takeIf { it.isNotBlank() }?.let { reset ->
                            Text("초기화 예정: $reset", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                        }
                    }
                    account.usageCheckedAt?.takeIf { it.isNotBlank() }?.let { usageChecked ->
                        Text("사용량 마지막 확인: $usageChecked", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                    }
                    account.lastCheckedAt?.takeIf { it.isNotBlank() }?.let { checked ->
                        Text("인증 상태 확인: $checked", style = MaterialTheme.typography.bodySmall, color = tokens.fg3)
                    }
                    if (recovery != null) {
                        NoticeBox(title = recovery.title, body = recovery.detail, tone = NoticeTone.WARN)
                    }
                    Text(
                        "${displayHost}의 설정 → 모델 · 계정에서 공식 로그인, 별칭 변경, 로그아웃 및 프로젝트 기본값을 관리합니다. 모바일에는 CLI 자격 증명을 전송하지 않습니다.",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg3,
                    )
                }
            },
            confirmButton = {
                if (allowPick) {
                    TextButton(
                        onClick = {
                            onSelectConversationAccount?.invoke(account)
                            selectedAccount = null
                        },
                        modifier = Modifier.testTag("mobile-pick-conversation-account"),
                    ) { Text(if (isPicked) "새 대화 계정 선택됨" else "이번 새 대화에 선택") }
                } else {
                    TextButton(onClick = { onRetryLoad(); selectedAccount = null }) { Text("다시 확인") }
                }
            },
            dismissButton = { TextButton(onClick = { selectedAccount = null }) { Text(FailoverNoticeCopy.DISMISS_LABEL) } },
        )
    }

    if (showTroubleshoot) {
        val issues = state.slices.flatMap { it.allAccounts }.mapNotNull { acct ->
            AccountRecoveryClassifier.classify(acct)?.let { acct to it }
        }
        AlertDialog(
            onDismissRequest = { showTroubleshoot = false },
            title = { Text("연결 문제 확인") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                    if (issues.isEmpty()) {
                        Text(
                            "현재 확인된 계정 연결 문제가 없습니다. 일시 장애 시에는 화면과 초안을 유지하며 자동 재전송하지 않습니다.",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                    } else {
                        issues.forEach { (acct, guide) ->
                            NoticeBox(
                                title = "${acct.provider.displayName} · ${acct.displayLabel}: ${guide.title}",
                                body = guide.detail,
                                tone = NoticeTone.WARN,
                            )
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { onRetryLoad(); showTroubleshoot = false }) { Text("상태 다시 확인") } },
            dismissButton = { TextButton(onClick = { showTroubleshoot = false }) { Text(FailoverNoticeCopy.DISMISS_LABEL) } },
        )
    }
}

@Composable
fun AccountFailoverHeader(
    hostName: String? = null,
    canSwitchConversationAccount: Boolean = false,
    onOpenTroubleshoot: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val observer = LocalAccountFailoverComposeObserver.current
    if (observer != null) SideEffect { observer("header") }
    val displayHost = hostName?.takeIf { it.isNotBlank() } ?: "연결된 컴퓨터"
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SectionLabel(FailoverNoticeCopy.SECTION_TITLE)
            TextButton(onClick = onOpenTroubleshoot, modifier = Modifier.testTag("mobile-troubleshoot-btn")) {
                Text("연결 문제 확인")
            }
        }
        NoticeBox(
            title = "$displayHost · ${if (canSwitchConversationAccount) "새 대화 계정 선택 허용됨" else "조회 전용"}",
            body = FailoverNoticeCopy.HOST_MANAGED_BODY,
            icon = DsIcons.Info,
            emphasized = false,
        )
    }
}

@Composable
private fun ProviderConnectedAccountsCard(
    slice: ProviderFailoverSlice,
    selectedAccountId: String?,
    onSelectAccount: (ProviderAccountItem) -> Unit,
    modifier: Modifier = Modifier,
) {
    val observer = LocalAccountFailoverComposeObserver.current
    if (observer != null) SideEffect { observer("provider:${slice.provider.wire}") }
    val tokens = AgentFlowTokens.colors
    val accounts = slice.allAccounts
    DsCard(modifier = modifier.testTag("connected-accounts-card-${slice.provider.wire}")) {
        SettingsRow(
            title = "${slice.provider.displayName} (${accounts.size})",
            subtitle = "호스트 연결 안내 · 모바일에서 등록/로그아웃 불가",
        )
        slice.errorMessage?.let { Text(text = it, style = MaterialTheme.typography.bodyMedium, color = tokens.failed) }
        HorizontalDivider(color = tokens.line)
        if (accounts.isEmpty()) {
            Text("연결된 컴퓨터에 등록된 계정이 없습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            accounts.forEach { account ->
                key(account.id) {
                    val recovery = AccountRecoveryClassifier.classify(account)
                    val quotaLine = when {
                        account.isApiKeyBilling -> "API 키 과금 · 구독 한도와 별도"
                        account.quotaWindows.isNotEmpty() -> account.quotaWindows.joinToString(" · ") { win ->
                            "${win.label} ${FailoverNoticeCopy.quotaBadgeLabel(win.remainingPercent, win.isLimited)}"
                        }
                        else -> FailoverNoticeCopy.quotaBadgeLabel(account.remainingPercent, account.isLimited)
                    }
                    val subtitle = recovery?.title ?: quotaLine
                    Row(
                        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("connected-account-${account.provider.wire}-${account.id}"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(account.displayLabel, style = MaterialTheme.typography.bodyLarge, color = tokens.fg, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                if (selectedAccountId == account.id) {
                                    StatusPill("새 대화 선택됨", StatusTone.DONE)
                                }
                            }
                            Text(
                                subtitle,
                                style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                color = if (account.isLimited || recovery != null) tokens.accessibleToneTextColor(StatusTone.FAILED) else tokens.fg3,
                            )
                        }
                        TextButton(
                            onClick = { onSelectAccount(account) },
                            modifier = Modifier.testTag("connected-account-detail-${account.provider.wire}-${account.id}"),
                        ) { Text("상세") }
                    }
                }
            }
        }
    }
}

@Composable
fun FailoverToastBanner(
    event: DeskRealtimeEvent.ProviderFailover,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val providerName = AccountFailoverProvider.fromWire(event.fromProvider)?.displayName ?: event.fromProvider
    DsCard(modifier = modifier.testTag("account-limit-notice-banner"), borderColorOverride = tokens.needs.copy(alpha = 0.4f)) {
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text("$providerName 계정 상태 안내", style = MaterialTheme.typography.titleMedium, color = tokens.fg, modifier = Modifier.weight(1f))
            StatusPill("확인 필요", StatusTone.NEEDS)
        }
        Text(FailoverNoticeCopy.limitReachedBody(providerName, event.resetsAt), style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onOpenSettings) { Text(FailoverNoticeCopy.OPEN_SETTINGS_LABEL) }
            TextButton(onClick = onDismiss) { Text(FailoverNoticeCopy.DISMISS_LABEL) }
        }
    }
}

@Composable
fun LimitNoticeDialog(
    notice: DeskRealtimeEvent.ProviderLimitReached,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val providerDisplay = AccountFailoverProvider.fromWire(notice.provider)?.displayName ?: notice.provider
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("$providerDisplay 구독 한도에 도달했습니다") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u)) {
                Text(
                    FailoverNoticeCopy.limitReachedBody(providerDisplay, notice.resetsAt),
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg2,
                )
            }
        },
        confirmButton = { TextButton(onClick = onOpenSettings) { Text(FailoverNoticeCopy.OPEN_SETTINGS_LABEL) } },
        dismissButton = { TextButton(onClick = onDismiss) { Text(FailoverNoticeCopy.DISMISS_LABEL) } },
    )
}
