package com.agentflow.mobile.ui.screens

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountBadgeInput
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.AccountManagementAccess
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.AccountNameValidation
import com.agentflow.mobile.core.model.LoginAttemptState
import com.agentflow.mobile.core.model.LoginInteraction
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.ProviderAccountItem
import com.agentflow.mobile.core.model.ProviderFailoverSlice
import com.agentflow.mobile.core.model.ProviderLoginAttempt
import com.agentflow.mobile.viewmodel.AccountManagementActions
import com.agentflow.mobile.viewmodel.AccountManagementUiState

object AccountManagementCopy {
    const val ENABLED_TITLE = "휴대폰 계정 관리 허용됨"
    const val ENABLED_BODY = "로그인 화면은 휴대폰 브라우저에서 열고, 로그인 정보는 연결된 컴퓨터에만 저장돼요."
    const val OWNER_DISABLED = "휴대폰에서 계정을 관리하려면 연결된 컴퓨터의 소유자가 휴대폰 계정 관리를 허용해야 해요."
    const val READ_ONLY = "보기만 권한이라 계정을 관리할 수 없어요."
    const val MANAGE = "관리"
    const val ADD = "계정 추가"
}

data class AccountManagementBinding(
    val state: AccountManagementUiState,
    val actions: AccountManagementActions,
    val onDenied: () -> Unit = {},
)

@Composable
internal fun ManagedAccountsSection(
    stateProvider: () -> AccountFailoverUiState,
    binding: AccountManagementBinding?,
    scope: String?,
    onReload: () -> Unit,
    hostName: String,
    canSwitchConversationAccount: Boolean,
    onSelectConversationAccount: ((ProviderAccountItem) -> Unit)?,
    showSectionTitle: Boolean = true,
) {
    val accounts = stateProvider()
    val enabled = binding != null &&
        binding.state.enabled &&
        AccountManagementAccess.allows(scope, accounts.allowAccountManagement)
    var managedId by rememberSaveable(hostName) { mutableStateOf<String?>(null) }
    var addingProvider by rememberSaveable(hostName) { mutableStateOf<String?>(null) }
    val revision = binding?.state?.revision ?: 0L
    var seenRevision by rememberSaveable(hostName) { mutableStateOf(revision) }
    LaunchedEffect(revision) {
        if (revision != seenRevision) {
            seenRevision = revision
            onReload()
        }
    }
    val denials = binding?.state?.denials ?: 0L
    var seenDenials by rememberSaveable(hostName) { mutableStateOf(denials) }
    LaunchedEffect(denials) {
        if (denials > seenDenials) binding?.onDenied?.invoke()
        seenDenials = denials
    }
    LaunchedEffect(enabled) {
        if (!enabled) {
            managedId = null
            addingProvider = null
            binding?.actions?.cancelLogin()
        }
    }
    val targetGone = managedId?.let { id ->
        accounts.slices.none { slice -> slice.allAccounts.any { it.id == id } }
    } ?: false
    LaunchedEffect(targetGone) {
        if (targetGone) {
            binding?.actions?.cancelLogin()
            managedId = null
        }
    }
    val openSheet: () -> Unit = { binding?.actions?.clearMessages() }
    AccountFailoverSectionPanel(
        stateProvider = stateProvider,
        onRetryLoad = onReload,
        hostName = hostName,
        canSwitchConversationAccount = canSwitchConversationAccount,
        onSelectConversationAccount = onSelectConversationAccount,
        showSectionTitle = showSectionTitle,
        management = if (enabled) {
            AccountManagementEntry(
                onManage = { _, account ->
                    openSheet()
                    managedId = account.id
                },
                onAdd = { slice ->
                    openSheet()
                    addingProvider = slice.provider.wire
                },
            )
        } else {
            null
        },
        managementBlockedReason = when {
            enabled || binding == null -> null
            !MobileScope.isMobileOwner(scope) -> AccountManagementCopy.READ_ONLY
            !accounts.allowAccountManagement && accounts.errorMessage == null -> AccountManagementCopy.OWNER_DISABLED
            else -> null
        },
    )
    if (!enabled || binding == null) return
    if (managedId == null && addingProvider == null) {
        AccountManagementMessages(binding.state)
    }
    managedId?.let { id ->
        val slice = accounts.slices.firstOrNull { candidate -> candidate.allAccounts.any { it.id == id } }
        val account = slice?.allAccounts?.firstOrNull { it.id == id }
        if (slice != null && account != null) {
            AccountManagementSheet(account, slice, binding.state, binding.actions, onDismiss = { managedId = null })
        }
    }
    addingProvider?.let { wire ->
        accounts.slices.firstOrNull { it.provider.wire == wire }?.let { slice ->
            AccountAddSheet(slice, binding.state, binding.actions, onDismiss = { addingProvider = null })
        }
    }
}

