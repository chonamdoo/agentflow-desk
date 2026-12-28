package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.RegisteredProject

@Composable
internal fun SearchInput(
    label: String,
    query: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    onSearch: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    OutlinedTextField(
        value = query,
        onValueChange = onChange,
        placeholder = { Text(label, color = tokens.fg3, modifier = Modifier.clearAndSetSemantics {}) },
        leadingIcon = {
            Icon(
                imageVector = Icons.Outlined.Search,
                contentDescription = null,
                tint = tokens.fg3,
                modifier = Modifier.size(AgentFlowComponentSize.iconLg),
            )
        },
        singleLine = true,
        shape = RoundedCornerShape(AgentFlowRadius.lg),
        colors = OutlinedTextFieldDefaults.colors(
            focusedContainerColor = tokens.s1,
            unfocusedContainerColor = tokens.s1,
            focusedBorderColor = tokens.ring,
            unfocusedBorderColor = tokens.line,
            focusedTextColor = tokens.fg,
            unfocusedTextColor = tokens.fg,
            focusedPlaceholderColor = tokens.fg3,
            unfocusedPlaceholderColor = tokens.fg3,
            cursorColor = tokens.ring,
        ),
        trailingIcon = if (query.isEmpty()) null else ({
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .sizeIn(
                        minWidth = NaraTouchMetrics.touchTarget,
                        minHeight = NaraTouchMetrics.touchTarget,
                    )
                    .semantics(mergeDescendants = true) {
                        contentDescription = "검색어 지우기"
                        role = Role.Button
                    }
                    .clickable(onClickLabel = "검색어 지우기") { onChange("") }
                    .padding(horizontal = AgentFlowSpacing.s2u),
            ) {
                Text(
                    text = "지우기",
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg2,
                )
            }
        }),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { onSearch?.invoke() ?: defaultKeyboardAction(ImeAction.Search) }),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .semantics { contentDescription = label },
    )
}

internal fun disambiguatedProjectLabels(projects: List<RegisteredProject>): Map<String, String> {
    val counts = projects.groupingBy { it.name }.eachCount()
    return projects.associate { project ->
        val label = if (counts[project.name] == 1) project.name else "${project.name} · ${project.projectId}"
        project.projectId to label
    }
}

@Composable
internal fun ProjectTargetList(
    projects: List<RegisteredProject>,
    selectedId: String?,
    onSelect: (String?) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    permissionNote: String? = null,
) {
    val tokens = AgentFlowTokens.colors
    var query by rememberSaveable { mutableStateOf("") }
    val term = query.trim()
    val matches = remember(projects, term) {
        if (term.isEmpty()) projects else projects.filter { it.name.contains(term, ignoreCase = true) }
    }
    val projectLabels = remember(projects) { disambiguatedProjectLabels(projects) }
    val listState = rememberLazyListState()
    LaunchedEffect(term) { listState.scrollToItem(0) }
    Column(
        modifier = modifier.fillMaxWidth().imePadding().padding(horizontal = AgentFlowSpacing.s4u).onPreviewKeyEvent {
            if (it.key == Key.Escape && it.type == KeyEventType.KeyUp) {
                onDismiss()
                true
            } else {
                false
            }
        },
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                "받는 곳",
                Modifier.weight(1f).semantics { heading() },
                color = tokens.fg,
                style = MaterialTheme.typography.titleLarge,
            )
            TextButton(onDismiss) { Text("닫기", color = tokens.fg2) }
        }
        if (permissionNote != null) {
            Text(
                text = permissionNote,
                style = MaterialTheme.typography.bodySmall,
                color = tokens.fg2,
                modifier = Modifier.testTag("project-target-permission"),
            )
        }
        SearchInput("프로젝트 검색", query, { query = it }, Modifier.testTag("project-target-query")) {
            if (term.isNotEmpty()) matches.singleOrNull()?.let { onSelect(it.projectId) }
        }
        Text(
            when {
                projects.isEmpty() -> "연결된 프로젝트가 아직 없어요"
                term.isEmpty() -> "프로젝트 ${projects.size}개"
                matches.isEmpty() -> "검색 결과가 없습니다"
                else -> "검색 결과 ${matches.size}개"
            },
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        LazyColumn(Modifier.weight(1f).testTag("project-target-list"), state = listState) {
            if (term.isEmpty()) item(key = "home") {
                val reset = if (selectedId == null) Modifier else Modifier.testTag("home-project-target-clear")
                TargetRow("전체 대화", selectedId == null, reset) { onSelect(null) }
            }
            items(matches, key = { "project:${it.projectId}" }) { project ->
                val name = projectLabels[project.projectId] ?: project.name
                TargetRow(name, project.projectId == selectedId) { onSelect(project.projectId) }
            }
        }
    }
}

@Composable
private fun TargetRow(name: String, selected: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = NaraTouchMetrics.touchTarget)
            .clip(shape)
            .background(if (selected) tokens.sel else tokens.bg.copy(alpha = 0f), shape)
            .naraFocusBorder(focused, shape)
            .selectable(
                selected = selected,
                interactionSource = interactionSource,
                indication = null,
                role = Role.RadioButton,
                onClick = onClick,
            )
            .padding(horizontal = AgentFlowSpacing.s2u, vertical = AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(name, Modifier.weight(1f), color = if (selected) tokens.fg else tokens.fg2)
        if (selected) Text("선택됨", color = tokens.fg2, style = MaterialTheme.typography.labelMedium)
    }
}
