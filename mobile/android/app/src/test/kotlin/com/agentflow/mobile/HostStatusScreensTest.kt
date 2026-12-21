package com.agentflow.mobile

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DesktopConnectionState
import com.agentflow.mobile.core.model.HostMode
import com.agentflow.mobile.core.model.HostStatus
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.ui.screens.HostModeBanner
import com.agentflow.mobile.ui.screens.HostModeDetailScreen
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class HostStatusScreensTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun bannerAndDetailDistinguishConnectedDisconnectedUnknownAndNullStatus() {
        var status by mutableStateOf<HostStatus?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                HostModeBanner(
                    status = status,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    isResuming = false,
                    onResume = {},
                    onOpenDetail = {},
                )
            }
        }

        compose.onNodeWithText("데스크톱만 끊겼습니다").assertDoesNotExist()

        status = HostStatus(
            mode = HostMode.NORMAL,
            headlessHost = true,
            canResume = false,
            desktopConnected = false,
            desktopConnectionState = DesktopConnectionState.UNKNOWN,
        )
        assertFalse(requireNotNull(status).desktopConnected)
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertDoesNotExist()

        status = HostStatus(
            mode = HostMode.NORMAL,
            headlessHost = true,
            canResume = false,
            desktopConnected = true,
            desktopConnectionState = DesktopConnectionState.CONNECTED,
        )
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertDoesNotExist()

        status = HostStatus(
            mode = HostMode.NORMAL,
            headlessHost = true,
            canResume = false,
            desktopConnected = false,
            desktopConnectionState = DesktopConnectionState.DISCONNECTED,
        )
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertIsDisplayed()
    }

    @Test
    fun detailScreenRendersNeutralNoticeForNullAndUnknownDesktopStatus() {
        var status by mutableStateOf<HostStatus?>(null)
        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                HostModeDetailScreen(
                    hostName = "원격 Mac",
                    status = status,
                    scope = MobileScope.MOBILE_STANDARD.wire,
                    isResuming = false,
                    onResume = {},
                    onBack = {},
                )
            }
        }

        compose.onNodeWithText("호스트 연결 상태 미확인").assertIsDisplayed()
        compose.onNodeWithText("정상 동작 중").assertDoesNotExist()
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertDoesNotExist()

        status = HostStatus(
            mode = HostMode.NORMAL,
            headlessHost = true,
            canResume = false,
            desktopConnected = false,
            desktopConnectionState = DesktopConnectionState.UNKNOWN,
        )
        compose.onNodeWithText("데스크톱 연결 상태 미확인").assertIsDisplayed()
        compose.onNodeWithText("정상 동작 중").assertDoesNotExist()
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertDoesNotExist()

        status = HostStatus(
            mode = HostMode.NORMAL,
            headlessHost = true,
            canResume = false,
            desktopConnected = true,
            desktopConnectionState = DesktopConnectionState.CONNECTED,
        )
        compose.onNodeWithText("정상 동작 중").assertIsDisplayed()
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertDoesNotExist()

        status = HostStatus(
            mode = HostMode.NORMAL,
            headlessHost = true,
            canResume = false,
            desktopConnected = false,
            desktopConnectionState = DesktopConnectionState.DISCONNECTED,
        )
        compose.onNodeWithText("데스크톱만 끊겼습니다").assertIsDisplayed()
        compose.onNodeWithText("정상 동작 중").assertDoesNotExist()
    }
}
