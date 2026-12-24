package com.agentflow.mobile

import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.ui.screens.GlobalHaltScreen
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class ContainmentGradeScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(estop: EstopState) {
        compose.setContent {
            AgentFlowTheme {
                GlobalHaltScreen(
                    state = GlobalHaltUiState(estop = estop),
                    connected = true,
                    onEngage = {},
                    onConfirmStepOne = {},
                    onRequestBiometricRelease = {},
                    onResetRelease = {},
                    onBack = {},
                )
            }
        }
    }

    @Test
    fun anUnknownGradeSaysItCannotBeChecked() {
        show(EstopState(active = false))

        compose.onNodeWithText("확인할 수 없음").assertIsDisplayed()
        compose.onAllNodesWithText("seatbelt", substring = true).assertCountEquals(0)
    }

    @Test
    fun aKnownGradeIsShownAsSent() {
        show(EstopState(active = false, containmentGrade = "B · microVM"))

        compose.onNodeWithText("B · microVM").assertIsDisplayed()
    }
}
