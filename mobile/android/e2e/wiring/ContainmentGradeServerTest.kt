package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.DeskSnapshot
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.EstopRepositoryImpl
import com.agentflow.mobile.domain.mvi.GlobalHaltUiState
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.ui.screens.GlobalHaltScreen
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h800dp-xhdpi")
class ContainmentGradeServerTest : WiringServerCase() {
    private fun halts(device: Device, token: String): EstopRepositoryImpl {
        val registry = ActiveHostRegistry().apply { update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs) }
        val retrofit = NetworkModule.provideRetrofit(NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry)), json)
        return EstopRepositoryImpl(
            InMemoryHostRepository(listOf(device.host), token),
            NetworkModule.provideApiService(retrofit),
            registry,
            SessionExpiry(),
        )
    }

    @Test
    fun theHaltScreenDoesNotInventAProtectionLevelTheRealServerNeverSends() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val readonlyToken = pairedToken(MobileScope.MOBILE_READONLY)
        val owner = Device(ownerToken, MobileScope.MOBILE_STANDARD.wire)
        val staleReadonly = Device(readonlyToken, MobileScope.MOBILE_STANDARD.wire)
        val ownerHalts = halts(owner, ownerToken)
        fun load(): DeskSnapshot = runBlocking { owner.snapshots.fetchSnapshot().getOrThrow() }

        assertTrue(runBlocking { halts(staleReadonly, readonlyToken).engage("wiring") }.isFailure)
        var snapshot by mutableStateOf(load())
        assertFalse(snapshot.estop.active)
        assertNull(snapshot.estop.containmentGrade)

        compose.setContent {
            AgentFlowTheme {
                GlobalHaltScreen(
                    state = GlobalHaltUiState(estop = snapshot.estop),
                    connected = true,
                    onEngage = {
                        runBlocking { ownerHalts.engage("wiring").getOrThrow() }
                        snapshot = load()
                    },
                    onConfirmStepOne = {},
                    onRequestBiometricRelease = {},
                    onResetRelease = {},
                    onBack = {},
                )
            }
        }

        compose.onNodeWithText("확인할 수 없음").assertIsDisplayed()
        compose.onNode(hasText("전체 정지") and hasClickAction()).performClick()
        await { snapshot.estop.active }
        assertTrue(load().estop.active)
        compose.onNodeWithText("전체 정지 중").assertIsDisplayed()
        compose.onNodeWithText("확인할 수 없음").assertIsDisplayed()
        compose.onAllNodesWithText("seatbelt", substring = true).assertCountEquals(0)
    }
}
