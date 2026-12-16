package com.agentflow.mobile.core.designsystem

import com.agentflow.mobile.core.designsystem.theme.AgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.AgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowDuration
import com.agentflow.mobile.core.designsystem.theme.AgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.AgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.AgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.AgentFlowRadius
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowBorder
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowComponentSize
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowDarkColors
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowDuration
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowLightColors
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowMotion
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowOpacity
import com.agentflow.mobile.core.designsystem.theme.GeneratedAgentFlowRadius
import com.agentflow.mobile.core.model.StatusTone
import org.junit.Assert.assertEquals
import org.junit.Test

class Ds6CommonTokensWiringTest {

    @Test
    fun darkAndLightColorsDelegateDirectlyToGeneratedTokens() {
        assertEquals(GeneratedAgentFlowDarkColors.bg, AgentFlowDarkColors.bg)
        assertEquals(GeneratedAgentFlowDarkColors.running, AgentFlowDarkColors.running)
        assertEquals(GeneratedAgentFlowDarkColors.done, AgentFlowDarkColors.done)
        assertEquals(GeneratedAgentFlowDarkColors.failed, AgentFlowDarkColors.failed)
        assertEquals(GeneratedAgentFlowDarkColors.action, AgentFlowDarkColors.action)
        assertEquals(GeneratedAgentFlowDarkColors.ring, AgentFlowDarkColors.ring)
        assertEquals(GeneratedAgentFlowDarkColors.running, AgentFlowDarkColors.toneColor(StatusTone.RUNNING))
        assertEquals(GeneratedAgentFlowDarkColors.done, AgentFlowDarkColors.toneColor(StatusTone.DONE))

        assertEquals(GeneratedAgentFlowLightColors.bg, AgentFlowLightColors.bg)
        assertEquals(GeneratedAgentFlowLightColors.running, AgentFlowLightColors.running)
        assertEquals(GeneratedAgentFlowLightColors.done, AgentFlowLightColors.done)
        assertEquals(GeneratedAgentFlowLightColors.failed, AgentFlowLightColors.failed)
        assertEquals(GeneratedAgentFlowLightColors.action, AgentFlowLightColors.action)
        assertEquals(GeneratedAgentFlowLightColors.ring, AgentFlowLightColors.ring)
        assertEquals(GeneratedAgentFlowLightColors.running, AgentFlowLightColors.toneColor(StatusTone.RUNNING))
        assertEquals(GeneratedAgentFlowLightColors.done, AgentFlowLightColors.toneColor(StatusTone.DONE))
    }

    @Test
    fun primitiveSizesBordersRadiiOpacityAndMotionDelegateToGeneratedTokens() {
        assertEquals(GeneratedAgentFlowRadius.xs, AgentFlowRadius.xs)
        assertEquals(GeneratedAgentFlowRadius.sm, AgentFlowRadius.sm)
        assertEquals(GeneratedAgentFlowRadius.md, AgentFlowRadius.md)
        assertEquals(GeneratedAgentFlowRadius.lg, AgentFlowRadius.lg)
        assertEquals(GeneratedAgentFlowRadius.xl, AgentFlowRadius.xl)
        assertEquals(GeneratedAgentFlowRadius.xxl, AgentFlowRadius.xxl)
        assertEquals(GeneratedAgentFlowRadius.pill, AgentFlowRadius.pill)

        assertEquals(GeneratedAgentFlowBorder.hairline, AgentFlowBorder.hairline)
        assertEquals(GeneratedAgentFlowBorder.focus, AgentFlowBorder.focus)
        assertEquals(GeneratedAgentFlowBorder.thick, AgentFlowBorder.thick)

        assertEquals(GeneratedAgentFlowDuration.dur1Ms, AgentFlowDuration.dur1Ms)
        assertEquals(GeneratedAgentFlowDuration.dur2Ms, AgentFlowDuration.dur2Ms)
        assertEquals(GeneratedAgentFlowDuration.dur3Ms, AgentFlowDuration.dur3Ms)
        assertEquals(GeneratedAgentFlowDuration.dur4Ms, AgentFlowDuration.dur4Ms)

        assertEquals(GeneratedAgentFlowMotion.PRESS_SCALE, AgentFlowMotion.PRESS_SCALE, 0f)

        assertEquals(GeneratedAgentFlowOpacity.TINT_BG, AgentFlowOpacity.TINT_BG, 0f)
        assertEquals(GeneratedAgentFlowOpacity.TINT_BORDER, AgentFlowOpacity.TINT_BORDER, 0f)
        assertEquals(GeneratedAgentFlowOpacity.DISABLED, AgentFlowOpacity.DISABLED, 0f)
        assertEquals(GeneratedAgentFlowOpacity.MUTED, AgentFlowOpacity.MUTED, 0f)
        assertEquals(GeneratedAgentFlowOpacity.SCRIM, AgentFlowOpacity.SCRIM, 0f)

        assertEquals(GeneratedAgentFlowComponentSize.iconSm, AgentFlowComponentSize.iconSm)
        assertEquals(GeneratedAgentFlowComponentSize.iconMd, AgentFlowComponentSize.iconMd)
        assertEquals(GeneratedAgentFlowComponentSize.iconLg, AgentFlowComponentSize.iconLg)
        assertEquals(GeneratedAgentFlowComponentSize.controlSm, AgentFlowComponentSize.controlSm)
        assertEquals(GeneratedAgentFlowComponentSize.controlMd, AgentFlowComponentSize.controlMd)
        assertEquals(GeneratedAgentFlowComponentSize.controlLg, AgentFlowComponentSize.controlLg)
        assertEquals(GeneratedAgentFlowComponentSize.avatarSm, AgentFlowComponentSize.avatarSm)
        assertEquals(GeneratedAgentFlowComponentSize.avatarMd, AgentFlowComponentSize.avatarMd)
    }
}
