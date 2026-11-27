package com.agentflow.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity

@Composable
fun ScreenList(
    modifier: Modifier = Modifier,
    spacing: Dp = 12.dp,
    bottomPadding: Dp = 48.dp,
    applyImePadding: Boolean = true,
    content: LazyListScope.() -> Unit,
) {
    val tokens = AgentFlowTokens.colors
    LazyColumn(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.bg)
            .let { if (applyImePadding) it.imePadding() else it },
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 12.dp, bottom = bottomPadding),
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

@Composable
fun BotAvatar(
    seed: String,
    state: BotCharacterState,
    modifier: Modifier = Modifier,
    size: Dp = 44.dp,
    ground: Color = AgentFlowTokens.colors.s1,
) {
    val identity = BotIdentity.of(seed)
    BotCharacter(
        state = state,
        silhouette = identity.silhouette,
        hueSlot = identity.hue,
        groundColor = ground,
        size = size,
        modifier = modifier,
    )
}
