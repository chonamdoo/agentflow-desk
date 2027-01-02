package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotIdentity

@Composable
internal fun NaraBotFace(
    seed: String,
    state: BotCharacterState,
    modifier: Modifier = Modifier,
    size: Dp = AgentFlowComponentSize.avatarSm,
    ground: Color = AgentFlowTokens.colors.s1,
) {
    val identity = BotIdentity.of(seed)
    BotCharacter(
        state = state,
        silhouette = identity.silhouette,
        hueSlot = identity.hue,
        groundColor = ground,
        size = size,
        showStatusPip = false,
        preset = identity.preset,
        modifier = modifier,
    )
}
