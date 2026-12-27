package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHost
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
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.AgentFlowSnackbar
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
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
import com.agentflow.mobile.core.model.ChatModelOption
import com.agentflow.mobile.core.model.ProviderDirectory
import kotlinx.coroutines.ensureActive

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
        "" -> "모델 기본 추론 강도를 사용합니다"
        "low" -> "빠른 응답에 집중합니다"
        "medium" -> "속도와 정확도의 균형을 맞춥니다"
        "high" -> "깊은 추론으로 정확도를 높입니다"
        "xhigh" -> "복잡한 문제에 더 오래 생각합니다"
        "max" -> "가장 높은 수준으로 추론합니다"
        else -> "선택한 추론 강도를 적용합니다"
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

internal fun resolveModelSelectionWithEffort(
    option: ChatModelOption,
    currentSelected: ChatModelOption?,
): ChatModelOption {
    if (option.efforts.isEmpty()) {
        return option.copy(effort = null, clearEffort = false)
    }
    val preserved = currentSelected
        ?.takeIf { it.accountId == option.accountId && it.model == option.model }
        ?.effort
        ?.takeIf { candidate -> option.efforts.any { it.equals(candidate, ignoreCase = true) } }
    if (preserved != null) {
        return option.withEffort(preserved)
    }
    val fallback = option.defaultEffort
        ?.takeIf { candidate -> option.efforts.any { it.equals(candidate, ignoreCase = true) } }
    return if (fallback != null) {
        option.withEffort(fallback)
    } else {
        option.copy(effort = null, clearEffort = false)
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
        it.accountId == selected.accountId && it.model == selected.model
    } ?: return selected
    val validEffort = selected.effort
        ?.takeIf { candidate -> matched.efforts.any { it.equals(candidate, ignoreCase = true) } }
    val shouldClear = validEffort == null && (selected.clearEffort || selected.effort != null)
    val reconciled = matched.copy(effort = validEffort, clearEffort = shouldClear)
    return reconciled.takeIf { it != selected }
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
) {
    val tokens = AgentFlowTokens.colors
    val providers = LocalProviderDirectory.current
    val host = LocalComposerUsage.current
    val cacheKey = listOf(host?.hostId, host?.baseUrl, host?.pairedAt, threadId)
    var open by remember(cacheKey) { mutableStateOf(false) }
    var effortSheetOpen by remember(cacheKey) { mutableStateOf(false) }
    var reloadNonce by remember(cacheKey) { mutableIntStateOf(0) }
    var result by remember(cacheKey) { mutableStateOf<Result<List<ChatModelOption>>?>(null) }
    val latestSelected by rememberUpdatedState(selected)
    val latestOnSelect by rememberUpdatedState(onSelect)
    val latestOnLoad by rememberUpdatedState(onLoad)
    val latestOnRefreshModels by rememberUpdatedState(onRefreshModels)
    val snackbar = remember(cacheKey) { SnackbarHostState() }
    val chipEnabled = enabled && threadId.isNotBlank()
    val labelText = selected?.label ?: currentModel?.takeIf { it.isNotBlank() } ?: "기본 모델"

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
        val actionLabel = if (!showEffort && !selected?.efforts.isNullOrEmpty()) {
            "모델 및 추론 강도 선택, ${formatEffortLabelKo(selected?.effort)}"
        } else {
            "모델 선택"
        }
        Row(
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ComposerPickerChip(
                label = displayLabel,
                accessibleLabel = labelText,
                actionLabel = actionLabel,
                enabled = chipEnabled,
                background = androidx.compose.ui.graphics.Color.Transparent,
                modifier = Modifier.weight(1f, fill = false),
                onClick = { open = true },
            )
            if (showEffort && selected != null && selected.efforts.isNotEmpty()) {
                ComposerPickerChip(
                    label = formatEffortLabelKo(selected.effort),
                    actionLabel = "추론 강도 선택",
                    enabled = chipEnabled,
                    background = tokens.s2,
                    highlighted = selected.effort != null,
                    onClick = { effortSheetOpen = true },
                )
            }
        }
    }

    if (open) {
        var refreshing by remember(cacheKey) { mutableStateOf(false) }
        var refreshNonce by remember(cacheKey) { mutableIntStateOf(0) }
        var loadEpoch by remember(cacheKey) { mutableIntStateOf(0) }
        var refreshRequest by remember(cacheKey) { mutableStateOf<Pair<List<String>, Map<String, String>>?>(null) }
        LaunchedEffect(cacheKey, reloadNonce) {
            val epoch = ++loadEpoch
            if (result?.isFailure == true) {
                result = null
            }
            val loaded = latestOnLoad(threadId)
            ensureActive()
            if (epoch != loadEpoch) return@LaunchedEffect
            result = loaded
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
                            result = reloaded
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
        AgentFlowModalBottomSheet(onDismissRequest = { open = false }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding(),
            ) {
                SheetHeaderBar(title = "모델 선택", onClose = { open = false })
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                val currentResult = result
                val choices = currentResult?.getOrNull().orEmpty()
                if (onRefreshModels != null) {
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
                    val refreshEnabled = enabled && !refreshing && refreshRequest == null && currentResult != null
                    if (refreshIds.isNotEmpty()) {
                        val refreshLabel = when {
                            refreshing -> "불러오는 중…"
                            refreshIds.size == 1 -> "${refreshNames.getValue(refreshIds.first())} 모델 다시 불러오기"
                            else -> "모든 모델 다시 불러오기"
                        }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = AgentFlowComponentSize.composerButton)
                                .testTag("model-picker-refresh-all")
                                .clickable(enabled = refreshEnabled, role = Role.Button) {
                                    if (refreshing || refreshRequest != null) return@clickable
                                    refreshing = true
                                    refreshRequest = refreshIds to refreshNames
                                    refreshNonce += 1
                                }
                                .padding(horizontal = AgentFlowSpacing.s4u, vertical = AgentFlowSpacing.s2u),
                            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (refreshing) {
                                CircularProgressIndicator(Modifier.size(AgentFlowComponentSize.iconMd), strokeWidth = AgentFlowBorder.thick, color = tokens.fg2)
                            } else {
                                Icon(DsIcons.Retry, contentDescription = null, tint = if (refreshEnabled) tokens.fg2 else tokens.fg4, modifier = Modifier.size(AgentFlowComponentSize.iconMd))
                            }
                            Text(refreshLabel, style = MaterialTheme.typography.labelLarge, color = if (refreshEnabled) tokens.fg2 else tokens.fg4, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                        HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                    }
                }
                val groupedChoices = remember(choices, providers) { groupModelsByProvider(choices, providers) }
                val activeOption = remember(selected, choices) {
                    if (selected == null) {
                        null
                    } else {
                        choices.firstOrNull {
                            it.accountId == selected.accountId && it.model == selected.model
                        }?.let { matched ->
                            val validEffort = selected.effort?.takeIf { candidate ->
                                matched.efforts.any { it.equals(candidate, ignoreCase = true) }
                            }
                            matched.copy(effort = validEffort, clearEffort = selected.clearEffort)
                        } ?: selected
                    }
                }
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = AgentFlowModelPickerMetrics.modelListMaxHeight)
                        .sheetScrollBarrier(),
                    contentPadding = PaddingValues(
                        start = AgentFlowSpacing.s4u,
                        end = AgentFlowSpacing.s4u,
                        top = AgentFlowSpacing.s3u,
                        bottom = AgentFlowSpacing.s6u,
                    ),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                ) {
                    if (activeOption != null && activeOption.efforts.isNotEmpty()) {
                        item(key = "effort-selector") {
                            EffortSelectorSection(
                                selectedEffort = activeOption.effort,
                                efforts = activeOption.efforts,
                                onSelectEffort = { nextEffort ->
                                    onSelect(activeOption.withEffort(nextEffort))
                                },
                            )
                        }
                    }

                    item(key = "default-model") {
                        ModelOptionCard(
                            title = "기본 모델",
                            caption = currentModel?.takeIf { it.isNotBlank() }?.let { "호스트 기본 설정 ($it)" }
                                ?: "호스트 기본 모델 사용",
                            isSelected = selected == null,
                            onClick = {
                                onSelect(null)
                                open = false
                            },
                        )
                    }

                    when {
                        currentResult == null -> {
                            item(key = "loading") {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(vertical = AgentFlowSpacing.s3u, horizontal = AgentFlowSpacing.s1u),
                                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2_5u),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                                        strokeWidth = AgentFlowBorder.thick,
                                        color = tokens.ember,
                                    )
                                    Text(
                                        text = "모델 목록을 불러오는 중…",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = tokens.fg3,
                                    )
                                }
                            }
                        }
                        currentResult.isFailure -> {
                            item(key = "error") {
                                Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
                                    NoticeBox(
                                        title = "모델 목록을 불러오지 못했습니다",
                                        body = currentResult.exceptionOrNull()?.message.orEmpty(),
                                        tone = NoticeTone.DANGER,
                                    )
                                    val retryEnabled = enabled && !refreshing && refreshRequest == null
                                    Text(
                                        text = "다시 시도",
                                        style = MaterialTheme.typography.labelLarge,
                                        color = if (retryEnabled) tokens.ember else tokens.fg3,
                                        modifier = Modifier
                                            .clip(RoundedCornerShape(AgentFlowRadius.md))
                                            .clickable(enabled = retryEnabled, role = Role.Button) { reloadNonce += 1 }
                                            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1_5u),
                                    )
                                }
                            }
                        }
                        choices.isEmpty() -> {
                            item(key = "empty") {
                                Text(
                                    text = "선택할 수 있는 구독 모델이 없습니다",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg3,
                                    modifier = Modifier.padding(horizontal = AgentFlowSpacing.s1u, vertical = AgentFlowSpacing.s1_5u),
                                )
                            }
                        }
                        else -> {
                            groupedChoices.forEach { (provider, providerModels) ->
                                val groupTitle = formatProviderDisplayName(
                                    provider = provider,
                                    providerLabel = providerModels.firstOrNull()?.providerLabel,
                                    providers = providers,
                                )
                                item(key = "header-$provider") {
                                    ProviderSectionHeader(
                                        title = groupTitle,
                                        count = providerModels.size,
                                    )
                                }
                                items(
                                    items = providerModels,
                                    key = { "${it.accountId}:${it.model}" },
                                ) { option ->
                                    val isSelected = selected?.accountId == option.accountId &&
                                        selected?.model == option.model
                                    val providerName = formatProviderDisplayName(
                                        provider = option.provider,
                                        providerLabel = option.providerLabel,
                                        providers = providers,
                                    )
                                    val caption = when {
                                        isSelected && !selected?.effort.isNullOrBlank() ->
                                            "$providerName · 추론 강도: ${formatEffortLabelKo(selected?.effort)}"
                                        option.efforts.isNotEmpty() ->
                                            "$providerName · 추론 강도 선택 가능"
                                        else -> providerName
                                    }
                                    ModelOptionCard(
                                        title = option.label,
                                        caption = caption,
                                        isSelected = isSelected,
                                        onClick = {
                                            onSelect(resolveModelSelectionWithEffort(option, selected))
                                            open = false
                                        },
                                    )
                                }
                            }
                        }
                    }
                }
                SnackbarHost(snackbar) { AgentFlowSnackbar(it) }
            }
        }
    }

    if (effortSheetOpen && selected != null && selected.efforts.isNotEmpty()) {
        AgentFlowModalBottomSheet(onDismissRequest = { effortSheetOpen = false }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding(),
            ) {
                SheetHeaderBar(title = "추론 강도", onClose = { effortSheetOpen = false })
                HorizontalDivider(thickness = AgentFlowBorder.hairline, color = tokens.line)
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = AgentFlowModelPickerMetrics.effortListMaxHeight)
                        .sheetScrollBarrier(),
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
                            onClick = {
                                onSelect(selected.withEffort(null))
                                effortSheetOpen = false
                            },
                        )
                    }
                    items(items = selected.efforts, key = { it }) { effort ->
                        val isSelected = selected.effort.equals(effort, ignoreCase = true)
                        ModelOptionCard(
                            title = formatEffortLabelKo(effort),
                            caption = formatEffortCaptionKo(effort),
                            isSelected = isSelected,
                            selectionRole = Role.RadioButton,
                            onClick = {
                                onSelect(selected.withEffort(effort))
                                effortSheetOpen = false
                            },
                        )
                    }
                }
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
private fun ProviderSectionHeader(
    title: String,
    count: Int,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = AgentFlowSpacing.s2u, bottom = AgentFlowSpacing.s0_5u, start = AgentFlowSpacing.s1u, end = AgentFlowSpacing.s1u),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
            color = tokens.fg3,
        )
        Text(
            text = "${count}개",
            style = MaterialTheme.typography.labelMedium,
            color = tokens.fg4,
        )
    }
}

