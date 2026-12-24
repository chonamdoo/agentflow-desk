package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.ui.screens.CompactionSettings
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class CompactionServerTest : WiringServerCase() {

    private class Phone(val host: HostProfile, val workspace: WorkspaceViewModel)

    private fun phone(tokenScope: MobileScope): Phone {
        val token = pairedToken(tokenScope)
        val host = Device(token, MobileScope.MOBILE_STANDARD.wire).host
        val registry = ActiveHostRegistry().apply { update(host.baseUrl, token, host.id, host.pairedAtEpochMs) }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        val workspace = WorkspaceViewModel(
            WorkspaceRepository(
                InMemoryHostRepository(listOf(host), token),
                registry,
                NetworkModule.provideWorkspaceApi(retrofit),
                SessionExpiry(),
            ) { error("Unexpected note") },
            DevicePrefs(RuntimeEnvironment.getApplication()),
        )
        return Phone(host, workspace)
    }

    private fun SemanticsNodeInteraction.pressInSheet() {
        assertIsDisplayed().assertIsEnabled().performSemanticsAction(SemanticsActions.OnClick)
    }

    @Test
    fun theRealServerSavesThePhonesCompactionSettingAndRefusesAReadonlyPhone() {
        val owner = phone(MobileScope.MOBILE_STANDARD)
        val refused = phone(MobileScope.MOBILE_READONLY)
        var device by mutableStateOf(refused)
        compose.setContent {
            AgentFlowTheme {
                key(device) {
                    CompactionSettings(device.host, device.workspace, writable = true)
                }
            }
        }
        fun saved() = call("GET", "/api/settings")["compaction"]?.jsonObject
        fun choose(level: String) {
            await { compose.onAllNodesWithText("모델에 맡겨요.", substring = true).fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("compaction-auto").performClick()
            compose.onNodeWithText(level).performScrollTo().pressInSheet()
            compose.onNodeWithText("저장").pressInSheet()
        }
        val before = saved()
        choose("75%")
        await { compose.onAllNodesWithText("승인·검토 권한으로 다시 연결해 주세요.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals(before, saved())

        compose.runOnIdle { device = owner }
        compose.waitForIdle()
        choose("75%")
        await { compose.onAllNodesWithText("75%가 차면", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("75", saved()!!.text("autoCompactThresholdPercent"))
        val idleOffered = compose.onAllNodesWithTag("compaction-idle-switch").fetchSemanticsNodes().isNotEmpty()
        assertEquals("idleCompactEnabled" in saved()!!, idleOffered)
        if (idleOffered) {
            compose.onNodeWithTag("compaction-idle-switch").performClick()
            await { compose.onAllNodesWithTag("compaction-idle-percent").fetchSemanticsNodes().isNotEmpty() }
            assertEquals("true", saved()!!.text("idleCompactEnabled"))
        }
    }
}
