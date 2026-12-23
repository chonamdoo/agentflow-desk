package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.clickable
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
import androidx.compose.material3.ExperimentalMaterial3Api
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
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.RegisteredProject
import com.agentflow.mobile.navigation.WAITS_FOR_SEND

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
                modifier = Modifier.size(18.dp),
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
                    .sizeIn(minWidth = 48.dp, minHeight = 48.dp)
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
                    color = tokens.accent,
                )
            }
        }),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { onSearch?.invoke() ?: defaultKeyboardAction(ImeAction.Search) }),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .semantics { contentDescription = label },
    )
}

internal const val ALL_PROJECTS_CHAT = "전체 프로젝트"
internal const val ALL_PROJECTS_CHAT_DETAIL = "총괄에게 요청"

@Composable
internal fun ProjectTargetList(
    projects: List<RegisteredProject>,
    selectedId: String?,
    onSelect: (String?) -> Unit,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    title: String = "프로젝트 바꾸기",
    allProjectsLabel: String? = null,
    allProjectsDetail: String? = null,
    allSelected: Boolean = selectedId == null,
    waits: (String?) -> Boolean = { false },
) {
    val tokens = AgentFlowTokens.colors
    var query by rememberSaveable { mutableStateOf("") }
    val term = query.trim()
    val matches = remember(projects, term) {
        if (term.isEmpty()) projects else projects.filter { it.name.contains(term, ignoreCase = true) }
    }
    val duplicates = remember(projects) { projects.groupingBy { it.name }.eachCount() }
    val listState = rememberLazyListState()
    LaunchedEffect(term) { listState.scrollToItem(0) }
    Column(
        modifier = modifier.fillMaxWidth().imePadding().padding(horizontal = AgentFlowSpacing.s4u).onPreviewKeyEvent {
            if (it.key == Key.Escape && it.type == KeyEventType.KeyUp) {
                onDismiss()
                true
            } else false
        },
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(title, Modifier.weight(1f).semantics { heading() }, color = tokens.fg, style = MaterialTheme.typography.titleLarge)
            TextButton(onDismiss) { Text("닫기") }
        }
        SearchInput("프로젝트 검색", query, { query = it }, Modifier.testTag("project-target-query")) {
            if (term.isNotEmpty()) matches.singleOrNull()?.takeUnless { waits(it.projectId) }?.let { onSelect(it.projectId) }
        }
        if (matches.any { waits(it.projectId) } || (allProjectsLabel != null && waits(null))) {
            Text(WAITS_FOR_SEND, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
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
            if (term.isEmpty() && allProjectsLabel != null) item(key = "all") {
                TargetRow(
                    allProjectsLabel,
                    allProjectsDetail,
                    allSelected,
                    Modifier.testTag("project-target-all"),
                    enabled = !waits(null),
                ) { onSelect(null) }
            }
            items(matches, key = { "project:${it.projectId}" }) { project ->
                val name = if (duplicates[project.name] == 1) project.name else "${project.name} · ${project.projectId}"
                val selected = project.projectId == selectedId
                TargetRow(
                    name = name,
                    detail = if (selected) "현재 프로젝트" else "대화 ${project.activeProjectSessions().size}개",
                    selected = selected,
                    enabled = !waits(project.projectId),
                ) { onSelect(project.projectId) }
            }
        }
    }
}

@Composable
private fun TargetRow(
    name: String,
    detail: String?,
    selected: Boolean,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier.fillMaxWidth().heightIn(min = 48.dp).selectable(selected, enabled = enabled, role = Role.RadioButton, onClick = onClick)
            .padding(vertical = AgentFlowSpacing.s2_5u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(name, color = if (!enabled) tokens.fg3 else if (selected) tokens.action else tokens.fg)
            if (detail != null) Text(detail, color = tokens.fg2, style = MaterialTheme.typography.labelMedium)
        }
        if (selected) Icon(DsIcons.Check, null, Modifier.size(AgentFlowComponentSize.iconSm), tint = tokens.action)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ProjectSwitchSheet(
    projects: List<RegisteredProject>,
    selectedId: String?,
    onSelect: (String?) -> Unit,
    onDismiss: () -> Unit,
    allSelected: Boolean = selectedId == null,
    waits: (String?) -> Boolean = { false },
) {
    AgentFlowModalBottomSheet(onDismissRequest = onDismiss, dragHandle = null) {
        ProjectTargetList(
            projects = projects,
            selectedId = selectedId,
            onSelect = onSelect,
            onDismiss = onDismiss,
            allProjectsLabel = ALL_PROJECTS_CHAT,
            allProjectsDetail = ALL_PROJECTS_CHAT_DETAIL,
            allSelected = allSelected,
            waits = waits,
        )
    }
}
