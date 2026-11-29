package com.agentflow.mobile.ui.screens

import android.app.Activity
import android.content.Intent
import android.speech.RecognizerIntent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Mic
import androidx.compose.material.icons.outlined.Settings
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BrandLogo
import com.agentflow.mobile.core.designsystem.components.CardStateBadge
import com.agentflow.mobile.core.designsystem.components.DsCard
import com.agentflow.mobile.core.designsystem.components.NoticeBox
import com.agentflow.mobile.core.designsystem.components.NoticeTone
import com.agentflow.mobile.core.designsystem.components.StatusPill
import com.agentflow.mobile.core.designsystem.components.innerTopHighlight
import com.agentflow.mobile.core.designsystem.icons.DsIcons
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BoardCard
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.StatusTone
import com.agentflow.mobile.domain.mvi.BriefingReducer
import com.agentflow.mobile.domain.mvi.BriefingUiState
import com.agentflow.mobile.domain.mvi.HomeChatMessage
import com.agentflow.mobile.domain.mvi.HomeChatRole
import com.agentflow.mobile.domain.mvi.HomeContentState
import com.agentflow.mobile.domain.mvi.HomeUiState

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BriefingScreen(
    home: HomeUiState,
    state: BriefingUiState,
    unreadCount: Int,
    pendingConfirmCount: Int,
    estopActive: Boolean,
    nowMs: Long,
    onEdit: (String) -> Unit,
    onSend: (String?) -> Unit,
    onRetry: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenPairing: () -> Unit,
    onOpenApprovals: () -> Unit,
    hostStatus: HostStatus? = null,
    activeScope: String = "mobile:readonly",
    isResumingHost: Boolean = false,
    pendingQaCount: Int = 0,
    onResumeHost: () -> Unit = {},
    onOpenHostDetail: () -> Unit = {},
    onOpenQaList: () -> Unit = {},
    onOpenProjects: () -> Unit = {},
    onOpenBots: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val contentState = HomeContentState.from(home)
    val sessionId = (contentState as? HomeContentState.Loaded)?.snapshot?.orchestratorSessionId
    val canSend = BriefingReducer.canSend(state, sessionId)
    val topStatusPill = HomeBriefingHelpers.resolveTopStatusPill(
        contentState = contentState,
        estopActive = estopActive,
        pendingConfirmCount = pendingConfirmCount,
        hostStatus = hostStatus,
    )
    val heroStatusPill = HomeBriefingHelpers.resolveHeroStatusPill(
        contentState = contentState,
        estopActive = estopActive,
        pendingConfirmCount = pendingConfirmCount,
        pendingQaCount = pendingQaCount,
        hostStatus = hostStatus,
    )
    val attentionSection = HomeBriefingHelpers.buildAttentionSection(
        contentState = contentState,
        pendingConfirmCount = pendingConfirmCount,
        pendingQaCount = pendingQaCount,
        nowMs = nowMs,
    )
    val greeting = HomeBriefingHelpers.timeOfDayGreeting(nowMs)

    var showQuickMenu by rememberSaveable { mutableStateOf(false) }
    var showQuickActions by rememberSaveable { mutableStateOf(false) }

    val voice = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == Activity.RESULT_OK) {
            result.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()?.let(onEdit)
        }
    }

    val handlePillAction: (HomeStatusPillAction) -> Unit = { action ->
        when (action) {
            HomeStatusPillAction.OPEN_HALT -> onOpenHalt()
            HomeStatusPillAction.OPEN_PAIRING -> onOpenPairing()
            HomeStatusPillAction.RETRY -> onRetry()
            HomeStatusPillAction.OPEN_HOST_DETAIL -> onOpenHostDetail()
            HomeStatusPillAction.OPEN_APPROVALS -> onOpenApprovals()
            HomeStatusPillAction.OPEN_QA -> onOpenQaList()
            HomeStatusPillAction.OPEN_SETTINGS -> onOpenSettings()
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .imePadding(),
    ) {
        HomeTopChrome(
            statusPill = topStatusPill,
            onOpenDrawer = { showQuickMenu = true },
            onClickStatusPill = { handlePillAction(topStatusPill.action) },
        )

        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            val hasConversation = state.messages.isNotEmpty() || state.pendingPrompt != null
            if (hasConversation) {
                HomeConversationStream(
                    messages = state.messages,
                    pendingPrompt = state.pendingPrompt,
                    isSending = state.isSending,
                    attentionSection = attentionSection,
                    hostStatus = hostStatus,
                    activeScope = activeScope,
                    isResumingHost = isResumingHost,
                    onResumeHost = onResumeHost,
                    onOpenHostDetail = onOpenHostDetail,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                )
            } else {
                HomeIdleCanvas(
                    greeting = greeting,
                    heroStatusPill = heroStatusPill,
                    attentionSection = attentionSection,
                    isLoading = contentState == HomeContentState.Loading,
                    hostStatus = hostStatus,
                    activeScope = activeScope,
                    isResumingHost = isResumingHost,
                    onResumeHost = onResumeHost,
                    onOpenHostDetail = onOpenHostDetail,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                    onClickHeroPill = { heroStatusPill?.let { handlePillAction(it.action) } },
                )
            }
        }

        if (state.resultIsError && !state.resultMessage.isNullOrBlank()) {
            Box(modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
                NoticeBox(
                    title = state.resultMessage.orEmpty(),
                    body = "",
                    tone = NoticeTone.DANGER,
                )
            }
        }

        HomeFloatingComposer(
            value = state.input,
            canSend = canSend,
            isSending = state.isSending,
            onEdit = onEdit,
            onSend = { onSend(sessionId) },
            onOpenPlus = { showQuickActions = true },
        )
    }

    if (showQuickMenu) {
        HomeQuickMenuSheet(
            statusPill = topStatusPill,
            unreadCount = unreadCount,
            pendingQaCount = pendingQaCount,
            estopActive = estopActive,
            onDismiss = { showQuickMenu = false },
            onOpenProjects = {
                showQuickMenu = false
                onOpenProjects()
            },
            onOpenQaList = {
                showQuickMenu = false
                onOpenQaList()
            },
            onOpenNotifications = {
                showQuickMenu = false
                onOpenNotifications()
            },
            onOpenHalt = {
                showQuickMenu = false
                onOpenHalt()
            },
            onOpenSettings = {
                showQuickMenu = false
                onOpenSettings()
            },
            onOpenPairing = {
                showQuickMenu = false
                onOpenPairing()
            },
        )
    }

    if (showQuickActions) {
        HomeQuickActionsSheet(
            pendingConfirmCount = pendingConfirmCount,
            pendingQaCount = pendingQaCount,
            onDismiss = { showQuickActions = false },
            onLaunchVoice = {
                showQuickActions = false
                voice.launch(
                    Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        .putExtra(RecognizerIntent.EXTRA_LANGUAGE, "ko-KR"),
                )
            },
            onOpenApprovals = {
                showQuickActions = false
                onOpenApprovals()
            },
            onOpenProjects = {
                showQuickActions = false
                onOpenProjects()
            },
            onOpenBots = {
                showQuickActions = false
                onOpenBots()
            },
            onOpenQaList = {
                showQuickActions = false
                onOpenQaList()
            },
        )
    }
}

