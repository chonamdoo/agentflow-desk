package com.agentflow.mobile

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingCamera
import com.agentflow.mobile.ui.screens.PairingCameraAccess
import com.agentflow.mobile.ui.screens.PairingEntryScreen
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class FirstRunPairingScreenTest {
    @get:Rule
    val rule = createComposeRule()

    private fun actions(
        onSkip: () -> Unit = {},
        onClearError: () -> Unit = {},
        onClose: () -> Unit = {},
    ) = PairingActions(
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
        onClose = onClose,
        onLoadDevices = {},
        onRevokeCurrentDevice = {},
        onRegisterBiometric = {},
        onClearError = onClearError,
    )

    @Test
    fun firstRunShowsMacSetupPathAndSingleErrorAndLaterActionInLightTheme() {
        var skips = 0
        var clears = 0
        rule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    PairingEntryScreen(
                        state = ConnectionUiState(
                            pairingInput = "bad://address",
                            errorMessage = "지원하지 않는 페어링 스킴입니다: bad",
                        ),
                        actions = actions(onClearError = { clears += 1 }),
                        camera = PairingCamera(PairingCameraAccess.FIRST_REQUEST, false, {}, {}),
                        showSkipAction = true,
                        onSkip = { skips += 1 },
                    )
                }
            }
        }

        rule.onNodeWithText("Mac에서 연결 코드를 여세요").assertIsDisplayed()
        rule.onNodeWithText("1. Mac의 Nara에서 설정을 여세요.").assertIsDisplayed()
        rule.onNodeWithText("2. 휴대폰과 기기를 선택하세요.").assertIsDisplayed()
        rule.onNodeWithText("3. 휴대폰 연결을 누르세요.").assertIsDisplayed()
        rule.onNodeWithText("QR 코드 스캔이나 주소와 코드 입력으로 연결할 수 있어요.").assertIsDisplayed()
        rule.onAllNodesWithText("지원하지 않는 페어링 스킴입니다: bad").assertCountEquals(1)
        rule.onNodeWithText("나중에 연결").performScrollTo().assertIsDisplayed().performClick()
        rule.onNodeWithText("주소와 연결 코드로 직접 연결").performScrollTo().performClick()
        rule.runOnIdle {
            assertEquals(1, skips)
            assertEquals(1, clears)
        }
    }

    @Test
    fun manualReentryHidesLaterActionAndCameraDeniedShowsGuideAndLaterOnFirstRun() {
        var showSkip by mutableStateOf(true)
        var access by mutableStateOf(PairingCameraAccess.SETTINGS)
        var skips = 0
        rule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(360.dp).height(740.dp)) {
                    PairingEntryScreen(
                        state = ConnectionUiState(),
                        actions = actions(),
                        camera = PairingCamera(access, false, {}, {}),
                        showSkipAction = showSkip,
                        onSkip = { skips += 1 },
                    )
                }
            }
        }

        rule.onNodeWithText("Mac에서 연결 코드를 여세요").assertIsDisplayed()
        rule.onNodeWithText("2. 휴대폰과 기기를 선택하세요.").assertIsDisplayed()
        rule.onNodeWithText("3. 휴대폰 연결을 누르세요.").assertIsDisplayed()
        rule.onNodeWithText("나중에 연결").performScrollTo().assertIsDisplayed().performClick()
        rule.runOnIdle {
            assertEquals(1, skips)
            showSkip = false
            access = PairingCameraAccess.FIRST_REQUEST
        }
        rule.onNodeWithText("나중에 연결").assertDoesNotExist()
    }
}
