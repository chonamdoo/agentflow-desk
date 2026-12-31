package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLegacySpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowModelPickerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AccountBadgeInput
import com.agentflow.mobile.core.model.AccountDisplayEntry
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ModelServiceTier
import com.agentflow.mobile.core.model.ProviderAccountDirectory
import com.agentflow.mobile.core.model.ProviderDirectory
import kotlinx.coroutines.ensureActive

private const val SERVER_DEFAULT_LOGIN_LABEL = "서버 기본 로그인"
private const val SERVER_DEFAULT_LOGIN_BADGE = "@"

internal fun isHostDiscoveryAccountId(providerKey: String, accountId: String): Boolean {
    val cleanId = accountId.trim().lowercase()
    return providerKey.isNotEmpty() && cleanId == "host:$providerKey"
}

internal fun isExplicitLegacyDefaultAccountId(providerKey: String, accountId: String): Boolean {
    val cleanId = accountId.trim()
    return providerKey.isNotEmpty() && cleanId == "default:$providerKey"
}

internal fun isExplicitSessionHostDefault(
    provider: String?,
    accountId: String?,
    providers: ProviderDirectory,
    accountDirectory: ProviderAccountDirectory,
    hostLoginInUse: Boolean,
): Boolean {
    val providerKey = providers.keyOf(provider)
    if (providerKey.isEmpty()) return false
    val cleanAccountId = accountId?.trim()?.takeIf { it.isNotEmpty() }
    return (cleanAccountId == null && hostLoginInUse) ||
        (cleanAccountId != null &&
            isExplicitLegacyDefaultAccountId(providerKey, cleanAccountId) &&
            accountDirectory.accountsFor(providerKey, providers).none { it.id == cleanAccountId })
}

internal data class ResolvedActiveAccount(
    val providerKey: String? = null,
    val accountId: String? = null,
    val badge: String? = null,
    val displayName: String? = null,
    val isMultiAccount: Boolean = false,
    val isUnknown: Boolean = false,
    val isHostDefault: Boolean = false,
)

internal fun rawAccountLabelsFor(
    option: ChatModelOption,
    providers: ProviderDirectory,
    accountDirectory: ProviderAccountDirectory,
): List<String> {
    val pKey = providers.keyOf(option.provider)
    val item = accountDirectory.accountsFor(pKey, providers)
        .firstOrNull { it.id == option.accountId }
        ?: return emptyList()
    return listOfNotNull(
        item.label.trim().takeIf { it.isNotEmpty() },
        item.displayAlias?.trim()?.takeIf { it.isNotEmpty() },
    ).distinct()
}

internal fun buildProviderAccountEntries(
    providerKey: String,
    providers: ProviderDirectory,
    accountDirectory: ProviderAccountDirectory,
    choices: List<ChatModelOption> = emptyList(),
): List<AccountDisplayEntry> {
    if (providerKey.isEmpty()) return emptyList()
    val choiceAccountIds = choices
        .filter { providers.keyOf(it.provider) == providerKey }
        .mapNotNull { it.accountId.trim().takeIf(String::isNotEmpty) }
        .toSet()
    val serverAccounts = accountDirectory.accountsFor(providerKey, providers)
        .filter { item ->
            (item.enabled && item.isSubscriptionCli && item.verificationState != "needs_login") ||
                item.id in choiceAccountIds
        }
    val rawEntries = mutableListOf<Triple<String, String?, String>>()
    val seenIds = mutableSetOf<String>()
    serverAccounts.forEachIndexed { index, item ->
        if (seenIds.add(item.id)) {
            val alias = AccountNameRules.badgeAlias(item)
            val displayName = AccountNameRules.displayName(item, index + 1)
            rawEntries.add(Triple(item.id, alias, displayName))
        }
    }
    choices.forEach { option ->
        if (providers.keyOf(option.provider) != providerKey) return@forEach
        val id = option.accountId.trim()
        if (id.isEmpty() || !seenIds.add(id)) return@forEach
        if (!accountDirectory.isLoaded && !accountDirectory.isHostDefaultAccount(providerKey, id, providers)) {
            rawEntries.add(Triple(id, null, "#${rawEntries.size + 1}"))
        }
    }
    val badges = AccountNameRules.badges(rawEntries.map { AccountBadgeInput(it.first, it.second) })
    return rawEntries.map { (id, alias, displayName) ->
        AccountDisplayEntry(
            id = id,
            providerKey = providerKey,
            alias = alias,
            displayName = displayName,
            badge = badges[id].orEmpty(),
        )
    }
}

private fun resolveSyntheticOrDirectAccount(
    providerKey: String,
    accountId: String,
    alias: String?,
    displayName: String,
    entries: List<AccountDisplayEntry>,
): ResolvedActiveAccount {
    val badgeInputs = entries.map { AccountBadgeInput(it.id, it.alias) } + AccountBadgeInput(accountId, alias)
    val computedBadge = AccountNameRules.badges(badgeInputs)[accountId].orEmpty()
    val isMulti = entries.isNotEmpty()
    return ResolvedActiveAccount(
        providerKey = providerKey,
        accountId = accountId,
        badge = computedBadge.takeIf { it.isNotEmpty() },
        displayName = displayName.takeIf { isMulti },
        isMultiAccount = isMulti,
        isUnknown = false,
    )
}

