package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

internal enum class ProjectDrawer { MENU, RECENT }

@Composable
internal fun ProjectListHeader(
    onOpenDrawer: (ProjectDrawer) -> Unit,
    modifier: Modifier = Modifier,
    query: String = "",
    onQueryChange: (String) -> Unit = {},
    onSearch: (() -> Unit)? = null,
    onAdd: (() -> Unit)? = null,
    addEnabled: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    val focusManager = LocalFocusManager.current
    var searchFocused by remember { mutableStateOf(false) }
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    Row(
        modifier = modifier
            .testTag("agentflow-top-bar")
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .padding(horizontal = AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        FloatingDrawerButton(
            onClick = { onOpenDrawer(ProjectDrawer.MENU) },
            modifier = Modifier.testTag("project-drawer-button"),
        )
        Row(
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 44.dp)
                .clip(pillShape)
                .background(if (searchFocused) tokens.s2 else tokens.s1, pillShape)
                .padding(horizontal = AgentFlowSpacing.s3u),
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
                        text = "프로젝트 검색",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                    )
                }
                BasicTextField(
                    value = query,
                    onValueChange = onQueryChange,
                    singleLine = true,
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.fg),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(
                        onSearch = {
                            focusManager.clearFocus()
                            onSearch?.invoke()
                        },
                    ),
                    modifier = Modifier
                        .fillMaxWidth()
                        .onFocusChanged { searchFocused = it.isFocused }
                        .semantics { contentDescription = "프로젝트 검색" }
                        .testTag("project-header-search-input"),
                )
            }
            if (query.isNotEmpty()) {
                Box(
                    modifier = Modifier
                        .size(AgentFlowSpacing.s6u)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClickLabel = "검색어 지우기") { onQueryChange("") },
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
        if (onAdd != null) {
            IconButton(
                onClick = onAdd,
                enabled = addEnabled,
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .testTag("project-header-add-button"),
            ) {
                Icon(
                    imageVector = DsIcons.Plus,
                    contentDescription = "프로젝트 추가",
                    tint = if (addEnabled) tokens.fg2 else tokens.fg4,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
        }
    }
}

@Composable
internal fun ProjectDetailHeader(
    title: String,
    backLabel: String?,
    onBack: (() -> Unit)?,
    onSearch: () -> Unit,
    onAllWork: () -> Unit,
    showAllWork: Boolean = true,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by remember { mutableStateOf(false) }
    val customBackDescription = backLabel?.takeIf { onBack != null && it != "뒤로" }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(end = AgentFlowSpacing.s2u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (customBackDescription != null && onBack != null) {
            val backSource = remember { MutableInteractionSource() }
            val backFocused by backSource.collectIsFocusedAsState()
            IconButton(
                onClick = onBack,
                interactionSource = backSource,
                modifier = Modifier
                    .padding(start = AgentFlowSpacing.s2u)
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusBorder(backFocused, RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(
                    imageVector = DsIcons.Back,
                    contentDescription = customBackDescription,
                    tint = tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
        }
        NaraHead(
            title = title,
            onBack = if (customBackDescription == null) onBack else null,
            modifier = Modifier.weight(1f),
        )
        Box {
            val toolsSource = remember { MutableInteractionSource() }
            val toolsFocused by toolsSource.collectIsFocusedAsState()
            IconButton(
                onClick = { expanded = true },
                interactionSource = toolsSource,
                modifier = Modifier
                    .size(NaraTouchMetrics.touchTarget)
                    .naraFocusBorder(toolsFocused, RoundedCornerShape(AgentFlowRadius.md)),
            ) {
                Icon(
                    imageVector = DsIcons.Dots,
                    contentDescription = "프로젝트 도구",
                    tint = tokens.fg2,
                    modifier = Modifier.size(AgentFlowComponentSize.iconLg),
                )
            }
            DropdownMenu(
                expanded = expanded,
                onDismissRequest = { expanded = false },
                containerColor = tokens.sheetBg,
            ) {
                DropdownMenuItem(
                    text = { Text("전체 대화 검색", color = tokens.fg) },
                    onClick = {
                        expanded = false
                        onSearch()
                    },
                )
                if (showAllWork) {
                    DropdownMenuItem(
                        text = { Text("전체 작업 · PR", color = tokens.fg) },
                        onClick = {
                            expanded = false
                            onAllWork()
                        },
                    )
                }
            }
        }
    }
}
