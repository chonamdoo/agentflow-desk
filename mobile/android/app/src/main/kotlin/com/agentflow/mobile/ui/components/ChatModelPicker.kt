package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.sheetScrollBarrier
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption

internal fun formatProviderDisplayName(provider: String, providerLabel: String? = null): String {
    val fromServer = providerLabel?.trim()?.takeIf { it.isNotEmpty() }
    if (fromServer != null) {
        return fromServer
    }
    return when (provider.trim().lowercase()) {
        "claude", "claude-code" -> "Claude"
        "codex" -> "Codex"
        "agy", "antigravity" -> "Antigravity"
        else -> provider.trim().ifEmpty { "기타" }
    }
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
): List<Pair<String, List<ChatModelOption>>> {
    val providerOrder = mapOf("claude" to 0, "codex" to 1, "agy" to 2)
    return models
        .groupBy { it.provider.trim().lowercase() }
        .entries
        .sortedWith(
            compareBy<Map.Entry<String, List<ChatModelOption>>> {
                providerOrder[it.key] ?: Int.MAX_VALUE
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
) {
    val tokens = AgentFlowTokens.colors
    var open by remember(threadId) { mutableStateOf(false) }
    var effortSheetOpen by remember(threadId) { mutableStateOf(false) }
    var reloadNonce by remember(threadId) { mutableIntStateOf(0) }
    val chipEnabled = enabled && threadId.isNotBlank()
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val labelText = selected?.label ?: currentModel?.takeIf { it.isNotBlank() } ?: "기본 모델"

    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .weight(1f, fill = false)
                .heightIn(min = 44.dp)
                .clip(pillShape)
                .then(
                    if (chipEnabled) {
                        Modifier.clickable(
                            role = Role.Button,
                            onClickLabel = "모델 선택",
                            onClick = { open = true },
                        )
                    } else {
                        Modifier
                    },
                ),
            contentAlignment = Alignment.CenterStart,
        ) {
            Row(
                modifier = Modifier
                    .heightIn(min = 34.dp)
                    .clip(pillShape)
                    .background(tokens.sunk, pillShape)
                    .border(1.dp, if (chipEnabled) tokens.line2 else tokens.line, pillShape)
                    .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1_5u),
                horizontalArrangement = Arrangement.spacedBy(5.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = labelText,
                    style = MaterialTheme.typography.labelLarge,
                    color = if (chipEnabled) tokens.fg2 else tokens.fg4,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                Icon(
                    imageVector = DsIcons.ChevronDown,
                    contentDescription = null,
                    tint = if (chipEnabled) tokens.fg3 else tokens.fg4,
                    modifier = Modifier.size(14.dp),
                )
            }
        }

        if (selected != null && selected.efforts.isNotEmpty()) {
            val effortLabel = formatEffortLabelKo(selected.effort)
            Box(
                modifier = Modifier
                    .heightIn(min = 44.dp)
                    .clip(pillShape)
                    .then(
                        if (chipEnabled) {
                            Modifier.clickable(
                                role = Role.Button,
                                onClickLabel = "추론 강도 선택",
                                onClick = { effortSheetOpen = true },
                            )
                        } else {
                            Modifier
                        },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Row(
                    modifier = Modifier
                        .heightIn(min = 34.dp)
                        .clip(pillShape)
                        .background(tokens.s2, pillShape)
                        .border(
                            1.dp,
                            if (chipEnabled && selected.effort != null) {
                                tokens.ember.copy(alpha = 0.55f)
                            } else if (chipEnabled) {
                                tokens.line2
                            } else {
                                tokens.line
                            },
                            pillShape,
                        )
                        .padding(horizontal = 10.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = effortLabel,
                        style = MaterialTheme.typography.labelLarge,
                        color = if (chipEnabled) tokens.fg2 else tokens.fg4,
                        maxLines = 1,
                        softWrap = false,
                    )
                    Icon(
                        imageVector = DsIcons.ChevronDown,
                        contentDescription = null,
                        tint = if (chipEnabled) tokens.fg3 else tokens.fg4,
                        modifier = Modifier.size(12.dp),
                    )
                }
            }
        }
    }

    if (open) {
        var result by remember(threadId) { mutableStateOf<Result<List<ChatModelOption>>?>(null) }
        LaunchedEffect(threadId, reloadNonce) {
            result = null
            val loaded = onLoad(threadId)
            result = loaded
            val choices = loaded.getOrNull()
            if (choices != null) {
                reconcileSelectedModelWithCatalog(selected, choices)?.let(onSelect)
            }
        }
        AgentFlowModalBottomSheet(onDismissRequest = { open = false }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding(),
            ) {
                SheetHeaderBar(title = "모델 선택", onClose = { open = false })
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                val currentResult = result
                val choices = currentResult?.getOrNull().orEmpty()
                val groupedChoices = remember(choices) { groupModelsByProvider(choices) }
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
                        .heightIn(max = 460.dp)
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
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(16.dp),
                                        strokeWidth = 2.dp,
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
                                    Text(
                                        text = "다시 시도",
                                        style = MaterialTheme.typography.labelLarge,
                                        color = tokens.ember,
                                        modifier = Modifier
                                            .clip(RoundedCornerShape(AgentFlowRadius.md))
                                            .clickable(role = Role.Button) { reloadNonce += 1 }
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
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 380.dp)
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
private fun SheetHeaderBar(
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
                modifier = Modifier.size(18.dp),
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
            .border(1.dp, tokens.line, cardShape)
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
                        .heightIn(min = 44.dp)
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
                            .heightIn(min = 34.dp)
                            .clip(pillShape)
                            .background(if (isSelected) tokens.action else tokens.s2, pillShape)
                            .border(
                                1.dp,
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
            .heightIn(min = 54.dp)
            .clip(cardShape)
            .background(if (isSelected) tokens.s2 else tokens.s1, cardShape)
            .border(
                width = 1.dp,
                color = if (isSelected) tokens.ember.copy(alpha = 0.55f) else tokens.line,
                shape = cardShape,
            )
            .selectable(
                selected = isSelected,
                role = selectionRole,
                onClick = onClick,
            )
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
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
                modifier = Modifier.size(18.dp),
            )
        }
    }
}