internal fun resolveActiveAccountInfo(
    activeProvider: String?,
    activeAccountId: String?,
    providers: ProviderDirectory,
    accountDirectory: ProviderAccountDirectory,
    choices: List<ChatModelOption> = emptyList(),
    hostLoginInUse: Boolean = false,
    allowHostDiscoveryAccount: Boolean = false,
): ResolvedActiveAccount {
    val cleanProvider = activeProvider?.trim()?.takeIf { it.isNotEmpty() }
    val cleanAccountId = activeAccountId?.trim()?.takeIf { it.isNotEmpty() }
    if (cleanProvider == null && cleanAccountId == null) {
        return ResolvedActiveAccount()
    }
    if (cleanProvider == null) {
        return ResolvedActiveAccount(
            accountId = cleanAccountId,
            displayName = AccountNameRules.UNKNOWN_LABEL.takeIf { accountDirectory.isLoaded },
            badge = "?".takeIf { accountDirectory.isLoaded },
            isUnknown = accountDirectory.isLoaded,
        )
    }
    val providerKey = providers.keyOf(cleanProvider)
    val entries = buildProviderAccountEntries(providerKey, providers, accountDirectory, choices)
    val isMulti = entries.size >= 2
    val providerAccounts = accountDirectory.accountsFor(providerKey, providers)
    if (cleanAccountId == null) {
        if (hostLoginInUse) {
            if (!accountDirectory.isLoaded || providerAccounts.isEmpty()) {
                return ResolvedActiveAccount(providerKey = providerKey)
            }
            return ResolvedActiveAccount(
                providerKey = providerKey,
                badge = SERVER_DEFAULT_LOGIN_BADGE,
                displayName = SERVER_DEFAULT_LOGIN_LABEL,
                isMultiAccount = true,
                isUnknown = false,
                isHostDefault = true,
            )
        }
        return if (isMulti) {
            ResolvedActiveAccount(
                providerKey = providerKey,
                badge = "?",
                displayName = AccountNameRules.UNKNOWN_LABEL,
                isMultiAccount = true,
                isUnknown = true,
            )
        } else {
            ResolvedActiveAccount(providerKey = providerKey)
        }
    }
    val hasRegisteredSameId = providerAccounts.any { it.id == cleanAccountId }
    val isExplicitLegacyDefault = isExplicitLegacyDefaultAccountId(providerKey, cleanAccountId)
    if (!isExplicitLegacyDefault || hasRegisteredSameId) {
        val matched = entries.firstOrNull { it.id == cleanAccountId }
        if (matched != null) {
            return ResolvedActiveAccount(
                providerKey = providerKey,
                accountId = matched.id,
                badge = matched.badge.takeIf { it.isNotEmpty() },
                displayName = matched.displayName.takeIf { isMulti },
                isMultiAccount = isMulti,
                isUnknown = false,
            )
        }
    }
    val directActive = providerAccounts.firstOrNull { it.id == cleanAccountId && it.enabled }
    if (directActive != null) {
        return resolveSyntheticOrDirectAccount(
            providerKey = providerKey,
            accountId = directActive.id,
            alias = AccountNameRules.badgeAlias(directActive),
            displayName = AccountNameRules.displayName(directActive, entries.size + 1),
            entries = entries,
        )
    }
    if (!hasRegisteredSameId && allowHostDiscoveryAccount && isHostDiscoveryAccountId(providerKey, cleanAccountId)) {
        if (!accountDirectory.isLoaded || providerAccounts.isEmpty()) {
            return ResolvedActiveAccount(
                providerKey = providerKey,
                accountId = cleanAccountId,
            )
        }
        if (hostLoginInUse) {
            return ResolvedActiveAccount(
                providerKey = providerKey,
                accountId = cleanAccountId,
                badge = SERVER_DEFAULT_LOGIN_BADGE,
                displayName = SERVER_DEFAULT_LOGIN_LABEL,
                isMultiAccount = true,
                isUnknown = false,
                isHostDefault = true,
            )
        }
    }
    if (!hasRegisteredSameId && isExplicitLegacyDefault) {
        if (!accountDirectory.isLoaded || providerAccounts.isEmpty()) {
            return ResolvedActiveAccount(
                providerKey = providerKey,
                accountId = cleanAccountId,
            )
        }
        return ResolvedActiveAccount(
            providerKey = providerKey,
            accountId = cleanAccountId,
            badge = SERVER_DEFAULT_LOGIN_BADGE,
            displayName = SERVER_DEFAULT_LOGIN_LABEL,
            isMultiAccount = true,
            isUnknown = false,
            isHostDefault = true,
        )
    }
    val canJudgeUnknown = accountDirectory.isLoaded || entries.isNotEmpty()
    if (!canJudgeUnknown) {
        return ResolvedActiveAccount(providerKey = providerKey, accountId = cleanAccountId)
    }
    return ResolvedActiveAccount(
        providerKey = providerKey,
        accountId = cleanAccountId,
        badge = "?",
        displayName = AccountNameRules.UNKNOWN_LABEL,
        isMultiAccount = isMulti,
        isUnknown = true,
    )
}

