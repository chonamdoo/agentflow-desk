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
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlert
import com.agentflow.mobile.core.designsystem.components.nara.NaraAlertSpec
import com.agentflow.mobile.core.designsystem.components.nara.NaraForm
import com.agentflow.mobile.core.designsystem.components.nara.NaraFormToggleRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityReason
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityStyle
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.*

val LocalAccountFailoverComposeObserver = staticCompositionLocalOf<((String) -> Unit)?> { null }

data class AccountManagementEntry(
    val onManage: (ProviderFailoverSlice, ProviderAccountItem) -> Unit,
    val onAdd: (ProviderFailoverSlice) -> Unit,
)

@Composable
fun AccountFailoverSectionPanel(
    stateProvider: () -> AccountFailoverUiState,
    onRetryLoad: () -> Unit,
    hostName: String? = null,
    canSwitchConversationAccount: Boolean = false,
    onSelectConversationAccount: ((ProviderAccountItem) -> Unit)? = null,
    canStartCliLogin: Boolean = ProviderLoginMobileBoundary.CAN_START_CLI_LOGIN,
    modifier: Modifier = Modifier,
    management: AccountManagementEntry? = null,
    managementBlockedReason: String? = null,
    showSectionTitle: Boolean = true,
) {
    val state = stateProvider()
    val tokens = AgentFlowTokens.colors
    val sheetController = LocalNaraSheetController.current
    var selectedAccount by remember { mutableStateOf<ProviderAccountItem?>(null) }
    var showTroubleshoot by remember { mutableStateOf(false) }
    val effectiveSwitchEnabled = canSwitchConversationAccount && onSelectConversationAccount != null

    fun recoveryFor(account: ProviderAccountItem): AccountRecoveryBanner? {
        val slice = state.slices.firstOrNull { it.provider == account.provider }
        return AccountRecoveryClassifier.classify(
            account,
            slice?.let(AccountRotationCopy::billingInactiveDetail) ?: AccountRotationCopy.BILLING_STOPPED,
        )
    }

    fun accountAlertSpec(account: ProviderAccountItem): NaraAlertSpec {
        val recovery = recoveryFor(account)
        val displayHost = hostName?.takeIf { it.isNotBlank() } ?: "연결된 컴퓨터"
        val allowPick = effectiveSwitchEnabled && account.isSelectableForConversation
        val isPicked = state.selectedNewChatAccounts[account.provider] == account.id
        val bodyText = buildList {
            if (account.isApiKeyBilling) {
                add("API 키 과금 방식 · 구독 사용량 한도와 분리되어 집계됩니다.")
            } else if (account.quotaWindows.isNotEmpty()) {
                account.quotaWindows.forEach { win ->
                    add("${win.label}: ${FailoverNoticeCopy.quotaBadgeLabel(win.remainingPercent, win.isLimited)}")
                    win.resetsAt?.takeIf { it.isNotBlank() }?.let { reset -> add("초기화 예정: $reset") }
                }
            } else {
                add(FailoverNoticeCopy.quotaBadgeLabel(account.remainingPercent, account.isLimited))
                account.resetsAt?.takeIf { it.isNotBlank() }?.let { reset -> add("초기화 예정: $reset") }
            }
            account.usageCheckedAt?.takeIf { it.isNotBlank() }?.let { add("사용량 마지막 확인: $it") }
            account.lastCheckedAt?.takeIf { it.isNotBlank() }?.let { add("인증 상태 확인: $it") }
            if (recovery != null) {
                add("${recovery.title}: ${recovery.detail}")
            }
            add(
                if (management != null) {
                    "프로젝트 기본값은 ${displayHost}의 설정에서 관리합니다. 모바일에는 CLI 자격 증명을 전송하지 않습니다."
                } else {
                    "${displayHost}의 설정 → 프로바이더와 계정에서 공식 로그인, 별칭 변경, 로그아웃 및 프로젝트 기본값을 관리합니다. 모바일에는 CLI 자격 증명을 전송하지 않습니다."
                },
            )
        }.joinToString("\n")
        return NaraAlertSpec(
            title = "${account.providerName} · ${account.displayLabel}",
            body = bodyText,
            confirmLabel = if (allowPick) {
                if (isPicked) "새 대화 계정 선택됨" else "이번 새 대화에 선택"
            } else {
                "다시 확인"
            },
            cancelLabel = FailoverNoticeCopy.DISMISS_LABEL,
            onConfirm = {
                if (allowPick) {
                    onSelectConversationAccount?.invoke(account)
                } else {
                    onRetryLoad()
                }
                selectedAccount = null
            },
            onDismiss = { selectedAccount = null },
        )
    }

    fun troubleshootAlertSpec(): NaraAlertSpec {
        val issues = state.slices.flatMap { it.allAccounts }.mapNotNull { acct ->
            recoveryFor(acct)?.let { acct to it }
        }
        val bodyText = if (issues.isEmpty()) {
            "현재 확인된 계정 연결 문제가 없습니다. 일시 장애 시에는 화면과 초안을 유지하며 자동 재전송하지 않습니다."
        } else {
            issues.joinToString("\n") { (acct, guide) ->
                "${acct.providerName} · ${acct.displayLabel}: ${guide.title} — ${guide.detail}"
            }
        }
        return NaraAlertSpec(
            title = "연결 문제 확인",
            body = bodyText,
            confirmLabel = "상태 다시 확인",
            cancelLabel = FailoverNoticeCopy.DISMISS_LABEL,
            onConfirm = {
                onRetryLoad()
                showTroubleshoot = false
            },
            onDismiss = { showTroubleshoot = false },
        )
    }

    Column(
        modifier = modifier.fillMaxWidth().testTag("mobile-connected-accounts-panel"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        AccountFailoverHeader(
            hostName = hostName,
            canSwitchConversationAccount = effectiveSwitchEnabled,
            canStartCliLogin = canStartCliLogin,
            managementEnabled = management != null,
            managementBlockedReason = managementBlockedReason,
            showSectionTitle = showSectionTitle,
            onOpenTroubleshoot = {
                if (sheetController != null) {
                    sheetController.openAlert(troubleshootAlertSpec())
                } else {
                    showTroubleshoot = true
                }
            },
        )
        if (state.isLoading && state.slices.all { it.allAccounts.isEmpty() }) {
            Text("연결된 컴퓨터의 계정 목록을 불러오는 중입니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        }
        state.errorMessage?.let { error ->
            NoticeBox(title = "연결 계정 정보를 불러오지 못했습니다", body = error, tone = NoticeTone.WARN)
            TextButton(onClick = onRetryLoad, modifier = Modifier.testTag("accounts-retry")) { Text("다시 확인") }
        }
        if (state.slices.isNotEmpty()) AccountRotationCard(state.slices)
        for (slice in state.slices) {
            key(slice.provider.wire) {
                ProviderConnectedAccountsCard(
                    slice = slice,
                    selectedAccountId = state.selectedNewChatAccounts[slice.provider],
                    management = management,
                    onSelectAccount = { account ->
                        if (sheetController != null) {
                            sheetController.openAlert(accountAlertSpec(account))
                        } else {
                            selectedAccount = account
                        }
                    },
                )
            }
        }
    }

    if (sheetController == null) {
        selectedAccount?.let { account ->
            val spec = accountAlertSpec(account)
            NaraAlert(
                spec = spec,
                onConfirm = spec.onConfirm,
                onDismiss = spec.onDismiss,
            )
        }

        if (showTroubleshoot) {
            val spec = troubleshootAlertSpec()
            NaraAlert(
                spec = spec,
                onConfirm = spec.onConfirm,
                onDismiss = spec.onDismiss,
            )
        }
    }
}

@Composable
fun AccountFailoverHeader(
    hostName: String? = null,
    canSwitchConversationAccount: Boolean = false,
    canStartCliLogin: Boolean = ProviderLoginMobileBoundary.CAN_START_CLI_LOGIN,
    onOpenTroubleshoot: () -> Unit = {},
    modifier: Modifier = Modifier,
    managementEnabled: Boolean = false,
    managementBlockedReason: String? = null,
    showSectionTitle: Boolean = true,
) {
    val observer = LocalAccountFailoverComposeObserver.current
    if (observer != null) SideEffect { observer("header") }
    val displayHost = hostName?.takeIf { it.isNotBlank() } ?: "연결된 컴퓨터"
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = if (showSectionTitle) Arrangement.SpaceBetween else Arrangement.End,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (showSectionTitle) {
                SectionLabel(FailoverNoticeCopy.SECTION_TITLE)
            }
            TextButton(onClick = onOpenTroubleshoot, modifier = Modifier.testTag("mobile-troubleshoot-btn")) {
                Text("연결 문제 확인")
            }
        }
        val noticeTitle = "$displayHost · ${if (canSwitchConversationAccount) "새 대화 계정 선택 허용됨" else "계정 전환은 데스크톱에서"}"
        val noticeBody = if (!canStartCliLogin) {
            "${FailoverNoticeCopy.HOST_MANAGED_BODY}\n${ProviderLoginContract.MOBILE_LOGIN_NOTICE_TITLE} — ${ProviderLoginContract.MOBILE_LOGIN_NOTICE_BODY}"
        } else {
            FailoverNoticeCopy.HOST_MANAGED_BODY
        }
        if (managementEnabled) {
            NoticeBox(
                title = "$displayHost · ${AccountManagementCopy.ENABLED_TITLE}",
                body = AccountManagementCopy.ENABLED_BODY,
                icon = DsIcons.Info,
                modifier = Modifier.testTag("mobile-account-management-enabled"),
            )
        } else {
            NoticeBox(
                title = noticeTitle,
                body = managementBlockedReason?.let { "${FailoverNoticeCopy.HOST_MANAGED_BODY}\n$it" } ?: noticeBody,
                icon = DsIcons.Info,
                modifier = when {
                    managementBlockedReason != null -> Modifier.testTag("mobile-account-management-blocked")
                    !canStartCliLogin -> Modifier.testTag("mobile-login-boundary-notice")
                    else -> Modifier
                },
            )
        }
    }
}

@Composable
private fun AccountRotationCard(slices: List<ProviderFailoverSlice>, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    DsCard(modifier = modifier.testTag("account-rotation-card")) {
        NaraForm(readOnlyOnPhone = true) {
            Text(AccountRotationCopy.TITLE, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            Text(AccountRotationCopy.SUMMARY, style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
            slices.forEach { slice ->
                key(slice.provider.wire) {
                    if (slice.autoRotateSupported) {
                        NaraFormToggleRow(
                            label = slice.providerName,
                            checked = slice.policy.ownerAutoRotate,
                            onCheckedChange = {},
                            modifier = Modifier.testTag("account-rotation-${slice.provider.wire}"),
                            lockedOnPhone = true,
                        )
                        if (slice.policy.ownerAutoRotate) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = NaraTouchMetrics.touchTarget)
                                    .padding(horizontal = AgentFlowSpacing.s1u)
                                    .testTag("account-rotation-threshold-${slice.provider.wire}"),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(AccountRotationCopy.THRESHOLD_TITLE, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2, modifier = Modifier.weight(1f))
                                Text(
                                    AccountRotationCopy.thresholdLabel(slice.policy.proactiveSwitchRemainingPct),
                                    style = MaterialTheme.typography.labelMedium,
                                    color = tokens.fg3,
                                )
                            }
                        }
                    } else {
                        val unsupportedReason = if (!slice.usesLogin) {
                            "로그인 계정을 쓰지 않아 자동 전환을 지원하지 않아요."
                        } else {
                            "이 프로바이더는 다중 계정 자동 전환을 지원하지 않아요."
                        }
                        NaraUnsupportedCapabilityReason(
                            label = slice.providerName,
                            reason = unsupportedReason,
                            style = NaraUnsupportedCapabilityStyle.ROW,
                            testTag = "account-rotation-unsupported-${slice.provider.wire}",
                        )
                    }
                }
            }
            Text(AccountRotationCopy.TERMS, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
            Text(AccountRotationCopy.PHONE_NOTICE, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
    }
}

@Composable
internal fun FailoverTimelineLine(event: DeskRealtimeEvent.ProviderFailover, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val text = remember(event) { FailoverTimelineCopy.line(event, System.currentTimeMillis()) }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowSpacing.s7u)
            .testTag("session-failover-line"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
    ) {
        Icon(
            imageVector = DsIcons.Retry,
            contentDescription = null,
            tint = tokens.fg3,
            modifier = Modifier.size(AgentFlowComponentSize.iconMd),
        )
        Text(
            text = text,
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg3,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun ProviderConnectedAccountsCard(
    slice: ProviderFailoverSlice,
    selectedAccountId: String?,
    onSelectAccount: (ProviderAccountItem) -> Unit,
    modifier: Modifier = Modifier,
    management: AccountManagementEntry? = null,
) {
    val observer = LocalAccountFailoverComposeObserver.current
    if (observer != null) SideEffect { observer("provider:${slice.provider.wire}") }
    val tokens = AgentFlowTokens.colors
    val accounts = slice.allAccounts
    DsCard(modifier = modifier.testTag("connected-accounts-card-${slice.provider.wire}")) {
        val capabilitySubtitle = when {
            management != null && slice.accountCapabilities.supportsMultiAccount -> "다중 계정 지원 · 휴대폰에서 로그인·관리"
            management != null && slice.accountCapabilities.officialLogin -> "단일 로그인 · 휴대폰에서 로그인·관리"

            slice.accountCapabilities.supportsMultiAccount -> "다중 계정 지원 · 호스트에서 로그인·등록"
            slice.accountCapabilities.officialLogin -> "단일 로그인 · 호스트에서 로그인·등록"
            else -> "호스트 연결 안내 · 모바일에서 등록/로그아웃 불가"
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ProviderBrandBadge(
                providerId = slice.provider.wire,
                displayName = slice.providerName,
                size = 24.dp,
                showTile = true,
            )
            SettingsRow(
                title = "${slice.providerName} (${accounts.size})",
                subtitle = capabilitySubtitle,
                modifier = Modifier.weight(1f),
            )
        }
        slice.errorMessage?.let { NoticeBox(title = it, body = "", tone = NoticeTone.DANGER) }
        if (slice.showsNoUsableAccounts) {
            NoticeBox(
                title = AccountRotationCopy.NO_USABLE_ACCOUNTS,
                body = AccountRotationCopy.NO_USABLE_ACCOUNTS_BODY,
                tone = NoticeTone.DANGER,
                modifier = Modifier.testTag("no-usable-accounts-${slice.provider.wire}"),
            )
        }
        HorizontalDivider(color = tokens.line)
        if (accounts.isNotEmpty()) SectionLabel(AccountRotationCopy.sectionTitle(slice))
        if (accounts.isEmpty()) {
            Text(if (slice.usesLogin) "연결된 컴퓨터에 등록된 계정이 없습니다." else "이 프로바이더는 로그인 계정을 쓰지 않습니다.", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
        } else {
            accounts.forEach { account ->
                key(account.id) {
                    val recovery = AccountRecoveryClassifier.classify(account, AccountRotationCopy.billingInactiveDetail(slice))
                    val quotaLine = when {
                        account.isApiKeyBilling -> "API 키 과금 · 구독 한도와 별도"
                        account.quotaWindows.isNotEmpty() -> account.quotaWindows.joinToString(" · ") { win ->
                            "${win.label} ${FailoverNoticeCopy.quotaBadgeLabel(win.remainingPercent, win.isLimited)}"
                        }
                        else -> FailoverNoticeCopy.quotaBadgeLabel(account.remainingPercent, account.isLimited)
                    }
                    val billingInactive = account.isBillingInactive
                    val subtitle = if (billingInactive) recovery?.detail.orEmpty() else recovery?.title ?: quotaLine
                    Row(
                        modifier = Modifier.fillMaxWidth().heightIn(min = NaraTouchMetrics.touchTarget).testTag("connected-account-${account.provider.wire}-${account.id}"),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    ) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u)) {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    account.displayLabel,
                                    style = MaterialTheme.typography.bodyLarge,
                                    color = tokens.fg,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f, fill = false),
                                )
                                if (billingInactive) {
                                    StatusPill(
                                        AccountRotationCopy.BILLING_INACTIVE_BADGE,
                                        StatusTone.IDLE,
                                        modifier = Modifier.testTag("billing-inactive-${account.provider.wire}-${account.id}"),
                                    )
                                }
                                if (selectedAccountId == account.id) {
                                    StatusPill("새 대화 선택됨", StatusTone.DONE)
                                }
                            }
                            Text(
                                subtitle,
                                style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                                color = if (!billingInactive && (account.isLimited || recovery != null)) tokens.accessibleToneTextColor(StatusTone.FAILED) else tokens.fg3,
                            )
                        }
                        TextButton(
                            onClick = { onSelectAccount(account) },
                            modifier = Modifier.testTag("connected-account-detail-${account.provider.wire}-${account.id}"),
                        ) { Text("상세") }
                        if (management != null && account.isSubscriptionCli) {
                            TextButton(
                                onClick = { management.onManage(slice, account) },
                                modifier = Modifier.testTag("connected-account-manage-${account.provider.wire}-${account.id}"),
                            ) { Text(AccountManagementCopy.MANAGE) }
                        }
                    }
                }
            }
        }
        if (management != null) {
            if (slice.usesLogin && slice.accountCapabilities.supportsMultiAccount) {
                TextButton(
                    onClick = { management.onAdd(slice) },
                    modifier = Modifier.testTag("connected-account-add-${slice.provider.wire}"),
                ) { Text(AccountManagementCopy.ADD) }
            } else {
                val addUnsupportedReason = if (!slice.usesLogin) {
                    "로그인 계정을 쓰지 않는 프로바이더예요."
                } else {
                    "이 프로바이더는 단일 로그인만 지원해 계정을 추가할 수 없어요."
                }
                NaraUnsupportedCapabilityReason(
                    label = AccountManagementCopy.ADD,
                    reason = addUnsupportedReason,
                    style = NaraUnsupportedCapabilityStyle.ROW,
                    testTag = "connected-account-add-unsupported-${slice.provider.wire}",
                )
            }
        }
    }
}