internal enum class AccountSheetStep { MAIN, MORE, RENAME, LOGIN, LOGOUT, DELETE }

@Composable
internal fun AccountManagementSheet(
    account: ProviderAccountItem,
    slice: ProviderFailoverSlice,
    state: AccountManagementUiState,
    actions: AccountManagementActions,
    onDismiss: () -> Unit,
) {
    var stepName by rememberSaveable(account.id) { mutableStateOf(AccountSheetStep.MAIN.name) }
    val step = AccountSheetStep.valueOf(stepName)
    val completedAtOpen = remember(account.id) { mutableLongStateOf(state.completed) }
    val close = {
        if (step == AccountSheetStep.LOGIN) actions.cancelLogin()
        actions.clearMessages()
        onDismiss()
    }
    val go: (AccountSheetStep) -> Unit = { next ->
        actions.clearMessages()
        completedAtOpen.longValue = state.completed
        stepName = next.name
    }
    LaunchedEffect(state.completed) {
        if (state.completed > completedAtOpen.longValue &&
            (step == AccountSheetStep.DELETE || step == AccountSheetStep.LOGOUT || step == AccountSheetStep.RENAME)
        ) {
            if (step == AccountSheetStep.DELETE) onDismiss() else stepName = AccountSheetStep.MAIN.name
        }
    }
    NaraSheet(title = account.displayLabel, onDismiss = close, sheetId = "account-manage-${account.id}") {
        SheetBody {
            when (step) {
                AccountSheetStep.MAIN -> AccountMainStep(account, slice, state, go, actions)
                AccountSheetStep.MORE -> AccountMoreStep(account, slice, state, go, actions)
                AccountSheetStep.RENAME -> AccountRenameStep(account, state, go, actions)
                AccountSheetStep.LOGIN -> AccountLoginStep(account, state, actions, onBack = {
                    actions.cancelLogin()
                    stepName = AccountSheetStep.MAIN.name
                })
                AccountSheetStep.LOGOUT, AccountSheetStep.DELETE ->
                    AccountRemovalStep(account, step == AccountSheetStep.DELETE, state, go, actions)
            }
            AccountManagementMessages(state)
        }
    }
}

