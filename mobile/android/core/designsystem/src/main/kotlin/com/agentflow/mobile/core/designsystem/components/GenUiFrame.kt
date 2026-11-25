package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.GenUiAllowedKind
import com.agentflow.mobile.core.model.GenUiGateResult

@Composable
fun GenUiFrame(
    result: GenUiGateResult,
    onFormSubmitted: (blockId: String, values: Map<String, String>) -> Unit = { _, _ -> },
    onOptionSelected: (blockId: String, optionId: String) -> Unit = { _, _ -> },
    onToggleChanged: (blockId: String, toggleId: String, enabled: Boolean) -> Unit = { _, _, _ -> },
    modifier: Modifier = Modifier,
) {
    when (result) {
        is GenUiGateResult.DegradedToProse -> {
            BotProseCard(
                modifier = modifier,
                headerLabel = "에이전트 UI 차단 → 평문 전환 (${result.requestedType} · ${result.reasonKo})",
                text = result.plainText,
            )
        }

        is GenUiGateResult.Allowed -> {
            AllowedGenUiContainer(
                result = result,
                onFormSubmitted = onFormSubmitted,
                onOptionSelected = onOptionSelected,
                onToggleChanged = onToggleChanged,
                modifier = modifier,
            )
        }
    }
}

@Composable
private fun AllowedGenUiContainer(
    result: GenUiGateResult.Allowed,
    onFormSubmitted: (String, Map<String, String>) -> Unit,
    onOptionSelected: (String, String) -> Unit,
    onToggleChanged: (String, String, Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(12.dp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .clip(shape)
            .background(tokens.s1, shape)
            .border(1.dp, tokens.line2, shape),
    ) {
        Box(
            modifier = Modifier
                .width(3.dp)
                .fillMaxHeight()
                .background(tokens.agent1),
        )
        Column(
            modifier = Modifier
                .weight(1f)
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = "이 영역은 ${result.botDisplayName}가 그렸습니다 · ${result.kind.labelKo}",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg3,
            )
            if (result.title.isNotBlank()) {
                Text(
                    text = result.title,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                )
            }

            when (result.kind) {
                GenUiAllowedKind.FORM -> {
                    val values = remember(result.id) {
                        mutableStateMapOf<String, String>().apply {
                            result.payload.fields.forEach { put(it.id, it.value) }
                        }
                    }
                    result.payload.fields.forEach { field ->
                        OutlinedTextField(
                            value = values[field.id].orEmpty(),
                            onValueChange = { values[field.id] = it },
                            label = { Text(field.label) },
                            placeholder = { Text(field.placeholder) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    Text(
                        text = "보내면 바로 실행되지 않고 앱의 승인 게이트로 올라갑니다.",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                    PrimaryActionButton(
                        label = "보내기",
                        onClick = { onFormSubmitted(result.id, values.toMap()) },
                    )
                }

                GenUiAllowedKind.SELECT_LIST -> {
                    result.payload.options.forEach { option ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(8.dp))
                                .background(tokens.s2)
                                .border(1.dp, tokens.line, RoundedCornerShape(8.dp))
                                .clickable { onOptionSelected(result.id, option.id) }
                                .padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(option.title, style = MaterialTheme.typography.labelLarge, color = tokens.fg)
                            Text(option.subtitle, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                        }
                    }
                }

                GenUiAllowedKind.PROGRESS_GROUP -> {
                    result.payload.progressItems.forEach { item ->
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Text(item.label, style = MaterialTheme.typography.labelLarge, color = tokens.fg)
                                Text(item.detail, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                            }
                            LinearProgressIndicator(
                                progress = { item.fraction.coerceIn(0f, 1f) },
                                modifier = Modifier.fillMaxWidth(),
                                color = tokens.running,
                                trackColor = tokens.sunk,
                            )
                        }
                    }
                }

                GenUiAllowedKind.DATA_TABLE -> {
                    if (result.payload.tableHeaders.isNotEmpty()) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            result.payload.tableHeaders.forEach { header ->
                                Text(
                                    text = header,
                                    style = MaterialTheme.typography.labelMedium,
                                    color = tokens.fg3,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                    result.payload.tableRows.forEach { row ->
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(tokens.sunk, RoundedCornerShape(6.dp))
                                .padding(horizontal = 8.dp, vertical = 6.dp),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            row.forEach { cell ->
                                Text(
                                    text = cell,
                                    style = MaterialTheme.typography.labelMedium,
                                    color = tokens.fg,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }
                }

                GenUiAllowedKind.PREVIEW_CARD -> {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(tokens.s2, RoundedCornerShape(10.dp))
                            .border(1.dp, tokens.line, RoundedCornerShape(10.dp))
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        if (result.payload.previewLive) {
                            Text("실시간 미리보기", style = MaterialTheme.typography.labelSmall, color = tokens.done)
                        }
                        Text(
                            text = result.payload.previewTitle.orEmpty(),
                            style = MaterialTheme.typography.titleMedium,
                            color = tokens.fg,
                        )
                        Text(
                            text = result.payload.previewSubtitle.orEmpty(),
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg2,
                        )
                        result.payload.previewUrl?.let { url ->
                            Text(text = url, style = MaterialTheme.typography.labelSmall, color = tokens.running)
                        }
                    }
                }

                GenUiAllowedKind.TOGGLE_GROUP -> {
                    result.payload.toggles.forEach { toggle ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text(toggle.label, style = MaterialTheme.typography.labelLarge, color = tokens.fg)
                                Text(toggle.schedule, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
                            }
                            Switch(
                                checked = toggle.enabled,
                                onCheckedChange = { checked -> onToggleChanged(result.id, toggle.id, checked) },
                            )
                        }
                    }
                }
            }
        }
    }
}
