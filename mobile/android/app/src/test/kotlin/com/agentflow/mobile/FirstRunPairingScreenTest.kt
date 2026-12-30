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
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostPreview
import com.agentflow.mobile.core.model.HostProbeResult
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.PairingPayload
import com.agentflow.mobile.core.model.TailscaleTransportKind
import com.agentflow.mobile.core.model.VpnTransportState
import com.agentflow.mobile.domain.mvi.ConnectionUiState
import com.agentflow.mobile.domain.repository.HostConnectionRepository
import com.agentflow.mobile.domain.repository.HostProfilesSnapshot
import com.agentflow.mobile.domain.usecase.ConnectRemoteHostUseCase
import com.agentflow.mobile.ui.screens.PairingActions
import com.agentflow.mobile.ui.screens.PairingCamera
import com.agentflow.mobile.ui.screens.PairingCameraAccess
import com.agentflow.mobile.ui.screens.PairingEntryScreen
import com.agentflow.mobile.viewmodel.ConnectionViewModel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w320dp-h480dp-xhdpi")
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
    fun firstRunGuideMatchesApprovedMockupAndSeparatesManualForm() {
        var skips = 0
        var clears = 0
        rule.setContent {
            AgentFlowTheme(darkTheme = false) {
                Box(Modifier.width(320.dp).height(480.dp)) {
                    PairingEntryScreen(
                        state = ConnectionUiState(
                            pairingInput = "bad://address",
                            errorMessage = "지원하지 않는 연결 주소 방식입니다: bad",
                        ),
                        actions = actions(onClearError = { clears += 1 }),
                        camera = PairingCamera(PairingCameraAccess.FIRST_REQUEST, false, {}, {}),
                        showSkipAction = true,
                        onSkip = { skips += 1 },
                    )
                }
            }
        }

        val errBounds = rule.onNodeWithText("지원하지 않는 연결 주소 방식입니다: bad")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        val guideBounds = rule.onNodeWithText("Mac에서 QR 코드를 여세요")
            .assertIsDisplayed()
            .getUnclippedBoundsInRoot()
        assertTrue(errBounds.bottom <= guideBounds.top)
        rule.onNodeWithText("1. Nara에서 설정을 여세요.").assertIsDisplayed()
        rule.onNodeWithText("2. 휴대폰과 기기를 선택하세요.").assertIsDisplayed()
        rule.onNodeWithText("3. 휴대폰 연결을 누르세요.").assertIsDisplayed()
        rule.onNodeWithText("QR 코드 스캔").assertIsDisplayed()
        rule.onNodeWithText("주소와 코드로 연결").assertIsDisplayed()
        rule.onAllNodesWithText("지원하지 않는 연결 주소 방식입니다: bad").assertCountEquals(1)
        rule.onNodeWithText("연결 링크").assertDoesNotExist()
        rule.onNodeWithText("나중에 연결").performScrollTo().assertIsDisplayed().performClick()
        rule.onNodeWithText("주소와 코드로 연결").performScrollTo().performClick()
        rule.onNodeWithText("Mac에서 QR 코드를 여세요").assertDoesNotExist()
        rule.onNodeWithText("나중에 연결").assertDoesNotExist()
        rule.onNode(hasScrollAction()).performScrollToNode(hasText("취소"))
        rule.onNodeWithText("취소").assertIsDisplayed()
        rule.runOnIdle {
            assertEquals(1, skips)
            assertEquals(1, clears)
        }
    }

    @Test
    fun firstRunCameraDeniedShowsApprovedCopyAndManualReentryHidesLaterAction() {
        var showSkip by mutableStateOf(true)
        var access by mutableStateOf(PairingCameraAccess.SETTINGS)
        var skips = 0
        rule.setContent {
            AgentFlowTheme(darkTheme = true) {
                Box(Modifier.width(320.dp).height(480.dp)) {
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

        rule.onNodeWithText("QR 코드 스캔").performClick()
        rule.onNodeWithText("카메라 권한이 필요해요").assertIsDisplayed()
        rule.onNodeWithText("권한을 거절했어요. 주소와 코드로 연결하거나 나중에 연결할 수 있어요.").assertIsDisplayed()
        rule.onNodeWithText("나중에 연결").performScrollTo().assertIsDisplayed().performClick()
        rule.runOnIdle {
            assertEquals(1, skips)
            showSkip = false
            access = PairingCameraAccess.FIRST_REQUEST
        }
        rule.onNodeWithText("나중에 연결").assertDoesNotExist()
    }

    @Test
    fun connectionViewModelUpdatesLoadedFlagAtomicallyFromSnapshot() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        Dispatchers.setMain(dispatcher)
        try {
            val snapshotFlow = MutableStateFlow(HostProfilesSnapshot())
            val repo = object : HostConnectionRepository {
                override val profiles: StateFlow<List<HostProfile>> = MutableStateFlow(emptyList())
                override val activeProfile: StateFlow<HostProfile?> = MutableStateFlow(null)
                override val vpnState: StateFlow<VpnTransportState> = MutableStateFlow(VpnTransportState())
                override val profilesSnapshot: StateFlow<HostProfilesSnapshot> = snapshotFlow
                override suspend fun saveAndActivateProfile(profile: HostProfile, bearerToken: String?) = Unit
                override suspend fun switchActiveHost(profileId: String): HostProfile? = null
                override suspend fun removeProfile(profileId: String) = Unit
                override suspend fun pairFromPayload(payload: PairingPayload, deviceLabel: String): Result<HostProfile> = error("unused")
                override suspend fun probeHost(baseUrl: String, bearerToken: String?): HostProbeResult = HostProbeResult(true)
                override suspend fun activeBearerToken(): String? = null
                override suspend fun signOutActiveDevice(): Result<Unit> = Result.success(Unit)
                override suspend fun previewHost(baseUrl: String): HostPreview = HostPreview()
            }
            val vm = ConnectionViewModel(repo, ConnectRemoteHostUseCase(repo))
            advanceUntilIdle()
            assertFalse(vm.state.value.hasLoadedProfiles)
            val host = HostProfile(
                id = "desk-1",
                displayName = "Studio Mac",
                baseUrl = "https://desk.tail.ts.net",
                transportKind = TailscaleTransportKind.TAILSCALE_MAGIC_DNS,
                isActive = true,
            )
            snapshotFlow.value = HostProfilesSnapshot(listOf(host), host, isLoaded = true)
            advanceUntilIdle()
            assertTrue(vm.state.value.hasLoadedProfiles)
            assertEquals(listOf(host), vm.state.value.profiles)
            assertEquals(host, vm.state.value.activeProfile)
        } finally {
            Dispatchers.resetMain()
        }
    }
}
