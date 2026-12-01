package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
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
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ChatModelOption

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
    var reloadNonce by remember(threadId) { mutableIntStateOf(0) }
    val chipEnabled = enabled && threadId.isNotBlank()
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val labelText = selected?.label ?: currentModel?.takeIf { it.isNotBlank() } ?: "기본 모델"

    Box(
        modifier = modifier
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
                .padding(horizontal = 12.dp, vertical = 6.dp),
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

    if (open) {
        var result by remember(threadId) { mutableStateOf<Result<List<ChatModelOption>>?>(null) }
        LaunchedEffect(threadId, reloadNonce) {
            result = null
            result = onLoad(threadId)
        }
        ModalBottomSheet(
            onDismissRequest = { open = false },
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            containerColor = tokens.s3,
            shape = RoundedCornerShape(
                topStart = AgentFlowRadius.sheetTop,
                topEnd = AgentFlowRadius.sheetTop,
            ),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding(),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 8.dp, vertical = 4.dp),
                ) {
                    IconButton(
                        onClick = { open = false },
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
                        text = "모델 선택",
                        style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = tokens.fg,
                        modifier = Modifier.align(Alignment.Center),
                    )
                }
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 420.dp)
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 16.dp, vertical = 12.dp)
                        .padding(bottom = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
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
                    val currentResult = result
                    when {
                        currentResult == null -> {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 12.dp, horizontal = 4.dp),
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
                        currentResult.isFailure -> {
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
                                    .padding(horizontal = 8.dp, vertical = 6.dp),
                            )
                        }
                        else -> {
                            val choices = currentResult.getOrNull().orEmpty()
                            if (choices.isEmpty()) {
                                Text(
                                    text = "선택할 수 있는 구독 모델이 없습니다",
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = tokens.fg3,
                                    modifier = Modifier.padding(horizontal = 4.dp, vertical = 6.dp),
                                )
                            } else {
                                choices.forEach { option ->
                                    val isSelected = selected?.accountId == option.accountId &&
                                        selected?.model == option.model
                                    ModelOptionCard(
                                        title = option.label,
                                        caption = option.provider,
                                        isSelected = isSelected,
                                        onClick = {
                                            onSelect(option)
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
}

@Composable
private fun ModelOptionCard(
    title: String,
    caption: String,
    isSelected: Boolean,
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
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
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
