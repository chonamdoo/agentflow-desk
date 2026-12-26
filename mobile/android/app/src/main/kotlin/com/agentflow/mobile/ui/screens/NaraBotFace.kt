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
import com.agentflow.mobile.core.model.BotIdentity
import com.agentflow.mobile.core.model.BotSilhouette

internal val NARA_BOT_SILHOUETTES: List<BotSilhouette> = listOf(
    BotSilhouette.CIRCLE,
    BotSilhouette.DROP,
    BotSilhouette.TRI,
    BotSilhouette.CLOUD,
)

internal fun naraBotSilhouette(seed: String): BotSilhouette =
    when (BotIdentity.of(seed).silhouette) {
        BotSilhouette.CIRCLE, BotSilhouette.HEX -> BotSilhouette.CIRCLE
        BotSilhouette.DROP, BotSilhouette.EGG -> BotSilhouette.DROP
        BotSilhouette.TRI, BotSilhouette.SHIELD -> BotSilhouette.TRI
        BotSilhouette.CLOUD -> BotSilhouette.CLOUD
    }

internal fun naraBotHueSlot(seed: String): AgentHueSlot =
    when (BotIdentity.of(seed).hue) {
        AgentHueSlot.SLOT_1, AgentHueSlot.SLOT_2 -> AgentHueSlot.SLOT_1
        AgentHueSlot.SLOT_3 -> AgentHueSlot.SLOT_3
        AgentHueSlot.SLOT_4, AgentHueSlot.SLOT_6 -> AgentHueSlot.SLOT_4
        AgentHueSlot.SLOT_5, AgentHueSlot.SLOT_7 -> AgentHueSlot.SLOT_5
    }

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
        silhouette = naraBotSilhouette(seed),
        hueSlot = naraBotHueSlot(seed),
        groundColor = ground,
        size = size,
        showStatusPip = false,
        preset = identity.preset,
        modifier = modifier,
    )
}
