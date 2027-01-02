package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StarBorder
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraRadioCircle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.ProviderAccountBadge
import com.agentflow.mobile.core.designsystem.components.SnackbarTone
import com.agentflow.mobile.core.designsystem.components.nara.LocalNaraSheetController
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityReason
import com.agentflow.mobile.core.designsystem.components.nara.NaraUnsupportedCapabilityStyle
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.components.showAgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowModelPickerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
import com.agentflow.mobile.core.model.AccountDisplayEntry
import com.agentflow.mobile.core.model.AccountNameRules
import com.agentflow.mobile.core.model.ChatModelDroppedRegistry
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.DroppedModelsSummary
import com.agentflow.mobile.core.model.FavoriteModel
import com.agentflow.mobile.core.model.ModelServiceTier
import com.agentflow.mobile.core.model.ProviderDirectory
import com.agentflow.mobile.core.model.ProviderDiscoveryFormatter
import com.agentflow.mobile.core.model.ProviderDiscoveryInfo
import com.agentflow.mobile.core.model.ProviderDiscoveryNoticeKind
import com.agentflow.mobile.ui.screens.SearchInput

private data class PickerRailItem(
    val tabKey: String,
    val providerId: String,
    val providerName: String,
    val accountId: String? = null,
    val accountLabel: String? = null,
    val accountBadge: String? = null,
)

private fun accountTabKey(providerId: String, accountId: String): String = "acct:$providerId:$accountId"

private const val FAVORITES_TAB = "favorites"
private const val ALL_DROPPED_TAB = "all-dropped"
private const val MODEL_PICKER_SHEET_ID = "model-picker-sheet"

@Immutable
data class ChatRunPermission(
    val label: String,
    val detail: String,
    val isFullAllow: Boolean = label.trim() == "전체 허용",
)

internal fun providerRailGlyph(name: String): String =
    name.trim().firstOrNull()?.uppercase() ?: "?"

internal fun formatPermissionOptionLabelKo(label: String): String = when (label.trim()) {
    "승인 후 수정" -> "먼저 묻기"
    "자동 수정" -> "자동"
    "전체 허용" -> "전체 허용"
    "읽기 전용" -> "읽기 전용"
    else -> label
}

internal val ServerRunPermission = ChatRunPermission(
    label = "서버 설정",
    detail = "실행 권한은 컴퓨터에서 정해요. 휴대폰에서는 확인만 할 수 있어요.",
)

@Immutable
internal data class FavoriteErrorEvent(
    val id: Long,
    val message: String,
)

internal class FavoriteModelsSource(
    val models: Set<FavoriteModel>,
    val onToggle: ((FavoriteModel) -> Unit)?,
    val lastError: FavoriteErrorEvent? = null,
    val onPickerVisibilityChanged: ((Boolean) -> Unit)? = null,
)

internal val LocalFavoriteModels = compositionLocalOf<FavoriteModelsSource?> { null }

internal val LocalModelPreferences = compositionLocalOf<com.agentflow.mobile.core.model.ModelPreferences?> { null }

internal val LocalProviderDiscovery = compositionLocalOf<Map<String, ProviderDiscoveryInfo>> { emptyMap() }

internal class ModelRefreshAction(
    val label: String,
    val busy: Boolean,
    val enabled: Boolean,
    val onRefresh: () -> Unit,
)

internal fun formatDefaultModelCaption(defaultModel: String?, currentEffort: String?): String =
    defaultModel?.takeIf { it.isNotBlank() }?.let {
        val label = listOfNotNull(it.trim(), currentEffort?.trim()?.takeIf(String::isNotEmpty)).joinToString(" · ")
        "호스트 기본 설정 ($label)"
    } ?: "일에 맞춰 골라요"

internal fun resolveActiveDefaultOption(
    matchedDefault: ChatModelOption,
    currentEffort: String?,
    currentServiceTier: String?,
): ChatModelOption {
    val effort = currentEffort?.trim()?.lowercase()
        ?.takeIf { candidate -> matchedDefault.efforts.any { it.equals(candidate, ignoreCase = true) } }
    val tier = normalizeServiceTierId(currentServiceTier)
        ?.takeIf { candidate -> activeServiceTiers(matchedDefault).any { it.id.trim().equals(candidate, ignoreCase = true) } }
    return matchedDefault.copy(effort = effort ?: matchedDefault.effort, serviceTier = tier)
}

internal fun ChatModelOption.favoriteKey(): FavoriteModel = FavoriteModel(provider.trim().lowercase(), model.trim())

internal fun localizedModelLabel(label: String): String =
    if (label.trim().equals("Default (recommended)", ignoreCase = true)) "기본 (권장)" else label

internal fun stripProviderPrefix(label: String, providerName: String): String {
    val cleanProvider = providerName.trim()
    if (cleanProvider.isEmpty()) return label
    val stripped = listOf("$cleanProvider · ", "$cleanProvider - ", "$cleanProvider / ")
        .firstOrNull { label.startsWith(it, ignoreCase = true) }
        ?.let { label.substring(it.length).trim() }
        ?: label
    return localizedModelLabel(stripped)
}

internal fun formatModelOptionTitle(
    option: ChatModelOption,
    providerName: String,
    rawAccountLabels: Collection<String> = emptyList(),
): String {
    val prefixes = buildList {
        val cleanProvider = providerName.trim()
        if (cleanProvider.isNotEmpty()) add(cleanProvider)
        option.providerLabel?.trim()?.takeIf { it.isNotEmpty() }?.let { add(it) }
        rawAccountLabels.forEach { raw ->
            val trimmed = raw.trim()
            if (trimmed.isNotEmpty()) add(trimmed)
        }
    }.distinctBy { it.lowercase() }
        .sortedByDescending { it.length }
    val rawLabel = option.label.trim()
    val separators = listOf(" · ", " - ", " / ")
    var stripped = rawLabel
    for (prefix in prefixes) {
        val matchedSep = separators.firstOrNull { sep ->
            stripped.startsWith("$prefix$sep", ignoreCase = true)
        }
        if (matchedSep != null) {
            stripped = stripped.substring(prefix.length + matchedSep.length).trim()
            break
        }
    }
    if (stripped == rawLabel) {
        val sepIndex = rawLabel.indexOf(" · ")
        if (sepIndex > 0) {
            val head = rawLabel.substring(0, sepIndex).trim()
            val tail = rawLabel.substring(sepIndex + 3).trim()
            if (tail.isNotEmpty() && AccountNameRules.isSensitive(head)) {
                stripped = tail
            }
        }
    }
    val candidate = localizedModelLabel(stripped)
    return if (candidate.isBlank() || AccountNameRules.isSensitive(candidate)) {
        localizedModelLabel(option.model)
    } else {
        candidate
    }
}

