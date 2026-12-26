package com.agentflow.mobile.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import com.agentflow.mobile.core.designsystem.components.BotCharacter
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTokens
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotSilhouette
import kotlin.math.abs

internal val NARA_BOT_SILHOUETTES: List<BotSilhouette> = listOf(
    BotSilhouette.CIRCLE,
    BotSilhouette.DROP,
    BotSilhouette.TRI,
    BotSilhouette.CLOUD,
)

private val NARA_BOT_HUE_SLOTS: List<AgentHueSlot> = listOf(
    AgentHueSlot.SLOT_1,
    AgentHueSlot.SLOT_3,
    AgentHueSlot.SLOT_4,
    AgentHueSlot.SLOT_5,
)

internal fun naraBotSilhouette(seed: String): BotSilhouette =
    NARA_BOT_SILHOUETTES[abs(seed.hashCode()) % NARA_BOT_SILHOUETTES.size]

internal fun naraBotHueSlot(seed: String): AgentHueSlot =
    when (naraBotSilhouette(seed)) {
        BotSilhouette.CIRCLE -> if (abs(seed.hashCode()) % 2 == 0) AgentHueSlot.SLOT_1 else AgentHueSlot.SLOT_5
        BotSilhouette.DROP -> AgentHueSlot.SLOT_3
        BotSilhouette.TRI -> AgentHueSlot.SLOT_4
        BotSilhouette.CLOUD -> AgentHueSlot.SLOT_5
        else -> NARA_BOT_HUE_SLOTS[abs(seed.hashCode()) % NARA_BOT_HUE_SLOTS.size]
    }

@Composable
internal fun NaraBotFace(
    seed: String,
    state: BotCharacterState,
    modifier: Modifier = Modifier,
    size: Dp = AgentFlowComponentSize.avatarSm,
    ground: Color = AgentFlowTokens.colors.s1,
) {
    BotCharacter(
        state = state,
        silhouette = naraBotSilhouette(seed),
        hueSlot = naraBotHueSlot(seed),
        groundColor = ground,
        size = size,
        showStatusPip = false,
        preset = null,
        modifier = modifier,
    )
}