@Composable
private fun HomeTopChrome(
    statusPill: HomeStatusPill,
    onOpenDrawer: () -> Unit,
    onClickStatusPill: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FloatingDrawerButton(onClick = onOpenDrawer)
        FloatingConnectionStatusPill(
            pill = statusPill,
            onClick = onClickStatusPill,
        )
    }
}

@Composable
private fun FloatingDrawerButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "drawer-btn-scale",
    )
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.5f) else Color(0xFF12151B).copy(alpha = 0.14f)

    Box(
        modifier = modifier
            .size(44.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .semantics { contentDescription = "빠른 메뉴 열기" }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.CenterStart,
    ) {
        Box(
            modifier = Modifier
                .size(40.dp)
                .shadow(elevation = 4.dp, shape = CircleShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(CircleShape)
                .background(tokens.s2, CircleShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = CircleShape, borderColor = tokens.line2),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = DsIcons.DrawerMenu,
                contentDescription = null,
                tint = tokens.fg,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
private fun FloatingConnectionStatusPill(
    pill: HomeStatusPill,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val toneColor = tokens.toneColor(pill.tone)
    val textColor = tokens.accessibleToneTextColor(pill.tone)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "status-pill-scale",
    )
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.45f) else Color(0xFF12151B).copy(alpha = 0.12f)

    Box(
        modifier = modifier
            .heightIn(min = 44.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClick = onClick,
            ),
        contentAlignment = Alignment.CenterEnd,
    ) {
        Row(
            modifier = Modifier
                .heightIn(min = 34.dp)
                .shadow(elevation = 4.dp, shape = pillShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(pillShape)
                .background(tokens.s2, pillShape)
                .innerTopHighlight(highlightColor = tokens.hl, shape = pillShape, borderColor = tokens.line2)
                .padding(horizontal = 12.dp, vertical = 6.dp),
            horizontalArrangement = Arrangement.spacedBy(7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .clip(CircleShape)
                    .background(toneColor, CircleShape),
            )
            Text(
                text = pill.label,
                style = MaterialTheme.typography.labelLarge,
                color = textColor,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun HomeIdleCanvas(
    greeting: String,
    heroStatusPill: HomeStatusPill?,
    attentionSection: HomeAttentionSectionModel?,
    isLoading: Boolean,
    hostStatus: HostStatus?,
    activeScope: String,
    isResumingHost: Boolean,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    onClickHeroPill: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (hostStatus != null && hostStatus.mode != HostMode.NORMAL) {
            HostModeBanner(
                status = hostStatus,
                scope = activeScope,
                isResuming = isResumingHost,
                onResume = onResumeHost,
                onOpenDetail = onOpenHostDetail,
            )
        }

        if (attentionSection != null) {
            HomeAttentionSection(
                model = attentionSection,
                onOpenApprovals = onOpenApprovals,
                onOpenQaList = onOpenQaList,
            )
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f, fill = true)
                .heightIn(min = 240.dp),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                BrandLogo(
                    size = 40.dp,
                    withTileBackground = false,
                    tint = tokens.ember.copy(alpha = 0.90f),
                )
                Text(
                    text = greeting,
                    style = MaterialTheme.typography.displaySmall.copy(
                        fontWeight = FontWeight.SemiBold,
                    ),
                    color = tokens.fg,
                    textAlign = TextAlign.Center,
                )
                if (isLoading) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(14.dp),
                            strokeWidth = 2.dp,
                            color = tokens.fg3,
                        )
                        Text(
                            text = "현재 상태를 불러오는 중입니다",
                            style = MaterialTheme.typography.bodyMedium,
                            color = tokens.fg3,
                        )
                    }
                } else if (heroStatusPill != null) {
                    HeroActionPill(
                        pill = heroStatusPill,
                        onClick = onClickHeroPill,
                    )
                }
            }
        }
    }
}

@Composable
private fun HeroActionPill(
    pill: HomeStatusPill,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(AgentFlowRadius.pill)
    val toneColor = tokens.toneColor(pill.tone)
    val textColor = tokens.accessibleToneTextColor(pill.tone)

    Row(
        modifier = modifier
            .heightIn(min = 40.dp)
            .clip(pillShape)
            .background(toneColor.copy(alpha = 0.14f), pillShape)
            .border(1.dp, toneColor.copy(alpha = 0.30f), pillShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = pill.label,
            style = MaterialTheme.typography.labelLarge,
            color = textColor,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
        Icon(
            imageVector = DsIcons.Chevron,
            contentDescription = null,
            tint = textColor,
            modifier = Modifier.size(14.dp),
        )
    }
}

@Composable
private fun HomeConversationStream(
    messages: List<HomeChatMessage>,
    pendingPrompt: String?,
    isSending: Boolean,
    attentionSection: HomeAttentionSectionModel?,
    hostStatus: HostStatus?,
    activeScope: String,
    isResumingHost: Boolean,
    onResumeHost: () -> Unit,
    onOpenHostDetail: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val listState = rememberLazyListState()
    LaunchedEffect(messages.size, pendingPrompt, isSending) {
        val total = messages.size + (if (pendingPrompt != null) 1 else 0) + (if (attentionSection != null) 1 else 0)
        if (total > 0) {
            listState.animateScrollToItem(total - 1)
        }
    }

    LazyColumn(
        state = listState,
        modifier = modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        if (hostStatus != null && hostStatus.mode != HostMode.NORMAL) {
            item(key = "host-banner") {
                HostModeBanner(
                    status = hostStatus,
                    scope = activeScope,
                    isResuming = isResumingHost,
                    onResume = onResumeHost,
                    onOpenDetail = onOpenHostDetail,
                )
            }
        }
        if (attentionSection != null) {
            item(key = "attention-section") {
                HomeAttentionSection(
                    model = attentionSection,
                    onOpenApprovals = onOpenApprovals,
                    onOpenQaList = onOpenQaList,
                )
            }
        }
        items(
            items = messages,
            key = { it.id },
        ) { message ->
            when (message.role) {
                HomeChatRole.USER -> HomeUserBubble(text = message.text)
                HomeChatRole.ASSISTANT -> HomeAssistantProse(text = message.text)
            }
        }
        if (pendingPrompt != null) {
            item(key = "pending-turn") {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    HomeUserBubble(text = pendingPrompt)
                    if (isSending) {
                        HomeSendingIndicator()
                    }
                }
            }
        }
    }
}

@Composable
private fun HomeUserBubble(text: String) {
    val tokens = AgentFlowTokens.colors
    val bubbleShape = RoundedCornerShape(AgentFlowRadius.xl)
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.End,
    ) {
        Box(
            modifier = Modifier
                .widthIn(max = 312.dp)
                .clip(bubbleShape)
                .background(tokens.s2, bubbleShape)
                .innerTopHighlight(
                    highlightColor = tokens.hl,
                    shape = bubbleShape,
                    borderColor = tokens.line2,
                )
                .padding(horizontal = 14.dp, vertical = 10.dp),
        ) {
            Text(
                text = text,
                style = MaterialTheme.typography.bodyMedium,
                color = tokens.fg,
            )
        }
    }
}

