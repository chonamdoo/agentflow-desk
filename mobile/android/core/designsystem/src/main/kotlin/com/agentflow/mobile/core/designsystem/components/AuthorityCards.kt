package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.VerifiedUser
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

data class AuthorityEntry(
    val label: String,
    val value: String,
)

@Composable
fun AuthoritySummaryCard(
    entries: List<AuthorityEntry>,
    modifier: Modifier = Modifier,
    headerTitle: String = "AgentFlow 검증 요약 · ActionDescriptor 직접 생성",
    footer: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.s2, shape)
            .border(1.dp, tokens.fg.copy(alpha = 0.20f), shape)
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = Icons.Outlined.VerifiedUser,
                contentDescription = null,
                tint = tokens.fg2,
                modifier = Modifier.size(14.dp),
            )
            Text(
                text = headerTitle,
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg2,
            )
        }
        entries.forEach { entry ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Text(
                    text = entry.label,
                    style = MaterialTheme.typography.labelMedium,
                    color = tokens.fg3,
                )
                Text(
                    text = entry.value,
                    style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg,
                    modifier = Modifier.weight(1f),
                )
            }
        }
        if (footer != null) {
            footer()
        }
    }
}

@Composable
fun BotProseCard(
    text: String,
    modifier: Modifier = Modifier,
    headerLabel: String = "봇이 쓴 글 (참고용, 판정 입력 아님)",
) {
    val tokens = AgentFlowTokens.colors
    val dashColor = tokens.fg.copy(alpha = 0.24f)
    val bgTint = tokens.fg.copy(alpha = 0.04f)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(bgTint, RoundedCornerShape(12.dp))
            .drawBehind {
                drawRoundRect(
                    color = dashColor,
                    cornerRadius = CornerRadius(12.dp.toPx(), 12.dp.toPx()),
                    style = Stroke(
                        width = 1.dp.toPx(),
                        pathEffect = PathEffect.dashPathEffect(floatArrayOf(12f, 8f), 0f),
                    ),
                )
            }
            .padding(12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(
            text = headerLabel,
            style = MaterialTheme.typography.labelSmall,
            color = tokens.fg4,
        )
        Text(
            text = text,
            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg3,
        )
    }
}
