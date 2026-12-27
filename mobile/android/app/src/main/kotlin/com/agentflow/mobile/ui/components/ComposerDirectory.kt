package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComposerMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ComposerDirectoryItem
import com.agentflow.mobile.core.model.ComposerDirectoryTarget

internal data class ComposerDirectorySource(
    val hostId: String,
    val baseUrl: String,
    val pairedAt: Long,
    val cached: (ComposerDirectoryTarget, Boolean, String?) -> List<ComposerDirectoryItem>? = { _, _, _ -> null },
    val read: suspend (ComposerDirectoryTarget, Boolean, String?) -> Result<List<ComposerDirectoryItem>>,
)

internal val LocalComposerDirectory = compositionLocalOf<ComposerDirectorySource?> { null }

internal fun ComposerDirectorySource.isValidSource(): Boolean =
    hostId.isNotBlank() && baseUrl.isNotBlank()

@Composable
internal fun ComposerDirectorySuggestionsPanel(
    query: ComposerDirectoryQuery,
    state: ComposerDirectoryState,
    enabled: Boolean,
    onSelect: (ComposerDirectoryItem) -> Unit,
    onRetry: () -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val panelShape = RoundedCornerShape(AgentFlowRadius.lg)
    val matches = remember(state.items, query) {
        state.items.filter { query.matches(it) }
    }
    val headingText = when {
        !query.isSkill -> "파일"
        query is ComposerDirectoryQuery.Skill && query.explicitSkillPrefix -> "스킬"
        matches.any { !it.isSkill } -> "명령 · 스킬"
        else -> "스킬"
    }
    val emptyText = when {
        !query.isSkill -> "일치하는 파일이 없습니다."
        query is ComposerDirectoryQuery.Skill && query.explicitSkillPrefix -> "일치하는 스킬이 없습니다."
        else -> "일치하는 명령이나 스킬이 없습니다."
    }
    Column(
        modifier = modifier
            .widthIn(max = AgentFlowComponentSize.composerMaxWidth)
            .fillMaxWidth()
            .testTag("composer-directory-panel")
            .clip(panelShape)
            .background(tokens.mobileSurface, panelShape)
            .border(AgentFlowBorder.hairline, tokens.line2, panelShape)
            .padding(AgentFlowSpacing.s2u),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = headingText,
                modifier = Modifier
                    .weight(1f)
                    .padding(start = AgentFlowSpacing.s1u)
                    .semantics { heading() },
                style = MaterialTheme.typography.labelMedium,
                color = tokens.fg2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val dismissInteraction = remember { MutableInteractionSource() }
            val dismissFocused by dismissInteraction.collectIsFocusedAsState()
            val dismissShape = RoundedCornerShape(AgentFlowRadius.md)
            Box(
                modifier = Modifier
                    .size(AgentFlowComponentSize.controlMd)
                    .testTag("composer-directory-dismiss")
                    .clip(dismissShape)
                    .then(
                        if (dismissFocused) {
                            Modifier.border(AgentFlowBorder.focus, tokens.ring, dismissShape)
                        } else {
                            Modifier
                        },
                    )
                    .clickable(
                        interactionSource = dismissInteraction,
                        indication = null,
                        role = Role.Button,
                        onClickLabel = "후보 닫기",
                        onClick = onDismiss,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Icons.Rounded.Close,
                    contentDescription = "후보 닫기",
                    tint = tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconMd),
                )
            }
        }
        when {
            (state.isLoading || (!state.hasLoaded && !state.hasError)) && matches.isEmpty() -> {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u)
                        .testTag("composer-directory-loading"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(AgentFlowSpacing.s4u),
                        strokeWidth = AgentFlowBorder.thick,
                        color = tokens.ring,
                    )
                    Text(
                        text = "목록을 불러오는 중",
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            state.hasError -> {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s1u)
                        .testTag("composer-directory-error"),
                    horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "목록을 불러오지 못했습니다.",
                        modifier = Modifier.weight(1f),
                        style = MaterialTheme.typography.bodySmall,
                        color = tokens.fg2,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val retryInteraction = remember { MutableInteractionSource() }
                    val retryFocused by retryInteraction.collectIsFocusedAsState()
                    val retryShape = RoundedCornerShape(AgentFlowRadius.md)
                    Box(
                        modifier = Modifier
                            .heightIn(min = AgentFlowComponentSize.controlMd)
                            .testTag("composer-directory-retry")
                            .clip(retryShape)
                            .background(tokens.s2, retryShape)
                            .then(
                                if (retryFocused) {
                                    Modifier.border(AgentFlowBorder.focus, tokens.ring, retryShape)
                                } else {
                                    Modifier.border(AgentFlowBorder.hairline, tokens.line, retryShape)
                                },
                            )
                            .clickable(
                                enabled = enabled,
                                interactionSource = retryInteraction,
                                indication = null,
                                role = Role.Button,
                                onClickLabel = "다시 시도",
                                onClick = onRetry,
                            )
                            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1u),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = "다시 시도",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            matches.isEmpty() -> {
                Text(
                    text = emptyText,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2u)
                        .testTag("composer-directory-empty"),
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg2,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            else -> {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = AgentFlowComposerMetrics.directoryMaxHeight)
                        .testTag("composer-directory-list"),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                ) {
                    items(matches, key = { it.stableKey }) { item ->
                        ComposerDirectorySuggestionRow(
                            item = item,
                            isSlashEntry = query.isSkill,
                            enabled = enabled,
                            onClick = { onSelect(item) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ComposerDirectorySuggestionRow(
    item: ComposerDirectoryItem,
    isSlashEntry: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val rowShape = RoundedCornerShape(AgentFlowRadius.md)
    val badgeShape = RoundedCornerShape(AgentFlowRadius.sm)
    val testTagValue = when {
        isSlashEntry && !item.isSkill -> "composer-directory-item-cmd-${item.name}"
        else -> "composer-directory-item-${item.name}"
    }
    val clickLabel = when {
        !isSlashEntry -> "파일 삽입"
        item.isSkill -> "스킬 삽입"
        else -> "명령 삽입"
    }
    val primaryLabel = if (isSlashEntry && item.isSkill) {
        "/skill:${item.name}"
    } else if (isSlashEntry) {
        "/${item.name}"
    } else {
        item.name
    }
    val secondaryText = buildString {
        if (item.description.isNotBlank()) {
            append(item.description)
        }
        if (!item.argumentHint.isNullOrBlank()) {
            if (isNotEmpty()) append(" · ")
            append(item.argumentHint)
        }
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AgentFlowComponentSize.controlMd)
            .testTag(testTagValue)
            .clip(rowShape)
            .background(tokens.s2, rowShape)
            .border(
                width = if (focused) AgentFlowBorder.focus else AgentFlowBorder.hairline,
                color = if (focused) tokens.ring else tokens.line,
                shape = rowShape,
            )
            .clickable(
                enabled = enabled,
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = clickLabel,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s2_5u, vertical = AgentFlowSpacing.s1_5u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (!isSlashEntry) {
            Text(
                text = "@",
                style = MaterialTheme.typography.labelLarge,
                color = tokens.fg2,
                maxLines = 1,
            )
        }
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = primaryLabel,
                    modifier = Modifier.weight(1f),
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (enabled) tokens.fg else tokens.fg4,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (isSlashEntry) {
                    Text(
                        text = if (item.isSkill) "스킬" else "명령",
                        style = MaterialTheme.typography.labelSmall,
                        color = tokens.fg2,
                        maxLines = 1,
                        modifier = Modifier
                            .clip(badgeShape)
                            .background(tokens.mobileSurface, badgeShape)
                            .padding(horizontal = AgentFlowSpacing.s1_5u, vertical = AgentFlowSpacing.s0_5u),
                    )
                }
            }
            if (secondaryText.isNotBlank()) {
                Text(
                    text = secondaryText,
                    style = MaterialTheme.typography.bodySmall,
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}
