package com.agentflow.mobile

import android.content.Context
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingCamera
import com.agentflow.mobile.ui.screens.PairingCameraAccess
import com.agentflow.mobile.ui.screens.PairingCameraHistory
import com.agentflow.mobile.ui.screens.PairingEntryScreen
import com.agentflow.mobile.ui.screens.pairingCameraAccess
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xxhdpi")
class PairingCameraAccessTest {
    @get:Rule
    val rule = createComposeRule()

    private var input by mutableStateOf(ConnectionUiState())
    private var access by mutableStateOf(PairingCameraAccess.FIRST_REQUEST)
    private val events = mutableListOf<String>()

    private fun show(dark: Boolean, compact: Boolean = false, unavailable: Boolean = false) {
        val actions = PairingActions(
            onUpdateInput = { input = input.copy(pairingInput = it) },
            onStage = { events.add("stage:$it") },
            onConfirmQrSummary = { error("unexpected confirmation") },
            onCodesMatch = { error("unexpected match") },
            onCodesDiffer = {},
            onConnect = { error("unexpected connection") },
            onFinishPermissions = {},
            onRestart = {},
            onRetry = {},
            onUpdateManualName = { input = input.copy(manualNameInput = it) },
            onUpdateManualHost = { input = input.copy(manualHostInput = it) },
            onUpdateManualToken = { input = input.copy(manualTokenInput = it) },
            onSubmitManual = { events.add("manual:${input.manualHostInput}") },
            onClose = { events.add("close") },
            onLoadDevices = {},
            onRevokeCurrentDevice = {},
            onRegisterBiometric = {},
        )
        rule.setContent {
            AgentFlowTheme(darkTheme = dark) {
                Box(Modifier.width(if (compact) 320.dp else 360.dp).height(if (compact) 440.dp else 740.dp)) {
                    PairingEntryScreen(
                        state = input,
                        actions = actions,
                        camera = PairingCamera(
                            access = access,
                            settingsUnavailable = unavailable,
                            openSettings = { events.add("settings") },
                            check = { events.add("check:$access") },
                        ),
                    )
                }
            }
        }
    }

    @Test
    fun onlyADenialWithoutRationaleOffersSettingsAndAGrantAlwaysRestoresScanning() {
        for (denied in listOf(false, true)) {
            for (rationale in listOf(false, true)) {
                assertEquals(PairingCameraAccess.SCAN, pairingCameraAccess(true, denied, rationale))
            }
            assertEquals(PairingCameraAccess.RETRY, pairingCameraAccess(false, denied, true))
        }
        assertEquals(PairingCameraAccess.FIRST_REQUEST, pairingCameraAccess(false, false, false))
        assertEquals(PairingCameraAccess.SETTINGS, pairingCameraAccess(false, true, false))
    }