internal fun matchesModelQuery(
    option: ChatModelOption,
    providerName: String,
    query: String,
    accountLabel: String? = null,
    displayTitle: String? = null,
): Boolean {
    val safeTitle = displayTitle ?: formatModelOptionTitle(option, providerName)
    val haystack = "$safeTitle ${option.model} $providerName ${accountLabel.orEmpty()}"
    return query.trim().split(Regex("\\s+")).all { haystack.contains(it, ignoreCase = true) }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ChatModelPickerSheet(
    result: Result<List<ChatModelOption>>?,
    selected: ChatModelOption?,
    currentModel: String?,
    permission: ChatRunPermission?,
    refresh: ModelRefreshAction?,
    retryEnabled: Boolean,
    snackbar: SnackbarHostState,
    onRetry: () -> Unit,
    onSelectModel: (ChatModelOption?) -> Unit,
    onSelectEffort: (ChatModelOption) -> Unit,
    onDismiss: () -> Unit,
    currentProvider: String? = null,
    currentAccountId: String? = null,
    currentServiceTier: String? = null,
    showServiceTier: Boolean = true,
    currentHostLoginInUse: Boolean = false,
    droppedModels: DroppedModelsSummary? = null,
    discoveryByProvider: Map<String, ProviderDiscoveryInfo> = emptyMap(),
) {
    val controller = LocalNaraSheetController.current
    val currentOnDismiss by rememberUpdatedState(onDismiss)
    var admitted by remember(controller) { mutableStateOf(controller == null) }
    DisposableEffect(controller) {
        if (controller != null) {
            admitted = controller.openSheet(MODEL_PICKER_SHEET_ID) { currentOnDismiss() }
        }
        onDispose {
            if (controller != null && admitted) {
                controller.clearSheetSlot(MODEL_PICKER_SHEET_ID)
            }
        }
    }
    if (!admitted) return

    val dismissAction: () -> Unit = {
        if (controller != null) controller.closeSheet(MODEL_PICKER_SHEET_ID) else currentOnDismiss()
    }

    AgentFlowModalBottomSheet(onDismissRequest = dismissAction) {
        ChatModelPickerContent(
            result = result,
            selected = selected,
            currentModel = currentModel,
            permission = permission,
            refresh = refresh,
            retryEnabled = retryEnabled,
            snackbar = snackbar,
            onRetry = onRetry,
            onSelectModel = onSelectModel,
            onSelectEffort = onSelectEffort,
            onBack = dismissAction,
            currentProvider = currentProvider,
            currentAccountId = currentAccountId,
            currentServiceTier = currentServiceTier,
            showServiceTier = showServiceTier,
            currentHostLoginInUse = currentHostLoginInUse,
            droppedModels = droppedModels,
            discoveryByProvider = discoveryByProvider,
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 560.dp)
                .navigationBarsPadding()
                .imePadding(),
        )
    }
}