@Composable
private fun HomeAssistantProse(text: String) {
    val tokens = AgentFlowTokens.colors
    Row(
        modifier = Modifier.fillMaxWidth().padding(end = 24.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.Top,
    ) {
        BrandLogo(
            size = 18.dp,
            withTileBackground = false,
            tint = tokens.ember,
            modifier = Modifier.padding(top = 2.dp),
        )
        Text(
            text = text,
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun HomeSendingIndicator() {
    val tokens = AgentFlowTokens.colors
    Row(
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(
            modifier = Modifier.size(16.dp),
            strokeWidth = 2.dp,
            color = tokens.ember,
        )
        Text(
            text = "전달하는 중…",
            style = MaterialTheme.typography.bodyMedium,
            color = tokens.fg3,
        )
    }
}

@Composable
private fun HomeAttentionSection(
    model: HomeAttentionSectionModel,
    onOpenApprovals: () -> Unit,
    onOpenQaList: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    var expanded by rememberSaveable { mutableStateOf(false) }
    val shape = RoundedCornerShape(AgentFlowRadius.lg)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(tokens.s1, shape)
            .border(1.dp, tokens.line, shape),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(role = Role.Button) { expanded = !expanded }
                .padding(horizontal = 14.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = model.title,
                    style = MaterialTheme.typography.labelLarge,
                    color = tokens.fg2,
                )
                StatusPill(
                    text = model.badgeText,
                    tone = if (model.pendingConfirmCount > 0 || model.pendingQaCount > 0) StatusTone.NEEDS else StatusTone.RUNNING,
                )
            }
            Icon(
                imageVector = if (expanded) DsIcons.ChevronUp else DsIcons.ChevronDown,
                contentDescription = if (expanded) "접기" else "펼치기",
                tint = tokens.fg3,
                modifier = Modifier.size(18.dp),
            )
        }

        AnimatedVisibility(
            visible = expanded,
            enter = fadeIn() + expandVertically(),
            exit = fadeOut() + shrinkVertically(),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, bottom = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                HorizontalDivider(thickness = 1.dp, color = tokens.line)
                model.summaryLines.forEach { line ->
                    Text(line, style = MaterialTheme.typography.bodyMedium, color = tokens.fg2)
                }
                model.cards.forEach { card ->
                    CompactWorkCardRow(
                        card = card,
                        onClick = onOpenApprovals,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (model.pendingConfirmCount > 0) {
                        CompactSectionLink(
                            label = "확인 ${model.pendingConfirmCount}건 보기",
                            onClick = onOpenApprovals,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    if (model.pendingQaCount > 0) {
                        CompactSectionLink(
                            label = "모바일 QA ${model.pendingQaCount}건",
                            onClick = onOpenQaList,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun CompactWorkCardRow(
    card: BoardCard,
    onClick: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    DsCard(onClick = onClick, contentPadding = 12) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f).padding(end = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = card.title,
                    style = MaterialTheme.typography.titleMedium,
                    color = tokens.fg,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (card.meta.isNotBlank()) {
                    Text(
                        text = card.meta,
                        style = MaterialTheme.typography.labelMedium,
                        color = tokens.fg3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            CardStateBadge(card.cardState)
        }
    }
}

@Composable
private fun CompactSectionLink(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val shape = RoundedCornerShape(AgentFlowRadius.md)
    Box(
        modifier = modifier
            .heightIn(min = 40.dp)
            .clip(shape)
            .background(tokens.s2, shape)
            .border(1.dp, tokens.line2, shape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = tokens.fg,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun HomeFloatingComposer(
    value: String,
    canSend: Boolean,
    isSending: Boolean,
    onEdit: (String) -> Unit,
    onSend: () -> Unit,
    onOpenPlus: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = AgentFlowTokens.colors
    val pillShape = RoundedCornerShape(28.dp)
    val shadowColor = if (tokens.isDark) Color.Black.copy(alpha = 0.55f) else Color(0xFF12151B).copy(alpha = 0.14f)
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val sendScale by animateFloatAsState(
        targetValue = if (canSend && pressed) AgentFlowMotion.CHIP_PRESS_SCALE else 1f,
        animationSpec = AgentFlowMotion.springSpec(),
        label = "home-send-scale",
    )

    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 6.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 52.dp)
                .shadow(elevation = 8.dp, shape = pillShape, ambientColor = shadowColor, spotColor = shadowColor)
                .clip(pillShape)
                .background(tokens.s2, pillShape)
                .innerTopHighlight(highlightColor = tokens.hl2, shape = pillShape, borderColor = tokens.line2)
                .padding(horizontal = 6.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(CircleShape)
                    .clickable(role = Role.Button, onClickLabel = "빠른 동작", onClick = onOpenPlus),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(34.dp)
                        .clip(CircleShape)
                        .background(tokens.s3, CircleShape)
                        .border(1.dp, tokens.line, CircleShape),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = DsIcons.Plus,
                        contentDescription = "빠른 동작",
                        tint = tokens.fg2,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            Box(
                modifier = Modifier
                    .weight(1f)
                    .padding(vertical = 10.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) {
                    Text(
                        text = "메시지나 작업을 입력하세요",
                        style = MaterialTheme.typography.bodyMedium,
                        color = tokens.fg4,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                BasicTextField(
                    value = value,
                    onValueChange = onEdit,
                    modifier = Modifier.fillMaxWidth(),
                    textStyle = MaterialTheme.typography.bodyMedium.copy(color = tokens.fg),
                    cursorBrush = SolidColor(tokens.fg),
                    maxLines = 4,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                    keyboardActions = KeyboardActions(onSend = { if (canSend) onSend() }),
                )
            }

            val sendBg = if (canSend) tokens.action else tokens.s3
            val sendFg = if (canSend) tokens.actionInk else tokens.fg4
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .graphicsLayer {
                        scaleX = sendScale
                        scaleY = sendScale
                    }
                    .clip(CircleShape)
                    .then(
                        if (canSend) {
                            Modifier.clickable(
                                interactionSource = interactionSource,
                                indication = null,
                                role = Role.Button,
                                onClickLabel = "보내기",
                                onClick = onSend,
                            )
                        } else {
                            Modifier
                        },
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(34.dp)
                        .clip(CircleShape)
                        .background(sendBg, CircleShape)
                        .then(
                            if (canSend) Modifier else Modifier.border(1.dp, tokens.line, CircleShape),
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    if (isSending) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            strokeWidth = 2.dp,
                            color = sendFg,
                        )
                    } else {
                        Icon(
                            imageVector = DsIcons.ArrowUp,
                            contentDescription = "보내기",
                            tint = sendFg,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeQuickMenuSheet(
    statusPill: HomeStatusPill,
    unreadCount: Int,
    pendingQaCount: Int,
    estopActive: Boolean,
    onDismiss: () -> Unit,
    onOpenProjects: () -> Unit,
    onOpenQaList: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenHalt: () -> Unit,
    onOpenSettings: () -> Unit,
    onOpenPairing: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = tokens.s3,
        shape = RoundedCornerShape(topStart = AgentFlowRadius.sheetTop, topEnd = AgentFlowRadius.sheetTop),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(bottom = 6.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    BrandLogo(size = 22.dp, withTileBackground = false, tint = tokens.ember)
                    Text(
                        text = "빠른 이동",
                        style = MaterialTheme.typography.headlineSmall,
                        color = tokens.fg,
                    )
                }
                StatusPill(text = statusPill.label, tone = statusPill.tone)
            }

            QuickMenuSheetRow(
                title = "프로젝트",
                subtitle = "진행 중인 작업 · PR과 변경 증거",
                icon = DsIcons.Folder,
                onClick = onOpenProjects,
            )
            QuickMenuSheetRow(
                title = "모바일 QA",
                subtitle = "검증 요청과 스크린샷 확인",
                icon = DsIcons.CheckCircle,
                badgeText = if (pendingQaCount > 0) "$pendingQaCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenQaList,
            )
            QuickMenuSheetRow(
                title = "알림",
                subtitle = "승인 요청과 작업 알림 내역",
                icon = DsIcons.Bell,
                badgeText = if (unreadCount > 0) "$unreadCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenNotifications,
            )
            QuickMenuSheetRow(
                title = "전체 봇 멈춤",
                subtitle = if (estopActive) "현재 모든 자동 작업이 멈춰 있습니다" else "긴급 정지 및 해제",
                icon = DsIcons.Stop,
                iconTint = tokens.failed,
                badgeText = if (estopActive) "정지 중" else null,
                badgeTone = StatusTone.FAILED,
                onClick = onOpenHalt,
            )
            HorizontalDivider(thickness = 1.dp, color = tokens.line, modifier = Modifier.padding(vertical = 2.dp))
            QuickMenuSheetRow(
                title = "설정",
                subtitle = "알림 · 사용량 · 연결된 기기",
                icon = Icons.Outlined.Settings,
                onClick = onOpenSettings,
            )
            QuickMenuSheetRow(
                title = "기기 연결",
                subtitle = "QR 스캔 또는 수동 호스트 연결",
                icon = DsIcons.QrGrid,
                onClick = onOpenPairing,
            )
        }
    }
}

@Composable
private fun QuickMenuSheetRow(
    title: String,
    subtitle: String,
    icon: ImageVector,
    onClick: () -> Unit,
    iconTint: Color = AgentFlowTokens.colors.fg2,
    badgeText: String? = null,
    badgeTone: StatusTone = StatusTone.IDLE,
) {
    val tokens = AgentFlowTokens.colors
    val rowShape = RoundedCornerShape(AgentFlowRadius.lg)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .clip(rowShape)
            .background(tokens.s2, rowShape)
            .border(1.dp, tokens.line, rowShape)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = iconTint, modifier = Modifier.size(20.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, color = tokens.fg)
            Text(subtitle, style = MaterialTheme.typography.labelMedium, color = tokens.fg3)
        }
        if (badgeText != null) {
            StatusPill(text = badgeText, tone = badgeTone)
        } else {
            Icon(DsIcons.Chevron, contentDescription = null, tint = tokens.fg3, modifier = Modifier.size(18.dp))
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeQuickActionsSheet(
    pendingConfirmCount: Int,
    pendingQaCount: Int,
    onDismiss: () -> Unit,
    onLaunchVoice: () -> Unit,
    onOpenApprovals: () -> Unit,
    onOpenProjects: () -> Unit,
    onOpenBots: () -> Unit,
    onOpenQaList: () -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = tokens.s3,
        shape = RoundedCornerShape(topStart = AgentFlowRadius.sheetTop, topEnd = AgentFlowRadius.sheetTop),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = "빠른 동작",
                style = MaterialTheme.typography.headlineSmall,
                color = tokens.fg,
                modifier = Modifier.padding(bottom = 4.dp),
            )
            QuickMenuSheetRow(
                title = "음성으로 입력",
                subtitle = "음성은 지시 입력만 받으며 승인·정지 해제는 직접 눌러야 합니다",
                icon = Icons.Outlined.Mic,
                onClick = onLaunchVoice,
            )
            QuickMenuSheetRow(
                title = "확인함 열기",
                subtitle = "승인이 필요한 요청 검토",
                icon = DsIcons.TabApprovals,
                badgeText = if (pendingConfirmCount > 0) "$pendingConfirmCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenApprovals,
            )
            QuickMenuSheetRow(
                title = "봇 대화",
                subtitle = "개별 봇과 대화 및 작업 상태 확인",
                icon = DsIcons.TabBots,
                onClick = onOpenBots,
            )
            QuickMenuSheetRow(
                title = "프로젝트",
                subtitle = "프로젝트별 변경 Diff와 증거 보기",
                icon = DsIcons.TabProjects,
                onClick = onOpenProjects,
            )
            QuickMenuSheetRow(
                title = "모바일 QA",
                subtitle = "모바일 검증 대기 및 결과 확인",
                icon = DsIcons.CheckCircle,
                badgeText = if (pendingQaCount > 0) "$pendingQaCount" else null,
                badgeTone = StatusTone.NEEDS,
                onClick = onOpenQaList,
            )
        }
    }
}
