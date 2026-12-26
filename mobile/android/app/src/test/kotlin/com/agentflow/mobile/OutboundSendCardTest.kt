package com.agentflow.mobile

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AgentHueSlot
import com.agentflow.mobile.core.model.ApprovalReadFailureKind
import com.agentflow.mobile.core.model.ApprovalScopeChoice
import com.agentflow.mobile.core.model.ApprovalScreenReadState
import com.agentflow.mobile.core.model.BotCharacterState
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.core.model.BotSummary
import com.agentflow.mobile.core.model.CardState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.model.OutboundSendCard
import com.agentflow.mobile.core.model.OutboundSendPhase
import com.agentflow.mobile.core.model.OutboundSendResult
import com.agentflow.mobile.domain.mvi.BotLiveUiState
import com.agentflow.mobile.domain.mvi.InboxUiEffect
import com.agentflow.mobile.domain.mvi.InboxUiIntent
import com.agentflow.mobile.domain.mvi.InboxUiState
import com.agentflow.mobile.ui.collectInboxEffects
import com.agentflow.mobile.ui.screens.ApprovalScreen
import com.agentflow.mobile.ui.screens.BotThreadScreen
import com.agentflow.mobile.ui.screens.approvalCard
import com.agentflow.mobile.ui.screens.botApprovalCards
import com.agentflow.mobile.ui.screens.outboundSendReadState
import java.io.File
import java.io.FileOutputStream
import kotlinx.collections.immutable.persistentMapOf
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class OutboundSendCardTest {
    @get:Rule
    val compose = createComposeRule()

    private val pending = outboundSendItem()
    private val approved = outboundSendItem(awaitingSend = true)
    private var item by mutableStateOf<BotApprovalItem?>(pending)
    private var inbox by mutableStateOf(InboxUiState())
    private var scope by mutableStateOf(MobileScope.MOBILE_STANDARD.wire)
    private var estop by mutableStateOf(false)
    private val intents = mutableListOf<InboxUiIntent>()

    private fun show() = compose.setContent {
        val density = LocalDensity.current
        CompositionLocalProvider(LocalDensity provides Density(density.density, fontScale = 2f)) {
            AgentFlowTheme {
                Box(Modifier.width(360.dp).fillMaxSize()) {
                    ApprovalScreen(
                        item = item,
                        inbox = inbox,
                        nowMs = pending.createdAtEpochMs,
                        dispatch = { intents += it },
                        onBack = {},
                        scope = scope,
                        estopActive = estop,
                    )
                }
            }
        }
    }

    private fun phase(phase: OutboundSendPhase, isApproved: Boolean = true) {
        compose.runOnIdle {
            inbox = InboxUiState(
                pendingApprovalIds = if (phase is OutboundSendPhase.Settled) emptySet() else setOf("send-1"),
                outboundSends = mapOf("send-1" to OutboundSendCard(pending, isApproved, phase)),
            )
        }
        compose.waitForIdle()
    }

    private fun settled(result: OutboundSendResult, isApproved: Boolean = true) =
        phase(OutboundSendPhase.Settled(result), isApproved)

    private fun shows(vararg texts: String) = texts.forEach { text ->
        val bounds = compose.onAllNodesWithText(text, substring = true).onFirst()
            .performScrollTo().assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$text $bounds", bounds.left >= 0.dp && bounds.right <= 360.dp)
    }

    private fun hides(vararg labels: String) = labels.forEach { label ->
        assertTrue(label, compose.onAllNodesWithText(label).fetchSemanticsNodes().isEmpty())
    }

    @Test
    fun theCardMovesFromApprovingToSendingToSent() {
        show()
        shows("acme_chat")
        hides("Slack", "보내기", "다시 보내기")
        compose.onNodeWithText("승인").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf<InboxUiIntent>(InboxUiIntent.RequestDecision(pending, ApprovalScopeChoice.ONCE)), intents.toList())

        phase(OutboundSendPhase.Approving, isApproved = false)
        shows("승인하고 있어요", "아직 나가지 않았어요")
        hides("승인", "거절", "보냈어요")

        phase(OutboundSendPhase.Sending)
        shows("메시지를 보내고 있어요", "1분 넘게 걸릴 수 있어요")
        compose.onNodeWithText("보내는 중").performScrollTo().assertIsNotEnabled()
        hides("승인", "거절", "보냈어요", "다시 보내기", "결과 확인")

        settled(OutboundSendResult.Sent())
        shows("보냈어요", "acme_chat · C_TEAM")
        hides("승인", "거절", "보내기", "다시 보내기", "결과 확인", "보내는 중")
    }

    @Test
    fun aFailedSendShowsTheReasonAndOffersANewApprovalOnlyWhenThereIsOne() {
        show()
        settled(OutboundSendResult.NotSent("slack API error: channel_not_found", "send-2"))
        shows("메시지를 보내지 못했어요", "slack API error: channel_not_found", "새 카드에서 한 번 더 승인해 주세요")
        compose.onNodeWithText("다시 보내기").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf<InboxUiIntent>(InboxUiIntent.OpenOutboundSendRetry("send-1")), intents.toList())

        settled(OutboundSendResult.NotSent("binding was removed"))
        shows("메시지를 보내지 못했어요", "binding was removed")
        hides("다시 보내기", "승인", "보내기", "결과 확인")

        settled(OutboundSendResult.NotSent("전체 봇 멈춤이 켜져 있어 보내지 않았습니다."))
        shows("메시지를 보내지 못했어요", "전체 봇 멈춤이 켜져 있어 보내지 않았습니다.")
        hides("다시 보내기", "승인", "보내기", "결과 확인")
    }

    @Test
    fun anUnknownResultHasNoButtonAndIsNotShownAsSent() {
        show()
        settled(OutboundSendResult.Unknown("Sending started, but its result was never recorded"))
        shows("보냈는지 확인하지 못했어요", "Sending started, but its result was never recorded")
        hides("다시 보내기", "보내기", "결과 확인", "승인", "보냈어요", "메시지를 보내지 못했어요")
    }

    @Test
    fun aMissingAnswerIsUnknownAndCanOnlyBeChecked() {
        show()
        settled(OutboundSendResult.Unanswered)
        shows("보냈는지 확인하지 못했어요")
        hides("다시 보내기", "보내기", "승인", "보냈어요", "메시지를 보내지 못했어요")
        compose.onNodeWithText("결과 확인").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf<InboxUiIntent>(InboxUiIntent.CheckOutboundSend("send-1")), intents.toList())
    }

    @Test
    fun anApprovedCardOffersOnlyTheSend() {
        item = approved
        show()
        shows("아직 보내지 않았어요")
        hides("승인", "거절", "보냈어요")
        compose.onNodeWithText("보내기").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf<InboxUiIntent>(InboxUiIntent.RequestDecision(approved, ApprovalScopeChoice.ONCE)), intents.toList())

        settled(OutboundSendResult.Refused("이 기기의 권한으로는 할 수 없습니다."))
        shows("승인했지만 보내지 않았어요", "이 기기의 권한으로는 할 수 없습니다.")
        compose.onNodeWithText("보내기").performScrollTo().assertIsEnabled()
    }

    @Test
    fun aRefusedSendThatLeftTheListKeepsItsSendButton() {
        show()
        settled(OutboundSendResult.Refused("지금은 보낼 수 없습니다."))
        shows("승인했지만 보내지 않았어요", "지금은 보낼 수 없습니다.")
        hides("승인", "거절")
        compose.onNodeWithText("보내기").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf<InboxUiIntent>(InboxUiIntent.RequestDecision(pending, ApprovalScopeChoice.ONCE)), intents.toList())
    }

    @Test
    fun aViewOnlyPhoneKeepsTheButtonsAndSaysWhy() {
        scope = MobileScope.MOBILE_READONLY.wire
        show()
        compose.onNodeWithText("승인").performScrollTo().assertIsNotEnabled()
        shows("보기만 권한에서는 승인·거절할 수 없습니다.")
        compose.runOnIdle { item = approved }
        compose.onNodeWithText("보내기").performScrollTo().assertIsNotEnabled()
        shows("보기만 권한에서는 승인·거절할 수 없습니다.")
        assertTrue(intents.isEmpty())
    }

    @Test
    fun duringAGlobalStopTheResultCanBeCheckedButNothingNewIsSent() {
        estop = true
        show()
        settled(OutboundSendResult.Unanswered)
        hides("실행 잠김", "보내기", "승인")
        compose.onNodeWithText("결과 확인").performScrollTo().assertIsEnabled().performClick()
        assertEquals(listOf<InboxUiIntent>(InboxUiIntent.CheckOutboundSend("send-1")), intents.toList())

        settled(OutboundSendResult.Refused("막혔습니다."))
        compose.onNodeWithText("보내기").performScrollTo().assertIsNotEnabled()
        shows("전체 봇 멈춤이 켜져 있어")

        compose.runOnIdle { scope = MobileScope.MOBILE_READONLY.wire }
        settled(OutboundSendResult.Unanswered)
        compose.onNodeWithText("결과 확인").performScrollTo().assertIsNotEnabled()
        shows("실행 잠김")
    }

    @Test
    fun theBotChatKeepsTheSendCardWhenTheListCannotBeRead() {
        val state = InboxUiState(
            readState = ApprovalScreenReadState.Error(ApprovalReadFailureKind.OFFLINE, "offline"),
            outboundSends = mapOf(
                "send-1" to OutboundSendCard(pending, true, OutboundSendPhase.Settled(OutboundSendResult.Unanswered)),
            ),
        )
        val other = outboundSendItem("send-9")
        compose.setContent {
            AgentFlowTheme {
                BotThreadScreen(
                    bot = BotSummary(
                        botId = "bot-1",
                        slug = "bot-1",
                        displayName = "알림 봇",
                        role = "worker",
                        cardState = CardState.IDLE,
                        characterState = BotCharacterState.IDLE,
                        hueSlot = AgentHueSlot.SLOT_1,
                        policyEpoch = 3,
                    ),
                    live = BotLiveUiState(),
                    approvals = botApprovalCards(listOf(other), state, "bot-1"),
                    inbox = state,
                    nowMs = pending.createdAtEpochMs,
                    dispatchInbox = { intents += it },
                    formStates = persistentMapOf(),
                    onSubmitForm = { _, _ -> },
                    onLoadModels = { Result.success(emptyList()) },
                    onSelectModel = {},
                    onOpenApproval = {},
                    onBack = {},
                )
            }
        }
        compose.onNodeWithText("결과 확인").performScrollTo().assertIsDisplayed()
        hides("승인")
    }

    @Test
    fun aFinishedSendStaysOnItsCardAfterTheListDropsIt() {
        val done = OutboundSendCard(pending, approved = true, phase = OutboundSendPhase.Settled(OutboundSendResult.NotSent("no", "send-2")))
        val state = InboxUiState(outboundSends = mapOf("send-1" to done))
        assertEquals(pending, approvalCard(emptyList(), state, "send-1"))
        assertNull(approvalCard(emptyList(), InboxUiState(), "send-1"))
        assertEquals(listOf(pending), botApprovalCards(emptyList(), state, "bot-1").toList())
        assertEquals(listOf(approved), botApprovalCards(listOf(approved), state, "bot-1").toList())
        assertTrue(botApprovalCards(emptyList(), state, "bot-2").isEmpty())

        val offline = ApprovalScreenReadState.Error(ApprovalReadFailureKind.OFFLINE, "offline")
        val ready = ApprovalScreenReadState.Authoritative
        assertEquals(ready, outboundSendReadState(offline, state, "send-1", isRefreshing = false, isListed = false))
        assertEquals(offline, outboundSendReadState(offline, state, "send-9", isRefreshing = false, isListed = false))
        assertEquals(
            ApprovalScreenReadState.Loading,
            outboundSendReadState(ready, state, "send-2", isRefreshing = true, isListed = false),
        )
        assertEquals(ready, outboundSendReadState(ready, state, "send-2", isRefreshing = false, isListed = true))
    }

    @OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun snackbarDoesNotBlockOpenApprovalOrRefresh() = runTest {
        val effects = MutableSharedFlow<InboxUiEffect>(extraBufferCapacity = 4)
        val snackbarHostState = SnackbarHostState()
        val opened = mutableListOf<String>()
        var refreshed = 0
        val job = launch {
            collectInboxEffects(
                effects = effects,
                snackbarHostState = snackbarHostState,
                onRefreshApprovals = { refreshed += 1 },
                onOpenApproval = { opened += it },
            )
        }
        runCurrent()
        effects.emit(InboxUiEffect.ShowMessage("보내지 못했어요", isRefusal = true))
        effects.emit(InboxUiEffect.OpenApproval("send-2"))
        effects.emit(InboxUiEffect.RefreshApprovals)
        runCurrent()
        assertEquals(listOf("send-2"), opened)
        assertEquals(1, refreshed)
        job.cancel()
    }

    @Test
    @GraphicsMode(GraphicsMode.Mode.NATIVE)
    @Config(sdk = [34], qualifiers = "w320dp-h1100dp-xhdpi")
    fun captureOutboundSendStatesLightAndDark320() {
        val outDir = File("build/reports/screenshots/pr-3024")
        outDir.mkdirs()
        var dark by mutableStateOf(false)
        var cardState by mutableStateOf(
            InboxUiState(
                outboundSends = mapOf(
                    pending.approvalId to OutboundSendCard(
                        pending,
                        approved = true,
                        phase = OutboundSendPhase.Settled(OutboundSendResult.NotSent("연결이 끊겼어요.", "send-2")),
                    ),
                ),
            ),
        )
        var hostView: View? = null
        compose.setContent {
            hostView = LocalView.current
            AgentFlowTheme(darkTheme = dark) {
                Box(Modifier.width(320.dp)) {
                    ApprovalScreen(
                        item = pending,
                        inbox = cardState,
                        nowMs = pending.createdAtEpochMs,
                        dispatch = {},
                        onBack = {},
                        scope = MobileScope.MOBILE_STANDARD.wire,
                        estopActive = false,
                    )
                }
            }
        }
        listOf(false to "light", true to "dark").forEach { (isDark, label) ->
            compose.runOnIdle { dark = isDark }
            compose.waitForIdle()
            val bitmap = compose.runOnIdle {
                val view = requireNotNull(hostView)
                val w = view.width.takeIf { it > 0 } ?: view.measuredWidth
                val h = view.height.takeIf { it > 0 } ?: view.measuredHeight
                Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
            }
            FileOutputStream(File(outDir, "outbound-send-not-sent-$label-320.png")).use {
                assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it))
            }
            bitmap.recycle()
        }
    }
}