@Composable
internal fun ChatModelPickerContent(
    result: Result<List<ChatModelOption>>?,
    selected: ChatModelOption?,
    currentModel: String?,
    permission: ChatRunPermission?,
    refresh: ModelRefreshAction?,
    retryEnabled: Boolean,
    snackbar: SnackbarHostState,
    onRetry: () -> Unit,
    onSelectModel: (ChatModelOption?) -> Unit,
    onSelectEffort: (ChatModelOption) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    backContentDescription: String = "닫기",
    currentProvider: String? = null,
    currentAccountId: String? = null,
    currentEffort: String? = null,
    currentServiceTier: String? = null,
    showServiceTier: Boolean = true,
    showAccountContext: Boolean = true,
    currentHostLoginInUse: Boolean = false,
    droppedModels: DroppedModelsSummary? = null,
    discoveryByProvider: Map<String, ProviderDiscoveryInfo> = emptyMap(),
) {
    val tokens = AgentFlowTokens.colors
    val providers = LocalProviderDirectory.current
    val localDiscovery = LocalProviderDiscovery.current
    val accountDirectory = LocalProviderAccounts.current
    val favorites = LocalFavoriteModels.current
    val modelPreferences = LocalModelPreferences.current ?: com.agentflow.mobile.core.model.ModelPreferences.EMPTY
    val onPickerVisibilityChanged = favorites?.onPickerVisibilityChanged
    DisposableEffect(onPickerVisibilityChanged) {
        onPickerVisibilityChanged?.invoke(true)
        onDispose {
            onPickerVisibilityChanged?.invoke(false)
        }
    }
    var seenFavoriteErrorId by remember { mutableStateOf(favorites?.lastError?.id ?: 0L) }
    val favoriteError = favorites?.lastError
    LaunchedEffect(favoriteError?.id) {
        if (favoriteError != null && favoriteError.id > seenFavoriteErrorId) {
            seenFavoriteErrorId = favoriteError.id
            snackbar.currentSnackbarData?.dismiss()
            snackbar.showAgentFlowSnackbar(message = favoriteError.message, tone = SnackbarTone.ERROR)
        }
    }
    var query by remember { mutableStateOf("") }
    var pickedTab by remember { mutableStateOf<String?>(null) }
    val rawChoices = result?.getOrNull().orEmpty()
    val choices = remember(rawChoices, modelPreferences, selected, currentModel, currentProvider, currentAccountId) {
        filterHiddenModels(
            models = rawChoices,
            hidden = modelPreferences.hidden,
            selected = selected,
            currentModel = currentModel,
            currentProvider = currentProvider,
            currentAccountId = currentAccountId,
        )
    }
    val visibleChoices = remember(choices, providers, accountDirectory) {
        if (!accountDirectory.isLoaded) {
            choices
        } else {
            choices.filter { option ->
                val pKey = providers.keyOf(option.provider)
                val cleanId = option.accountId.trim()
                val providerAccounts = accountDirectory.accountsFor(pKey, providers)
                val isUnregisteredHost = isHostDiscoveryAccountId(pKey, cleanId) &&
                    providerAccounts.none { it.id == cleanId }
                !(isUnregisteredHost && providerAccounts.isNotEmpty())
            }
        }
    }
    val groups = remember(visibleChoices, providers) { groupModelsByProvider(visibleChoices, providers) }
    val currentProviderKey = providers.keyOf(currentProvider)
    val isCurrentExplicitHostDefault = isExplicitSessionHostDefault(
        provider = currentProvider,
        accountId = currentAccountId,
        providers = providers,
        accountDirectory = accountDirectory,
        hostLoginInUse = currentHostLoginInUse,
    )
    val hostDefaultRegisteredProviderKey = currentProviderKey.takeIf { pKey ->
        showAccountContext &&
            accountDirectory.isLoaded &&
            isCurrentExplicitHostDefault &&
            accountDirectory.accountsFor(pKey, providers).isNotEmpty()
    }
    val defaultModel = currentModel?.trim()?.takeIf { it.isNotEmpty() }
    val matchedDefault = remember(
        choices,
        defaultModel,
        currentProvider,
        currentProviderKey,
        currentAccountId,
        isCurrentExplicitHostDefault,
        providers,
        accountDirectory,
    ) {
        when {
            defaultModel == null -> null
            isCurrentExplicitHostDefault -> {
                val hostAccountId = "host:$currentProviderKey"
                val isRegisteredHostId = accountDirectory.accountsFor(currentProviderKey, providers)
                    .any { it.id == hostAccountId }
                if (isRegisteredHostId) {
                    null
                } else {
                    resolveScopedModelOption(
                        choices = choices.filter {
                            providers.keyOf(it.provider) == currentProviderKey &&
                                isHostDiscoveryAccountId(currentProviderKey, it.accountId)
                        },
                        targetModel = defaultModel,
                        targetProvider = currentProvider,
                        targetAccountId = hostAccountId,
                        matchLabel = true,
                    )
                }
            }
            else -> resolveScopedModelOption(
                choices = choices,
                targetModel = defaultModel,
                targetProvider = currentProvider,
                targetAccountId = currentAccountId,
                matchLabel = true,
            )
        }
    }
    val defaultOptionKey = remember(matchedDefault, providers) {
        matchedDefault?.let { "${providers.keyOf(it.provider)}:${it.accountId}:${it.model}" }
    }
    fun isDefault(option: ChatModelOption) = defaultOptionKey != null &&
        "${providers.keyOf(option.provider)}:${option.accountId}:${option.model}" == defaultOptionKey
    fun nameOf(option: ChatModelOption) = formatProviderDisplayName(option.provider, option.providerLabel, providers)
    val railProviders = remember(groups, providers) {
        val byId = LinkedHashMap<String, String>()
        groups.forEach { (id, models) ->
            val key = providers.keyOf(id)
            if (key.isNotEmpty()) byId[key] = nameOf(models.first())
        }
        providers.entries.forEach { entry ->
            val id = entry.id.wire.trim().lowercase()
            if (id.isNotEmpty() && id !in byId) byId[id] = entry.displayName
        }
        byId.entries
            .sortedWith(compareBy<Map.Entry<String, String>> { providers.orderOf(it.key) }.thenBy { it.key })
            .map { it.key to it.value }
    }
    val accountEntriesByProvider = remember(showAccountContext, railProviders, providers, accountDirectory, rawChoices) {
        if (!showAccountContext) {
            emptyMap()
        } else {
            railProviders.associate { (providerId, _) ->
                providerId to buildProviderAccountEntries(providerId, providers, accountDirectory, rawChoices)
            }
        }
    }
    fun accountEntryFor(option: ChatModelOption): AccountDisplayEntry? {
        val key = providers.keyOf(option.provider)
        return accountEntriesByProvider[key]?.firstOrNull { it.id == option.accountId }
    }
    val railItems = remember(railProviders, accountEntriesByProvider, hostDefaultRegisteredProviderKey) {
        buildList {
            railProviders.forEach { (providerId, providerName) ->
                val entries = accountEntriesByProvider[providerId].orEmpty()
                val showSingleEntryName = entries.size == 1 && providerId == hostDefaultRegisteredProviderKey
                if (entries.size >= 2 || showSingleEntryName) {
                    entries.forEach { entry ->
                        add(
                            PickerRailItem(
                                tabKey = if (entries.size >= 2) accountTabKey(providerId, entry.id) else providerId,
                                providerId = providerId,
                                providerName = providerName,
                                accountId = entry.id,
                                accountLabel = entry.displayName,
                                accountBadge = entry.badge.takeIf { it.isNotEmpty() },
                            ),
                        )
                    }
                } else {
                    add(
                        PickerRailItem(
                            tabKey = providerId,
                            providerId = providerId,
                            providerName = providerName,
                        ),
                    )
                }
            }
        }
    }
    val activeProviderRaw = selected?.provider ?: currentProvider
    val activeAccountIdRaw = selected?.accountId ?: currentAccountId
    val allowHostDiscoveryAccount = selected != null
    val activeHostLoginInUse = if (selected == null) {
        currentHostLoginInUse && currentAccountId.isNullOrBlank()
    } else {
        isCurrentExplicitHostDefault && providers.keyOf(selected.provider) == currentProviderKey
    }
    val activeAccount = remember(
        showAccountContext,
        activeProviderRaw,
        activeAccountIdRaw,
        activeHostLoginInUse,
        allowHostDiscoveryAccount,
        providers,
        accountDirectory,
        rawChoices,
    ) {
        if (!showAccountContext) {
            ResolvedActiveAccount()
        } else {
            resolveActiveAccountInfo(
                activeProvider = activeProviderRaw,
                activeAccountId = activeAccountIdRaw,
                providers = providers,
                accountDirectory = accountDirectory,
                choices = rawChoices,
                hostLoginInUse = activeHostLoginInUse,
                allowHostDiscoveryAccount = allowHostDiscoveryAccount,
            )
        }
    }
    val hasMultiAccountOrUnknown = remember(showAccountContext, railItems, activeAccount.isUnknown, activeAccount.isMultiAccount) {
        showAccountContext && (railItems.any { it.accountId != null } || activeAccount.isUnknown || activeAccount.isMultiAccount)
    }
    val starred = visibleChoices.filter { it.favoriteKey() in favorites?.models.orEmpty() }
    fun railTabFor(provider: String?, accountId: String?): String? {
        val pKey = providers.keyOf(provider)
        if (pKey.isEmpty()) return null
        val cleanAccount = accountId?.trim()?.takeIf { it.isNotEmpty() }
        if (cleanAccount != null) {
            railItems.firstOrNull { it.providerId == pKey && it.accountId == cleanAccount }?.let { return it.tabKey }
        }
        return railItems.firstOrNull { it.providerId == pKey }?.tabKey
    }
    val effectiveDropped = remember(droppedModels, result, rawChoices) {
        when {
            droppedModels != null -> droppedModels
            result?.isSuccess == true -> ChatModelDroppedRegistry.resolveFor(rawChoices)
            else -> DroppedModelsSummary.EMPTY
        }
    }
    val allModelsDropped = result?.isSuccess == true && rawChoices.isEmpty() && effectiveDropped.count > 0
    val droppedProviderTab = effectiveDropped.byProvider.keys.firstNotNullOfOrNull { railTabFor(it, null) }
    val initialTab = if (allModelsDropped) {
        (if (selected != null) {
            railTabFor(selected.provider, selected.accountId)?.takeIf {
                effectiveDropped.countForProvider(providers.keyOf(selected.provider)) > 0
            }
        } else {
            null
        })
            ?: droppedProviderTab
            ?: ALL_DROPPED_TAB
    } else {
        (if (selected != null) railTabFor(selected.provider, selected.accountId) else null)
            ?: visibleChoices.firstOrNull(::isDefault)?.let { railTabFor(it.provider, it.accountId) }
            ?: FAVORITES_TAB.takeIf { starred.isNotEmpty() }
            ?: activeAccount.providerKey?.takeUnless { isCurrentExplicitHostDefault && !accountDirectory.isLoaded }?.let { railTabFor(it, activeAccount.accountId) }
            ?: railItems.firstOrNull()?.takeUnless { isCurrentExplicitHostDefault && !accountDirectory.isLoaded }?.tabKey
            ?: FAVORITES_TAB
    }
    val tab = when {
        allModelsDropped && pickedTab == FAVORITES_TAB -> initialTab
        else -> pickedTab?.takeIf { id -> id == FAVORITES_TAB || railItems.any { it.tabKey == id } } ?: initialTab
    }
    val selectedRailItem = railItems.firstOrNull { it.tabKey == tab }
    val searching = query.isNotBlank()
    val shown = when {
        searching -> visibleChoices.filter { option ->
            val pKey = providers.keyOf(option.provider)
            val providerLabel = nameOf(option)
            val showAccountName = (accountEntriesByProvider[pKey]?.size ?: 0) >= 2 ||
                pKey == hostDefaultRegisteredProviderKey
            val displayTitle = formatModelOptionTitle(
                option = option,
                providerName = providerLabel,
                rawAccountLabels = rawAccountLabelsFor(option, providers, accountDirectory),
            )
            matchesModelQuery(
                option = option,
                providerName = providerLabel,
                query = query,
                accountLabel = if (showAccountName) accountEntryFor(option)?.displayName else null,
                displayTitle = displayTitle,
            )
        }
        tab == FAVORITES_TAB -> starred
        selectedRailItem?.accountId != null -> visibleChoices.filter {
            providers.keyOf(it.provider) == selectedRailItem.providerId &&
                it.accountId == selectedRailItem.accountId
        }
        selectedRailItem != null -> groups.firstOrNull { providers.keyOf(it.first) == selectedRailItem.providerId }?.second.orEmpty()
        else -> emptyList()
    }
    val title = when {
        searching -> "검색 결과"
        tab == FAVORITES_TAB -> "즐겨찾기"
        selectedRailItem?.accountId != null -> "${selectedRailItem.providerName} · ${selectedRailItem.accountLabel}"
        else -> selectedRailItem?.providerName.orEmpty()
    }
    val activeOption = remember(selected, matchedDefault, choices, currentEffort, currentServiceTier, providers) {
        when {
            selected != null -> activeModelOption(selected, choices, providers)
            matchedDefault != null -> resolveActiveDefaultOption(matchedDefault, currentEffort, currentServiceTier)
            else -> null
        }
    }
    val keyboardOpen = WindowInsets.ime.getBottom(LocalDensity.current) > 0
    val droppedScopeProvider = selectedRailItem?.providerId?.takeUnless { searching || tab == FAVORITES_TAB }
    val activeDiscoveryInfo = remember(droppedScopeProvider, discoveryByProvider, localDiscovery, providers) {
        val key = droppedScopeProvider ?: return@remember null
        discoveryByProvider[key]
            ?: discoveryByProvider.entries.firstOrNull { it.key.equals(key, ignoreCase = true) }?.value
            ?: localDiscovery[key]
            ?: localDiscovery.entries.firstOrNull { it.key.equals(key, ignoreCase = true) }?.value
            ?: providers.entry(key)?.discovery
    }
    val activeDiscoveryNotice = remember(activeDiscoveryInfo) {
        ProviderDiscoveryFormatter.resolveNotice(activeDiscoveryInfo)
    }
    val scopedDroppedNotice = remember(effectiveDropped, droppedScopeProvider) {
        effectiveDropped.pickerNoticeLineKo(droppedScopeProvider)
    }
    val scopedAllDroppedMessage = remember(effectiveDropped, droppedScopeProvider, allModelsDropped, tab) {
        effectiveDropped.allDroppedMessageKo(droppedScopeProvider)
            ?: effectiveDropped.allDroppedMessageKo(null).takeIf {
                allModelsDropped && (tab == ALL_DROPPED_TAB || effectiveDropped.unattributedCount > 0)
            }
    }

    BoxWithConstraints(
        modifier = modifier
            .semantics { paneTitle = "모델 선택" }
            .testTag("model-picker-sheet"),
    ) {
        val isLandscape = maxWidth > maxHeight && maxWidth >= AgentFlowModelPickerMetrics.landscapeMinWidth
        val modelList: @Composable (Modifier) -> Unit = { listModifier ->
            LazyColumn(
                modifier = listModifier.sheetScrollBarrier().testTag("model-picker-list"),
                contentPadding = PaddingValues(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
            ) {
                if (title.isNotBlank()) {
                    item(key = "title") {
                        val headerItem = selectedRailItem.takeUnless { searching || tab == FAVORITES_TAB }
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1u),
                        ) {
                            if (headerItem != null) {
                                ProviderAccountBadge(
                                    providerId = headerItem.providerId,
                                    displayName = headerItem.providerName,
                                    accountBadge = headerItem.accountBadge,
                                    size = 16.dp,
                                    showTile = false,
                                    ringColor = tokens.s1,
                                )
                            }
                            PickerLabel(title, modifier = Modifier.padding(horizontal = AgentFlowSpacing.zero, vertical = AgentFlowSpacing.zero))
                        }
                    }
                }
                if (activeAccount.isHostDefault && activeAccount.isMultiAccount) {
                    item(key = "host-default-notice") {
                        NoticeBox(
                            title = "서버 기본 로그인",
                            body = "서버 기본 로그인으로 대화 중이에요. 프로젝트 기본 계정과는 별개예요.",
                            tone = NoticeTone.INFO,
                            modifier = Modifier
                                .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1u)
                                .testTag("model-picker-host-default-notice"),
                        )
                    }
                }
                if (activeAccount.isUnknown) {
                    item(key = "unknown-account-notice") {
                        NoticeBox(
                            title = AccountNameRules.UNKNOWN_LABEL,
                            body = AccountNameRules.UNKNOWN_NOTICE,
                            tone = NoticeTone.WARN,
                            modifier = Modifier
                                .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1u)
                                .testTag("model-picker-unknown-account-notice"),
                        )
                    }
                }
                if (!searching) {
                    val hasConcreteDefault = defaultModel != null && visibleChoices.any(::isDefault)
                    item(key = "default-model") {
                        ModelRadioRow(
                            title = "자동",
                            caption = formatDefaultModelCaption(defaultModel, currentEffort),
                            selected = selected == null && !activeAccount.isUnknown && !(activeAccount.isHostDefault && activeAccount.isMultiAccount),
                            isDefault = !hasConcreteDefault,
                            onClick = { onSelectModel(null) },
                        )
                    }
                }
                if (result?.isSuccess == true && activeDiscoveryNotice.isVisible && shown.isNotEmpty()) {
                    item(key = "server-discovery-notice") {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md))
                                .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1_5u)
                                .semantics(mergeDescendants = true) {}
                                .testTag("model-picker-discovery-notice"),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = if (activeDiscoveryNotice.kind == ProviderDiscoveryNoticeKind.PARTIAL_OMITTED) {
                                    DsIcons.Info
                                } else {
                                    DsIcons.Warning
                                },
                                contentDescription = null,
                                tint = if (activeDiscoveryNotice.kind == ProviderDiscoveryNoticeKind.PARTIAL_OMITTED) {
                                    tokens.fg3
                                } else {
                                    tokens.needs
                                },
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = activeDiscoveryNotice.lineKo,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                                maxLines = 4,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
                if (result?.isSuccess == true && !scopedDroppedNotice.isNullOrBlank() && shown.isNotEmpty()) {
                    item(key = "dropped-models-notice") {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(AgentFlowRadius.md))
                                .background(tokens.s2, RoundedCornerShape(AgentFlowRadius.md))
                                .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1_5u)
                                .semantics(mergeDescendants = true) {}
                                .testTag("model-picker-dropped-models-notice"),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = DsIcons.Info,
                                contentDescription = null,
                                tint = tokens.fg3,
                                modifier = Modifier.size(14.dp),
                            )
                            Text(
                                text = scopedDroppedNotice,
                                style = MaterialTheme.typography.labelMedium,
                                color = tokens.fg2,
                                maxLines = 4,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
                when {
                    result == null -> item(key = "loading") { ModelsLoading() }
                    result.isFailure -> modelsFailed(result.exceptionOrNull()?.message.orEmpty(), retryEnabled, onRetry)
                    shown.isEmpty() -> item(key = "empty") {
                        if (!searching && tab != FAVORITES_TAB && activeDiscoveryNotice.isVisible) {
                            NoticeBox(
                                title = activeDiscoveryNotice.titleKo,
                                body = activeDiscoveryNotice.detailKo ?: activeDiscoveryNotice.lineKo,
                                tone = when (activeDiscoveryNotice.kind) {
                                    ProviderDiscoveryNoticeKind.AUTH_REQUIRED,
                                    ProviderDiscoveryNoticeKind.ALL_OMITTED,
                                    -> NoticeTone.WARN
                                    ProviderDiscoveryNoticeKind.UNAVAILABLE -> NoticeTone.DANGER
                                    else -> NoticeTone.INFO
                                },
                                modifier = Modifier
                                    .padding(AgentFlowSpacing.s1u)
                                    .testTag("model-picker-discovery-notice"),
                            )
                        } else if (!searching && tab != FAVORITES_TAB && !scopedAllDroppedMessage.isNullOrBlank()) {
                            NoticeBox(
                                title = "표시할 수 없는 모델이 있어요",
                                body = scopedAllDroppedMessage,
                                tone = NoticeTone.WARN,
                                modifier = Modifier
                                    .padding(AgentFlowSpacing.s1u)
                                    .testTag("model-picker-dropped-models-notice"),
                            )
                        } else {
                            Text(
                                text = when {
                                    searching -> "찾는 모델이 없어요"
                                    tab == FAVORITES_TAB -> "별표를 누르면 여기에 모여요"
                                    visibleChoices.isEmpty() -> "선택할 수 있는 구독 모델이 없습니다"
                                    else -> "불러온 모델이 없어요"
                                },
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                                modifier = Modifier.padding(AgentFlowSpacing.s2u),
                            )
                        }
                    }
                    else -> items(shown, key = { "${providers.keyOf(it.provider)}:${it.accountId}:${it.model}" }) { option ->
                        val key = option.favoriteKey()
                        val pKey = providers.keyOf(option.provider)
                        val providerLabel = nameOf(option)
                        val showAccountName = (accountEntriesByProvider[pKey]?.size ?: 0) >= 2 ||
                            pKey == hostDefaultRegisteredProviderKey
                        val accountName = if (showAccountName) accountEntryFor(option)?.displayName else null
                        val rowTitle = formatModelOptionTitle(
                            option = option,
                            providerName = providerLabel,
                            rawAccountLabels = rawAccountLabelsFor(option, providers, accountDirectory),
                        )
                        val rowCaption = if (searching || tab == FAVORITES_TAB) {
                            listOfNotNull(providerLabel, accountName).joinToString(" · ")
                        } else {
                            null
                        }
                        val isSelectedRow = selected != null &&
                            providers.keyOf(selected.provider) == pKey &&
                            selected.accountId == option.accountId &&
                            selected.model == option.model
                        ModelRadioRow(
                            title = rowTitle,
                            caption = rowCaption,
                            selected = isSelectedRow,
                            isDefault = isDefault(option),
                            starred = favorites?.let { key in it.models },
                            onToggleStar = favorites?.onToggle?.let { toggle -> { toggle(key) } },
                            onClick = { onSelectModel(option) },
                        )
                    }
                }
                if (refresh != null) {
                    item(key = "refresh") { ModelRefreshRow(refresh) }
                }
            }
        }

        Column(Modifier.fillMaxWidth().fillMaxHeight()) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(
                    start = AgentFlowSpacing.s1_5u,
                    end = AgentFlowSpacing.s3u,
                    top = AgentFlowSpacing.s1u,
                    bottom = AgentFlowSpacing.s2u,
                ),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(onClick = onBack, modifier = Modifier.size(AgentFlowComponentSize.controlMd)) {
                    Icon(DsIcons.Back, contentDescription = backContentDescription, tint = tokens.fg, modifier = Modifier.size(AgentFlowComponentSize.iconLg))
                }
                val focusManager = LocalFocusManager.current
                val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
                val searchBg = tokens.sunk
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = NaraTouchMetrics.touchTarget)
                        .clip(pillShape)
                        .background(searchBg, pillShape)
                        .padding(horizontal = AgentFlowSpacing.s4u),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    Icon(
                        imageVector = DsIcons.Search,
                        contentDescription = null,
                        tint = tokens.fg3,
                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                    )
                    Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                        if (query.isEmpty()) {
                            Text(
                                text = "모델 찾기",
                                style = MaterialTheme.typography.bodyMedium,
                                color = tokens.fg3,
                                maxLines = 1,
                            )
                        }
                        BasicTextField(
                            value = query,
                            onValueChange = { query = it },
                            singleLine = true,
                            textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                            cursorBrush = SolidColor(tokens.fg),
                            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                            keyboardActions = KeyboardActions(onSearch = { focusManager.clearFocus() }),
                            modifier = Modifier
                                .fillMaxWidth()
                                .semantics { contentDescription = "모델 찾기" }
                                .testTag("model-picker-search"),
                        )
                    }
                    if (query.isNotEmpty()) {
                        Box(
                            modifier = Modifier
                                .size(NaraTouchMetrics.touchTarget)
                                .clip(CircleShape)
                                .clickable(role = Role.Button, onClickLabel = "검색어 지우기") { query = "" },
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                imageVector = DsIcons.Close,
                                contentDescription = "검색어 지우기",
                                tint = tokens.fg3,
                                modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                            )
                        }
                    }
                }
            }
            if (hasMultiAccountOrUnknown && (activeProviderRaw != null || activeAccount.isUnknown)) {
                val activeProviderName = activeProviderRaw?.takeIf { it.isNotBlank() }?.let {
                    formatProviderDisplayName(it, selected?.providerLabel, providers)
                }
                val activeModelLabel = selected?.let {
                    formatModelOptionTitle(
                        option = it,
                        providerName = activeProviderName.orEmpty(),
                        rawAccountLabels = rawAccountLabelsFor(it, providers, accountDirectory),
                    )
                } ?: currentModel?.takeIf { it.isNotBlank() }?.let(::localizedModelLabel)
                    ?: "자동"
                val activeAccountText = when {
                    activeAccount.isUnknown -> AccountNameRules.UNKNOWN_LABEL
                    activeAccount.isMultiAccount -> activeAccount.displayName
                    else -> null
                }
                val summaryText = listOfNotNull(activeProviderName, activeModelLabel, activeAccountText)
                    .joinToString(" · ")
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s1_5u)
                        .testTag("model-picker-current-account"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "사용 중",
                        style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Medium),
                        color = tokens.fg3,
                        maxLines = 1,
                        softWrap = false,
                    )
                    if (!activeProviderRaw.isNullOrBlank()) {
                        ProviderAccountBadge(
                            providerId = activeProviderRaw,
                            displayName = activeProviderName ?: activeProviderRaw,
                            accountBadge = activeAccount.badge.takeIf { activeAccount.isMultiAccount && !activeAccount.isUnknown },
                            isUnknownAccount = activeAccount.isUnknown,
                            size = 18.dp,
                            showTile = false,
                            ringColor = tokens.s1,
                            badgeTestTag = "model-picker-active-account-badge",
                        )
                    }
                    Text(
                        text = summaryText,
                        style = MaterialTheme.typography.labelMedium,
                        color = if (activeAccount.isUnknown) tokens.amb else tokens.fg2,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
            Row(Modifier.fillMaxWidth().weight(1f)) {
                ModelProviderRail(
                    items = railItems,
                    showFavorites = favorites != null,
                    selectedTab = tab.takeUnless { searching },
                    onSelect = {
                        query = ""
                        pickedTab = it
                    },
                )
                VerticalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                modelList(Modifier.weight(1f).fillMaxHeight())
                if (isLandscape && !keyboardOpen) {
                    VerticalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                    ModelOptions(
                        active = activeOption,
                        permission = permission,
                        showServiceTier = showServiceTier,
                        onSelectEffort = onSelectEffort,
                        modifier = Modifier
                            .width(AgentFlowModelPickerMetrics.landscapeOptionsWidth)
                            .fillMaxHeight()
                            .verticalScroll(rememberScrollState()),
                    )
                }
            }
            if (!isLandscape && !keyboardOpen) {
                ModelOptions(
                    active = activeOption,
                    permission = permission,
                    showServiceTier = showServiceTier,
                    onSelectEffort = onSelectEffort,
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = AgentFlowModelPickerMetrics.optionsMaxHeight)
                        .verticalScroll(rememberScrollState()),
                )
            }
            SnackbarHost(snackbar) { AgentFlowSnackbar(it) }
        }
    }
}