internal fun formatProviderDisplayName(
    provider: String,
    providerLabel: String? = null,
    providers: ProviderDirectory = ProviderDirectory(),
): String {
    val fromServer = providerLabel?.trim()?.takeIf { it.isNotEmpty() }
    if (fromServer != null) {
        return fromServer
    }
    return if (provider.isBlank()) "기타" else providers.nameOf(provider)
}

internal fun formatEffortLabelKo(effort: String?): String =
    when (effort?.trim()?.lowercase().orEmpty()) {
        "" -> "기본"
        "low" -> "낮음"
        "medium" -> "보통"
        "high" -> "높음"
        "xhigh" -> "매우 높음"
        "max" -> "최대"
        else -> effort!!.trim()
    }

internal fun formatEffortCaptionKo(effort: String?): String =
    when (effort?.trim()?.lowercase().orEmpty()) {
        "" -> "모델 기본값을 사용합니다"
        "low" -> "빠른 응답에 집중합니다"
        "medium" -> "속도와 정확도의 균형을 맞춥니다"
        "high" -> "깊은 추론으로 정확도를 높입니다"
        "xhigh" -> "복잡한 문제에 더 오래 생각합니다"
        "max" -> "가장 높은 수준으로 추론합니다"
        else -> "선택한 값을 적용합니다"
    }

internal fun normalizeServiceTierId(tierId: String?): String? =
    tierId?.trim()?.lowercase()?.takeIf { it.isNotEmpty() && it != "standard" }

internal fun activeServiceTiers(option: ChatModelOption?): List<ModelServiceTier> =
    option?.serviceTiers.orEmpty()
        .filter { tier -> normalizeServiceTierId(tier.id) != null }
        .distinctBy { it.id.trim().lowercase() }

internal fun formatServiceTierLabelKo(tierId: String?, fallbackLabel: String? = null): String =
    when (tierId?.trim()?.lowercase().orEmpty()) {
        "", "standard" -> "보통"
        "fast" -> "빠름"
        "ultrafast" -> "초고속"
        else -> fallbackLabel?.trim()?.takeIf { it.isNotEmpty() } ?: tierId!!.trim()
    }

internal fun formatServiceTierSuffixKo(option: ChatModelOption?): String? {
    val tierId = normalizeServiceTierId(option?.serviceTier) ?: return null
    val matched = activeServiceTiers(option).firstOrNull {
        it.id.trim().equals(tierId, ignoreCase = true)
    } ?: return null
    return formatServiceTierLabelKo(matched.id, matched.label)
}

internal fun formatEffectiveServiceTierSuffixKo(
    selected: ChatModelOption?,
    currentServiceTier: String? = null,
): String? {
    if (selected != null) {
        return formatServiceTierSuffixKo(selected)
    }
    val activeTier = normalizeServiceTierId(currentServiceTier) ?: return null
    return formatServiceTierLabelKo(activeTier)
}

internal fun resolveSelectedServiceTier(
    option: ChatModelOption,
    currentSelected: ChatModelOption?,
): String? {
    val candidate = normalizeServiceTierId(currentSelected?.serviceTier) ?: return null
    return candidate.takeIf { value ->
        activeServiceTiers(option).any { it.id.trim().equals(value, ignoreCase = true) }
    }
}

internal fun groupModelsByProvider(
    models: List<ChatModelOption>,
    providers: ProviderDirectory = ProviderDirectory(),
): List<Pair<String, List<ChatModelOption>>> {
    return models
        .groupBy { it.provider.trim().lowercase() }
        .entries
        .sortedWith(
            compareBy<Map.Entry<String, List<ChatModelOption>>> {
                providers.orderOf(it.key)
            }.thenBy { it.key },
        )
        .map { (provider, items) -> provider to items }
}

internal fun filterHiddenModels(
    models: List<ChatModelOption>,
    hidden: Map<String, List<String>>,
    selected: ChatModelOption? = null,
    currentModel: String? = null,
    currentProvider: String? = null,
    currentAccountId: String? = null,
): List<ChatModelOption> {
    if (hidden.isEmpty() || models.isEmpty()) return models
    val normalizedHidden = hidden.entries
        .groupBy({ it.key.trim().lowercase() }) { it.value }
        .mapValues { (_, lists) ->
            lists.flatten().map { it.trim().lowercase() }.filter { it.isNotEmpty() }.toSet()
        }
    val cleanCurrentModel = currentModel?.trim()?.takeIf { it.isNotEmpty() }
    val cleanCurrentProvider = currentProvider?.trim()?.takeIf { it.isNotEmpty() }
    val cleanCurrentAccount = currentAccountId?.trim()?.takeIf { it.isNotEmpty() }
    val selectedProvider = selected?.provider?.trim()?.takeIf { it.isNotEmpty() }
    return models.filter { option ->
        val hiddenIds = normalizedHidden[option.provider.trim().lowercase()].orEmpty()
        if (option.model.trim().lowercase() !in hiddenIds) return@filter true
        val isSelected = selected != null &&
            selected.accountId == option.accountId &&
            selected.model.equals(option.model, ignoreCase = true) &&
            (selectedProvider == null || option.provider.equals(selectedProvider, ignoreCase = true))
        val isCurrent = cleanCurrentModel != null &&
            (option.model.equals(cleanCurrentModel, ignoreCase = true) ||
                option.label.equals(cleanCurrentModel, ignoreCase = true)) &&
            (cleanCurrentProvider == null || option.provider.equals(cleanCurrentProvider, ignoreCase = true)) &&
            (cleanCurrentAccount == null || option.accountId == cleanCurrentAccount)
        isSelected || isCurrent
    }
}