@Composable
internal fun AccountAddSheet(
    slice: ProviderFailoverSlice,
    state: AccountManagementUiState,
    actions: AccountManagementActions,
    onDismiss: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val focusManager = LocalFocusManager.current
    var aliasValue by rememberSaveable(slice.provider.wire, stateSaver = TextFieldValue.Saver) {
        mutableStateOf(TextFieldValue(""))
    }
    val existingNames = remember(slice.allAccounts) {
        slice.allAccounts.mapNotNull(AccountNameRules::aliasForValidation)
    }
    val existingBadgeAccounts = remember(slice.allAccounts) {
        slice.allAccounts.map { AccountBadgeInput(it.id, AccountNameRules.badgeAlias(it)) }
    }
    val isComposing = aliasValue.composition != null
    val validation = remember(aliasValue.text, existingNames) {
        AccountNameRules.validate(aliasValue.text, existingNames)
    }
    val (hintText, showError) = remember(aliasValue.text, isComposing, existingNames, existingBadgeAccounts) {
        AccountNameRules.hintForInput(aliasValue.text, isComposing, existingNames, existingBadgeAccounts)
    }
    val canSubmit = !state.busy && validation is AccountNameValidation.Valid
    val submit: () -> Unit = {
        if (!state.busy) {
            if (aliasValue.composition != null) {
                aliasValue = aliasValue.copy(composition = null)
            }
            when (val checked = AccountNameRules.validate(aliasValue.text, existingNames)) {
                is AccountNameValidation.Valid -> {
                    focusManager.clearFocus()
                    actions.createAccount(slice.provider, checked.name)
                }
                is AccountNameValidation.Invalid -> Unit
            }
        }
    }
    val completedAtOpen = remember(slice.provider.wire) { mutableLongStateOf(state.completed) }
    val close = {
        actions.clearMessages()
        onDismiss()
    }
    LaunchedEffect(state.completed) {
        if (state.completed > completedAtOpen.longValue) onDismiss()
    }
    NaraSheet(
        title = "${slice.providerName} 계정 추가",
        onDismiss = close,
        sheetId = "account-add-${slice.provider.wire}",
    ) {
        SheetBody {
            OutlinedTextField(
                value = aliasValue,
                onValueChange = { aliasValue = it },
                label = { Text(AccountNameRules.FIELD_LABEL) },
                placeholder = { Text(AccountNameRules.FIELD_PLACEHOLDER) },
                supportingText = {
                    Text(
                        text = hintText,
                        color = if (showError) tokens.amb else tokens.fg3,
                        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    )
                },
                isError = showError,
                singleLine = true,
                enabled = !state.busy,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { if (!isComposing) submit() }),
                modifier = Modifier.fillMaxWidth().testTag("account-add-alias"),
            )
            PrimaryActionButton(
                label = if (state.busy) "추가하는 중…" else AccountManagementCopy.ADD,
                onClick = submit,
                enabled = canSubmit,
                modifier = Modifier.fillMaxWidth().testTag("account-add-confirm"),
            )
            AccountManagementMessages(state)
        }
    }
}

@Composable
private fun ColumnScope.SheetBody(content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier.fillMaxWidth().weight(1f, fill = false).verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        content = content,
    )
}

@Composable
private fun AccountManagementMessages(state: AccountManagementUiState) {
    val tokens = AgentFlowTokens.colors
    state.notice?.let {
        Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2, modifier = Modifier.testTag("account-manage-notice"))
    }
    state.error?.let {
        Text(it, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.testTag("account-manage-error"))
    }
}

