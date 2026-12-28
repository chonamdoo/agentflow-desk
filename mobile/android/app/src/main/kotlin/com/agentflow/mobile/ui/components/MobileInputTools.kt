package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.rounded.AlternateEmail
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.navigation.ProjectStart
import com.agentflow.mobile.navigation.SettingsStart
import com.agentflow.mobile.core.model.SubscriptionLimit
import com.agentflow.mobile.domain.mvi.Loadable
import kotlinx.coroutines.flow.Flow

internal data class MobileMenuActions(
    val host: HostProfile?,
    val onUsage: () -> Unit,
    val onScope: () -> Unit,
    val onBots: () -> Unit,
    val onSchedule: () -> Unit,
    val onOperations: () -> Unit,
    val onProjectTool: (ProjectStart) -> Unit,
    val onSettingsTool: (SettingsStart) -> Unit,
    val readLimits: (HostProfile) -> Flow<Loadable<List<SubscriptionLimit>?>>,
)

internal val LocalMobileMenu = compositionLocalOf<MobileMenuActions?> { null }

@Composable
internal fun MobileDrawerActions(onNew: () -> Unit, onSearch: () -> Unit) {
    val colors = AgentFlowTokens.colors
    val surface = Modifier.clip(RoundedCornerShape(AgentFlowRadius.md)).background(colors.accentTint)
    Row(
        Modifier.fillMaxWidth().padding(bottom = AgentFlowSpacing.s3u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s2u),
    ) {
        Row(
            Modifier.weight(1f).then(surface).heightIn(min = AgentFlowComponentSize.controlMd)
                .clickable(role = Role.Button, onClick = onNew)
                .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
            horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(DsIcons.Compose, null, Modifier.size(AgentFlowComponentSize.iconLg), tint = colors.accentTintInk)
            Text("새 대화", style = MaterialTheme.typography.titleMedium, color = colors.accentTintInk)
        }
        IconButton(onClick = onSearch, modifier = surface.size(AgentFlowComponentSize.controlMd)) {
            Icon(DsIcons.Search, "전체 검색", Modifier.size(AgentFlowComponentSize.iconLg), tint = colors.accentTintInk)
        }
    }
}

@Composable
internal fun MobileActionRow(
    label: String,
    icon: ImageVector,
    modifier: Modifier = Modifier,
    hint: String? = null,
    enabled: Boolean = true,
    forward: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = AgentFlowTokens.colors
    Row(
        modifier.fillMaxWidth().heightIn(min = AgentFlowComponentSize.controlMd)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(AgentFlowComponentSize.iconLg), tint = colors.fg2)
        Text(label, Modifier.weight(1f), color = if (enabled) colors.fg else colors.fg4, style = MaterialTheme.typography.bodyLarge)
        if (forward) Icon(DsIcons.Chevron, null, Modifier.size(AgentFlowComponentSize.iconMd), tint = colors.fg3)
        if (hint != null) Text(hint, color = colors.fg3, style = MaterialTheme.typography.labelMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ComposerTools(
    source: ComposerUsageSource?,
    sessionId: String,
    busy: Boolean,
    sending: Boolean,
    attach: (() -> Unit)?,
    voice: (() -> Unit)?,
    listening: Boolean,
    additionalActions: (@Composable (() -> Unit) -> Unit)?,
    enabled: Boolean = true,
    onInsertMention: (() -> Unit)? = null,
    onInsertSlash: (() -> Unit)? = null,
    onPickPhoto: (() -> Unit)? = attach,
) {
    val menu = LocalMobileMenu.current
    val scope = source?.let { ComposerUsageScope(it.hostId, it.baseUrl, it.pairedAt, sessionId) }
    var open by remember(menu?.host, scope) { mutableStateOf(false) }
    val reading = if (source != null) rememberComposerReading(source, sessionId, busy) else null
    if (attach == null && voice == null && additionalActions == null && reading == null && menu == null && onInsertMention == null && onInsertSlash == null && onPickPhoto == null) return
    PlusActionButton { open = true }
    if (!open) return
    val dismiss = { open = false }
    AgentFlowModalBottomSheet(onDismissRequest = dismiss) {
        Column(
            Modifier.fillMaxWidth().imePadding().navigationBarsPadding()
                .verticalScroll(rememberScrollState()).padding(horizontal = AgentFlowSpacing.s3u),
        ) {
            SheetHeaderBar(title = "입력 도구", onClose = dismiss)
            if (attach != null || !enabled) {
                MobileActionRow("파일 추가", Icons.Rounded.AttachFile, enabled = enabled) { dismiss(); attach?.invoke() }
            }
            if (onPickPhoto != null || !enabled) {
                MobileActionRow(
                    "사진 선택",
                    Icons.Rounded.PhotoLibrary,
                    Modifier.testTag("composer-tool-photo"),
                    enabled = enabled,
                ) { dismiss(); onPickPhoto?.invoke() }
            }
            if (onInsertMention != null) {
                MobileActionRow(
                    "봇 · 파일 멘션(@)",
                    Icons.Rounded.AlternateEmail,
                    Modifier.testTag("composer-tool-mention"),
                    enabled = enabled && !sending,
                ) { dismiss(); onInsertMention() }
            }
            if (onInsertSlash != null) {
                MobileActionRow(
                    "스킬 호출(/)",
                    Icons.Rounded.AutoAwesome,
                    Modifier.testTag("composer-tool-slash"),
                    enabled = enabled && !sending,
                ) { dismiss(); onInsertSlash() }
            }
            if (voice != null) {
                MobileActionRow(
                    if (listening) "음성 입력 중지" else "음성 입력",
                    if (listening) DsIcons.Stop else Icons.Outlined.Mic,
                    Modifier.testTag("composer-voice-mic"),
                    enabled = enabled && !sending,
                ) { dismiss(); voice() }
            }
            HorizontalDivider(color = AgentFlowTokens.colors.line)
            if (source != null && reading != null) {
                ComposerContextButton(source, sessionId, busy, state = reading)
            }
            if (menu != null) {
                MobileActionRow("실행 권한", DsIcons.Shield) { dismiss(); menu.onScope() }
                MobileActionRow("계정과 사용량", DsIcons.Gauge) { dismiss(); menu.onUsage() }
                MobileActionRow("내 봇과 그룹", DsIcons.TabBots) { dismiss(); menu.onBots() }
            }
            additionalActions?.invoke(dismiss)
        }
    }
}