internal fun resolveScopedModelOption(
    choices: List<ChatModelOption>,
    targetModel: String?,
    targetProvider: String? = null,
    targetAccountId: String? = null,
    matchLabel: Boolean = false,
): ChatModelOption? {
    val cleanModel = targetModel?.trim()?.takeIf { it.isNotEmpty() }
    val cleanProvider = targetProvider?.trim()?.takeIf { it.isNotEmpty() }
    val cleanAccount = targetAccountId?.trim()?.takeIf { it.isNotEmpty() }
    val scoped = choices.filter { option ->
        (cleanProvider == null || option.provider.equals(cleanProvider, ignoreCase = true)) &&
            (cleanAccount == null || option.accountId == cleanAccount)
    }
    if (scoped.isEmpty()) return null
    if (cleanModel == null) {
        return scoped.singleOrNull()
    }
    val matches = scoped.filter { option ->
        option.model.equals(cleanModel, ignoreCase = true) ||
            (matchLabel && option.label.equals(cleanModel, ignoreCase = true))
    }
    if (matches.isEmpty()) return null
    if (matches.size == 1) return matches.first()
    if (cleanProvider != null && cleanAccount != null) {
        return matches.first()
    }
    val distinctOwners = matches.map { it.provider.trim().lowercase() to it.accountId }.distinct()
    return if (distinctOwners.size == 1) matches.first() else null
}

internal fun resolveModelSelectionWithEffort(
    option: ChatModelOption,
    currentSelected: ChatModelOption?,
): ChatModelOption {
    val nextTier = resolveSelectedServiceTier(option, currentSelected)
    val shouldClearTier = nextTier == null && (currentSelected?.clearServiceTier == true || currentSelected?.serviceTier != null)
    val withTier = option.copy(serviceTier = nextTier, clearServiceTier = shouldClearTier)
    if (withTier.efforts.isEmpty()) {
        return withTier.copy(effort = null, clearEffort = false)
    }
    val preserved = currentSelected
        ?.takeIf {
            it.provider.equals(withTier.provider, ignoreCase = true) &&
                it.accountId == withTier.accountId &&
                it.model == withTier.model
        }
        ?.effort
        ?.takeIf { candidate -> withTier.efforts.any { it.equals(candidate, ignoreCase = true) } }
    if (preserved != null) {
        return withTier.withEffort(preserved)
    }
    val fallback = withTier.defaultEffort
        ?.takeIf { candidate -> withTier.efforts.any { it.equals(candidate, ignoreCase = true) } }
    return if (fallback != null) {
        withTier.withEffort(fallback)
    } else {
        withTier.copy(effort = null, clearEffort = false)
    }
}

internal fun reconcileSelectedModelWithCatalog(
    selected: ChatModelOption?,
    catalog: List<ChatModelOption>,
): ChatModelOption? {
    if (selected == null) {
        return null
    }
    val matched = catalog.firstOrNull {
        it.provider.equals(selected.provider, ignoreCase = true) &&
            it.accountId == selected.accountId &&
            it.model == selected.model
    } ?: return selected
    val validEffort = selected.effort
        ?.takeIf { candidate -> matched.efforts.any { it.equals(candidate, ignoreCase = true) } }
    val shouldClearEffort = validEffort == null && (selected.clearEffort || selected.effort != null)
    val validTier = resolveSelectedServiceTier(matched, selected)
    val shouldClearTier = validTier == null && (selected.clearServiceTier || selected.serviceTier != null)
    val reconciled = matched.copy(
        effort = validEffort,
        clearEffort = shouldClearEffort,
        serviceTier = validTier,
        clearServiceTier = shouldClearTier,
    )
    return reconciled.takeIf { it != selected }
}

internal class ChatModelPickerSession(
    val result: Result<List<ChatModelOption>>?,
    val refresh: ModelRefreshAction?,
    val retryEnabled: Boolean,
    val onRetry: () -> Unit,
)

@Composable
internal fun chatModelPickerCacheKey(threadId: String): List<Any?> {
    val host = LocalComposerUsage.current
    return listOf(host?.hostId, host?.baseUrl, host?.pairedAt, threadId)
}

