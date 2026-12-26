package com.agentflow.mobile.e2e

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import com.agentflow.mobile.InMemoryHostRepository
import com.agentflow.mobile.core.designsystem.components.nara.NaraPhoneLock
import com.agentflow.mobile.core.designsystem.components.nara.NaraReconnectionCopy
import com.agentflow.mobile.core.designsystem.theme.AgentFlowTheme
import com.agentflow.mobile.core.model.MobileScope
import com.agentflow.mobile.core.network.di.NetworkModule
import com.agentflow.mobile.core.network.interceptor.ActiveHostRegistry
import com.agentflow.mobile.core.network.interceptor.DynamicHostInterceptor
import com.agentflow.mobile.data.repository.UsageRepositoryImpl
import com.agentflow.mobile.domain.mvi.Loadable
import com.agentflow.mobile.ui.screens.EvidenceListScreen
import com.agentflow.mobile.ui.screens.UsageScreen
import java.io.File
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "w360dp-h740dp-xhdpi")
class NaraToolsUsageSettingsServerTest : WiringServerCase() {
    @Test
    fun realServerSnapshotSettingsUsageDriveEvidenceAndUsageScreens() {
        val workDir = File(root, "work")
        val projectId = call(
            "POST",
            "/api/projects",
            """{"name":"nara-tools-live","source":{"type":"local","path":"${workDir.absolutePath}"}}""",
        ).getValue("project").jsonObject.text("id")
        val sessionId = call(
            "POST",
            "/api/sessions",
            """{"provider":"claude","role":"worker","autonomy":"supervised","cwd":"${workDir.absolutePath}","projectId":"$projectId","title":"Nara tools live"}""",
        ).text("sessionId")

        val settingsJson = call("GET", "/api/settings")
        assertTrue(settingsJson.isNotEmpty())

        val token = pairedToken(MobileScope.MOBILE_STANDARD)
        val device = Device(token, MobileScope.MOBILE_STANDARD.wire)
        val snapshot = runBlocking { device.snapshots.fetchSnapshot().getOrThrow() }
        val hosts = InMemoryHostRepository(listOf(device.host), token)
        val registry = ActiveHostRegistry().apply {
            update(device.host.baseUrl, token, device.host.id, device.host.pairedAtEpochMs)
        }
        val http = NetworkModule.provideOkHttpClient(DynamicHostInterceptor(registry))
        val retrofit = NetworkModule.provideRetrofit(http, json)
        val api = NetworkModule.provideApiService(retrofit)
        val usageRepo = UsageRepositoryImpl(hosts, api, registry)
        val usageResult = runBlocking { usageRepo.load() }
        val usageLoadable = usageResult.fold(
            onSuccess = { Loadable.Loaded(it) },
            onFailure = { Loadable.Failed(it.message ?: "error") },
        )

        var openedSession: String? = null
        var authExpired by mutableStateOf(false)
        var reconnected = false
        var showUsage by mutableStateOf(false)

        compose.setContent {
            AgentFlowTheme(darkTheme = false) {
                if (showUsage) {
                    UsageScreen(
                        state = usageLoadable,
                        nowMs = System.currentTimeMillis(),
                        onRetry = {},
                        onBack = { showUsage = false },
                    )
                } else {
                    EvidenceListScreen(
                        title = "프로젝트",
                        targets = snapshot.evidence,
                        connected = true,
                        authExpired = authExpired,
                        onOpenPairing = {
                            reconnected = true
                            authExpired = false
                        },
                        onOpen = {},
                        projects = snapshot.projects,
                        onOpenSession = { session, _ -> openedSession = session.sessionId },
                    )
                }
            }
        }

        compose.onNodeWithText("Nara tools live").assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(sessionId, openedSession) }

        authExpired = true
        compose.onAllNodesWithTag("nara-reconnection-note").assertCountEquals(1)
        compose.onNodeWithText(NaraReconnectionCopy.DEFAULT_EXPIRED).assertIsDisplayed()
        compose.onNodeWithText(NaraReconnectionCopy.ACTION_RECONNECT).performClick()
        compose.runOnIdle { assertTrue(reconnected) }

        showUsage = true
        when (usageLoadable) {
            is Loadable.Loaded -> {
                compose.onNode(hasScrollAction()).performScrollToNode(hasText(NaraPhoneLock.DESKTOP_ONLY_NOTICE))
                compose.onNodeWithText(NaraPhoneLock.DESKTOP_ONLY_NOTICE).assertIsDisplayed()
            }
            is Loadable.Failed -> compose.onNodeWithText("값을 받지 못했어요").assertIsDisplayed()
            else -> error("unexpected usage state: $usageLoadable")
        }
    }
}