@Composable
private fun EffortSelectorSection(
    selectedEffort: String?,
    efforts: List<String>,
    onSelectEffort: (String?) -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val cardShape = RoundedCornerShape(AgentFlowRadius.lg)
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(cardShape)
            .background(tokens.s1, cardShape)
            .border(AgentFlowBorder.hairline, tokens.line, cardShape)
            .padding(horizontal = AgentFlowSpacing.s3_5u, vertical = AgentFlowSpacing.s3u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Text(
            text = "추론 강도",
            style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.SemiBold),
            color = tokens.fg2,
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val allChoices: List<String?> = listOf(null) + efforts
            allChoices.forEach { choice ->
                val isSelected = if (choice == null) {
                    selectedEffort == null
                } else {
                    selectedEffort.equals(choice, ignoreCase = true)
                }
                Box(
                    modifier = Modifier
                        .heightIn(min = AgentFlowLegacySpacing.dp44)
                        .clip(pillShape)
                        .selectable(
                            selected = isSelected,
                            role = Role.RadioButton,
                            onClick = { onSelectEffort(choice) },
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Box(
                        modifier = Modifier
                            .heightIn(min = AgentFlowComponentSize.pillSm)
                            .clip(pillShape)
                            .background(if (isSelected) tokens.action else tokens.s2, pillShape)
                            .border(
                                AgentFlowBorder.hairline,
                                if (isSelected) tokens.action else tokens.line2,
                                pillShape,
                            )
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = formatEffortLabelKo(choice),
                            style = MaterialTheme.typography.labelLarge,
                            color = if (isSelected) tokens.actionInk else tokens.fg2,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
        }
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
            .background(if (isSelected) tokens.s2 else tokens.s1, cardShape)
            .border(
                width = AgentFlowBorder.hairline,
                color = if (isSelected) tokens.edge else tokens.line,
                shape = cardShape,
            )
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