@Composable
internal fun rememberChatModelPickerSession(
    threadId: String,
    selected: ChatModelOption?,
    enabled: Boolean,
    cachedResult: Result<List<ChatModelOption>>?,
    onResultChange: (Result<List<ChatModelOption>>?) -> Unit,
    snackbar: SnackbarHostState,
    onLoad: suspend (String) -> Result<List<ChatModelOption>>,
    onSelect: (ChatModelOption?) -> Unit,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)?,
    skipInitialLoad: Boolean = false,
    onConsumeSkipInitialLoad: () -> Unit = {},
): ChatModelPickerSession {
    val providers = LocalProviderDirectory.current
    val cacheKey = chatModelPickerCacheKey(threadId)
    val latestSelected by rememberUpdatedState(selected)
    val latestOnSelect by rememberUpdatedState(onSelect)
    val latestOnLoad by rememberUpdatedState(onLoad)
    val latestOnRefreshModels by rememberUpdatedState(onRefreshModels)
    val latestOnResultChange by rememberUpdatedState(onResultChange)
    val latestResult by rememberUpdatedState(cachedResult)
    val latestSkipInitialLoad by rememberUpdatedState(skipInitialLoad)
    val latestOnConsumeSkipInitialLoad by rememberUpdatedState(onConsumeSkipInitialLoad)
    var reloadNonce by remember(cacheKey) { mutableIntStateOf(0) }
    var refreshing by remember(cacheKey) { mutableStateOf(false) }
    var refreshNonce by remember(cacheKey) { mutableIntStateOf(0) }
    var loadEpoch by remember(cacheKey) { mutableIntStateOf(0) }
    var refreshRequest by remember(cacheKey) { mutableStateOf<Pair<List<String>, Map<String, String>>?>(null) }

    LaunchedEffect(cacheKey, reloadNonce) {
        if (reloadNonce == 0 && latestSkipInitialLoad && latestResult?.isSuccess == true) {
            latestOnConsumeSkipInitialLoad()
            latestResult?.getOrNull()?.let { choices ->
                reconcileSelectedModelWithCatalog(latestSelected, choices)?.let(latestOnSelect)
            }
            return@LaunchedEffect
        }
        val epoch = ++loadEpoch
        if (latestResult?.isFailure == true) {
            latestOnResultChange(null)
        }
        val loaded = latestOnLoad(threadId)
        ensureActive()
        if (epoch != loadEpoch) return@LaunchedEffect
        latestOnResultChange(loaded)
        val choices = loaded.getOrNull()
        if (choices != null) {
            reconcileSelectedModelWithCatalog(latestSelected, choices)?.let(latestOnSelect)
        }
    }
    LaunchedEffect(cacheKey, refreshNonce) {
        val request = refreshRequest ?: return@LaunchedEffect
        val refreshFn = latestOnRefreshModels ?: run {
            refreshing = false
            refreshRequest = null
            return@LaunchedEffect
        }
        val (refreshIds, refreshNames) = request
        val epoch = ++loadEpoch
        refreshing = true
        val outcome = try {
            val failures = refreshFn(refreshIds, refreshNames)
            ensureActive()
            val reloadError = if (failures.size < refreshIds.size) {
                val reloaded = latestOnLoad(threadId)
                ensureActive()
                if (reloaded.isSuccess) {
                    if (epoch == loadEpoch) {
                        latestOnResultChange(reloaded)
                        reloaded.getOrNull()?.let { list ->
                            reconcileSelectedModelWithCatalog(latestSelected, list)?.let(latestOnSelect)
                        }
                    }
                    null
                } else {
                    reloaded.exceptionOrNull()?.message?.trim()?.ifEmpty { null }
                }
            } else {
                null
            }
            when {
                failures.isNotEmpty() -> {
                    val names = failures.joinToString(", ") { it.first }
                    val reason = failures.firstNotNullOfOrNull { it.second }
                    val base = "$names 모델 목록을 다시 불러오지 못했어요"
                    (if (reason != null) "$base · $reason" else base) to SnackbarTone.ERROR
                }
                reloadError != null -> "모델 목록을 다시 불러오지 못했어요 · $reloadError" to SnackbarTone.ERROR
                refreshIds.size == 1 -> "${refreshNames.getValue(refreshIds.first())} 모델 목록을 다시 불러왔어요." to SnackbarTone.SUCCESS
                else -> "모델 목록을 다시 불러왔어요." to SnackbarTone.SUCCESS
            }
        } finally {
            refreshing = false
            refreshRequest = null
        }
        ensureActive()
        snackbar.currentSnackbarData?.dismiss()
        snackbar.showAgentFlowSnackbar(message = outcome.first, tone = outcome.second)
    }

    val choices = cachedResult?.getOrNull().orEmpty()
    val refreshNames = remember(choices, providers) {
        buildMap {
            choices.forEach {
                val id = it.provider.trim().lowercase()
                if (id.isNotEmpty()) put(id, formatProviderDisplayName(it.provider, it.providerLabel, providers))
            }
            providers.entries.forEach { entry ->
                val id = entry.id.wire.trim().lowercase()
                if (id.isNotEmpty() && id !in this) put(id, entry.displayName)
            }
        }
    }
    val refreshIds = refreshNames.keys.toList()
    val idle = enabled && !refreshing && refreshRequest == null
    return ChatModelPickerSession(
        result = cachedResult,
        refresh = if (onRefreshModels != null && refreshIds.isNotEmpty()) {
            ModelRefreshAction(
                label = when {
                    refreshing -> "불러오는 중…"
                    refreshIds.size == 1 -> "${refreshNames.getValue(refreshIds.first())} 모델 다시 불러오기"
                    else -> "모든 모델 다시 불러오기"
                },
                busy = refreshing,
                enabled = idle && cachedResult != null,
                onRefresh = {
                    if (!refreshing && refreshRequest == null) {
                        refreshing = true
                        refreshRequest = refreshIds to refreshNames
                        refreshNonce += 1
                    }
                },
            )
        } else {
            null
        },
        retryEnabled = idle,
        onRetry = { reloadNonce += 1 },
    )
}