private fun activeModelOption(
    selected: ChatModelOption,
    choices: List<ChatModelOption>,
    providers: ProviderDirectory,
): ChatModelOption {
    val selectedProviderKey = providers.keyOf(selected.provider)
    val matched = choices.firstOrNull {
        providers.keyOf(it.provider) == selectedProviderKey &&
            it.accountId == selected.accountId &&
            it.model == selected.model
    } ?: return selected
    val effort = selected.effort?.takeIf { value -> matched.efforts.any { it.equals(value, ignoreCase = true) } }
    val serviceTier = resolveSelectedServiceTier(matched, selected)
    return matched.copy(
        effort = effort,
        clearEffort = selected.clearEffort,
        serviceTier = serviceTier,
        clearServiceTier = selected.clearServiceTier,
    )
}

@Composable
private fun ModelProviderRail(
    items: List<PickerRailItem>,
    showFavorites: Boolean,
    selectedTab: String?,
    onSelect: (String) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val hasMultiAccounts = items.any { it.accountId != null }
    val railWidth = if (hasMultiAccounts) 76.dp else AgentFlowModelPickerMetrics.railWidth
    Column(
        modifier = Modifier
            .width(railWidth)
            .fillMaxHeight()
            .verticalScroll(rememberScrollState())
            .padding(vertical = AgentFlowSpacing.s2u, horizontal = if (hasMultiAccounts) AgentFlowSpacing.s1u else 0.dp)
            .testTag("model-picker-rail"),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        if (showFavorites) {
            RailTile("즐겨찾기", selectedTab == FAVORITES_TAB, { onSelect(FAVORITES_TAB) }, Modifier.testTag("model-picker-tab-favorites")) {
                Icon(
                    if (selectedTab == FAVORITES_TAB) Icons.Rounded.Star else Icons.Rounded.StarBorder,
                    contentDescription = null,
                    tint = if (selectedTab == FAVORITES_TAB) tokens.fg else tokens.fg3,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
        items.forEach { item ->
            val tileLabel = if (item.accountLabel != null) {
                "${item.providerName} · ${item.accountLabel}"
            } else {
                item.providerName
            }
            val tileTag = if (item.accountId != null) {
                "model-picker-tab-${item.providerId}-${item.accountId}"
            } else {
                "model-picker-tab-${item.providerId}"
            }
            RailTile(
                label = tileLabel,
                selected = selectedTab == item.tabKey,
                onClick = { onSelect(item.tabKey) },
                modifier = Modifier.testTag(tileTag),
                caption = item.accountLabel,
                fillWidth = hasMultiAccounts,
            ) {
                ProviderAccountBadge(
                    providerId = item.providerId,
                    displayName = item.providerName,
                    accountBadge = item.accountBadge,
                    size = 20.dp,
                    showTile = false,
                    ringColor = if (selectedTab == item.tabKey) tokens.sel else tokens.s1,
                    badgeTestTag = item.accountId?.let { "model-picker-rail-badge-${item.providerId}-$it" },
                    modifier = Modifier.clearAndSetSemantics {},
                )
            }
        }
    }
}

@Composable
private fun RailTile(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    caption: String? = null,
    fillWidth: Boolean = false,
    icon: @Composable () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val baseModifier = if (fillWidth) {
        modifier.fillMaxWidth().heightIn(min = NaraTouchMetrics.touchTarget)
    } else {
        modifier.size(NaraTouchMetrics.touchTarget)
    }
    Column(
        modifier = baseModifier
            .clip(shape)
            .background(if (selected) tokens.sel else Color.Transparent, shape)
            .selectable(selected = selected, role = Role.Tab, onClick = onClick)
            .padding(horizontal = if (caption != null) AgentFlowSpacing.s1u else 0.dp, vertical = if (caption != null) AgentFlowSpacing.s1_5u else 0.dp)
            .semantics { contentDescription = label },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u, Alignment.CenterVertically),
    ) {
        icon()
        if (!caption.isNullOrBlank()) {
            Text(
                text = caption,
                style = MaterialTheme.typography.labelSmall.copy(
                    fontSize = AgentFlowTypeScale.xs2Size,
                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                ),
                color = if (selected) tokens.fg else tokens.fg2,
                textAlign = TextAlign.Center,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.clearAndSetSemantics {},
            )
        }
    }
}

@Composable
private fun PickerLabel(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
        color = AgentFlowTokens.colors.fg3,
        modifier = modifier
            .padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1u)
            .semantics { heading() },
    )
}

