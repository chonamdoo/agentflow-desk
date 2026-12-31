package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.R
import com.agentflow.mobile.core.designsystem.components.AgentFlowModalBottomSheet
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTypeScale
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
    val updateNoticeLabel: String? = null,
)

internal val LocalMobileMenu = compositionLocalOf<MobileMenuActions?> { null }

@Composable
internal fun MobileDrawerActions(onNew: () -> Unit, onSearch: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
    ) {
        MobileActionRow("새 대화", DsIcons.Compose, compact = true, onClick = onNew)
        MobileActionRow("검색", DsIcons.Search, compact = true, onClick = onSearch)
    }
}

@Composable
internal fun MobileActionRow(
    label: String,
    icon: ImageVector,
    modifier: Modifier = Modifier,
    hint: String? = null,
    hintTint: androidx.compose.ui.graphics.Color? = null,
    enabled: Boolean = true,
    forward: Boolean = false,
    compact: Boolean = false,
    active: Boolean = false,
    trailingDotLabel: String? = null,
    onClick: () -> Unit,
) {
    val colors = AgentFlowTokens.colors
    val iconSize = if (compact) 16.dp else AgentFlowComponentSize.iconLg
    val hPad = if (compact) AgentFlowSpacing.s2u else AgentFlowSpacing.s3u
    val textColor = when {
        !enabled -> colors.fg4
        compact && active -> colors.fg2
        compact -> colors.fg3
        else -> colors.fg
    }
    Row(
        modifier.fillMaxWidth().heightIn(min = AgentFlowComponentSize.controlMd)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .padding(horizontal = hPad, vertical = AgentFlowSpacing.s2u),
        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s3u),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier.size(if (compact) 20.dp else AgentFlowComponentSize.iconLg),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, null, Modifier.size(iconSize), tint = if (compact && !active) colors.fg3 else colors.fg2)
        }
        Text(
            label,
            Modifier.weight(1f),
            color = textColor,
            style = if (compact) {
                MaterialTheme.typography.bodyMedium.copy(fontSize = AgentFlowTypeScale.uiSize, fontWeight = FontWeight.Normal)
            } else {
                MaterialTheme.typography.bodyLarge
            },
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (forward) Icon(DsIcons.Chevron, null, Modifier.size(AgentFlowComponentSize.iconMd), tint = colors.fg3)
        if (trailingDotLabel != null) {
            com.agentflow.mobile.core.designsystem.components.nara.NaraUpdateNoticeDot(
                label = trailingDotLabel,
                testTag = "drawer-settings-update-dot",
            )
        }
        if (hint != null) {
            Text(
                hint,
                color = hintTint ?: colors.fg3,
                style = MaterialTheme.typography.labelMedium.copy(
                    fontWeight = if (hintTint != null) FontWeight.SemiBold else FontWeight.Normal,
                ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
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
    onPickPhoto: (() -> Unit)? = null,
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
                Text(
                    text = stringResource(R.string.voice_processing_location_android),
                    style = MaterialTheme.typography.bodySmall,
                    color = AgentFlowTokens.colors.fg3,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s1u)
                        .testTag("composer-voice-processing-location"),
                )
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
