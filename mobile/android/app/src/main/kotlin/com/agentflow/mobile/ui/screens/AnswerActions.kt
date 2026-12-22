package com.agentflow.mobile.ui.screens

import android.content.ClipData
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.MoreHoriz
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.ui.components.AskAside
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

@Composable
internal fun AnswerActions(
    messageId: String,
    copyText: String,
    onQuote: (() -> Unit)?,
    askAside: AskAside?,
) {
    val tokens = AgentFlowTokens.colors
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    var copied by remember(messageId) { mutableStateOf(false) }
    var expanded by remember(messageId) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(COPIED_NOTICE_MS)
            copied = false
        }
    }
    Row {
        if (copyText.isNotBlank()) {
            AnswerIconButton(
                icon = if (copied) DsIcons.Check else DsIcons.Copy,
                label = if (copied) "복사됨" else "답변 복사",
                testTag = "answer-copy-$messageId",
                onClick = {
                    scope.launch {
                        clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("agentflow", copyText)))
                        copied = true
                    }
                },
            )
        }
        if (onQuote != null || askAside != null) {
            Box {
                AnswerIconButton(
                    icon = Icons.Rounded.MoreHoriz,
                    label = "더 보기",
                    testTag = "answer-more-$messageId",
                    onClick = { expanded = true },
                )
                DropdownMenu(
                    expanded = expanded,
                    onDismissRequest = { expanded = false },
                    containerColor = tokens.s2,
                    shape = RoundedCornerShape(AgentFlowRadius.lg),
                    border = BorderStroke(AgentFlowBorder.hairline, tokens.line2),
                ) {
                    if (onQuote != null) {
                        AnswerMenuItem("이 답변으로 이어 묻기") {
                            expanded = false
                            onQuote()
                        }
                    }
                    if (askAside != null) {
                        AnswerMenuItem("하던 일은 두고 잠깐 물어보기", askAside.blockedReason) {
                            expanded = false
                            askAside.onOpen()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AnswerMenuItem(label: String, blockedReason: String? = null, onClick: () -> Unit) {
    val tokens = AgentFlowTokens.colors
    DropdownMenuItem(
        text = {
            Column {
                Text(
                    label,
                    style = MaterialTheme.typography.bodyMedium,
                    color = if (blockedReason == null) tokens.fg else tokens.fg3,
                )
                blockedReason?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = tokens.fg3) }
            }
        },
        enabled = blockedReason == null,
        onClick = onClick,
    )
}

@Composable
private fun AnswerIconButton(icon: ImageVector, label: String, testTag: String, onClick: () -> Unit) {
    IconButton(onClick = onClick, modifier = Modifier.size(44.dp).testTag(testTag)) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            tint = AgentFlowTokens.colors.fg3,
            modifier = Modifier.size(18.dp),
        )
    }
}

private const val COPIED_NOTICE_MS = 1_800L
