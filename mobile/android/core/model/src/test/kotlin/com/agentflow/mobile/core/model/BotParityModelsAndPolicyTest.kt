package com.agentflow.mobile.core.model

import kotlinx.collections.immutable.persistentListOf
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class BotParityModelsAndPolicyTest {

    @Test
    fun actionGatingEnforcesMobileReadonlyBootHoldAndGlobalHalt() {
        // mobile:standard on normal host without estop -> allowed
        assertTrue(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertTrue(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertTrue(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertTrue(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertTrue(BotControlPolicy.canResolveWorkflowHandoff("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL))
        assertTrue(BotControlPolicy.canApproveOutboundSend("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL))
        assertTrue(BotControlPolicy.canResolveBrowserWall("mobile:standard", estopActive = false, hostMode = HostMode.NORMAL))

        // mobile:readonly -> ALL mutations disabled
        assertFalse(BotControlPolicy.canToggleBotState("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertFalse(BotControlPolicy.canToggleRoutine("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL, currentlyPaused = false))
        assertFalse(BotControlPolicy.canResolveWorkflowHandoff("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canApproveOutboundSend("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canResolveBrowserWall("mobile:readonly", estopActive = false, hostMode = HostMode.NORMAL))

        // 전체 봇 멈춤 (estopActive = true) -> ALL mutations disabled
        assertFalse(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertFalse(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL, currentlyPaused = true))
        assertFalse(BotControlPolicy.canResolveWorkflowHandoff("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canApproveOutboundSend("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL))
        assertFalse(BotControlPolicy.canResolveBrowserWall("mobile:standard", estopActive = true, hostMode = HostMode.NORMAL))

        // boot-hold -> outbound send approval disabled, resuming paused bot/routine disabled, pausing allowed
        assertFalse(BotControlPolicy.canApproveOutboundSend("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD))
        assertFalse(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = true))
        assertTrue(BotControlPolicy.canToggleBotState("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = false))
        assertFalse(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = true))
        assertTrue(BotControlPolicy.canToggleRoutine("mobile:standard", estopActive = false, hostMode = HostMode.BOOT_HOLD, currentlyPaused = false))
    }

    @Test
    fun browserCapabilityAndCaptchaWallUseCanonicalCopyWithZeroBypass() {
        val readOnly = BotBrowserCapabilityState(readEnabled = true, interactEnabled = false)
        assertEquals("내장 브라우저 · 읽기 전용", readOnly.capabilityPillKo)
        assertEquals("로컬 · 클라우드 지원", readOnly.availabilityPillKo)

        val interactive = BotBrowserCapabilityState(readEnabled = true, interactEnabled = true)
        assertEquals("내장 브라우저 · 조작 포함 (매번 확인)", interactive.capabilityPillKo)

        val wall = BotBrowserWallAlert(
            botId = "bot-1",
            wallKind = BotBrowserWallKind.CAPTCHA,
            url = "https://example.com",
            origin = "https://example.com",
            siteEtld1 = "example.com",
            signal = "recaptcha",
            message = BotBrowserWallAlert.HEADLINE_KO,
        )
        assertEquals("보안 확인이 필요해 브라우저 작업을 멈췄습니다", wall.headlineKo)
        assertEquals("작업 끝내기", BotBrowserWallAlert.FINISH_LABEL_KO)
        assertEquals("그만두기", BotBrowserWallAlert.ABORT_LABEL_KO)
        assertEquals("나중에", BotBrowserWallAlert.LATER_LABEL_KO)
    }

    @Test
    fun workflowStatusAndOutboundSendPreviewExposeExpectedLabels() {
        assertTrue(WorkflowRunStatus.WAITING_HANDOFF.requiresOwnerAction)
        assertTrue(WorkflowRunStatus.NEEDS_YOU.requiresOwnerAction)
        assertFalse(WorkflowRunStatus.RUNNING.requiresOwnerAction)

        val preview = OutboundSendPreview(
            connectorId = "conn-gmail-1",
            kind = ExternalConnectorKind.GMAIL,
            accountLabel = "ops@example.com",
            recipientsOrTarget = persistentListOf("alice@example.com", "bob@example.com"),
            subject = "주간 보고서",
            bodyPreview = "이번 주 진행 내역입니다.",
            attachmentCount = 1,
            attachmentSha256s = persistentListOf("abcdef0123456789"),
            payloadSha256 = "0".repeat(64),
        )
        assertEquals("Gmail", preview.kind.labelKo)
        assertEquals(2, preview.recipientsOrTarget.size)
        assertEquals(1, preview.attachmentCount)
    }
}
