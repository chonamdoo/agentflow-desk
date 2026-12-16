package com.agentflow.mobile.ui.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.ComposerUsage
import kotlin.math.roundToInt

internal data class ComposerUsageSource(
    val hostId: String,
    val baseUrl: String,
    val pairedAt: Long,
    val read: suspend (String) -> Result<ComposerUsage>,
)

internal val LocalComposerUsage = compositionLocalOf<ComposerUsageSource?> { null }

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ComposerContextButton(source: ComposerUsageSource, id: String, busy: Boolean, wide: Boolean) {
    val colors = AgentFlowTokens.colors
    var usage by remember(source, id) { mutableStateOf<ComposerUsage?>(null) }
    var expanded by remember(source, id) { mutableStateOf(false) }
    LaunchedEffect(source, id, busy, expanded) {
        if (!busy || expanded) {
            usage = source.read(id).getOrNull()
            if (usage == null) expanded = false
        }
    }
    val current = usage ?: return
    val percent = current.percent?.takeIf { it.isFinite() && it >= 0.0 }
    val label = percent?.let { it.roundToInt().toString() + "%" } ?: "미확인"
    Row(
        modifier = Modifier
            .sizeIn(minWidth = AgentFlowComponentSize.composerButton, minHeight = AgentFlowComponentSize.composerButton)
            .testTag("composer-usage")
            .semantics { contentDescription = "컨텍스트 $label" }
            .clickable(role = Role.Button) { expanded = true },
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u, Alignment.CenterHorizontally),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(
            progress = { ((percent ?: 0.0) / 100).toFloat().coerceIn(0f, 1f) },
            modifier = Modifier.size(AgentFlowComponentSize.iconLg).clearAndSetSemantics {},
            color = colors.ring,
            trackColor = colors.line2,
            strokeWidth = AgentFlowBorder.thick,
        )
        if (wide && percent != null) Text(label, color = colors.fg2, style = MaterialTheme.typography.labelMedium)
    }
    if (expanded) {
        AgentFlowModalBottomSheet(onDismissRequest = { expanded = false }) {
            Column(
                Modifier
                    .align(Alignment.CenterHorizontally)
                    .widthIn(max = AgentFlowComponentSize.composerPanel)
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(AgentFlowSpacing.s4u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            ) {
                Text("컨텍스트 · $label", style = MaterialTheme.typography.titleMedium, color = colors.fg)
                Text("사용한 토큰  " + (current.used ?: "—"), color = colors.fg2)
                Text("남은 토큰  " + (current.remaining ?: "—"), color = colors.fg2)
                Text("전체 토큰  " + (current.capacity ?: "—"), color = colors.fg2)
            }
        }
    }
}
