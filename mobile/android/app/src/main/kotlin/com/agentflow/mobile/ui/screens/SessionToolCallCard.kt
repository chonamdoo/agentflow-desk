package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.R
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.SessionToolCall
import com.agentflow.mobile.core.model.SessionToolChange
import com.agentflow.mobile.core.model.SessionToolStatus

private const val VISIBLE_CHANGES = 5
private const val VISIBLE_OUTPUT_LINES = 40

@Composable
internal fun SessionToolCallCard(call: SessionToolCall, modifier: Modifier = Modifier) {
    val tokens = AgentFlowTokens.colors
    val mono = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace)
    var expanded by rememberSaveable(call.id) { mutableStateOf(false) }
    DsCard(modifier = modifier.testTag("session_tool_call_${call.id}"), contentPadding = 12) {
        Column(verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    toolKindLabel(call.toolKind),
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                    modifier = Modifier.weight(1f),
                )
                val (label, tone) = when (call.status) {
                    SessionToolStatus.RUNNING -> "실행 중" to StatusTone.RUNNING
                    SessionToolStatus.SUCCEEDED -> "성공" to StatusTone.DONE
                    SessionToolStatus.FAILED -> "실패" to StatusTone.FAILED
                    SessionToolStatus.DECLINED -> "거절됨" to StatusTone.IDLE
                    SessionToolStatus.CANCELLED -> "취소됨" to StatusTone.IDLE
                }
                StatusPill(label, tone)
            }
            if (call.title.isNotEmpty() && call.title != call.target) {
                Text(
                    call.title,
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (call.target.isNotEmpty()) {
                Text(call.target, style = mono, color = tokens.fg2, maxLines = 3, overflow = TextOverflow.Ellipsis)
            }
            call.changes.take(VISIBLE_CHANGES).forEach { change ->
                Text(toolChangeLine(change), style = mono, color = tokens.fg2, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
            if (call.changes.size > VISIBLE_CHANGES) {
                Text("외 ${call.changes.size - VISIBLE_CHANGES}개 파일", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
            }
            call.exitCode?.takeIf { it != 0 }?.let {
                Text("종료 코드 $it", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
            }
            val detail = call.output.ifEmpty { call.error }
            if (call.outputHidden) {
                Text(
                    stringResource(R.string.tool_output_hidden),
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                    modifier = Modifier.testTag("session_tool_output_hidden"),
                )
            } else if (detail.isNotEmpty()) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = NaraTouchMetrics.minTouchTarget)
                        .clickable { expanded = !expanded }
                        .testTag("session_tool_output_toggle"),
                    contentAlignment = Alignment.CenterStart,
                ) {
                    Text(
                        if (expanded) "출력 접기" else "출력 보기",
                        style = MaterialTheme.typography.labelLarge,
                        color = tokens.fg,
                    )
                }
                if (expanded) {
                    Text(detail, style = mono, color = tokens.fg2, maxLines = VISIBLE_OUTPUT_LINES, overflow = TextOverflow.Ellipsis)
                    if (call.outputTruncated) {
                        Text("출력 일부만 보여요", style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                    }
                }
            }
        }
    }
}

private fun toolKindLabel(toolKind: String): String = when (toolKind) {
    "command" -> "명령 실행"
    "file_edit" -> "파일 변경"
    "file_read" -> "파일 읽기"
    "search" -> "검색"
    "web" -> "웹"
    "browser" -> "브라우저"
    else -> "도구 호출"
}

private fun toolChangeLine(change: SessionToolChange): String {
    val path = change.previousPath?.let { "$it → ${change.path}" } ?: change.path
    val kind = when (change.change) {
        "add" -> "추가"
        "delete" -> "삭제"
        "rename" -> "이름 변경"
        else -> "수정"
    }
    val counts = if (change.additions != null || change.deletions != null) {
        " +${change.additions ?: 0} −${change.deletions ?: 0}"
    } else {
        ""
    }
    return "$kind $path$counts"
}