@Composable
private fun AccountMainStep(
    account: ProviderAccountItem,
    slice: ProviderFailoverSlice,
    state: AccountManagementUiState,
    go: (AccountSheetStep) -> Unit,
    actions: AccountManagementActions,
) {
    val tokens = AgentFlowTokens.colors
    val status = when {
        !account.enabled -> "사용 꺼짐"
        account.isVerified -> "로그인 확인됨"
        else -> "로그인이 필요해요"
    }
    Text("${account.providerName} · $status", style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
    if (slice.accountCapabilities.officialLogin) {
        PrimaryActionButton(
            label = if (account.isVerified) "다시 로그인" else "로그인",
            onClick = {
                go(AccountSheetStep.LOGIN)
                actions.startLogin(account.id)
            },
            enabled = !state.busy,
            modifier = Modifier.fillMaxWidth().testTag("account-manage-login"),
        )
    }
    SecondaryActionButton(
        label = "더 보기",
        onClick = { go(AccountSheetStep.MORE) },
        modifier = Modifier.fillMaxWidth().testTag("account-manage-more"),
    )
}

@Composable
private fun AccountMoreStep(
    account: ProviderAccountItem,
    slice: ProviderFailoverSlice,
    state: AccountManagementUiState,
    go: (AccountSheetStep) -> Unit,
    actions: AccountManagementActions,
) {
    val orderedIds = slice.allAccounts.filter { it.isSubscriptionCli }.sortedWith(
        compareBy<ProviderAccountItem> { it.priority }.thenBy { it.defaultDisplayNumber ?: 0 }.thenBy { it.id },
    ).map { it.id }
    val index = orderedIds.indexOf(account.id)
    fun move(offset: Int) {
        val next = orderedIds.toMutableList()
        next.removeAt(index)
        next.add(index + offset, account.id)
        actions.reorderAccounts(next)
    }
    val idle = !state.busy
    NaraRow(title = "이름 바꾸기", modifier = Modifier.testTag("account-manage-rename"), onClick = { go(AccountSheetStep.RENAME) })
    NaraRow(
        title = if (account.enabled) "이 계정 사용 끄기" else "이 계정 사용 켜기",
        modifier = Modifier.testTag("account-manage-toggle"),
        onClick = if (idle) ({ actions.setAccountEnabled(account.id, !account.enabled) }) else null,
    )
    if (index > 0) {
        NaraRow(
            title = "순서 위로 올리기",
            modifier = Modifier.testTag("account-manage-up"),
            onClick = if (idle) ({ move(-1) }) else null,
        )
    }
    if (index >= 0 && index < orderedIds.lastIndex) {
        NaraRow(
            title = "순서 아래로 내리기",
            modifier = Modifier.testTag("account-manage-down"),
            onClick = if (idle) ({ move(1) }) else null,
        )
    }
    NaraRow(
        title = "상태 다시 확인",
        modifier = Modifier.testTag("account-manage-probe"),
        onClick = if (idle) ({ actions.probeAccount(account.id) }) else null,
    )
    if (slice.accountCapabilities.supportsIndividualLogout) {
        NaraRow(
            title = "로그아웃",
            modifier = Modifier.testTag("account-manage-logout"),
            onClick = {
                go(AccountSheetStep.LOGOUT)
                actions.loadImpact(account.id)
            },
        )
    }
    NaraRow(
        title = "계정 연결 해제",
        modifier = Modifier.testTag("account-manage-delete"),
        onClick = {
            go(AccountSheetStep.DELETE)
            actions.loadImpact(account.id)
        },
    )
    SecondaryActionButton(label = "뒤로", onClick = { go(AccountSheetStep.MAIN) }, modifier = Modifier.fillMaxWidth())
}

@Composable
private fun AccountRenameStep(
    account: ProviderAccountItem,
    state: AccountManagementUiState,
    go: (AccountSheetStep) -> Unit,
    actions: AccountManagementActions,
) {
    var alias by rememberSaveable(account.id) { mutableStateOf(account.displayAlias.orEmpty()) }
    OutlinedTextField(
        value = alias,
        onValueChange = { alias = it },
        label = { Text("별칭") },
        singleLine = true,
        modifier = Modifier.fillMaxWidth().testTag("account-rename-input"),
    )
    PrimaryActionButton(
        label = "저장",
        onClick = { actions.renameAccount(account.id, alias) },
        enabled = !state.busy && alias.isNotBlank(),
        modifier = Modifier.fillMaxWidth().testTag("account-rename-save"),
    )
    SecondaryActionButton(label = "뒤로", onClick = { go(AccountSheetStep.MORE) }, modifier = Modifier.fillMaxWidth())
}

@Composable
private fun AccountRemovalStep(
    account: ProviderAccountItem,
    disconnect: Boolean,
    state: AccountManagementUiState,
    go: (AccountSheetStep) -> Unit,
    actions: AccountManagementActions,
) {
    val tokens = AgentFlowTokens.colors
    val impact = state.impact.takeIf { state.impactAccountId == account.id }
    val verb = if (disconnect) "연결 해제" else "로그아웃"
    val supported = impact != null &&
        if (disconnect) impact.disconnectSupported else impact.individualLogoutSupported
    val summary = when {
        impact == null -> "영향 범위를 확인하는 중이에요."
        impact.isBlocked ->
            "진행 중인 작업 ${impact.runningTurns}건, 대기 중인 승인 ${impact.pendingApprovals}건이 있어 지금은 ${verb}할 수 없어요."
        !supported -> "이 계정에는 $verb 기능이 없어요."
        else -> buildList {
            add("프로젝트 ${impact.projectNames.size}개, 예약 ${impact.scheduledJobCount}개, 자동화 ${impact.automationCount}개에 영향이 있어요.")
            if (impact.projectNames.isNotEmpty()) add(impact.projectNames.joinToString(", "))
            add("대화 기록 ${impact.sessionCount}건과 사용량 기록은 남아요.")
        }.joinToString("\n")
    }
    Text(summary, style = MaterialTheme.typography.bodyMedium, color = tokens.fg, modifier = Modifier.testTag("account-removal-impact"))
    PrimaryActionButton(
        label = verb,
        onClick = { if (disconnect) actions.deleteAccount(account.id) else actions.logoutAccount(account.id) },
        enabled = !state.busy && supported && impact?.isBlocked == false,
        modifier = Modifier.fillMaxWidth().testTag("account-removal-confirm"),
    )
    SecondaryActionButton(label = "뒤로", onClick = { go(AccountSheetStep.MORE) }, modifier = Modifier.fillMaxWidth())
}

@Composable
private fun AccountLoginStep(
    account: ProviderAccountItem,
    state: AccountManagementUiState,
    actions: AccountManagementActions,
    onBack: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val context = LocalContext.current
    val attempt = state.login.takeIf { state.loginAccountId == account.id }
    var openFailed by remember(attempt?.attemptId) { mutableStateOf(false) }
    Text(
        text = loginStatusText(attempt, state.busy),
        style = MaterialTheme.typography.bodyMedium,
        color = tokens.fg,
        modifier = Modifier.testTag("account-login-status"),
    )
    if (attempt?.state == LoginAttemptState.AWAITING_USER) {
        val url = AccountManagementAccess.openableAuthorizationUrl(attempt.authorizationUrl)
        attempt.deviceUserCode?.let { code ->
            SelectionContainer {
                Text(
                    text = code,
                    style = MaterialTheme.typography.headlineSmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                    modifier = Modifier.testTag("account-login-device-code"),
                )
            }
        }
        if (url != null) {
            PrimaryActionButton(
                label = "브라우저에서 로그인 열기",
                onClick = { openFailed = !openInSystemBrowser(context, url) },
                modifier = Modifier.fillMaxWidth().testTag("account-login-open"),
            )
        }
        if (openFailed) {
            Text("브라우저를 열지 못했어요.", style = MaterialTheme.typography.bodySmall, color = tokens.fg)
        }
        if (url != null && attempt.interaction != LoginInteraction.DEVICE_CODE) {
            LoginCallbackRelayField(
                attemptId = attempt.attemptId,
                busy = state.relayBusy,
                notice = state.relayNotice,
                error = state.relayError,
                onRelay = actions::relayCallback,
            )
        }
    }
    SecondaryActionButton(
        label = if (attempt?.state?.isTerminal == false) "로그인 취소" else "뒤로",
        onClick = onBack,
        modifier = Modifier.fillMaxWidth().testTag("account-login-cancel"),
    )
}

private fun loginStatusText(attempt: ProviderLoginAttempt?, busy: Boolean): String {
    if (attempt == null) return if (busy) "로그인을 준비하는 중이에요." else "로그인을 시작하지 못했어요."
    return when (attempt.state) {
        LoginAttemptState.STARTING -> "로그인을 준비하는 중이에요."
        LoginAttemptState.AWAITING_USER -> when {
            attempt.deviceUserCode != null && attempt.authorizationUrl != null -> "브라우저를 열고 아래 코드를 입력해 주세요."
            attempt.deviceUserCode != null -> "컴퓨터에 보이는 인증 주소에 아래 코드를 입력해 주세요."
            attempt.authorizationUrl != null -> "브라우저에서 로그인해 주세요."
            else -> "이 로그인은 연결된 컴퓨터에서 이어서 해 주세요."
        }
        LoginAttemptState.VERIFYING -> "로그인을 확인하는 중이에요."
        LoginAttemptState.SUCCEEDED -> if (attempt.verified) "로그인했어요." else "로그인을 확인하지 못했어요."
        LoginAttemptState.FAILED -> "로그인에 실패했어요."
        LoginAttemptState.CANCELLED -> "로그인을 취소했어요."
        LoginAttemptState.EXPIRED -> "로그인 시간이 지났어요."
        LoginAttemptState.UNKNOWN -> "로그인 상태를 확인하는 중이에요."
    }
}

private fun openInSystemBrowser(context: Context, url: String): Boolean =
    runCatching {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE))
    }.isSuccess
