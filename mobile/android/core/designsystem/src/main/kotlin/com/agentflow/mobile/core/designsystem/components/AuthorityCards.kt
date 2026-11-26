package com.agentflow.mobile.core.designsystem.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.unit.sp
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens

data class AuthorityEntry(
    val label: String,
    val value: String,
)

/** App-drawn verification summary: no band, drawn from the ledger descriptor only. */
@Composable
fun AuthoritySummaryCard(
    entries: List<AuthorityEntry>,
    modifier: Modifier = Modifier,
    headerTitle: String = "AgentFlow 검증 요약",
    labelWidth: Int = 72,
    footer: (@Composable () -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(14.dp)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(tokens.s2, shape)
            .border(1.dp, tokens.fg.copy(alpha = 0.20f), shape)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(DsIcons.Shield, contentDescription = null, tint = tokens.fg2, modifier = Modifier.size(16.dp))
            Text(
                text = headerTitle.uppercase(),
                style = MaterialTheme.typography.labelLarge.copy(letterSpacing = 1.2.sp),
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
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                    color = tokens.fg3,
                    modifier = Modifier.widthIn(min = labelWidth.dp),
                )
                Text(
                    text = entry.value,
                    style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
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



/** Bot-written text, dashed and dimmed: reference only, never a basis for the decision. */
@Composable
fun BotProseCard(
    text: String,
    modifier: Modifier = Modifier,
    headerLabel: String = "봇이 쓴 글 (참고용, 판단 근거 아님)",
) {
    val tokens = AgentFlowTokens.colors
    val dashColor = tokens.fg.copy(alpha = 0.24f)
    val bgTint = tokens.fg.copy(alpha = 0.04f)
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(bgTint, RoundedCornerShape(14.dp))
            .drawBehind {
                drawRoundRect(
                    color = dashColor,
                    cornerRadius = CornerRadius(14.dp.toPx(), 14.dp.toPx()),
                    style = Stroke(
                        width = 1.dp.toPx(),
                        pathEffect = PathEffect.dashPathEffect(floatArrayOf(12f, 8f), 0f),
                    ),
                )
            }
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = headerLabel,
            style = MaterialTheme.typography.labelMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg4,
        )
        Text(
            text = text,
            style = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
            color = tokens.fg3,
        )
    }
}
