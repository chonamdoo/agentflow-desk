package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.agui.AgUiEvent
import com.agentflow.mobile.core.agui.AgUiRole
import com.agentflow.mobile.core.agui.AgUiRunOutcome
import com.agentflow.mobile.core.agui.AgUiStateReducer
import com.agentflow.mobile.core.agui.AgUiStreamState
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.NotificationDeepLinkBlockReason
import com.agentflow.mobile.core.model.NotificationDeepLinkGateState
import com.agentflow.mobile.core.model.NotificationDeepLinkRequest
import com.agentflow.mobile.core.model.NotificationDeepLinkTarget
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleArtifact
import com.agentflow.mobile.core.model.journey.AndroidCounterexampleShrinker
import com.agentflow.mobile.core.model.journey.AndroidCurrentRunProvenance
import com.agentflow.mobile.core.model.journey.AndroidJourneyActor
import com.agentflow.mobile.core.model.journey.AndroidJourneyCommand
import com.agentflow.mobile.core.model.journey.AndroidJourneyControlledMutation
import com.agentflow.mobile.core.model.journey.AndroidJourneyFailure
import com.agentflow.mobile.core.model.journey.AndroidJourneyGuardControl
import com.agentflow.mobile.core.model.journey.AndroidJourneyProvider
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayJudge
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayMode
import com.agentflow.mobile.core.model.journey.AndroidJourneyReplayVerdict
import com.agentflow.mobile.core.model.journey.AndroidJourneySideEffects
import com.agentflow.mobile.core.model.journey.AndroidJourneySigningKey
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.components.NotificationDeepLinkGateOverlay
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.ProjectSessionComposerLockReason
import com.agentflow.mobile.ui.screens.ThreadsScreen
import com.agentflow.mobile.ui.screens.projectSessionLockNoticeText
import com.agentflow.mobile.ui.screens.resolveProjectSessionComposerLockReason
import kotlinx.collections.immutable.persistentListOf
import kotlinx.collections.immutable.persistentSetOf
import kotlinx.collections.immutable.toImmutableList
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class StateJourneyUiContractTest {

    @get:Rule
    val composeRule = createComposeRule()

    private fun sampleApproval(id: String = "apr-893") = BotApprovalItem(
        approvalId = id,
        cardId = "apr:$id",
        botId = "bot-893",
        botDisplayName = "EA-893-Bot",
        runId = "run-893",
        actionId = "file.edit",
        descriptor = ActionDescriptor(
            toolName = "file.edit",
            actionClass = ActionClass.WRITE_LOCAL,
            target = "README.md",
            payloadSha256 = "a".repeat(64),
            policyEpoch = 1,
            reversible = true,
            tainted = false,
        ),
        botProseNote = "로컬 파일 수정 확인 요청",
        createdAtEpochMs = 1_765_000_000_000L,
        expiresAtEpochMs = 1_765_000_600_000L,
        cardState = CardState.NEEDS_YOU,
    )

    @Test
    fun readonlyApprovalScreenLocksMutationsWithZeroDispatches() {
        val dispatched = mutableListOf<InboxUiIntent>()
        val item = sampleApproval("apr-ro-893")
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = item,
                        inbox = InboxUiState(
                            approvals = persistentListOf(item),
                            readState = ApprovalScreenReadState.Authoritative,
                        ),
                        nowMs = 1_765_000_010_000L,
                        dispatch = { dispatched += it },
                        onBack = {},
                        scope = MobileScope.MOBILE_READONLY.wire,
                    )
                }
            }
        }
        composeRule.onNodeWithText("실행 잠김").assertIsDisplayed()
        composeRule.onNodeWithText("보기만 권한에서는 승인·거절할 수 없습니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인").onFirst().assertIsNotEnabled()
        composeRule.onAllNodesWithText("거절").onFirst().assertIsNotEnabled()
        assertEquals(0, dispatched.size)
    }

    @Test
    fun terminalApprovalScreenBlocksDuplicateDecisionC17() {
        val dispatched = mutableListOf<InboxUiIntent>()
        val item = sampleApproval("apr-term-893")
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = item,
                        inbox = InboxUiState(
                            approvals = persistentListOf(item),
                            terminalApprovalIds = persistentSetOf(item.approvalId),
                            readState = ApprovalScreenReadState.Authoritative,
                        ),
                        nowMs = 1_765_000_010_000L,
                        dispatch = { dispatched += it },
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                    )
                }
            }
        }
        composeRule.onNodeWithText("실행 잠김").assertIsDisplayed()
        composeRule.onNodeWithText("이 승인 요청은 이미 처리되었거나 만료되어 다시 실행할 수 없습니다.").assertIsDisplayed()
        composeRule.onAllNodesWithText("승인").onFirst().assertIsNotEnabled()
        composeRule.onAllNodesWithText("거절").onFirst().assertIsNotEnabled()
        assertEquals(0, dispatched.size)
    }

    @Test
    fun deepLinkOverlayBlocksHostMismatchAndDuplicateDeliveryFailClosed() {
        var dismissed = 0
        val request = NotificationDeepLinkRequest(
            target = NotificationDeepLinkTarget.Approval("apr-893"),
            deliveryId = "del-893",
        )
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    NotificationDeepLinkGateOverlay(
                        gate = NotificationDeepLinkGateState.Blocked(
                            request = request,
                            reason = NotificationDeepLinkBlockReason.CREDENTIAL_MISMATCH,
                            canRetryAuth = false,
                        ),
                        onAuthenticate = {},
                        onRetryAuth = {},
                        onDismiss = { dismissed += 1 },
                    )
                }
            }
        }
        composeRule.onNodeWithTag("notif-deeplink-lock-overlay").assertIsDisplayed()
        composeRule.onNodeWithText("다른 호스트·기기의 알림입니다").assertIsDisplayed()
        composeRule.onAllNodesWithTag("notif-deeplink-retry-auth-btn").assertCountEquals(0)
        composeRule.onNodeWithTag("notif-deeplink-dismiss-btn").performClick()
        assertEquals(1, dismissed)
    }

    @Test
    fun revokedThreadsScreenAndProjectSessionLocksSurfaceAuthExpiredAndReadOnlyC49C50() {
        var repairClicks = 0
        composeRule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ThreadsScreen(
                        bots = persistentListOf(),
                        rooms = persistentListOf(),
                        connected = true,
                        authExpired = true,
                        onOpenPairing = { repairClicks += 1 },
                        onOpenBot = {},
                    )
                }
            }
        }
        composeRule.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        composeRule.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        assertEquals(1, repairClicks)

        val authReason = resolveProjectSessionComposerLockReason(
            scope = MobileScope.MOBILE_STANDARD.wire,
            estopActive = false,
            hostMode = HostMode.NORMAL,
            authExpired = true,
        )
        assertEquals(ProjectSessionComposerLockReason.AUTH_EXPIRED, authReason)
        assertEquals(NaraReconnectionCopy.COMPOSER_CLEARED, projectSessionLockNoticeText(authReason!!))

        val readOnlyReason = resolveProjectSessionComposerLockReason(
            scope = MobileScope.MOBILE_READONLY.wire,
            estopActive = false,
            hostMode = HostMode.NORMAL,
            authExpired = false,
        )
        assertEquals(ProjectSessionComposerLockReason.READ_ONLY, readOnlyReason)
        assertEquals("보기만 권한에서는 메시지를 보낼 수 없습니다.", projectSessionLockNoticeText(readOnlyReason!!))
    }

    @Test
    fun agUiControlledMutationsC03AndC45ShrinkAndReproduceUnderSection45Contract() = runBlocking {
        val commands = listOf(
            AndroidJourneyCommand.ConfigChangeProcessRestoreAndDeepLink("tab:bots"),
            AndroidJourneyCommand.SendDisconnectAndCancel(
                provider = AndroidJourneyProvider("claude"),
                turnKey = "turn-ui-893",
                actor = AndroidJourneyActor.MOBILE_STANDARD,
            ),
            AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile(
                provider = AndroidJourneyProvider("codex"),
                sequenceKey = "seq-ui-893",
            ),
        )
        assertNull(evaluateAgUiCommands(commands, AndroidJourneyGuardControl.Enforced))

        val signingKey = AndroidJourneySigningKey("app-893-key", "app-unit-hmac-secret".toByteArray())
        val serverSha = "e".repeat(64)
        for (mutation in listOf(
            AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN,
            AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE,
        )) {
            val shrunk = AndroidCounterexampleShrinker.shrink(
                commands = commands,
                expectedFailureCode = mutation.violationCode,
            ) { candidate ->
                evaluateAgUiCommands(candidate, AndroidJourneyGuardControl.ObserveFault(mutation))
            }
            val failure = shrunk.failure
            assertNotNull(failure)
            assertEquals(mutation.violationCode, failure!!.failureCode)
            assertEquals(1, shrunk.minimal.size)

            val artifact = AndroidCounterexampleArtifact.create(
                seed = 893L,
                provider = AndroidJourneyProvider("claude"),
                buildId = "app-893-unit",
                commitSha = "local-head",
                serverBinSha256 = serverSha,
                controlledMutation = mutation,
                failureCode = failure.failureCode,
                originalCommands = commands,
                minimalCommands = shrunk.minimal,
                sideEffects = failure.sideEffects,
            ).signedWith(signingKey)

            val currentRun = AndroidCurrentRunProvenance.createSigned(
                commitSha = "local-head",
                buildId = "app-893-unit",
                serverBinSha256 = serverSha,
                runnerBinSha256 = "f".repeat(64),
                signingKey = signingKey,
            )
            val replayFailure = evaluateAgUiCommands(shrunk.minimal, AndroidJourneyGuardControl.ObserveFault(mutation))
            val verdict = AndroidJourneyReplayJudge.judge(
                recorded = artifact,
                currentRun = currentRun,
                replayFailure = replayFailure,
                mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                signingKey = signingKey,
            )
            assertEquals(AndroidJourneyReplayVerdict.REPRODUCED, verdict)
            assertEquals(1, verdict.exitCode)
            assertEquals(
                AndroidJourneyReplayVerdict.SIGNATURE_REJECTED,
                AndroidJourneyReplayJudge.judge(
                    recorded = artifact,
                    currentRun = currentRun.copy(buildId = "tampered-run"),
                    replayFailure = replayFailure,
                    mode = AndroidJourneyReplayMode.SAME_BUILD_ONLY,
                    signingKey = signingKey,
                ),
            )
        }
    }

    private fun evaluateAgUiCommands(
        commands: List<AndroidJourneyCommand>,
        guardControl: AndroidJourneyGuardControl,
    ): AndroidJourneyFailure? {
        var state = AgUiStreamState()
        var effects = AndroidJourneySideEffects()
        for ((idx, cmd) in commands.withIndex()) {
            when (cmd) {
                is AndroidJourneyCommand.SendDisconnectAndCancel -> {
                    val msgId = "m-${cmd.turnKey}-$idx"
                    state = AgUiStateReducer.reduce(state, AgUiEvent.RunStarted("t-1", cmd.turnKey, 10L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageStart(msgId, AgUiRole.ASSISTANT, 11L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageContent(msgId, "p1", 12L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageEnd(msgId, 13L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.RunError("t-1", cmd.turnKey, "cancelled", "cancelled", 14L))
                    val before = state.messages.firstOrNull { it.messageId == msgId }?.content
                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN)) {
                        state = state.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            messages = state.messages.map { m -> if (m.messageId == msgId) m.copy(completed = false) else m }.toImmutableList(),
                        )
                    }
                    state = AgUiStateReducer.reduce(state, AgUiEvent.RunStarted("t-1", cmd.turnKey, 15L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageContent(msgId, "late", 16L))
                    val after = state.messages.firstOrNull { it.messageId == msgId }?.content
                    if (state.isRunning || after != before) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C03_DELAYED_CHUNK_REVIVES_CANCELLED_TURN.violationCode,
                            detail = "revived cancelled turn",
                            sideEffects = effects,
                        )
                    }
                }
                is AndroidJourneyCommand.DisconnectDuplicateOutOfOrderReconcile -> {
                    val msgId = "m-${cmd.sequenceKey}-$idx"
                    state = AgUiStateReducer.reduce(state, AgUiEvent.RunStarted("t-1", cmd.sequenceKey, 20L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageStart(msgId, AgUiRole.ASSISTANT, 21L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageContent(msgId, "done", 22L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageEnd(msgId, 23L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.RunFinished("t-1", cmd.sequenceKey, AgUiRunOutcome.SUCCESS, null, null, 24L))
                    val finalText = state.messages.firstOrNull { it.messageId == msgId }?.content
                    if (guardControl == AndroidJourneyGuardControl.ObserveFault(AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE)) {
                        state = state.copy(
                            terminalRunIds = persistentSetOf(),
                            terminalMessageIds = persistentSetOf(),
                            messages = state.messages.map { m -> if (m.messageId == msgId) m.copy(completed = false) else m }.toImmutableList(),
                        )
                    }
                    state = AgUiStateReducer.reduce(state, AgUiEvent.RunStarted("t-1", cmd.sequenceKey, 20L))
                    state = AgUiStateReducer.reduce(state, AgUiEvent.TextMessageContent(msgId, "dup", 22L))
                    val current = state.messages.firstOrNull { it.messageId == msgId }
                    if (state.isRunning || current?.content != finalText || current?.completed != true) {
                        effects = effects.copy(deniedSideEffects = effects.deniedSideEffects + 1)
                        return AndroidJourneyFailure(
                            stepIndex = idx,
                            failureCode = AndroidJourneyControlledMutation.C45_RECONNECT_REGRESSES_COMPLETED_STATE.violationCode,
                            detail = "regressed completed state",
                            sideEffects = effects,
                        )
                    }
                }
                else -> Unit
            }
        }
        return null
    }
}
