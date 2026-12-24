package com.agentflow.mobile

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.ActionClass
import com.agentflow.mobile.core.model.ActionDescriptor
import com.agentflow.mobile.core.model.BotApprovalItem
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.domain.mvi.PairingStep
import com.agentflow.mobile.notification.ApprovalNotifier
import com.agentflow.mobile.push.approvalAlertWording
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingScreen
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ApprovalAlertWordingTest {
    @get:Rule
    val compose = createComposeRule()

    private val pushOff = "승인이 필요할 때만 알립니다. 앱이 화면에 떠 있지 않으면 알림이 오지 않습니다"

    @Test
    fun aBuildWithPushKeepsTheOldSentenceAndThisBuildTellsTheTruth() {
        assertEquals("승인이 필요할 때만 보냅니다", approvalAlertWording(pushEnabled = true))
        assertEquals(pushOff, approvalAlertWording(pushEnabled = false))
        assertEquals(pushOff, approvalAlertWording())
    }

    @Test
    fun thePairingPermissionStepSaysNothingArrivesWhileTheAppIsClosed() {
        compose.setContent {
            AgentFlowTheme {
                PairingScreen(
                    state = ConnectionUiState(pairingStep = PairingStep.PERMISSIONS),
                    actions = PairingActions(
                        onUpdateInput = {},
                        onStage = {},
                        onConfirmQrSummary = {},
                        onCodesMatch = {},
                        onCodesDiffer = {},
                        onConnect = {},
                        onFinishPermissions = {},
                        onRestart = {},
                        onRetry = {},
                        onUpdateManualName = {},
                        onUpdateManualHost = {},
                        onUpdateManualToken = {},
                        onSubmitManual = {},
                        onClose = {},
                        onLoadDevices = {},
                        onRevokeCurrentDevice = {},
                        onRegisterBiometric = {},
                    ),
                    devices = Loadable.Idle,
                    nowMs = 1_765_000_000_000L,
                )
            }
        }

        compose.onNodeWithText("$pushOff.", substring = true).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun theSystemNotificationChannelIsRewordedOnAPhoneThatAlreadyHasIt() {
        val app = RuntimeEnvironment.getApplication()
        Shadows.shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)
        val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.createNotificationChannel(
            NotificationChannel(ApprovalNotifier.CHANNEL_ID, "승인 알림", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "승인이 필요할 때만 보냅니다."
            },
        )

        assertTrue(ApprovalNotifier(app).post(approval()))

        assertEquals("$pushOff.", manager.getNotificationChannel(ApprovalNotifier.CHANNEL_ID).description)
    }

    @Test
    fun startingTheAppRewordsTheChannelEvenWithoutTheNotificationPermission() {
        val app = RuntimeEnvironment.getApplication() as AgentFlowApplication
        val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        manager.createNotificationChannel(
            NotificationChannel(ApprovalNotifier.CHANNEL_ID, "승인 알림", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "승인이 필요할 때만 보냅니다."
            },
        )

        app.onCreate()

        assertEquals("$pushOff.", manager.getNotificationChannel(ApprovalNotifier.CHANNEL_ID).description)
    }

    @Test
    fun startingTheAppAddsNoChannelToAPhoneThatNeverHadOne() {
        val app = RuntimeEnvironment.getApplication() as AgentFlowApplication
        val manager = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

        app.onCreate()

        assertNull(manager.getNotificationChannel(ApprovalNotifier.CHANNEL_ID))
    }

    private fun approval() = BotApprovalItem(
        approvalId = "apr_1",
        cardId = "apr:apr_1",
        botId = "bot-ops",
        botDisplayName = "OpsBot",
        runId = "run-1",
        actionId = "act-1",
        descriptor = ActionDescriptor(
            actionClass = ActionClass.FINANCIAL,
            toolName = "pay_invoice",
            target = "vendor@example.test",
            reversible = false,
            tainted = false,
            payloadSha256 = "a".repeat(64),
            policyEpoch = 2,
        ),
        botProseNote = "",
        createdAtEpochMs = 1_000L,
        expiresAtEpochMs = 2_000_000_000_000L,
    )
}
