package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.nara.NaraHead
import com.agentflow.mobile.core.designsystem.components.nara.NaraNote
import com.agentflow.mobile.core.designsystem.components.nara.NaraRow
import com.agentflow.mobile.core.designsystem.components.nara.NaraTouchMetrics
import com.agentflow.mobile.core.designsystem.components.nara.naraFocusBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowSpacing
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.PrimaryUiLabels
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import kotlinx.collections.immutable.ImmutableList

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun BotCatalogScreen(
    state: BotCatalogUiState,
    installedBots: ImmutableList<BotSummary>,
    scope: String,
    estopActive: Boolean,
    hostMode: HostMode,
    onSelectCategory: (String) -> Unit,
    onRetry: () -> Unit,
    onOpenBot: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onCloseSettings: (() -> Unit)? = null,
) {
    val tokens = AgentFlowTokens.colors
    val categories = remember(state.categories) {
        if (state.categories.isNotEmpty()) {
            state.categories
        } else {
            listOf(BotTemplateCategory("all", "전체"))
        }
    }
    val filtered = state.filteredTemplates

    SettingsLayerList(onCloseSettings, modifier, onBack, standaloneLabel = "봇") {
        item(key = "title", contentType = "title") {
            NaraHead(
                title = "봇 템플릿 카탈로그",
                subtitle = "큐레이션된 봇 템플릿과 설치된 봇 상태를 확인합니다.",
            )
        }
        item(key = "desktop-only-banner", contentType = "notice") {
            NaraNote(
                title = "데스크톱에서 설치할 수 있습니다",
                reason = "새 봇 설치와 외부 봇 가져오기는 보안 검증을 위해 데스크톱에서만 진행됩니다.",
            )
        }
        if (estopActive) {
            item(key = "estop-banner", contentType = "notice") {
                NaraNote(
                    title = "전체 봇 멈춤이 켜져 있습니다",
                    reason = "전체 봇 멈춤 중에는 개별 봇을 다시 켜거나 멈출 수 없습니다.",
                    isError = true,
                )
            }
        }
        if (installedBots.isNotEmpty()) {
            item(key = "installed-header", contentType = "section") {
                SectionLabel("설치된 봇 (${installedBots.size})")
            }
            item(key = "installed-control-note", contentType = "notice") {
                NaraNote(
                    title = "목록에서는 상태만 표시합니다",
                    reason = "일시정지·다시 켜기·삭제는 각 봇을 눌러 해당 봇 설정에서 제어하세요.",
                )
            }
            items(
                items = installedBots,
                key = { "installed-" + it.botId },
                contentType = { "installed-bot" },
            ) { bot ->
                Column(
                    modifier = Modifier.fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                ) {
                    NaraRow(
                        title = bot.displayName,
                        subtitle = PrimaryUiLabels.botRoleLabelKo(bot.role),
                        trailing = "설정 열기",
                        leading = {
                            BotAvatar(
                                seed = bot.identitySeed,
                                state = bot.characterState,
                                size = AgentFlowComponentSize.avatarMd,
                                ground = tokens.bg,
                            )
                        },
                        onClick = { onOpenBot(bot.botId) },
                    )
                    FlowRow(
                        modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                        horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
                    ) {
                        CardStateBadge(bot.cardState)
                    }
                    if (!MobileScope.isMobileOwner(scope)) {
                        Text(
                            text = "보기만 권한에서는 봇 상태를 변경할 수 없습니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                        )
                    } else if (bot.isPaused && hostMode == HostMode.BOOT_HOLD) {
                        Text(
                            text = "재개 대기 중에는 봇을 다시 켤 수 없습니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                        )
                    } else if (hostMode == HostMode.QUARANTINE || hostMode == HostMode.ADOPTING || hostMode == HostMode.UNKNOWN) {
                        Text(
                            text = "현재 호스트 상태(${hostMode.labelKo})에서는 봇 상태를 변경할 수 없습니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                            modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                        )
                    }
                }
            }
        }
        item(key = "catalog-header", contentType = "section") {
            SectionLabel("템플릿 목록 (${filtered.size})")
        }
        item(key = "category-filters", contentType = "filters") {
            FlowRow(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                categories.forEach { cat ->
                    val isSelected = state.selectedCategoryId == cat.id
                    val shape = RoundedCornerShape(AgentFlowRadius.pill)
                    val interactionSource = remember { MutableInteractionSource() }
                    val focused by interactionSource.collectIsFocusedAsState()
                    Row(
                        modifier = Modifier
                            .heightIn(min = NaraTouchMetrics.touchTarget)
                            .clip(shape)
                            .background(if (isSelected) tokens.sel else tokens.s1, shape)
                            .naraFocusBorder(focused, shape)
                            .semantics { selected = isSelected }
                            .clickable(
                                interactionSource = interactionSource,
                                indication = null,
                                role = Role.Tab,
                            ) { onSelectCategory(cat.id) }
                            .padding(horizontal = AgentFlowSpacing.s3u, vertical = AgentFlowSpacing.s2u),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = cat.labelKo,
                            style = MaterialTheme.typography.labelLarge.copy(
                                fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                            ),
                            color = if (isSelected) tokens.fg else tokens.fg2,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
        if (state.isLoading && state.templates.isEmpty()) {
            item(key = "loading", contentType = "loading") {
                Text(
                    "봇 템플릿을 불러오는 중입니다.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.fg3,
                )
            }
        } else if (state.errorMessage != null && state.templates.isEmpty()) {
            item(key = "error", contentType = "error") {
                NaraNote(
                    title = "봇 템플릿을 불러오지 못했습니다",
                    reason = state.errorMessage,
                    isError = true,
                )
            }
            item(key = "retry", contentType = "retry") {
                PrimaryActionButton("다시 시도", onRetry, Modifier.fillMaxWidth())
            }
        } else if (filtered.isEmpty()) {
            item(key = "empty", contentType = "empty") {
                EmptyStateCard(
                    title = "표시할 템플릿이 없습니다",
                    body = "다른 분류를 선택하거나 잠시 후 다시 확인하세요.",
                )
            }
        } else {
            items(
                items = filtered,
                key = { "tpl-" + it.templateId },
                contentType = { "template-card" },
            ) { template ->
                BotTemplateRow(template = template)
            }
        }
    }
}

@Composable
private fun BotTemplateRow(
    template: BotTemplateSummary,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1u),
    ) {
        NaraRow(
            title = template.titleKo,
            subtitle = template.summaryKo,
            trailing = "데스크톱에서 설치",
            leading = {
                NaraBotFace(
                    seed = template.templateId,
                    state = BotCharacterState.IDLE,
                    size = AgentFlowComponentSize.avatarSm,
                    ground = tokens.bg,
                )
            },
        )
        if (template.firstStepsKo.isNotEmpty()) {
            Column(
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
                verticalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s0_5u),
            ) {
                template.firstStepsKo.take(2).forEach { step ->
                    Text(
                        text = "• $step",
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                    )
                }
            }
        }
        if (template.bundledSkillNamesKo.isNotEmpty() || template.integrations.isNotEmpty()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = AgentFlowSpacing.s2u),
                horizontalArrangement = Arrangement.spacedBy(AgentFlowSpacing.s1_5u),
            ) {
                template.bundledSkillNamesKo.forEach { skill ->
                    StatusPill(skill, tokens.fg2)
                }
                template.integrations.forEach { slot ->
                    val tone = if (slot.state == "connected") StatusTone.DONE else StatusTone.IDLE
                    StatusPill(slot.displayName, tone)
                }
            }
        }
        template.defaultTriggers.firstOrNull()?.let { trigger ->
            Text(
                text = "기본 실행: ${trigger.whenKo}",
                style = MaterialTheme.typography.labelSmall,
                color = tokens.fg4,
                modifier = Modifier.padding(horizontal = AgentFlowSpacing.s2u),
            )
        }
    }
}