@Composable
private fun ModelRadioRow(
    title: String,
    caption: String?,
    selected: Boolean,
    onClick: () -> Unit,
    isDefault: Boolean = false,
    starred: Boolean? = null,
    onToggleStar: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val rowHeight = if (!caption.isNullOrBlank()) 52.dp else NaraTouchMetrics.touchTarget
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = rowHeight)
            .clip(shape)
            .background(if (selected) tokens.sel else Color.Transparent, shape),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier
                .weight(1f)
                .heightIn(min = rowHeight)
                .selectable(selected = selected, role = Role.RadioButton, onClick = onClick)
                .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            NaraRadioCircle(
                selected = selected,
                modifier = if (selected) Modifier.semantics { contentDescription = "선택됨" } else Modifier,
            )
            Column(Modifier.weight(1f)) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontSize = AgentFlowTypeScale.uiSize,
                            fontWeight = FontWeight.Medium,
                        ),
                        color = tokens.fg,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (isDefault) {
                        Text(
                            text = "기본",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg2,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier
                                .background(tokens.s3, RoundedCornerShape(AgentFlowRadius.sm))
                                .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s0_5u),
                        )
                    }
                }
                if (!caption.isNullOrBlank()) {
                    Text(
                        text = caption,
                        style = MaterialTheme.typography.labelMedium.copy(
                            fontSize = AgentFlowTypeScale.xs2Size,
                            fontWeight = FontWeight.Normal,
                        ),
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (starred != null) {
            IconButton(
                onClick = { onToggleStar?.invoke() },
                enabled = onToggleStar != null,
                modifier = Modifier.size(NaraTouchMetrics.touchTarget),
            ) {
                Icon(
                    imageVector = if (starred) Icons.Rounded.Star else Icons.Rounded.StarBorder,
                    contentDescription = if (starred) "$title 즐겨찾기 해제" else "$title 즐겨찾기 추가",
                    tint = if (starred) tokens.accent else tokens.fg3,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
private fun ModelsLoading() {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth().padding(vertical = AgentFlowSpacing.s3u, horizontal = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(Modifier.size(AgentFlowComponentSize.iconMd), strokeWidth = AgentFlowBorder.thick, color = tokens.accent)
        Text("모델 목록을 불러오는 중…", style = MaterialTheme.typography.bodyMedium, color = tokens.fg3)
    }
}

private fun LazyListScope.modelsFailed(message: String, retryEnabled: Boolean, onRetry: () -> Unit) {
    item(key = "error") {
        val tokens = AgentFlowTokens.colors
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
            NoticeBox(title = "모델 목록을 불러오지 못했습니다", body = message, tone = NoticeTone.DANGER)
            Box(
                modifier = Modifier
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .clip(RoundedCornerShape(AgentFlowRadius.md))
                    .clickable(enabled = retryEnabled, role = Role.Button, onClick = onRetry)
                    .padding(horizontal = AgentFlowSpacing.s2u),
                contentAlignment = Alignment.CenterStart,
            ) {
                Text("다시 시도", style = MaterialTheme.typography.labelLarge, color = if (retryEnabled) tokens.accent else tokens.fg3)
            }
        }
    }
}

@Composable
private fun ModelRefreshRow(refresh: ModelRefreshAction) {
    val tokens = AgentFlowTokens.colors
    val ink = if (refresh.enabled || refresh.busy) tokens.fg2 else tokens.fg4
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .clip(RoundedCornerShape(AgentFlowRadius.lg))
            .testTag("model-picker-refresh-all")
            .clickable(enabled = refresh.enabled, role = Role.Button, onClick = refresh.onRefresh)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (refresh.busy) {
            CircularProgressIndicator(Modifier.size(AgentFlowComponentSize.iconMd), strokeWidth = AgentFlowBorder.thick, color = ink)
        } else {
            Icon(DsIcons.Retry, contentDescription = null, tint = ink, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
        }
        Text(refresh.label, style = MaterialTheme.typography.labelLarge, color = ink, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun ModelOptions(
    active: ChatModelOption?,
    permission: ChatRunPermission?,
    showServiceTier: Boolean = true,
    onSelectEffort: (ChatModelOption) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.lg)
    val efforts = active?.efforts.orEmpty()
    val serviceTiers = activeServiceTiers(active)
    val selectedTierMeta = active?.serviceTier?.let { currentId ->
        serviceTiers.firstOrNull { it.id.trim().equals(currentId.trim(), ignoreCase = true) }
    }
    var effortOpen by remember { mutableStateOf(false) }
    var speedOpen by remember(active?.accountId, active?.model, serviceTiers.isNotEmpty()) { mutableStateOf(false) }
    var permissionOpen by remember { mutableStateOf(false) }
    Column(
        modifier = modifier
            .padding(start = AgentFlowSpacing.s2u, end = AgentFlowSpacing.s2u, top = AgentFlowSpacing.s1u, bottom = AgentFlowSpacing.s3u)
            .testTag("model-picker-options"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Text(
            text = "옵션",
            style = MaterialTheme.typography.labelMedium.copy(fontSize = AgentFlowTypeScale.xs2Size, fontWeight = FontWeight.Normal),
            color = tokens.fg3,
            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u).semantics { heading() },
        )
        Column(Modifier.fillMaxWidth().clip(shape).background(tokens.hov, shape)) {
            ModelOptionRow(
                label = "생각하는 정도",
                value = formatEffortLabelKo(active?.effort),
                icon = if (effortOpen && efforts.isNotEmpty()) DsIcons.ChevronUp else DsIcons.ChevronDown,
                state = when {
                    efforts.isEmpty() -> "이 모델에서는 바꿀 수 없음"
                    effortOpen -> "펼쳐짐"
                    else -> "접힘"
                },
                enabled = efforts.isNotEmpty(),
                modifier = Modifier.testTag("model-picker-effort"),
                onClick = { effortOpen = !effortOpen },
            )
            if (effortOpen && active != null && efforts.isNotEmpty()) {
                EffortChoices(active.effort, efforts) { onSelectEffort(active.withEffort(it)) }
            }
            if (active != null && efforts.isEmpty()) {
                NaraUnsupportedCapabilityReason(
                    reason = "이 모델은 생각하는 정도 조절을 지원하지 않아요.",
                    style = NaraUnsupportedCapabilityStyle.INLINE,
                    testTag = "model-picker-effort-unsupported",
                )
            }
            if (showServiceTier && active != null && serviceTiers.isNotEmpty()) {
                HorizontalDivider(Modifier.padding(start = AgentFlowSpacing.s3u), AgentFlowBorder.hairline, tokens.line)
                ModelOptionRow(
                    label = "속도",
                    value = formatServiceTierLabelKo(active.serviceTier, selectedTierMeta?.label),
                    icon = if (speedOpen) DsIcons.ChevronUp else DsIcons.ChevronDown,
                    state = if (speedOpen) "펼쳐짐" else "접힘",
                    enabled = true,
                    modifier = Modifier.testTag("model-picker-speed"),
                    onClick = { speedOpen = !speedOpen },
                )
                if (speedOpen) {
                    SpeedTierChoices(
                        selectedTier = active.serviceTier,
                        tiers = serviceTiers,
                    ) { nextTierId ->
                        onSelectEffort(active.withServiceTier(nextTierId))
                        speedOpen = false
                    }
                }
            }
            if (permission != null) {
                HorizontalDivider(Modifier.padding(start = AgentFlowSpacing.s3u), AgentFlowBorder.hairline, tokens.line)
                ModelOptionRow(
                    label = "실행 권한",
                    value = formatPermissionOptionLabelKo(permission.label),
                    icon = DsIcons.Lock,
                    state = if (permissionOpen) "컴퓨터에서만 변경, 펼쳐짐" else "컴퓨터에서만 변경, 접힘",
                    enabled = true,
                    modifier = Modifier.testTag("model-picker-permission"),
                    onClick = { permissionOpen = !permissionOpen },
                )
                if (permissionOpen) {
                    Text(
                        text = permission.detail,
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                        modifier = Modifier.padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s3u, bottom = AgentFlowSpacing.s3u),
                    )
                }
            }
        }
    }
}

@Composable
private fun ModelOptionRow(
    label: String,
    value: String,
    icon: ImageVector,
    state: String,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { stateDescription = state }
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, style = MaterialTheme.typography.bodyMedium.copy(fontSize = AgentFlowTypeScale.uiSize), color = tokens.fg, modifier = Modifier.weight(1f))
        Text(value, style = MaterialTheme.typography.labelMedium.copy(fontSize = AgentFlowTypeScale.xs2Size), color = tokens.fg3, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (enabled) {
            Icon(icon, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
        }
    }
}

@Composable
private fun EffortChoices(
    selectedEffort: String?,
    efforts: List<String>,
    onSelect: (String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.pill)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s3u, bottom = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        (listOf<String?>(null) + efforts).forEach { choice ->
            val isSelected = if (choice == null) selectedEffort == null else selectedEffort.equals(choice, ignoreCase = true)
            Box(
                modifier = Modifier
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .clip(shape)
                    .selectable(selected = isSelected, role = Role.RadioButton, onClick = { onSelect(choice) }),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .heightIn(min = AgentFlowComponentSize.pillSm)
                        .clip(shape)
                        .background(if (isSelected) tokens.action else tokens.s3, shape)
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = formatEffortLabelKo(choice),
                        style = MaterialTheme.typography.labelLarge,
                        color = if (isSelected) tokens.actionInk else tokens.fg,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

@Composable
internal fun SpeedTierChoices(
    selectedTier: String?,
    tiers: List<ModelServiceTier>,
    onSelect: (String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = AgentFlowSpacing.s3u, end = AgentFlowSpacing.s3u, bottom = AgentFlowSpacing.s2u)
            .testTag("model-picker-speed-options"),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        val options = listOf<ModelServiceTier?>(null) + tiers
        options.forEach { tier ->
            val tierId = tier?.id?.trim()?.lowercase()
            val isSelected = if (tierId == null) {
                selectedTier.isNullOrBlank() || selectedTier.equals("standard", ignoreCase = true)
            } else {
                selectedTier.equals(tierId, ignoreCase = true)
            }
            val title = formatServiceTierLabelKo(tierId, tier?.label)
            val subtitle = tier?.description?.trim()?.takeIf { it.isNotEmpty() }
            val optionTag = "model-picker-speed-option-${tierId ?: "standard"}"
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = AgentFlowComponentSize.controlMd)
                    .clip(shape)
                    .background(if (isSelected) tokens.sel else Color.Transparent, shape)
                    .testTag(optionTag)
                    .selectable(
                        selected = isSelected,
                        role = Role.RadioButton,
                        onClick = { onSelect(tierId) },
                    )
                    .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                NaraRadioCircle(
                    selected = isSelected,
                    modifier = if (isSelected) Modifier.semantics { contentDescription = "선택됨" } else Modifier,
                )
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = title,
                        style = MaterialTheme.typography.bodyMedium.copy(fontSize = AgentFlowTypeScale.uiSize),
                        color = tokens.fg,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (subtitle != null) {
                        Text(
                            text = subtitle,
                            style = MaterialTheme.typography.labelMedium.copy(fontSize = AgentFlowTypeScale.xs2Size),
                            color = tokens.fg3,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}
