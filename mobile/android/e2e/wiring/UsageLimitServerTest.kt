package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.isOff
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.AccountFailoverUiState
import com.agentflow.mobile.core.model.HostProfile
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.WorkspaceRepository
import com.agentflow.mobile.domain.repository.SessionExpiry
import com.agentflow.mobile.prefs.DevicePrefs
import com.agentflow.mobile.prefs.LastChat
import com.agentflow.mobile.ui.screens.UsageLimitSettings
import com.agentflow.mobile.viewmodel.WorkspaceViewModel
import java.io.File
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h1400dp-xhdpi")
class UsageLimitServerTest : PhoneServerCase() {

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

    private fun stopAtTheLimit() = File(root, "bin/claude").writeText(
        listOf(
            "#!/bin/sh",
            "IFS= read -r first || first=",
            "case \"\$* \$first\" in *--no-session-persistence*) exit 0 ;; esac",
            "/bin/sleep 2",
            "printf '%s\\n' '{\"is_error\":true,\"result\":\"weekly limit reached · resets Monday 00:00 UTC\"}'",
            "exit 1",
        ).joinToString("\n", postfix = "\n"),
    )

    @Test
    fun aRealLimitStopShowsTheCardAndAnotherConversationsStopShowsTheNotice() {
        stopAtTheLimit()
        val project = newProject("reading-club")
        val session = newConversation(project, "모임 준비")
        val other = newConversation(project, "뒷정리")
        onPhone(LastChat(project, session)) {
            await { compose.onAllNodesWithTag("composer-input").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("composer-input").performTextInput("모집 글을 써 줘")
            compose.onNodeWithTag("composer-primary-action").performClick()
            awaitText("Claude 사용 한도가 찼어요")
            awaitText("다시 쓸 수 있는 시각: Monday 00:00 UTC.")
            compose.onNodeWithText("서버 오류 글").performClick()
            awaitText("weekly limit reached")
            compose.onAllNodesWithText("이 대화를 이어서 해요", substring = true).assertCountEquals(0)

            call("POST", "/api/sessions/$other/messages", """{"text":"정리해 줘"}""")
            awaitText("멈춘 대화를 열면 어떻게 이어지는지 볼 수 있어요.")
        }
        assertEquals(1, savedItems(session, "error").size)
    }

    @Test
    fun theRealServerSavesThePhonesLimitSettingAndRefusesAReadonlyPhone() {
        val owner = phone(MobileScope.MOBILE_STANDARD)
        val refused = phone(MobileScope.MOBILE_READONLY)
        var device by mutableStateOf(refused)
        compose.setContent {
            AgentFlowTheme {
                key(device) {
                    UsageLimitSettings(device.host, device.workspace, writable = true, accounts = AccountFailoverUiState())
                }
            }
        }
        fun saved() = call("GET", "/api/settings")["sessions"]!!.jsonObject.text("autoRetry")
        fun flip() {
            await { compose.onAllNodesWithTag("usage-limit-resume-switch").fetchSemanticsNodes().isNotEmpty() }
            compose.onNodeWithTag("usage-limit-resume-switch").performClick()
        }
        assertEquals("true", saved())
        flip()
        await { compose.onAllNodesWithText("승인·검토 권한으로 다시 연결해 주세요.", substring = true).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("true", saved())

        compose.runOnIdle { device = owner }
        compose.waitForIdle()
        flip()
        await { compose.onAllNodes(hasTestTag("usage-limit-resume-switch") and isOff()).fetchSemanticsNodes().isNotEmpty() }
        assertEquals("false", saved())
    }
}