@Composable
fun FailoverToastBanner(
    event: DeskRealtimeEvent.ProviderFailover,
    providers: ProviderDirectory,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val providerName = providers.nameOf(event.fromProvider)
    DsCard(modifier = modifier.testTag("account-limit-notice-banner")) {
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Text("$providerName 계정 상태 안내", style = MaterialTheme.typography.titleMedium, color = tokens.fg, modifier = Modifier.weight(1f))
            StatusPill("확인 필요", StatusTone.NEEDS)
        }
        Text(FailoverTimelineCopy.line(event, System.currentTimeMillis()), style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically) {
            TextButton(onClick = onOpenSettings) { Text(FailoverNoticeCopy.OPEN_SETTINGS_LABEL) }
            TextButton(onClick = onDismiss) { Text(FailoverNoticeCopy.DISMISS_LABEL) }
        }
    }
}

@Composable
fun LimitNoticeDialog(
    notice: DeskRealtimeEvent.ProviderLimitReached,
    providers: ProviderDirectory,
    onOpenSettings: () -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetController = LocalNaraSheetController.current
    val currentOnOpenSettings by rememberUpdatedState(onOpenSettings)
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    val providerDisplay = providers.nameOf(notice.provider)
    val releaseGuard = remember(sheetController, notice, providerDisplay) { booleanArrayOf(false) }
    val spec = remember(sheetController, notice, providerDisplay) {
        NaraAlertSpec(
            title = "$providerDisplay 구독 한도에 도달했습니다",
            body = FailoverNoticeCopy.limitReachedBody(providerDisplay, notice.resetsAt),
            confirmLabel = FailoverNoticeCopy.OPEN_SETTINGS_LABEL,
            cancelLabel = FailoverNoticeCopy.DISMISS_LABEL,
            onConfirm = {
                if (!releaseGuard[0]) {
                    currentOnOpenSettings()
                }
            },
            onDismiss = {
                if (!releaseGuard[0]) {
                    currentOnDismiss()
                }
            },
        )
    }
    if (sheetController != null) {
        var opened by remember(sheetController, spec) { mutableStateOf(false) }
        val activeAlert = sheetController.activeAlert
        LaunchedEffect(sheetController, spec, activeAlert) {
            if (!opened && activeAlert == null) {
                opened = sheetController.openAlert(spec)
            }
        }
        DisposableEffect(sheetController, spec) {
            releaseGuard[0] = false
            onDispose {
                if (sheetController.activeAlert === spec) {
                    releaseGuard[0] = true
                    sheetController.dismissAlert()
                }
            }
        }
    } else {
        NaraAlert(
            spec = spec,
            onConfirm = spec.onConfirm,
            onDismiss = spec.onDismiss,
        )
    }
}