@Composable
internal fun ChatModelPickerChips(
    selected: ChatModelOption?,
    currentModel: String? = null,
    enabled: Boolean,
    showEffortChip: Boolean = true,
    permission: ChatRunPermission? = null,
    onOpenModel: () -> Unit,
    onOpenEffort: () -> Unit,
    modifier: Modifier = Modifier,
    currentServiceTier: String? = null,
    currentProvider: String? = null,
    currentAccountId: String? = null,
    choices: List<ChatModelOption> = emptyList(),
    showAccountContext: Boolean = true,
    currentHostLoginInUse: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val providers = LocalProviderDirectory.current
    val accountDirectory = LocalProviderAccounts.current
    val activeProviderRaw = selected?.provider ?: currentProvider
    val activeAccountIdRaw = selected?.accountId ?: currentAccountId
    val allowHostDiscoveryAccount = selected != null
    val isSessionExplicitHostDefault = isExplicitSessionHostDefault(
        provider = currentProvider,
        accountId = currentAccountId,
        providers = providers,
        accountDirectory = accountDirectory,
        hostLoginInUse = currentHostLoginInUse,
    )
    val activeHostLoginInUse = if (selected == null) {
        currentHostLoginInUse && currentAccountId.isNullOrBlank()
    } else {
        isSessionExplicitHostDefault && providers.keyOf(selected.provider) == providers.keyOf(currentProvider)
    }
    val activeAccount = remember(
        showAccountContext,
        activeProviderRaw,
        activeAccountIdRaw,
        activeHostLoginInUse,
        allowHostDiscoveryAccount,
        providers,
        accountDirectory,
        choices,
    ) {
        if (!showAccountContext) {
            ResolvedActiveAccount()
        } else {
            resolveActiveAccountInfo(
                activeProvider = activeProviderRaw,
                activeAccountId = activeAccountIdRaw,
                providers = providers,
                accountDirectory = accountDirectory,
                choices = choices,
                hostLoginInUse = activeHostLoginInUse,
                allowHostDiscoveryAccount = allowHostDiscoveryAccount,
            )
        }
    }
    val labelText = selected?.let {
        formatModelOptionTitle(
            option = it,
            providerName = formatProviderDisplayName(it.provider, it.providerLabel, providers),
            rawAccountLabels = rawAccountLabelsFor(it, providers, accountDirectory),
        )
    } ?: currentModel?.takeIf { it.isNotBlank() }?.let(::localizedModelLabel)
        ?: "자동"

    BoxWithConstraints(modifier) {
        val showEffort = showEffortChip && maxWidth >= AgentFlowComponentSize.controlMd * 3 + AgentFlowSpacing.s3u
        val displayLabel = if (!showEffortChip && selected != null && maxWidth < 180.dp) {
            val effortSuffix = selected.effort?.takeIf { it.isNotBlank() }?.let { " · ${formatEffortLabelKo(it)}" }
            val withoutEffort = if (effortSuffix != null) labelText.removeSuffix(effortSuffix).ifBlank { labelText } else labelText
            val providerPrefix = "${formatProviderDisplayName(selected.provider, selected.providerLabel, providers)} "
            if (withoutEffort.startsWith(providerPrefix, ignoreCase = true)) {
                val remainder = withoutEffort.substring(providerPrefix.length).trim()
                val versionBody = remainder.trimStart('v', 'V')
                if (remainder.any { it.isLetter() } && versionBody.any { !it.isDigit() && it !in "._-" }) {
                    remainder
                } else {
                    withoutEffort
                }
            } else {
                withoutEffort
            }
        } else {
            labelText
        }
        val actionLabel = when {
            !showEffort && !selected?.efforts.isNullOrEmpty() ->
                "모델 및 생각하는 정도 선택, ${formatEffortLabelKo(selected?.effort)}"
            activeAccount.isMultiAccount || activeAccount.isUnknown ->
                "모델과 계정 선택"
            else -> "모델 선택"
        }
        Row(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val selectedProviderName = selected?.let {
                formatProviderDisplayName(it.provider, it.providerLabel, providers)
            } ?: currentProvider?.takeIf { it.isNotBlank() && (activeAccount.isMultiAccount || activeAccount.isUnknown) }?.let {
                formatProviderDisplayName(it, null, providers)
            }
            val effortKo = selected?.effort?.takeIf { it.isNotBlank() }?.let(::formatEffortLabelKo)
            val rawWithoutProvider = if (selected != null && !selectedProviderName.isNullOrBlank()) {
                stripProviderPrefix(displayLabel, selectedProviderName)
                    .removePrefix("$selectedProviderName ")
            } else {
                displayLabel
            }
            val modelDisplayTitle = rawWithoutProvider
                .let { text ->
                    if (effortKo != null) {
                        text.removeSuffix(" · $effortKo").ifBlank { text }
                    } else {
                        text
                    }
                }
                .trimStart('·', ' ', '-')
                .ifBlank { rawWithoutProvider }
            val speedKo = formatEffectiveServiceTierSuffixKo(selected, currentServiceTier)
            val effortMeta = if (!showEffort && effortKo != null) {
                effortKo
            } else {
                null
            }
            val accountMeta = when {
                activeAccount.isUnknown -> AccountNameRules.UNKNOWN_LABEL
                activeAccount.isMultiAccount -> activeAccount.displayName
                else -> null
            }
            val baseMeta = when {
                effortMeta != null && speedKo != null -> "$effortMeta · $speedKo"
                speedKo != null -> "· $speedKo"
                else -> effortMeta
            }
            val pillMeta = when {
                accountMeta != null && baseMeta != null -> "· $accountMeta · ${baseMeta.trimStart('·', ' ')}"
                accountMeta != null -> "· $accountMeta"
                else -> baseMeta
            }
            val baseAccessibleLabel = if (speedKo != null) "$labelText · $speedKo" else labelText
            val pillAccessibleLabel = when {
                accountMeta != null && !selectedProviderName.isNullOrBlank() && !baseAccessibleLabel.contains(selectedProviderName, ignoreCase = true) ->
                    "$selectedProviderName · $baseAccessibleLabel · $accountMeta"
                accountMeta != null -> "$baseAccessibleLabel · $accountMeta"
                else -> baseAccessibleLabel
            }
            val chipProviderId = selected?.provider
                ?: currentProvider?.takeIf { it.isNotBlank() && (activeAccount.isMultiAccount || activeAccount.isUnknown) }
            ComposerPickerChip(
                label = modelDisplayTitle,
                accessibleLabel = pillAccessibleLabel,
                actionLabel = actionLabel,
                enabled = enabled,
                background = Color.Transparent,
                showShieldWarning = permission?.isFullAllow == true,
                providerId = chipProviderId,
                providerName = selectedProviderName,
                metaLabel = pillMeta,
                showChevron = false,
                accountBadge = activeAccount.badge.takeIf { activeAccount.isMultiAccount && !activeAccount.isUnknown },
                isUnknownAccount = activeAccount.isUnknown,
                modifier = Modifier.weight(1f, fill = false),
                onClick = onOpenModel,
            )
            if (showEffort && selected != null && selected.efforts.isNotEmpty()) {
                ComposerPickerChip(
                    label = formatEffortLabelKo(selected.effort),
                    actionLabel = "생각하는 정도 선택",
                    enabled = enabled,
                    background = tokens.liftControl,
                    highlighted = selected.effort != null,
                    onClick = onOpenEffort,
                )
            }
        }
    }
}

