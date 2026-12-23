package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ProjectSessionMessage
import com.agentflow.mobile.core.model.SessionWorkRow
import com.agentflow.mobile.domain.mvi.HomeChatMessage

@Composable
internal fun SessionWorkMessage(message: ProjectSessionMessage, content: @Composable () -> Unit) =
    SessionWorkBlock(message.work, message.content.isNotBlank(), content)

@Composable
internal fun SessionWorkMessage(message: HomeChatMessage, content: @Composable () -> Unit) =
    SessionWorkBlock(message.work, message.hasProse, content)

@Composable
private fun SessionWorkBlock(work: List<SessionWorkRow>, hasProse: Boolean, content: @Composable () -> Unit) {
    if (work.isEmpty()) {
        content()
        return
    }
    Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u)) {
        SessionWorkCard(work)
        if (hasProse) content()
    }
}

@Composable
private fun SessionWorkCard(rows: List<SessionWorkRow>) {
    val tokens = AgentFlowTokens.colors
    var open by rememberSaveable(rows.first().rowId) { mutableStateOf(false) }
    val failed = rows.count { it.isFailed }
    val count = rows.count { !it.isNote }
    val headline = if (count == 0) {
        "파일 기록이 일부 빠졌습니다"
    } else {
        "작업 ${count}건" + if (failed > 0) " · 실패 ${failed}건" else ""
    }
    DsCard(modifier = Modifier.testTag("session_work_card"), contentPadding = 12) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = headline,
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = if (failed > 0) tokens.failed else tokens.fg2,
                modifier = Modifier.weight(1f),
            )
            TodoLinkButton(
                label = if (open) "접기" else "펼치기",
                onClick = { open = !open },
                trailingIcon = if (open) DsIcons.ChevronUp else DsIcons.ChevronDown,
                modifier = Modifier.testTag("session_work_toggle"),
            )
        }
        if (open) {
            rows.forEach { row -> key(row.rowId) { SessionWorkLine(row) } }
        }
    }
}

@Composable
private fun SessionWorkLine(row: SessionWorkRow) {
    val tokens = AgentFlowTokens.colors
    var open by rememberSaveable(row.rowId) { mutableStateOf(false) }
    val expandable = row.detail.isNotBlank()
    val state = when {
        !expandable -> ""
        open -> "펼침"
        else -> "접힘"
    }
    Column(modifier = Modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clickable(enabled = expandable, role = Role.Button) { open = !open }
                .heightIn(min = AgentFlowSpacing.s8u)
                .semantics(mergeDescendants = true) { stateDescription = state }
                .testTag("session_work_row_${row.rowId}"),
            verticalArrangement = Arrangement.Center,
        ) {
            Text(
                text = listOf(row.title, row.status).filter { it.isNotBlank() }.joinToString(" · "),
                style = MaterialTheme.typography.labelLarge.copy(fontFamily = FontFamily.Monospace),
                color = if (row.isFailed) tokens.failed else tokens.fg2,
            )
            if (row.summary.isNotBlank()) {
                Text(
                    text = row.summary,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (open && expandable) {
            SelectionContainer {
                Text(
                    text = row.detail,
                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg2,
                    modifier = Modifier.testTag("session_work_detail_${row.rowId}"),
                )
            }
        }
    }
}