    @Test
    fun denialSurvivesReopeningUntilAnObservedGrantClearsIt() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        fun reopen(rationale: Boolean = false): PairingCameraAccess {
            val history = PairingCameraHistory(context)
            history.observe(granted = false)
            return pairingCameraAccess(false, history.denied, rationale)
        }
        assertEquals(PairingCameraAccess.FIRST_REQUEST, reopen())
        PairingCameraHistory(context).observe(granted = false, result = false)
        assertEquals(PairingCameraAccess.RETRY, reopen(rationale = true))
        PairingCameraHistory(context).observe(granted = false, result = false)
        assertEquals(PairingCameraAccess.SETTINGS, reopen())
        PairingCameraHistory(context).observe(granted = true)
        assertEquals(PairingCameraAccess.FIRST_REQUEST, reopen())
    }

    @Test
    fun dismissingTheFirstPromptLeavesRetryAvailableWithAnEmptyOrNegativeResult() {
        val context = ApplicationProvider.getApplicationContext<Context>()
        val history = PairingCameraHistory(context)
        history.observe(granted = false, result = null)
        assertEquals(PairingCameraAccess.FIRST_REQUEST, pairingCameraAccess(false, history.denied, false))
        history.observe(granted = false, result = false)
        access = pairingCameraAccess(false, PairingCameraHistory(context).denied, false)
        show(dark = true, compact = true)
        rule.onNodeWithText("주소로 연결").assertIsDisplayed()
        rule.onNodeWithText("카메라 설정 열기").assertIsDisplayed()
        rule.onNode(hasScrollAction()).performScrollToNode(hasText("카메라 권한 확인"))
        rule.onNodeWithText("카메라 권한 확인").assertIsDisplayed().performClick()
        rule.runOnIdle { assertEquals(listOf("check:SETTINGS"), events) }
        history.observe(granted = true, result = true)
        assertEquals(false, PairingCameraHistory(context).denied)
    }

    @Test
    fun firstRequestIsExplicitAndRetryRemainsSecondaryOnAShortScreen() {
        show(dark = false, compact = true)
        rule.onNodeWithText("카메라 허용").assertIsDisplayed()
        rule.onNodeWithText("주소로 연결").assertDoesNotExist()
        assertTrue(events.isEmpty())
        rule.onNodeWithText("카메라 허용").performClick()
        rule.runOnIdle { access = PairingCameraAccess.RETRY }
        rule.onNodeWithText("카메라 허용").assertDoesNotExist()
        rule.onNodeWithText("카메라 설정 열기").assertDoesNotExist()
        val address = rule.onNodeWithText("주소로 연결").assertIsDisplayed().getUnclippedBoundsInRoot()
        val retry = rule.onNodeWithText("카메라 권한 확인").assertIsDisplayed()
        val camera = retry.getUnclippedBoundsInRoot()
        assertTrue(address.bottom - address.top >= 48.dp)
        assertTrue(camera.bottom - camera.top >= 48.dp)
        assertTrue(address.bottom < camera.top && camera.bottom <= 440.dp)
        retry.performClick()
        rule.runOnIdle { assertEquals(listOf("check:FIRST_REQUEST", "check:RETRY"), events) }
    }

    @Test
    fun deniedCameraOpensManualFormWithoutRequestingAccessAndBackPreservesDraft() {
        access = PairingCameraAccess.SETTINGS
        show(dark = true)
        rule.onNodeWithText("주소로 연결할 수 있어요").assertIsDisplayed()
        rule.onNodeWithText("주소로 연결").performClick()
        val submit = rule.onNode(hasText("직접 연결") and hasClickAction())
        submit.assertIsNotEnabled()
        rule.onNodeWithText("호스트 주소").performTextInput("https://studio.example.invalid")
        rule.onNodeWithContentDescription("뒤로").performClick()
        rule.onNodeWithText("주소로 연결").performClick()
        rule.onNodeWithText("https://studio.example.invalid").assertIsDisplayed()
        rule.runOnIdle { input = input.copy(isBusy = true) }
        submit.assertIsNotEnabled()
        rule.runOnIdle { input = input.copy(isBusy = false) }
        submit.performClick()
        rule.onNodeWithContentDescription("뒤로").performClick()
        rule.onNodeWithContentDescription("뒤로").performClick()
        rule.runOnIdle { assertEquals(listOf("manual:https://studio.example.invalid", "close"), events) }
    }

    @Test
    fun settingsUnavailableKeepsLinkStagingReachableWithoutSubmittingHostCredentials() {
        access = PairingCameraAccess.SETTINGS
        show(dark = false, unavailable = true)
        rule.onNodeWithText("앱 설정을 열 수 없습니다").assertIsDisplayed()
        rule.onNodeWithText("카메라 권한 확인").performScrollTo().assertIsDisplayed()
        rule.onNodeWithText("카메라 설정 열기").performClick()
        rule.onNodeWithText("주소로 연결").performClick()
        rule.onNodeWithText("연결 링크").performScrollTo().performTextInput("agentflow://pair?sample")
        rule.onNodeWithText("다음").performScrollTo().performClick()
        rule.runOnIdle { assertEquals(listOf("settings", "stage:agentflow://pair?sample"), events) }
    }
}