@Composable
internal fun EffortPickerList(
    selected: ChatModelOption,
    onSelect: (ChatModelOption) -> Unit,
    modifier: Modifier = Modifier,
) {
    LazyColumn(
        modifier = modifier.sheetScrollBarrier(),
        contentPadding = PaddingValues(
            start = AgentFlowSpacing.s4u,
            end = AgentFlowSpacing.s4u,
            top = AgentFlowSpacing.s3u,
            bottom = AgentFlowSpacing.s6u,
        ),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        item(key = "effort-default") {
            ModelOptionCard(
                title = "기본",
                caption = formatEffortCaptionKo(null),
                isSelected = selected.effort == null,
                selectionRole = Role.RadioButton,
                onClick = { onSelect(selected.withEffort(null)) },
            )
        }
        items(items = selected.efforts, key = { it }) { effort ->
            val isSelected = selected.effort.equals(effort, ignoreCase = true)
            ModelOptionCard(
                title = formatEffortLabelKo(effort),
                caption = formatEffortCaptionKo(effort),
                isSelected = isSelected,
                selectionRole = Role.RadioButton,
                onClick = { onSelect(selected.withEffort(effort)) },
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatModelPicker(
    threadId: String,
    selected: ChatModelOption?,
    currentModel: String? = null,
    enabled: Boolean,
    onLoad: suspend (String) -> Result<List<ChatModelOption>>,
    onSelect: (ChatModelOption?) -> Unit,
    modifier: Modifier = Modifier,
    showEffortChip: Boolean = true,
    onRefreshModels: (suspend (List<String>, Map<String, String>) -> List<Pair<String, String?>>)? = null,
    permission: ChatRunPermission? = null,
    currentProvider: String? = null,
    currentAccountId: String? = null,
    currentServiceTier: String? = null,
    showServiceTier: Boolean = true,
    currentHostLoginInUse: Boolean = false,
) {
    val tokens = AgentFlowTokens.colors
    val providers = LocalProviderDirectory.current
    val accountDirectory = LocalProviderAccounts.current
    val cacheKey = chatModelPickerCacheKey(threadId)
    val latestOnLoad by rememberUpdatedState(onLoad)
    var open by remember(cacheKey) { mutableStateOf(false) }
    var effortSheetOpen by remember(cacheKey) { mutableStateOf(false) }
    var result by remember(cacheKey) { mutableStateOf<Result<List<ChatModelOption>>?>(null) }
    var skipInitialSheetLoad by remember(cacheKey) { mutableStateOf(false) }
    val snackbar = remember(cacheKey) { SnackbarHostState() }
    val chipEnabled = enabled && threadId.isNotBlank()
    val activeProviderKey = providers.keyOf(selected?.provider ?: currentProvider)
    val needsPreloadForAccountContext = remember(chipEnabled, activeProviderKey, providers, accountDirectory) {
        if (!chipEnabled || activeProviderKey.isEmpty() || !accountDirectory.isLoaded) {
            false
        } else {
            val providerAccounts = accountDirectory.accountsFor(activeProviderKey, providers)
            providerAccounts.any { it.enabled && it.isSubscriptionCli } &&
                providerAccounts.none { it.isSubscriptionCli && it.isHostDefaultIsolation }
        }
    }

    LaunchedEffect(cacheKey, needsPreloadForAccountContext, open) {
        if (!needsPreloadForAccountContext || open || result != null) {
            return@LaunchedEffect
        }
        val loaded = latestOnLoad(threadId)
        ensureActive()
        if (result == null) {
            result = loaded
            if (loaded.isSuccess) {
                skipInitialSheetLoad = true
            }
        }
    }

    ChatModelPickerChips(
        selected = selected,
        currentModel = currentModel,
        enabled = chipEnabled,
        showEffortChip = showEffortChip,
        permission = permission,
        onOpenModel = { open = true },
        onOpenEffort = { effortSheetOpen = true },
        modifier = modifier,
        currentServiceTier = currentServiceTier,
        currentProvider = currentProvider,
        currentAccountId = currentAccountId,
        choices = result?.getOrNull().orEmpty(),
        currentHostLoginInUse = currentHostLoginInUse,
    )

    if (open) {
        val session = rememberChatModelPickerSession(
            threadId = threadId,
            selected = selected,
            enabled = enabled,
            cachedResult = result,
            onResultChange = { result = it },
            snackbar = snackbar,
            onLoad = onLoad,
            onSelect = onSelect,
            onRefreshModels = onRefreshModels,
            skipInitialLoad = skipInitialSheetLoad,
            onConsumeSkipInitialLoad = { skipInitialSheetLoad = false },
        )
        ChatModelPickerSheet(
            result = session.result,
            selected = selected,
            currentModel = currentModel,
            permission = permission,
            refresh = session.refresh,
            retryEnabled = session.retryEnabled,
            snackbar = snackbar,
            onRetry = session.onRetry,
            onSelectModel = { option ->
                val fallbackForTier = selected ?: normalizeServiceTierId(currentServiceTier)?.let { tier ->
                    option?.copy(serviceTier = tier, effort = null)
                }
                onSelect(option?.let { resolveModelSelectionWithEffort(it, fallbackForTier) })
                open = false
            },
            onSelectEffort = onSelect,
            onDismiss = { open = false },
            currentProvider = currentProvider,
            currentAccountId = currentAccountId,
            currentServiceTier = currentServiceTier,
            showServiceTier = showServiceTier,
            currentHostLoginInUse = currentHostLoginInUse,
        )
    }

    if (effortSheetOpen && selected != null && selected.efforts.isNotEmpty()) {
        AgentFlowModalBottomSheet(onDismissRequest = { effortSheetOpen = false }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding(),
            ) {
                SheetHeaderBar(title = "생각하는 정도", onClose = { effortSheetOpen = false })
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                EffortPickerList(
                    selected = selected,
                    onSelect = { next ->
                        onSelect(next)
                        effortSheetOpen = false
                    },
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = AgentFlowModelPickerMetrics.effortListMaxHeight),
                )
            }
        }
    }
}

@Composable
internal fun SheetHeaderBar(
    title: String,
    onClose: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u),
    ) {
        IconButton(
            onClick = onClose,
            modifier = Modifier.align(Alignment.CenterStart),
        ) {
            Icon(
                imageVector = DsIcons.Close,
                contentDescription = "닫기",
                tint = tokens.fg2,
                modifier = Modifier.size(AgentFlowLegacySpacing.dp18),
            )
        }
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
            color = tokens.fg,
            modifier = Modifier.align(Alignment.Center),
        )
    }
}

@Composable
private fun ModelOptionCard(
    title: String,
    caption: String,
    isSelected: Boolean,
    selectionRole: Role = Role.Button,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowModelPickerMetrics.optionMinHeight)
            .clip(cardShape)
            .background(if (isSelected) tokens.sel else Color.Transparent, cardShape)
            .selectable(
                selected = isSelected,
                role = selectionRole,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s2_5u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (caption.isNotBlank()) {
                Text(
                    text = caption,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (isSelected) {
            Icon(
                imageVector = DsIcons.Check,
                contentDescription = "선택됨",
                tint = tokens.ember,
                modifier = Modifier.size(AgentFlowLegacySpacing.dp18),
            )
        }
    }
}
