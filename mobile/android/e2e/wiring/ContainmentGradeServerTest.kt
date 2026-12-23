package com.agentflow.mobile.e2e

import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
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
import com.agentflow.mobile.core.model.EstopState
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.EstopRepositoryImpl
import com.agentflow.mobile.domain.repository.BiometricSignRequest
import com.agentflow.mobile.domain.repository.BiometricSigner
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.domain.usecase.ToggleGlobalHaltUseCase
import com.agentflow.mobile.ui.screens.GlobalHaltScreen
import com.agentflow.mobile.viewmodel.GlobalHaltViewModel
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
    private object NoSigner : BiometricSigner {
        override suspend fun sign(request: BiometricSignRequest): Result<String> =
            Result.failure(IllegalStateException("this journey never releases"))
    }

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
        val first = load()
        assertFalse(first.estop.active)
        assertNull(first.estop.containmentGrade)
        val halt = GlobalHaltViewModel(ToggleGlobalHaltUseCase(ownerHalts, NoSigner))
        halt.syncFromSnapshot(first.estop)

        compose.setContent {
            val state by halt.state.collectAsState()
            AgentFlowTheme {
                GlobalHaltScreen(
                    state = state,
                    connected = true,
                    onEngage = halt::engageGlobalHalt,
                    onConfirmStepOne = {},
                    onRequestBiometricRelease = {},
                    onResetRelease = {},
                    onBack = {},
                )
            }
        }

        compose.onNodeWithText("확인할 수 없음").assertIsDisplayed()
        compose.onNode(hasText("전체 정지") and hasClickAction()).performClick()
        await { halt.state.value.estop.active }
        assertTrue(load().estop.active)
        compose.onNodeWithText("전체 정지 중").assertIsDisplayed()
        compose.onNodeWithText("확인할 수 없음").assertIsDisplayed()
        compose.onAllNodesWithText("seatbelt", substring = true).assertCountEquals(0)
    }

    @Test
    fun haltingThroughTheRealServerKeepsTheGradeAlreadyShown() {
        val ownerToken = pairedToken(MobileScope.MOBILE_STANDARD)
        val halt = GlobalHaltViewModel(
            ToggleGlobalHaltUseCase(halts(Device(ownerToken, MobileScope.MOBILE_STANDARD.wire), ownerToken), NoSigner),
        )
        halt.syncFromSnapshot(EstopState(active = false, containmentGrade = "B · microVM"))

        compose.setContent {
            val state by halt.state.collectAsState()
            AgentFlowTheme {
                GlobalHaltScreen(
                    state = state,
                    connected = true,
                    onEngage = halt::engageGlobalHalt,
                    onConfirmStepOne = {},
                    onRequestBiometricRelease = {},
                    onResetRelease = {},
                    onBack = {},
                )
            }
        }

        compose.onNode(hasText("전체 정지") and hasClickAction()).performClick()
        await { halt.state.value.estop.active }
        compose.onNodeWithText("B · microVM").assertIsDisplayed()
    }
}
