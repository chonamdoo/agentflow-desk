package com.agentflow.mobile.ui.screens

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BackHeader
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DangerActionButton
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.EmptyStateCard
import com.agentflow.mobile.core.designsystem.components.FilterPill
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.PrimaryActionButton
import com.agentflow.mobile.core.designsystem.components.ScreenTitle
import com.agentflow.mobile.core.designsystem.components.SecondaryActionButton
import com.agentflow.mobile.core.designsystem.components.SectionLabel
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotControlPolicy
import com.agentflow.mobile.core.model.BotExecutionMode
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.BotTemplateCategory
import com.agentflow.mobile.core.model.BotTemplateSummary
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.ui.components.BotAvatar
import com.agentflow.mobile.ui.components.ScreenList
import com.agentflow.mobile.viewmodel.BotCatalogUiState
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf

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
    onToggleBotPaused: (String, Boolean) -> Unit,
    onOpenBot: (String) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    onDeleteBot: (String) -> Unit = {},
) {
    val tokens = AgentFlowTokens.colors
    var pendingDeleteBot by remember { mutableStateOf<BotSummary?>(null) }
    val categories = remember(state.categories) {
        if (state.categories.isNotEmpty()) {
            state.categories
        } else {
            listOf(BotTemplateCategory("all", "전체"))
        }
    }
    val filtered = state.filteredTemplates

    ScreenList(modifier = modifier) {
        item(key = "back", contentType = "back") {
            BackHeader(onBack = onBack, label = "봇")
        }
        item(key = "title", contentType = "title") {
            ScreenTitle(
                text = "봇 템플릿 카탈로그",
                subtitle = "큐레이션된 봇 템플릿과 설치된 봇 상태를 확인합니다.",
            )
        }
        item(key = "desktop-only-banner", contentType = "notice") {
            NoticeBox(
                title = "데스크톱에서 설치할 수 있습니다",
                body = "새 봇 설치와 외부 봇 가져오기는 보안 검증을 위해 데스크톱에서만 진행됩니다.",
                icon = DsIcons.Info,
                tone = NoticeTone.INFO,
            )
        }
        if (estopActive) {
            item(key = "estop-banner", contentType = "notice") {
                NoticeBox(
                    title = "전체 봇 멈춤이 켜져 있습니다",
                    body = "전체 봇 멈춤 중에는 개별 봇을 다시 켜거나 멈출 수 없습니다.",
                    tone = NoticeTone.DANGER,
                )
            }
        }
        if (installedBots.isNotEmpty()) {
            item(key = "installed-header", contentType = "section") {
                SectionLabel("설치된 봇 (${installedBots.size})")
            }
            items(
                items = installedBots,
                key = { "installed-" + it.botId },
                contentType = { "installed-bot" },
            ) { bot ->
                val canToggle = BotControlPolicy.canToggleBotState(
                    scope = scope,
                    estopActive = estopActive,
                    hostMode = hostMode,
                    currentlyPaused = bot.isPaused,
                )
                val canDelete = BotControlPolicy.canDeleteBot(
                    scope = scope,
                    estopActive = estopActive,
                    hostMode = hostMode,
                )
                val busy = bot.botId in state.busyBotIds
                DsCard(onClick = { onOpenBot(bot.botId) }) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        BotAvatar(seed = bot.identitySeed, state = bot.characterState, size = 40.dp)
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(bot.displayName, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                CardStateBadge(bot.cardState)
                                if (bot.isTwoStageDeepExecution) {
                                    StatusPill(BotExecutionMode.TWO_STAGE_BADGE_KO, StatusTone.RUNNING)
                                }
                            }
                        }
                    }
                    if (MobileScope.isMobileOwner(scope)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            SecondaryActionButton(
                                label = if (bot.isPaused) "다시 켜기" else "이 봇 멈추기",
                                onClick = { onToggleBotPaused(bot.botId, !bot.isPaused) },
                                enabled = canToggle && !busy,
                                modifier = Modifier.weight(1f),
                            )
                            DangerActionButton(
                                label = "삭제",
                                onClick = { pendingDeleteBot = bot },
                                enabled = canDelete && !busy,
                            )
                        }
                    }
                    if (!MobileScope.isMobileOwner(scope)) {
                        Text(
                            text = "보기만 권한에서는 봇 상태를 변경할 수 없습니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    } else if (bot.isPaused && hostMode == HostMode.BOOT_HOLD) {
                        Text(
                            text = "재개 대기 중에는 봇을 다시 켤 수 없습니다.",
                            style = MaterialTheme.typography.labelMedium,
                            color = tokens.fg3,
                        )
                    }
                }
            }
        }
        item(key = "catalog-header", contentType = "section") {
            SectionLabel("템플릿 목록 (${filtered.size})")
        }
        item(key = "category-filters", contentType = "filters") {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                categories.forEach { cat ->
                    FilterPill(
                        label = cat.labelKo,
                        selected = state.selectedCategoryId == cat.id,
                        onClick = { onSelectCategory(cat.id) },
                    )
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
                NoticeBox("봇 템플릿을 불러오지 못했습니다", state.errorMessage, tone = NoticeTone.DANGER)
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
                BotTemplateCard(template = template)
            }
        }
    }

    pendingDeleteBot?.let { target ->
        AlertDialog(
            onDismissRequest = { pendingDeleteBot = null },
            containerColor = tokens.s2,
            titleContentColor = tokens.fg,
            textContentColor = tokens.fg2,
            title = { Text("봇을 삭제할까요?") },
            text = {
                Text("${target.displayName} 봇을 목록에서 삭제합니다. 진행 중인 작업이 있으면 함께 정리됩니다.")
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        pendingDeleteBot = null
                        onDeleteBot(target.botId)
                    },
                ) {
                    Text("삭제", color = tokens.failed)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingDeleteBot = null }) {
                    Text("취소", color = tokens.fg2)
                }
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun BotTemplateCard(
    template: BotTemplateSummary,
) {
    val tokens = AgentFlowTokens.colors
    DsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = template.titleKo,
                style = MaterialTheme.typography.titleMedium,
                color = tokens.fg,
                modifier = Modifier.weight(1f),
            )
            StatusPill("데스크톱에서 설치", tokens.fg3)
        }
        if (template.isTwoStageDeepExecution) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                StatusPill(BotExecutionMode.TWO_STAGE_BADGE_KO, StatusTone.RUNNING)
            }
        }
        Text(
            text = template.summaryKo,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg2,
        )
        if (template.firstStepsKo.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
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
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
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
            )
        }
    }
}
